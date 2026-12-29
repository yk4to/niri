//! `zwp_virtual_keyboard_v1` handling.
//!
//! Smithay sends virtual keys straight to the focused surface, so they trigger no binds and never
//! reach the input method. This routes them through our input handling instead, like the keys of a
//! physical keyboard, except when:
//!
//! - the client is an input method: it uses its virtual keyboard to pass on the keys that it didn't
//!   handle, and routing those would send them right back to it;
//! - the keymap doesn't match the seat's: such clients type arbitrary characters by uploading a
//!   keymap for them, so their key codes only make sense together with it.

use std::collections::HashSet;
use std::os::fd::{AsFd as _, OwnedFd};

use smithay::backend::input::{
    Device, DeviceCapability, Event, InputBackend, InputEvent, KeyState, KeyboardKeyEvent,
    UnusedEvent,
};
use smithay::input::keyboard::{xkb, Keycode};
use smithay::output::Output;
use smithay::reexports::wayland_protocols_misc::zwp_virtual_keyboard_v1::server::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use smithay::reexports::wayland_protocols_misc::zwp_virtual_keyboard_v1::server::zwp_virtual_keyboard_v1::{
    self, ZwpVirtualKeyboardV1,
};
use smithay::reexports::wayland_server::backend::ClientId;
use smithay::reexports::wayland_server::protocol::wl_keyboard;
use smithay::reexports::wayland_server::{
    delegate_dispatch, delegate_global_dispatch, Client, DataInit, Dispatch, DisplayHandle,
};
use smithay::wayland::virtual_keyboard::{
    VirtualKeyboardManagerGlobalData, VirtualKeyboardManagerState, VirtualKeyboardUserData,
};

use crate::input::backend_ext::NiriInputDevice;
use crate::niri::State;
use crate::utils::get_monotonic_time;

/// Difference between evdev and XKB key codes.
const EVDEV_OFFSET: u32 = 8;

/// XKB key codes of the digit row and the three letter rows.
const CHARACTER_KEYS: [std::ops::RangeInclusive<u32>; 4] = [10..=21, 24..=35, 38..=48, 52..=61];

pub struct VirtualKeyboardInputBackend;

/// State of a virtual keyboard whose keys go through our input handling.
#[derive(Debug, Default)]
pub struct RoutedVirtualKeyboard {
    pressed: HashSet<Keycode>,
}

#[derive(Clone, Debug, Hash, Eq, PartialEq)]
pub struct VirtualKeyboard(ZwpVirtualKeyboardV1);

impl Device for VirtualKeyboard {
    fn id(&self) -> String {
        use smithay::reexports::wayland_server::Resource as _;
        format!("virtual keyboard {}", self.0.id())
    }

    fn name(&self) -> String {
        String::from("virtual keyboard")
    }

    fn has_capability(&self, capability: DeviceCapability) -> bool {
        matches!(capability, DeviceCapability::Keyboard)
    }

    fn usb_id(&self) -> Option<(u32, u32)> {
        None
    }

    fn syspath(&self) -> Option<std::path::PathBuf> {
        None
    }
}

impl NiriInputDevice for VirtualKeyboard {
    fn output(&self, _state: &State) -> Option<Output> {
        None
    }
}

pub struct VirtualKeyboardKeyEvent {
    keyboard: VirtualKeyboard,
    time: u32,
    key_code: Keycode,
    state: KeyState,
    count: u32,
}

impl Event<VirtualKeyboardInputBackend> for VirtualKeyboardKeyEvent {
    fn time(&self) -> u64 {
        u64::from(self.time) * 1000 // millis to micros
    }

    fn device(&self) -> VirtualKeyboard {
        self.keyboard.clone()
    }
}

impl KeyboardKeyEvent<VirtualKeyboardInputBackend> for VirtualKeyboardKeyEvent {
    fn key_code(&self) -> Keycode {
        self.key_code
    }

