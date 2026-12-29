//! Upscaling of videos and their conversion to HDR in a helper process.
//!
//! The helper runs a proprietary AI model, so it is kept out of niri: it can crash or stall
//! without taking the session along. niri sends it the client's video buffers and keeps drawing
//! the most recent result in their place. Until there is one, the client's buffer is shown.

use std::cell::RefCell;
use std::io::{self, IoSlice, IoSliceMut};
use std::os::fd::{AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::process::CommandExt;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};
use std::{mem, ptr};

use calloop::generic::Generic;
use calloop::{Interest, Mode, PostAction, RegistrationToken};
use niri_config::output::HdrMode;
use smithay::backend::allocator::dmabuf::{Dmabuf, DmabufFlags};
use smithay::backend::allocator::{Buffer as _, Fourcc, Modifier};
use smithay::backend::renderer::gles::GlesTexture;
use smithay::backend::renderer::utils::{Buffer, CommitCounter, RendererSurfaceStateUserData};
use smithay::backend::renderer::ImportDma;
use smithay::output::Output;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Resource;
use smithay::utils::{Buffer as BufferCoords, Logical, Physical, Size};
use smithay::wayland::color::management::ColorManagementSurfaceCachedState;
use smithay::wayland::compositor::{with_states, with_surface_tree_downward, TraversalAction};
use smithay::wayland::dmabuf::get_dmabuf;

use crate::layout::LayoutElement as _;
use crate::niri::State;
use crate::render_helpers::blend::ContentColor;

const JOB: u32 = 1;
const RELEASE: u32 = 2;
const FRAME: u32 = 3;
const FAILED: u32 = 4;

const SUPER_RESOLUTION: u32 = 1;
const HDR: u32 = 2;
const INDICATOR: u32 = 4;

/// Output buffers of the helper.
const BUFFERS: usize = 4;
/// Smaller ones are previews and ads.
const MIN_SIZE: (i32, i32) = (480, 270);
const MAX_SIZE: i32 = 4096;
/// How long a new size must last before the models are loaded for it.
const RESIZE_DELAY: Duration = Duration::from_millis(300);
/// How long the enhanced video keeps its place against a larger one without new frames.
const STALE_AFTER: Duration = Duration::from_secs(1);
/// When to stop waiting for a frame and show the client's own. Loading the models takes longer, but
/// then there is no enhanced frame yet that would look stuck.
const LATE_AFTER: Duration = Duration::from_millis(250);
const HUNG_AFTER: Duration = Duration::from_secs(10);
const RETRY_AFTER: Duration = Duration::from_secs(10);
const MAX_FAILURES: u32 = 3;

/// Commits of enhanced frames, far from those of client buffers so that switching between the two
/// counts as damage.
const FIRST_COMMIT: usize = 1 << 40;

/// `ve_msg` in the helper's `protocol.h`.
#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Message {
    type_: u32,
    serial: u32,
    flags: u32,
    quality: u32,
    peak: u32,
    width: u32,
    height: u32,
    out_width: u32,
    out_height: u32,
    index: u32,
    fourcc: u32,
    planes: u32,
    modifier: u64,
    offset: [u32; 4],
    stride: [u32; 4],
}

const _: () = assert!(mem::size_of::<Message>() == 88);

/// The frame to draw in place of the surface's own buffer.
#[derive(Debug, Clone)]
pub struct EnhancedFrame {
    pub texture: GlesTexture,
    /// Size of the client buffer it was made from.
    pub source: Size<i32, BufferCoords>,
    pub content: ContentColor,
    pub commit: CommitCounter,
}

type EnhancedFrameUserData = RefCell<Option<EnhancedFrame>>;

/// Returns the frame to draw instead of the surface's buffer, if there is one.
pub fn enhanced_frame(states: &smithay::wayland::compositor::SurfaceData) -> Option<EnhancedFrame> {
    states
        .data_map
        .get::<EnhancedFrameUserData>()?
        .borrow()
        .clone()
}

#[derive(Debug)]
struct Process {
    child: Child,
    socket: OwnedFd,
    token: RegistrationToken,
    buffers: Vec<(u32, GlesTexture)>,
    in_flight: Option<Job>,
}

#[derive(Debug)]
struct Job {
    message: Message,
    surface: WlSurface,
    // Keeps the client from reusing the buffer while the helper reads it.
    buffer: Buffer,
    sent: Instant,
}

