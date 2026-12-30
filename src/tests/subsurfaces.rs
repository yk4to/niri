use smithay::desktop::utils::bbox_from_surface_tree;

use super::client::ClientId;
use super::*;

fn bbox_width(f: &mut Fixture, id: ClientId) -> i32 {
    f.double_roundtrip(id);
    let mapped = f.niri().layout.windows().next().unwrap().1;
    bbox_from_surface_tree(mapped.toplevel().wl_surface(), (0, 0))
        .size
        .w
}

#[test]
fn group_without_buffer_shows_children() {
    let mut f = Fixture::new();
    f.add_output(1, (1920, 1080));

    let id = f.add_client();
    let window = f.client(id).create_window();
    let surface = window.surface.clone();
    window.commit();
    f.roundtrip(id);

    let window = f.client(id).window(&surface);
    window.attach_new_buffer();
    window.set_size(100, 100);
    window.ack_last_and_commit();
    assert_eq!(bbox_width(&mut f, id), 100);

    let group = f.client(id).create_subsurface_group(&surface, 150, 0);
    let child = f.client(id).create_committed_subsurface(&group);
    surface.commit();
    assert_eq!(bbox_width(&mut f, id), 151);

    // The group gets a buffer of its own.
    f.client(id).window(&surface).attach_new_buffer_to(&group);
    group.commit();
    surface.commit();
    assert_eq!(bbox_width(&mut f, id), 151);

    // Unmapping it now hides the child too.
    group.attach(None, 0, 0);
    group.commit();
    surface.commit();
    assert_eq!(bbox_width(&mut f, id), 100);

    drop(child);
}
