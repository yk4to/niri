use insta::assert_snapshot;
use wayland_client::protocol::wl_keyboard::KeyState;

use super::*;

const CTRL: u32 = 1 << 2;
const KEY_A: u32 = 30;

#[test]
fn modifiers_reach_the_input_method() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));

    let id = f.add_client();
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);
    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.ack_last_and_commit();
    f.double_roundtrip(id);

    let ime = f.add_client();
    f.roundtrip(ime);
    let _grab = f.client(ime).state.grab_keyboard();
    let ime_keyboard = f.client(ime).state.create_virtual_keyboard();
    f.double_roundtrip(ime);
    f.client(ime).state.format_recent_grab_events();

    let remote = f.add_client();
    f.roundtrip(remote);
    let keyboard = f.client(remote).state.create_virtual_keyboard();
    keyboard.modifiers(CTRL, 0, 0, 0);
    keyboard.key(0, KEY_A, KeyState::Pressed as u32);
    keyboard.key(0, KEY_A, KeyState::Released as u32);
    f.roundtrip(remote);
    f.double_roundtrip(ime);
    f.double_roundtrip(id);
    assert_snapshot!(f.client(ime).state.format_recent_grab_events(), @r"
    modifiers: depressed=4, latched=0, locked=0, group=0
    key pressed: 30
    key released: 30
    ");
    let state = &mut f.client(id).state;
    assert_snapshot!(state.format_recent_keyboard_events(&surface), @r"
    enter: []
    modifiers: depressed=0, latched=0, locked=0, group=0
    ");

    // What the input method passes on goes to the window, not back to the input method.
    ime_keyboard.modifiers(0, 0, 0, 0);
    f.double_roundtrip(ime);
    f.double_roundtrip(id);
    assert_snapshot!(f.client(ime).state.format_recent_grab_events(), @"");
    let state = &mut f.client(id).state;
    assert_snapshot!(state.format_recent_keyboard_events(&surface), @r"
    modifiers: depressed=0, latched=0, locked=0, group=0
    ");
}