#[derive(Debug)]
struct Shown {
    /// `None` if the helper that made it is gone.
    index: Option<u32>,
    size: Size<i32, Physical>,
    flags: u32,
}

/// The one video that is being enhanced.
#[derive(Debug)]
struct Current {
    surface: WlSurface,
    root: WlSurface,
    output: Output,
    area: i32,
    source: Size<i32, BufferCoords>,
    commit: CommitCounter,
    last_commit: Instant,
    size: Size<i32, Physical>,
    new_size: Option<(Size<i32, Physical>, Instant)>,
    queued: Option<Job>,
    shown: Option<Shown>,
    /// Whether the output should be in HDR for it. Also set while the models are loaded again, so
    /// that the display doesn't switch back and forth.
    hdr: bool,
}

#[derive(Debug)]
pub struct VideoEnhancement {
    enabled: bool,
    process: Option<Process>,
    current: Option<Current>,
    serial: u32,
    commit: CommitCounter,
    failures: u32,
    retry_at: Option<Instant>,
}

impl Default for VideoEnhancement {
    fn default() -> Self {
        Self {
            enabled: true,
            process: None,
            current: None,
            serial: 0,
            commit: CommitCounter::from(FIRST_COMMIT),
            failures: 0,
            retry_at: None,
        }
    }
}

struct Candidate {
    surface: WlSurface,
    buffer: Buffer,
    dmabuf: Dmabuf,
    commit: CommitCounter,
    /// Size on screen, before the scale of the output and the window.
    dst: Size<f64, Logical>,
}

/// Finds the largest SDR video in a surface tree.
fn find_video(root: &WlSurface) -> Option<Candidate> {
    let mut found: Option<Candidate> = None;
    with_surface_tree_downward(
        root,
        (),
        |_, states, _| {
            let data = states.data_map.get::<RendererSurfaceStateUserData>();
            if data.is_some_and(|d| d.lock().unwrap().children_offset(states).is_some()) {
                TraversalAction::DoChildren(())
            } else {
                TraversalAction::SkipChildren
            }
        },
        |surface, states, _| {
            let Some(data) = states.data_map.get::<RendererSurfaceStateUserData>() else {
                return;
            };
            let data = data.lock().unwrap();
            let (Some(view), Some(buffer)) = (data.view(), data.buffer()) else {
                return;
            };
            // Players and browsers use NV12 for video only.
            let Ok(dmabuf) = get_dmabuf(buffer) else {
                return;
            };
            if dmabuf.format().code != Fourcc::Nv12 {
                return;
            }
            let dst = view.dst.to_f64();
            if found
                .as_ref()
                .is_some_and(|f| f.dst.w * f.dst.h >= dst.w * dst.h)
            {
                return;
            }
            let description = states
                .cached_state
                .get::<ColorManagementSurfaceCachedState>()
                .current()
                .description;
            if ContentColor::from_description(description) != ContentColor::Sdr {
                return;
            }
            found = Some(Candidate {
                surface: surface.clone(),
                buffer: buffer.clone(),
                dmabuf: dmabuf.clone(),
                commit: data.current_commit(),
                dst,
            });
        },
        |_, _, _| true,
    );
    found
}

/// What the helper should do to a video of the given size, shown at `out`.
///
/// `None` if there is nothing to gain.
fn plan(
    config: &niri_config::VideoEnhancement,
    size: Size<i32, Physical>,
    out: Size<i32, Physical>,
    hdr: bool,
) -> Option<u32> {
    let fits = |size: Size<i32, Physical>| size.w <= MAX_SIZE && size.h <= MAX_SIZE;
    if out.w < MIN_SIZE.0 || out.h < MIN_SIZE.1 || !fits(size) || !fits(out) {
        return None;
    }
    let mut flags = 0;
    if config.super_resolution && out.w > size.w && out.h > size.h {
        flags |= SUPER_RESOLUTION;
    }
    if config.hdr && hdr {
        flags |= HDR;
    }
    if flags == 0 {
        return None;
    }
    if config.indicator {
        flags |= INDICATOR;
    }
    Some(flags)
}

impl VideoEnhancement {
    /// Whether the window with this root surface shows a video converted to HDR.
    pub fn shows_hdr(&self, root: &WlSurface) -> bool {
        self.current
            .as_ref()
            .is_some_and(|c| c.root == *root && c.hdr)
    }

