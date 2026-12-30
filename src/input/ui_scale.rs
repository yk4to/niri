//! Coordinates in windows with a `scale-factor` rule.
//!
//! Smithay expresses a focused surface's position as a plain offset, so niri picks the offset for
//! each location such that `location - offset` comes out in client units.

use smithay::utils::{Logical, Point};

/// Where a surface really is, given the `offset` niri picked for it at `location`.
pub fn surface_origin(
    location: Point<f64, Logical>,
    offset: Point<f64, Logical>,
    ui_scale: f64,
) -> Point<f64, Logical> {
    if ui_scale == 1. {
        return offset;
    }
    location - (location - offset).upscale(ui_scale)
}

/// Offset to give Smithay at `location` for a surface that is at `origin`.
pub fn surface_offset(
    location: Point<f64, Logical>,
    origin: Point<f64, Logical>,
    ui_scale: f64,
) -> Point<f64, Logical> {
    if ui_scale == 1. {
        return origin;
    }
    location - (location - origin).downscale(ui_scale)
}
