use niri_config::animations::{Curve, EasingParams, Kind};
use niri_config::{FloatingPosition, LayoutPart};

use super::*;

// With the default gaps of 16 on a 1280x720 output.
const TOP_LEFT: (f64, f64) = (16., 16.);
const TOP_RIGHT: (f64, f64) = (944., 16.);
const BOTTOM_LEFT: (f64, f64) = (16., 524.);
const BOTTOM_RIGHT: (f64, f64) = (944., 524.);

fn params(id: usize) -> TestWindowParams {
    TestWindowParams {
        is_floating: true,
        bbox: Rectangle::from_size(Size::from((320, 180))),
        rules: Some(ResolvedWindowRules {
            snap_to_corners: Some(true),
            ..ResolvedWindowRules::default()
        }),
        ..TestWindowParams::new(id)
    }
}

fn set_up() -> Layout<TestWindow> {
    check_ops([
        Op::AddOutput(1),
        Op::AddWindow { params: params(1) },
        Op::CompleteAnimations,
    ])
}

fn pos(layout: &Layout<TestWindow>) -> (f64, f64) {
    let pos = window_pos_on_active_workspace(layout, 1);
    (pos.x, pos.y)
}

fn settle(layout: &mut Layout<TestWindow>, ops: impl IntoIterator<Item = Op>) -> (f64, f64) {
    check_ops_on_layout(layout, ops);
    check_ops_on_layout(layout, [Op::CompleteAnimations]);
    pos(layout)
}

/// Drags the window from the bottom right corner to a pointer position, holding it in the center.
fn drag_to(layout: &mut Layout<TestWindow>, px: f64, py: f64) {
    check_ops_on_layout(
        layout,
        [
            Op::InteractiveMoveBegin {
                window: 1,
                output_idx: 1,
                px: 1104.,
                py: 614.,
            },
            Op::InteractiveMoveUpdate {
                window: 1,
                dx: px - 1104.,
                dy: py - 614.,
                output_idx: 1,
                px,
                py,
            },
            Op::CompleteAnimations,
        ],
    );
}

#[test]
fn opens_in_bottom_right_corner() {
    assert_eq!(pos(&set_up()), BOTTOM_RIGHT);
}

#[test]
fn opens_in_corner_nearest_to_default_position() {
    let mut params = params(1);
    params.rules.as_mut().unwrap().default_floating_position = Some(FloatingPosition {
        x: FloatOrInt(100.),
        y: FloatOrInt(50.),
        relative_to: RelativeTo::TopRight,
    });
    let layout = check_ops([Op::AddOutput(1), Op::AddWindow { params }]);
    assert_eq!(pos(&layout), TOP_RIGHT);
}

#[test]
fn slow_drag_ends_in_nearest_corner() {
    for (px, py, corner) in [
        (600., 300., TOP_LEFT),
        (700., 300., TOP_RIGHT),
        (600., 400., BOTTOM_LEFT),
        (700., 400., BOTTOM_RIGHT),
    ] {
        let mut layout = set_up();
        drag_to(&mut layout, px, py);
        assert_eq!(
            settle(&mut layout, [Op::InteractiveMoveEnd { window: 1 }]),
            corner
        );
    }
}

#[test]
fn flick_decides_corner_and_keeps_velocity() {
    let mut layout = set_up();
    drag_to(&mut layout, 1000., 600.);
    let released_at = pos_while_moving(&layout);

    layout.interactive_move_end_with_velocity(&1, Point::from((-2000., 0.)));
    layout.verify_invariants();
    assert_eq!(pos(&layout), released_at);

    // An animation starting at rest would cover about 3 pixels in this time.
    check_ops_on_layout(&mut layout, [Op::AdvanceAnimations { msec_delta: 3 }]);
    let moved = released_at.0 - pos(&layout).0;
    assert!((5. ..12.).contains(&moved), "moved by {moved}");

    assert_eq!(settle(&mut layout, []), BOTTOM_LEFT);
}