    fn release(&mut self, index: Option<u32>) {
        if let (Some(process), Some(index)) = (&self.process, index) {
            let message = Message {
                type_: RELEASE,
                index,
                ..Default::default()
            };
            // If this fails, the socket's event source notices too.
            let _ = send(&process.socket, &message, &[]);
        }
    }

    /// Goes back to showing the client's own buffers.
    fn hide(&mut self) -> Option<Output> {
        let current = self.current.as_mut()?;
        let shown = current.shown.take()?;
        let output = current.output.clone();
        if current.surface.is_alive() {
            with_states(&current.surface, |states| {
                if let Some(frame) = states.data_map.get::<EnhancedFrameUserData>() {
                    frame.replace(None);
                }
            });
        }
        self.release(shown.index);
        Some(output)
    }
}

impl State {
    pub fn toggle_video_enhancement(&mut self) {
        let enhancement = &mut self.niri.video_enhancement;
        enhancement.enabled = !enhancement.enabled;
        enhancement.failures = 0;
        enhancement.retry_at = None;
        self.clear_video_enhancement();

        // A paused video doesn't commit.
        let windows = self.niri.layout.windows();
        let roots: Vec<_> = windows
            .map(|(_, mapped)| mapped.toplevel().wl_surface().clone())
            .collect();
        for root in roots {
            self.update_video_enhancement(&root);
        }
    }

    fn clear_video_enhancement(&mut self) {
        self.hide_enhanced_frame();
        if let Some(current) = self.niri.video_enhancement.current.take() {
            // The output may have to leave HDR.
            if current.hdr && self.niri.output_state.contains_key(&current.output) {
                self.niri.queue_redraw(&current.output);
            }
        }
    }

    /// Stops waiting for a helper that doesn't answer.
    fn check_video_enhancer(&mut self) {
        let process = self.niri.video_enhancement.process.as_ref();
        let Some(job) = process.and_then(|p| p.in_flight.as_ref()) else {
            return;
        };
        let waited = job.sent.elapsed();
        if waited >= LATE_AFTER {
            self.hide_enhanced_frame();
        }
        if waited >= HUNG_AFTER {
            self.on_video_enhancer_exit();
        }
    }

    fn hide_enhanced_frame(&mut self) {
        if let Some(output) = self.niri.video_enhancement.hide() {
            if self.niri.output_state.contains_key(&output) {
                self.niri.queue_redraw(&output);
            }
        }
    }

    /// Hands a newly committed video frame to the helper.
    pub fn update_video_enhancement(&mut self, root: &WlSurface) {
        let config = self.niri.config.borrow().video_enhancement.clone();
        let enhancement = &self.niri.video_enhancement;
        if enhancement
            .current
            .as_ref()
            .is_some_and(|c| !c.surface.is_alive())
        {
            self.clear_video_enhancement();
        }

        let is_current = self
            .niri
            .video_enhancement
            .current
            .as_ref()
            .is_some_and(|c| c.root == *root);
        let plan = (self.niri.video_enhancement.enabled && config.is_on())
            .then(|| self.plan_video_enhancement(&config, root))
            .flatten();
        let Some((video, output, out, flags, peak)) = plan else {
            if is_current {
                self.clear_video_enhancement();
            }
            return;
        };

        let now = Instant::now();
        let area = out.w * out.h;
        let enhancement = &mut self.niri.video_enhancement;
        if let Some(current) = &enhancement.current {
            if current.surface != video.surface || current.source != video.dmabuf.size() {
                let stale = now.duration_since(current.last_commit) > STALE_AFTER;
                if current.root != *root && !stale && current.area >= area {
                    return;
                }
                self.clear_video_enhancement();
            }
        }

        let enhancement = &mut self.niri.video_enhancement;
        let current = enhancement.current.get_or_insert_with(|| Current {
            surface: video.surface.clone(),
            root: root.clone(),
            output: output.clone(),
            area,
            source: video.dmabuf.size(),
            commit: CommitCounter::default(),
            last_commit: now,
            size: out,
            new_size: None,
            queued: None,
            shown: None,
            hdr: false,
        });
        if current.last_commit != now && current.commit == video.commit && current.size == out {
            return;
        }
        current.commit = video.commit;
        current.last_commit = now;
        current.output = output;
        current.area = area;

        // Loading the models for every step of a resize would only show stutter.
        if current.size == out {
            current.size = out;
            current.new_size = None;
        } else {
            match current.new_size {
                Some((size, since)) if size == out => {
                    if now.duration_since(since) >= RESIZE_DELAY {
                        current.size = out;
                        current.new_size = None;
                    }
                }
                _ => current.new_size = Some((out, now)),
            }
        }

        let format = video.dmabuf.format();
        let mut message = Message {
            type_: JOB,
            flags,
            quality: config.quality as u32,
            peak,
            width: video.dmabuf.width(),
            height: video.dmabuf.height(),
            out_width: current.size.w as u32,
            out_height: current.size.h as u32,
            fourcc: format.code as u32,
            planes: video.dmabuf.num_planes() as u32,
            modifier: format.modifier.into(),
            ..Default::default()
        };
        for (i, (offset, stride)) in
            std::iter::zip(video.dmabuf.offsets(), video.dmabuf.strides()).enumerate()
        {
            message.offset[i] = offset;
            message.stride[i] = stride;
        }

        if flags & HDR == 0 {
            current.hdr = false;
        }
        // Loading the models for something else takes most of a second.
        let size = if flags & SUPER_RESOLUTION != 0 {
            current.size
        } else {
            Size::from((message.width as i32, message.height as i32))
        };
        let reload = (current.shown.as_ref()).is_some_and(|s| s.size != size || s.flags != flags);

        // Replaces a frame that is still waiting: only the latest one is of use.
        current.queued = Some(Job {
            message,
            surface: video.surface,
            buffer: video.buffer,
            sent: now,
        });
        if reload {
            self.hide_enhanced_frame();
        }
        self.check_video_enhancer();
        self.submit_video_frame();
    }