    fn state(&self) -> KeyState {
        self.state
    }

    fn count(&self) -> u32 {
        self.count
    }
}

impl InputBackend for VirtualKeyboardInputBackend {
    type Device = VirtualKeyboard;

    type KeyboardKeyEvent = VirtualKeyboardKeyEvent;
    type PointerAxisEvent = UnusedEvent;
    type PointerButtonEvent = UnusedEvent;
    type PointerMotionEvent = UnusedEvent;
    type PointerMotionAbsoluteEvent = UnusedEvent;

    type GestureSwipeBeginEvent = UnusedEvent;
    type GestureSwipeUpdateEvent = UnusedEvent;
    type GestureSwipeEndEvent = UnusedEvent;
    type GesturePinchBeginEvent = UnusedEvent;
    type GesturePinchUpdateEvent = UnusedEvent;
    type GesturePinchEndEvent = UnusedEvent;
    type GestureHoldBeginEvent = UnusedEvent;
    type GestureHoldEndEvent = UnusedEvent;

    type TouchDownEvent = UnusedEvent;
    type TouchUpEvent = UnusedEvent;
    type TouchMotionEvent = UnusedEvent;
    type TouchCancelEvent = UnusedEvent;
    type TouchFrameEvent = UnusedEvent;
    type TabletToolAxisEvent = UnusedEvent;
    type TabletToolProximityEvent = UnusedEvent;
    type TabletToolTipEvent = UnusedEvent;
    type TabletToolButtonEvent = UnusedEvent;

    type SwitchToggleEvent = UnusedEvent;

    type SpecialEvent = UnusedEvent;
}

delegate_global_dispatch!(State: [ZwpVirtualKeyboardManagerV1: VirtualKeyboardManagerGlobalData] => VirtualKeyboardManagerState);
delegate_dispatch!(State: [ZwpVirtualKeyboardManagerV1: ()] => VirtualKeyboardManagerState);

type UserData = VirtualKeyboardUserData<State>;

impl Dispatch<ZwpVirtualKeyboardV1, UserData> for State {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &ZwpVirtualKeyboardV1,
        request: zwp_virtual_keyboard_v1::Request,
        data: &UserData,
        dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match &request {
            zwp_virtual_keyboard_v1::Request::Keymap { format, fd, size } => {
                state.release_virtual_keyboard(resource);
                if *format == wl_keyboard::KeymapFormat::XkbV1 as u32
                    && !is_input_method(dh, client)
                    && read_keymap(fd, *size as usize)
                        .is_some_and(|keymap| state.matches_seat_keymap(&keymap))
                {
                    state
                        .niri
                        .routed_virtual_keyboards
                        .insert(resource.clone(), RoutedVirtualKeyboard::default());
                }
            }
            zwp_virtual_keyboard_v1::Request::Key {
                time,
                key,
                state: key_state,
            } if state.niri.routed_virtual_keyboards.contains_key(resource)
                && !is_input_method(dh, client) =>
            {
                let key_state = if *key_state == 1 {
                    KeyState::Pressed
                } else {
                    KeyState::Released
                };
                state.virtual_keyboard_key(resource, *time, *key, key_state);
                return;
            }
            // The modifier keys themselves already updated the seat.
            zwp_virtual_keyboard_v1::Request::Modifiers { .. }
                if state.niri.routed_virtual_keyboards.contains_key(resource) =>
            {
                return
            }
            _ => (),
        }

        <VirtualKeyboardManagerState as Dispatch<ZwpVirtualKeyboardV1, UserData, State>>::request(
            state, client, resource, request, data, dh, data_init,
        );
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &ZwpVirtualKeyboardV1,
        _data: &UserData,
    ) {
        state.release_virtual_keyboard(resource);
    }
}