fn pos_while_moving(layout: &Layout<TestWindow>) -> (f64, f64) {
    let move_ = layout.interactive_move.as_ref().unwrap().moving().unwrap();
    let pos = move_.tile_render_location(1.);
    (pos.x, pos.y)
}

#[test]
fn stays_in_corner_when_size_changes() {
    let mut options = Options::default();
    let linear = Kind::Easing(EasingParams {
        duration_ms: 1000,
        curve: Curve::Linear,
    });
    options.animations.window_resize.anim.kind = linear;
    let mut layout = check_ops_with_options(
        options,
        [
            Op::AddOutput(1),
            Op::AddWindow { params: params(1) },
            Op::CompleteAnimations,
            Op::SetWindowWidth {
                id: Some(1),
                change: SizeChange::SetFixed(480),
            },
            Op::Communicate(1),
        ],
    );

    // The far edge doesn't move while the resize is animated.
    for _ in 0..4 {
        let ws = layout.active_workspace().unwrap();
        let (tile, pos, _) = ws.tiles_with_render_positions().next().unwrap();
        let right = pos.x + tile.animated_tile_size().w;
        assert!((right - 1264.).abs() <= 1., "right edge at {right}");
        check_ops_on_layout(&mut layout, [Op::AdvanceAnimations { msec_delta: 250 }]);
    }

    assert_eq!(settle(&mut layout, []), (784., 524.));
}

#[test]
fn returns_to_same_corner_after_interactive_resize() {
    let mut layout = set_up();
    let ops = [
        Op::InteractiveResizeBegin {
            window: 1,
            edges: ResizeEdge::RIGHT,
        },
        Op::InteractiveResizeUpdate {
            window: 1,
            dx: -200.,
            dy: 0.,
        },
        Op::Communicate(1),
    ];
    // The pointer holds the right edge, so the left one must not move yet.
    check_ops_on_layout(&mut layout, ops);
    assert_eq!(pos(&layout), BOTTOM_RIGHT);

    let end = [Op::InteractiveResizeEnd { window: 1 }];
    assert_eq!(settle(&mut layout, end), (1144., 524.));
}

#[test]
fn keyboard_moves_between_corners() {
    let mut layout = set_up();
    assert_eq!(
        settle(&mut layout, [Op::MoveColumnLeft { focus: true }]),
        BOTTOM_LEFT
    );
    assert_eq!(settle(&mut layout, [Op::MoveWindowUp(true)]), TOP_LEFT);
    assert_eq!(settle(&mut layout, [Op::MoveWindowUp(true)]), TOP_LEFT);
    assert_eq!(
        settle(&mut layout, [Op::CenterWindow { id: Some(1) }]),
        TOP_LEFT
    );

    let move_ = Op::MoveFloatingWindow {
        id: Some(1),
        x: PositionChange::SetFixed(700.),
        y: PositionChange::AdjustFixed(10.),
        animate: true,
    };
    assert_eq!(settle(&mut layout, [move_]), TOP_RIGHT);
}

#[test]
fn keeps_corner_through_fullscreen_and_tiling() {
    let mut layout = set_up();
    settle(&mut layout, [Op::MoveColumnLeft { focus: true }]);

    let toggle = || {
        [
            Op::FullscreenWindow(1),
            Op::Communicate(1),
            Op::CompleteAnimations,
        ]
    };
    check_ops_on_layout(&mut layout, toggle());
    assert_eq!(settle(&mut layout, toggle()), BOTTOM_LEFT);

    let toggle = || [Op::ToggleWindowFloating { id: Some(1) }, Op::Communicate(1)];
    check_ops_on_layout(&mut layout, toggle());
    assert_eq!(settle(&mut layout, toggle()), BOTTOM_LEFT);
}

#[test]
fn follows_gaps() {
    let mut layout = set_up();
    let layout_config = Box::new(LayoutPart {
        gaps: Some(FloatOrInt(40.)),
        ..Default::default()
    });
    assert_eq!(
        settle(&mut layout, [Op::UpdateConfig { layout_config }]),
        (920., 500.)
    );
}