    #[allow(clippy::type_complexity)]
    fn plan_video_enhancement(
        &self,
        config: &niri_config::VideoEnhancement,
        root: &WlSurface,
    ) -> Option<(Candidate, Output, Size<i32, Physical>, u32, u32)> {
        let (mapped, output) = self.niri.layout.find_window_and_output(root)?;
        let output = output?.clone();
        let video = find_video(root)?;

        let scale = output.current_scale().fractional_scale() * mapped.ui_scale();
        let out = video.dst.to_physical(scale).to_i32_round();
        let size = Size::from((video.dmabuf.width() as i32, video.dmabuf.height() as i32));

        let hdr = self.niri.output_hdr_config(&output);
        let peak = hdr.as_ref().map_or(0, |(_, caps)| caps.max_luminance);
        // Like Windows, this only helps while the display is in HDR. In auto mode that takes a
        // fullscreen window.
        let hdr = hdr.is_some_and(|(hdr, _)| match hdr.mode {
            HdrMode::On => true,
            HdrMode::Auto => {
                mapped.sizing_mode().is_fullscreen()
                    && self
                        .niri
                        .layout
                        .monitor_for_output(&output)
                        .and_then(|mon| mon.active_window())
                        .is_some_and(|active| active.id() == mapped.id())
            }
        });

        let flags = plan(config, size, out, hdr)?;
        // Same placeholder as for displays that don't report their peak.
        let peak = if peak > 0 { u32::from(peak) } else { 500 };
        Some((video, output, out, flags, peak))
    }

    fn submit_video_frame(&mut self) {
        let enhancement = &mut self.niri.video_enhancement;
        if enhancement
            .process
            .as_ref()
            .is_some_and(|p| p.in_flight.is_some())
            || enhancement
                .current
                .as_ref()
                .is_none_or(|c| c.queued.is_none())
        {
            return;
        }

        if enhancement.process.is_none() && !self.start_video_enhancer() {
            return;
        }

        let enhancement = &mut self.niri.video_enhancement;
        let process = enhancement.process.as_mut().unwrap();
        let mut job = enhancement.current.as_mut().unwrap().queued.take().unwrap();
        enhancement.serial = enhancement.serial.wrapping_add(1);
        job.message.serial = enhancement.serial;
        job.sent = Instant::now();

        let Ok(dmabuf) = get_dmabuf(&job.buffer) else {
            return;
        };
        let fds: Vec<_> = dmabuf.handles().collect();
        match send(&process.socket, &job.message, &fds) {
            Ok(()) => process.in_flight = Some(job),
            Err(err) => warn!("error sending a frame to the video enhancer: {err}"),
        }
    }

