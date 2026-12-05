use smithay::input::pointer::{
    AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
    GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
    GestureSwipeUpdateEvent, GrabStartData as PointerGrabStartData, MotionEvent, PointerGrab,
    PointerInnerHandle, RelativeMotionEvent,
};
use smithay::input::SeatHandler;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::utils::{Logical, Point};

use crate::niri::State;

/// Smithay's `ClickGrab` for surfaces of windows with a `scale-factor` rule.
///
/// Smithay expresses a focused surface's position as a plain offset, so niri picks the offset
/// for each pointer position such that the surface-local coordinates come out in client units.
/// The default click grab keeps the offset from the button press, which is only right at the
/// press location; this grab recomputes it on every motion instead.
pub struct UiScaleClickGrab {
    start_data: PointerGrabStartData<State>,
    /// Origin of the focused surface in global compositor coordinates.
    origin: Point<f64, Logical>,
    ui_scale: f64,
}

impl UiScaleClickGrab {
    /// `start_data.focus` must hold the offset niri computed for `start_data.location`.
    pub fn new(start_data: PointerGrabStartData<State>, ui_scale: f64) -> Self {
        let pos = start_data.location;
        let origin = start_data.focus.as_ref().map_or(pos, |(_, offset)| {
            // offset = pos - (pos - origin) / ui_scale, solved for origin.
            pos - (pos - *offset).upscale(ui_scale)
        });

        Self {
            start_data,
            origin,
            ui_scale,
        }
    }

    fn focus(&self, location: Point<f64, Logical>) -> Option<(WlSurface, Point<f64, Logical>)> {
        let (surface, _) = self.start_data.focus.as_ref()?;
        let offset = location - (location - self.origin).downscale(self.ui_scale);
        Some((surface.clone(), offset))
    }
}

/// Touch counterpart of [`UiScaleClickGrab`].
///
/// Smithay's default touch grab keeps each touch point's surface offset from its down event and
/// ignores the focus niri passes with later events, so a replacement grab cannot help. Instead,
/// niri rewrites the location it hands to smithay while that grab is active on a window with a
/// `scale-factor` rule, so that smithay's `location - offset` comes out in client units.
#[derive(Debug)]
pub struct TouchUiScale {
    /// Origin of the touched surface in global compositor coordinates.
    origin: Point<f64, Logical>,
    /// Surface offset that smithay keeps for the touch points.
    offset: Point<f64, Logical>,
    ui_scale: f64,
    /// Touch points currently down.
    pub touch_points: usize,
}

impl TouchUiScale {
    /// `offset` must be the one niri computed for `location`.
    pub fn new(location: Point<f64, Logical>, offset: Point<f64, Logical>, ui_scale: f64) -> Self {
        Self {
            origin: location - (location - offset).upscale(ui_scale),
            offset,
            ui_scale,
            touch_points: 0,
        }
    }

    /// Location to give smithay for a touch point at `location`.
    pub fn adjust(&self, location: Point<f64, Logical>) -> Point<f64, Logical> {
        self.offset + (location - self.origin).downscale(self.ui_scale)
    }
}

impl PointerGrab<State> for UiScaleClickGrab {
    fn motion(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        _focus: Option<(<State as SeatHandler>::PointerFocus, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        handle.motion(data, self.focus(event.location), event);
    }

    fn relative_motion(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        focus: Option<(<State as SeatHandler>::PointerFocus, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn button(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);
        if handle.current_pressed().is_empty() {
            // No more buttons are pressed, release the grab.
            handle.unset_grab(self, data, event.serial, event.time, false);
        }
    }

    fn axis(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        details: AxisFrame,
    ) {
        handle.axis(data, details);
    }

    fn frame(&mut self, data: &mut State, handle: &mut PointerInnerHandle<'_, State>) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event);
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event);
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event);
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event);
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event);
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event);
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event);
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut State,
        handle: &mut PointerInnerHandle<'_, State>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event);
    }

    fn start_data(&self) -> &PointerGrabStartData<State> {
        &self.start_data
    }

    fn unset(&mut self, _data: &mut State) {}
}