impl State {
    fn virtual_keyboard_key(
        &mut self,
        keyboard: &ZwpVirtualKeyboardV1,
        time: u32,
        key: u32,
        state: KeyState,
    ) {
        let Some(routed) = self.niri.routed_virtual_keyboards.get_mut(keyboard) else {
            return;
        };

        let key_code = Keycode::new(key.saturating_add(EVDEV_OFFSET));
        // Some clients repeat the press while a key is held. Seat keyboards repeat on their own.
        let changed = match state {
            KeyState::Pressed => routed.pressed.insert(key_code),
            KeyState::Released => routed.pressed.remove(&key_code),
        };
        if !changed {
            return;
        }

        let event = VirtualKeyboardKeyEvent {
            keyboard: VirtualKeyboard(keyboard.clone()),
            time,
            key_code,
            state,
            count: routed.pressed.len() as u32,
        };
        self.process_input_event(InputEvent::<VirtualKeyboardInputBackend>::Keyboard { event });
    }

    /// Stops routing the virtual keyboard's keys, releasing the held ones.
    fn release_virtual_keyboard(&mut self, keyboard: &ZwpVirtualKeyboardV1) {
        let Some(routed) = self.niri.routed_virtual_keyboards.get(keyboard) else {
            return;
        };

        let time = get_monotonic_time().as_millis() as u32;
        for key_code in routed.pressed.clone() {
            let key = key_code.raw() - EVDEV_OFFSET;
            self.virtual_keyboard_key(keyboard, time, key, KeyState::Released);
        }

        self.niri.routed_virtual_keyboards.remove(keyboard);
    }

    /// Whether the keymap has the same characters in the same places as the seat's.
    ///
    /// The rest may differ, for example by an option that the client doesn't know about.
    fn matches_seat_keymap(&mut self, keymap: &xkb::Keymap) -> bool {
        let keyboard = self.niri.seat.get_keyboard().unwrap();
        keyboard.with_xkb_state(self, |context| {
            let xkb = context.xkb().lock().unwrap();
            let layout = xkb.active_layout().0;
            // SAFETY: the reference doesn't outlive the Xkb.
            let seat_keymap = unsafe { xkb.keymap() };
            same_characters(keymap, 0, seat_keymap, layout)
        })
    }
}

fn same_characters(
    a: &xkb::Keymap,
    a_layout: xkb::LayoutIndex,
    b: &xkb::Keymap,
    b_layout: xkb::LayoutIndex,
) -> bool {
    CHARACTER_KEYS.into_iter().flatten().all(|key| {
        let key = Keycode::new(key);
        (0..2).all(|level| {
            a.key_get_syms_by_level(key, a_layout, level)
                == b.key_get_syms_by_level(key, b_layout, level)
        })
    })
}

fn read_keymap(fd: &OwnedFd, size: usize) -> Option<xkb::Keymap> {
    let fd = fd.as_fd().try_clone_to_owned().ok()?;
    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
    // SAFETY: the same as what Smithay does with this fd.
    unsafe {
        xkb::Keymap::new_from_fd(
            &context,
            fd,
            size,
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
    }
    .ok()
    .flatten()
}

fn is_input_method(dh: &DisplayHandle, client: &Client) -> bool {
    let mut found = false;
    let _ = dh.backend_handle().with_all_objects_for(client.id(), |id| {
        found |= id.interface().name == "zwp_input_method_v2";
    });
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keymap(layout: &str, options: Option<&str>) -> xkb::Keymap {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let options = options.map(String::from);
        xkb::Keymap::new_from_names(&context, "", "", layout, "", options, 0).unwrap()
    }

    #[test]
    fn keymaps_match_by_characters() {
        let us = keymap("us", None);
        assert!(same_characters(&us, 0, &keymap("us", None), 0));
        assert!(same_characters(
            &us,
            0,
            &keymap("us", Some("ctrl:nocaps")),
            0
        ));
        assert!(same_characters(&us, 0, &keymap("de,us", None), 1));
        assert!(!same_characters(&us, 0, &keymap("de", None), 0));
    }
}