    fn start_video_enhancer(&mut self) -> bool {
        let enhancement = &self.niri.video_enhancement;
        if enhancement.failures >= MAX_FAILURES
            || enhancement.retry_at.is_some_and(|at| Instant::now() < at)
        {
            return false;
        }
        let Some(helper) = self.niri.config.borrow().video_enhancement.helper.clone() else {
            return false;
        };

        let result = spawn(&helper).and_then(|(child, socket)| {
            let source = Generic::new(socket.try_clone()?, Interest::READ, Mode::Level);
            let token = self
                .niri
                .event_loop
                .insert_source(source, |_, _, state| {
                    state.on_video_enhancer_readable();
                    Ok(PostAction::Continue)
                })
                .map_err(|err| io::Error::other(err.to_string()))?;
            Ok(Process {
                child,
                socket,
                token,
                buffers: Vec::new(),
                in_flight: None,
            })
        });
        match result {
            Ok(process) => {
                debug!("started the video enhancer, pid {}", process.child.id());
                self.niri.video_enhancement.process = Some(process);
                true
            }
            Err(err) => {
                warn!("error starting the video enhancer: {err}");
                self.niri.video_enhancement.failures = MAX_FAILURES;
                false
            }
        }
    }

    fn on_video_enhancer_readable(&mut self) {
        loop {
            let Some(process) = &self.niri.video_enhancement.process else {
                return;
            };
            match receive(&process.socket) {
                Ok(Some((message, fd))) => self.on_video_enhancer_message(message, fd),
                Err(err) if err.kind() == io::ErrorKind::WouldBlock => return,
                Err(err) if err.kind() == io::ErrorKind::Interrupted => (),
                Ok(None) | Err(_) => {
                    self.on_video_enhancer_exit();
                    return;
                }
            }
        }
    }

    fn on_video_enhancer_exit(&mut self) {
        let Some(mut process) = self.niri.video_enhancement.process.take() else {
            return;
        };
        self.niri.event_loop.remove(process.token);
        // It closed its end, so nothing is lost even if it hangs.
        let _ = process.child.kill();
        let _ = process.child.wait();

        // Without work it leaves by itself, to free the video memory.
        if process.in_flight.is_some() {
            let enhancement = &mut self.niri.video_enhancement;
            enhancement.failures += 1;
            enhancement.retry_at = Some(Instant::now() + RETRY_AFTER);
            warn!(
                "the video enhancer stopped unexpectedly ({} of {MAX_FAILURES})",
                enhancement.failures
            );
            self.clear_video_enhancement();
        } else {
            debug!("the video enhancer left");
            if let Some(current) = &mut self.niri.video_enhancement.current {
                // The frame of a paused video stays, but there is nobody left to return it to.
                if let Some(shown) = &mut current.shown {
                    shown.index = None;
                }
            }
        }
    }

    fn on_video_enhancer_message(&mut self, message: Message, fd: Option<OwnedFd>) {
        let Some(process) = &mut self.niri.video_enhancement.process else {
            return;
        };
        let Some(job) = process
            .in_flight
            .take_if(|job| job.message.serial == message.serial)
        else {
            return;
        };

        match message.type_ {
            FRAME => {
                if let Some(texture) = self.import_enhanced_frame(&message, fd) {
                    self.show_enhanced_frame(&job, &message, texture);
                } else {
                    self.niri.video_enhancement.release(Some(message.index));
                }
            }
            FAILED => {
                let enhancement = &mut self.niri.video_enhancement;
                enhancement.failures += 1;
                if enhancement.failures >= MAX_FAILURES {
                    warn!("giving up on video enhancement");
                    enhancement.enabled = false;
                    self.clear_video_enhancement();
                }
            }
            type_ => warn!("unknown message from the video enhancer: {type_}"),
        }
        self.submit_video_frame();
    }

    fn import_enhanced_frame(
        &mut self,
        message: &Message,
        fd: Option<OwnedFd>,
    ) -> Option<GlesTexture> {
        if let Some(fd) = fd {
            let size = (message.width as i32, message.height as i32);
            let format = Fourcc::try_from(message.fourcc).ok()?;
            let modifier = Modifier::from(message.modifier);
            let mut builder = Dmabuf::builder(size, format, modifier, DmabufFlags::empty());
            builder.add_plane(fd, 0, message.offset[0], message.stride[0]);
            let dmabuf = builder.build()?;
            let texture = self
                .backend
                .with_primary_renderer(|renderer| renderer.import_dmabuf(&dmabuf, None))?
                .map_err(|err| warn!("error importing an enhanced frame: {err:?}"))
                .ok()?;
            let process = self.niri.video_enhancement.process.as_mut()?;
            if process.buffers.len() == BUFFERS {
                process.buffers.remove(0);
            }
            process.buffers.push((message.index, texture));
        }
        let process = self.niri.video_enhancement.process.as_ref()?;
        let (_, texture) = process.buffers.iter().find(|(i, _)| *i == message.index)?;
        Some(texture.clone())
    }

