use niri_config::Config;
use smithay::reexports::wayland_protocols::xdg::shell::client::xdg_positioner::ConstraintAdjustment;
use smithay::reexports::wayland_protocols::xdg::shell::client::xdg_surface::XdgSurface;
use smithay::utils::{Logical, Point};

use super::client::ClientId;
use super::*;

const WINDOW_SIZE: (u16, u16) = (800, 600);

/// Opens a floating 800x600 window with `rule` on an output that is barely taller.
fn set_up(rule: &str) -> (Fixture, ClientId, XdgSurface) {
    let config = format!("window-rule {{\nopen-floating true\n{rule}\n}}");
    let mut f = Fixture::with_config(Config::parse_mem(&config).unwrap());
    f.add_output(1, (1920, 620));

    let id = f.add_client();
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    let xdg_surface = window.xdg_surface.clone();
    window.commit();
    f.roundtrip(id);

    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(WINDOW_SIZE.0, WINDOW_SIZE.1);
    window.ack_last_and_commit();
    f.double_roundtrip(id);
    f.niri_complete_animations();

    (f, id, xdg_surface)
}

/// Opens a pop-up like a native menu and returns the geometry niri configured.
fn open(
    f: &mut Fixture,
    id: ClientId,
    parent: &XdgSurface,
    anchor: (i32, i32),
    size: (i32, i32),
) -> (XdgSurface, (i32, i32, i32, i32)) {
    let adjustment = ConstraintAdjustment::SlideX | ConstraintAdjustment::FlipY;
    open_with(f, id, parent, anchor, size, adjustment)
}

/// Opens a pop-up like the list of a `<select>` in Chromium.
fn open_web(
    f: &mut Fixture,
    id: ClientId,
    parent: &XdgSurface,
    anchor: (i32, i32),
    size: (i32, i32),
) -> (XdgSurface, (i32, i32, i32, i32)) {
    open_with(f, id, parent, anchor, size, ConstraintAdjustment::FlipY)
}

fn open_with(
    f: &mut Fixture,
    id: ClientId,
    parent: &XdgSurface,
    anchor: (i32, i32),
    size: (i32, i32),
    adjustment: ConstraintAdjustment,
) -> (XdgSurface, (i32, i32, i32, i32)) {
    let xdg_surface = f
        .client(id)
        .create_popup(parent, anchor, size, adjustment)
        .xdg_surface
        .clone();
    f.double_roundtrip(id);
    f.client(id).map_last_popup();
    f.double_roundtrip(id);
    let geometry = f.client(id).state.popups.last().unwrap().geometry;
    (xdg_surface, geometry)
}

/// Surface-local position that the client sees for the pointer at `pos` in the unscaled window,
/// and whether it is on a pop-up.
fn hit(f: &mut Fixture, pos: (f64, f64)) -> (bool, Point<f64, Logical>) {
    let niri = f.niri();
    let output = niri.global_space.outputs().next().unwrap().clone();
    let mapped = niri.layout.windows().next().unwrap().1;
    let toplevel = mapped.toplevel().wl_surface().clone();
    let area = niri.layout.popup_target_rect(&mapped.window, false);
    let area_in_output = smithay::desktop::layer_map_for_output(&output)
        .non_exclusive_zone()
        .loc
        .to_f64();

    let pos = Point::from(pos) + area_in_output - area.loc;
    let (surface, origin) = niri.contents_under(pos).surface.unwrap();
    (surface != toplevel, pos - origin)
}

fn assert_close(a: Point<f64, Logical>, b: (f64, f64)) {
    assert!(
        (a.x - b.0).abs() < 0.01 && (a.y - b.1).abs() < 0.01,
        "{a:?} != {b:?}"
    );
}

#[test]
fn popup_is_scaled_separately_from_window() {
    let (mut f, id, window) = set_up("popups { scale-factor 0.5; }");
    let (_, geo) = open(&mut f, id, &window, (100, 100), (200, 100));
    // The client keeps its size; the anchor is in the window's units.
    assert_eq!(geo, (100, 100, 200, 100));

    let (on_popup, local) = hit(&mut f, (110., 120.));
    assert!(on_popup);
    assert_close(local, (20., 40.));

    // Drawn at half the size, so this is past its edge.
    let (on_popup, local) = hit(&mut f, (210., 120.));
    assert!(!on_popup);
    assert_close(local, (210., 120.));
}

#[test]
fn flipped_popup_ends_at_anchor() {
    let (mut f, id, window) = set_up("popups { scale-factor 0.5; }");
    let (_, geo) = open(&mut f, id, &window, (100, 580), (200, 100));
    assert_eq!((geo.2, geo.3), (200, 100));

    // 100px drawn as 50px, ending at the bottom of the 1px anchor or right above it.
    let bottom = geo.1 + 50;
    assert!((580..=581).contains(&bottom), "bottom edge at {bottom}");
    assert!(hit(&mut f, (110., 578.)).0);
    assert!(!hit(&mut f, (110., 528.)).0);
}

#[test]
fn nested_popup_uses_popup_units() {
    let (mut f, id, window) = set_up("popups { scale-factor 0.5; }");
    let (menu, _) = open(&mut f, id, &window, (100, 100), (200, 100));
    let (_, geo) = open(&mut f, id, &menu, (200, 40), (100, 100));
    assert_eq!(geo, (200, 40, 100, 100));

    // The menu starts at 100 and the submenu at 200 / 2 = 100 further right, 40 / 2 = 20 lower.
    let (on_popup, local) = hit(&mut f, (210., 130.));
    assert!(on_popup);
    assert_close(local, (20., 20.));
}

#[test]
fn popup_inherits_window_scale() {
    let (mut f, id, window) = set_up("scale-factor 0.5");
    open(&mut f, id, &window, (100, 100), (200, 100));

    let (on_popup, local) = hit(&mut f, (60., 60.));
    assert!(on_popup);
    assert_close(local, (20., 20.));
}

#[test]
fn popup_scale_can_undo_window_scale() {
    let (mut f, id, window) = set_up("scale-factor 0.5\npopups { scale-factor 1.0; }");
    open(&mut f, id, &window, (100, 100), (200, 100));

    let (on_popup, local) = hit(&mut f, (70., 80.));
    assert!(on_popup);
    assert_close(local, (20., 30.));
}

#[test]
fn web_content_popup_keeps_window_scale() {
    let (mut f, id, window) = set_up("popups { scale-factor 0.5; }");
    let (_, geo) = open_web(&mut f, id, &window, (100, 100), (200, 100));
    assert_eq!(geo, (100, 100, 200, 100));

    let (on_popup, local) = hit(&mut f, (290., 190.));
    assert!(on_popup);
    assert_close(local, (190., 90.));
}

#[test]
fn flipped_web_content_popup_ends_at_anchor() {
    let (mut f, id, window) = set_up("popups { scale-factor 0.5; }");
    let (_, geo) = open_web(&mut f, id, &window, (100, 580), (200, 100));

    let bottom = geo.1 + 100;
    assert!((580..=581).contains(&bottom), "bottom edge at {bottom}");
    assert!(hit(&mut f, (110., 490.)).0);
}

#[test]
fn menu_in_web_content_popup_uses_window_units() {
    let (mut f, id, window) = set_up("popups { scale-factor 0.5; }");
    let (list, _) = open_web(&mut f, id, &window, (100, 100), (200, 100));
    open(&mut f, id, &list, (200, 40), (100, 100));

    let (on_popup, local) = hit(&mut f, (310., 150.));
    assert!(on_popup);
    assert_close(local, (20., 20.));
}