    fn show_enhanced_frame(&mut self, job: &Job, message: &Message, texture: GlesTexture) {
        let enhancement = &mut self.niri.video_enhancement;
        enhancement.failures = 0;

        let Some(current) = enhancement
            .current
            .as_mut()
            .filter(|c| c.surface == job.surface && c.surface.is_alive())
        else {
            enhancement.release(Some(message.index));
            return;
        };

        let hdr = message.flags & HDR != 0;
        let old = current.shown.replace(Shown {
            index: Some(message.index),
            size: Size::from((message.width as i32, message.height as i32)),
            flags: message.flags,
        });
        current.hdr = hdr;
        enhancement.commit.increment();
        let frame = EnhancedFrame {
            texture,
            source: current.source,
            content: if hdr {
                ContentColor::HdrPq
            } else {
                ContentColor::Sdr
            },
            commit: enhancement.commit,
        };
        with_states(&current.surface, |states| {
            states
                .data_map
                .insert_if_missing(|| EnhancedFrameUserData::new(None));
            let data = states.data_map.get::<EnhancedFrameUserData>().unwrap();
            data.replace(Some(frame));
        });
        let output = current.output.clone();
        if let Some(old) = old {
            enhancement.release(old.index);
        }
        if self.niri.output_state.contains_key(&output) {
            self.niri.queue_redraw(&output);
        }
    }
}

fn spawn(helper: &std::path::Path) -> io::Result<(Child, OwnedFd)> {
    let mut fds = [0; 2];
    let flags = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC | libc::SOCK_NONBLOCK;
    if unsafe { libc::socketpair(libc::AF_UNIX, flags, 0, fds.as_mut_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let [ours, theirs] = fds.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });

    let mut command = Command::new(helper);
    command.stdin(Stdio::null()).stdout(Stdio::null());
    let raw = theirs.as_raw_fd();
    unsafe {
        command.pre_exec(crate::utils::signals::unblock_all);
        command.pre_exec(move || {
            // The helper blocks on its end.
            if libc::fcntl(raw, libc::F_SETFL, 0) < 0 {
                return Err(io::Error::last_os_error());
            }
            // dup2() onto itself would keep the close-on-exec flag.
            let res = if raw == 3 {
                libc::fcntl(raw, libc::F_SETFD, 0)
            } else {
                libc::dup2(raw, 3)
            };
            if res < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let child = command.spawn()?;
    Ok((child, ours))
}

/// Room for the file descriptors of one message.
#[repr(C, align(8))]
struct Control([u8; 64]);

fn send(socket: &OwnedFd, message: &Message, fds: &[BorrowedFd<'_>]) -> io::Result<()> {
    let bytes = unsafe {
        std::slice::from_raw_parts(
            ptr::from_ref(message).cast::<u8>(),
            mem::size_of::<Message>(),
        )
    };
    let mut iov = [IoSlice::new(bytes)];
    let mut control = Control([0; 64]);
    let mut header: libc::msghdr = unsafe { mem::zeroed() };
    header.msg_iov = iov.as_mut_ptr().cast();
    header.msg_iovlen = 1;

    let len = mem::size_of_val(fds) as u32;
    if !fds.is_empty() {
        let space = unsafe { libc::CMSG_SPACE(len) } as usize;
        if space > control.0.len() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        header.msg_control = control.0.as_mut_ptr().cast();
        header.msg_controllen = space as _;
        unsafe {
            let cmsg = libc::CMSG_FIRSTHDR(&header);
            (*cmsg).cmsg_level = libc::SOL_SOCKET;
            (*cmsg).cmsg_type = libc::SCM_RIGHTS;
            (*cmsg).cmsg_len = libc::CMSG_LEN(len) as _;
            // BorrowedFd is a transparent RawFd.
            ptr::copy_nonoverlapping(
                fds.as_ptr().cast::<u8>(),
                libc::CMSG_DATA(cmsg),
                len as usize,
            );
        }
    }

    let flags = libc::MSG_NOSIGNAL | libc::MSG_DONTWAIT;
    if unsafe { libc::sendmsg(socket.as_raw_fd(), &header, flags) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Returns `None` once the other side is gone.
fn receive(socket: &OwnedFd) -> io::Result<Option<(Message, Option<OwnedFd>)>> {
    let mut message = Message::default();
    let bytes = unsafe {
        std::slice::from_raw_parts_mut(
            ptr::from_mut(&mut message).cast::<u8>(),
            mem::size_of::<Message>(),
        )
    };
    let mut iov = [IoSliceMut::new(bytes)];
    let mut control = Control([0; 64]);
    let mut header: libc::msghdr = unsafe { mem::zeroed() };
    header.msg_iov = iov.as_mut_ptr().cast();
    header.msg_iovlen = 1;
    header.msg_control = control.0.as_mut_ptr().cast();
    // The helper sends at most one.
    header.msg_controllen = unsafe { libc::CMSG_SPACE(mem::size_of::<RawFd>() as u32) } as _;

    let flags = libc::MSG_DONTWAIT | libc::MSG_CMSG_CLOEXEC;
    let len = unsafe { libc::recvmsg(socket.as_raw_fd(), &mut header, flags) };
    if len < 0 {
        return Err(io::Error::last_os_error());
    }

    let mut fd = None;
    unsafe {
        let cmsg = libc::CMSG_FIRSTHDR(&header);
        if !cmsg.is_null()
            && (*cmsg).cmsg_level == libc::SOL_SOCKET
            && (*cmsg).cmsg_type == libc::SCM_RIGHTS
        {
            let raw = libc::CMSG_DATA(cmsg).cast::<RawFd>().read_unaligned();
            fd = Some(OwnedFd::from_raw_fd(raw));
        }
    }
    if len as usize != mem::size_of::<Message>() {
        return Ok(None);
    }
    Ok(Some((message, fd)))
}

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::os::fd::AsFd;

    use super::*;

    fn config() -> niri_config::VideoEnhancement {
        niri_config::VideoEnhancement {
            super_resolution: true,
            hdr: true,
            ..Default::default()
        }
    }

    #[test]
    fn plan_only_what_helps() {
        let full_hd = Size::from((1920, 1080));
        let uhd = Size::from((3840, 2160));

        assert_eq!(
            plan(&config(), full_hd, uhd, true),
            Some(SUPER_RESOLUTION | HDR)
        );
        assert_eq!(plan(&config(), full_hd, uhd, false), Some(SUPER_RESOLUTION));
        // Nothing to upscale.
        assert_eq!(plan(&config(), uhd, uhd, true), Some(HDR));
        assert_eq!(plan(&config(), uhd, full_hd, false), None);
        // Previews.
        let preview = Size::from((400, 225));
        assert_eq!(plan(&config(), (320, 180).into(), preview, true), None);

        let off = niri_config::VideoEnhancement::default();
        assert_eq!(plan(&off, full_hd, uhd, true), None);
    }

    #[test]
    fn messages_carry_file_descriptors() {
        let mut fds = [0; 2];
        let flags = libc::SOCK_SEQPACKET | libc::SOCK_CLOEXEC;
        assert_eq!(
            unsafe { libc::socketpair(libc::AF_UNIX, flags, 0, fds.as_mut_ptr()) },
            0
        );
        let [a, b] = fds.map(|fd| unsafe { OwnedFd::from_raw_fd(fd) });

        assert_eq!(receive(&b).unwrap_err().kind(), io::ErrorKind::WouldBlock);

        let message = Message {
            type_: FRAME,
            serial: 7,
            modifier: 1 << 60,
            stride: [1, 2, 3, 4],
            ..Default::default()
        };
        let file = File::open("/dev/null").unwrap();
        send(&a, &message, &[file.as_fd()]).unwrap();
        send(&a, &message, &[]).unwrap();
        let (received, fd) = receive(&b).unwrap().unwrap();
        assert_eq!(received, message);
        assert!(fd.is_some());
        let (received, fd) = receive(&b).unwrap().unwrap();
        assert_eq!(received, message);
        assert!(fd.is_none());

        drop(a);
        assert!(receive(&b).unwrap().is_none());
    }
}
