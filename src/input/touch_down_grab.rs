use smithay::input::touch::{
    DownEvent, GrabStartData, MotionEvent, OrientationEvent, ShapeEvent, TouchDownGrab, TouchGrab,
    TouchInnerHandle, UpEvent,
};
use smithay::input::SeatHandler;
use smithay::utils::{Logical, Point};

use super::ui_scale::{surface_offset, surface_origin};

type Focus<D> = Option<(<D as SeatHandler>::TouchFocus, Point<f64, Logical>)>;

/// Smithay's [`TouchDownGrab`] for windows with a `scale-factor` rule.
///
/// Smithay keeps each touch point's surface offset from its down event, so this moves the later
/// locations instead, such that `location - offset` comes out in client units.
pub struct UiScaleTouchDownGrab<D: SeatHandler> {
    inner: TouchDownGrab<D>,
    /// Surface offset that Smithay keeps for the touch points.
    offset: Point<f64, Logical>,
    /// Real origin of the touched surface.
    origin: Point<f64, Logical>,
    ui_scale: f64,
}

impl<D: SeatHandler> UiScaleTouchDownGrab<D> {
    pub fn new(start_data: GrabStartData<D>, ui_scale: f64) -> Self {
        let offset = start_data
            .focus
            .as_ref()
            .map_or_else(Point::default, |(_, offset)| *offset);
        Self {
            origin: surface_origin(start_data.location, offset, ui_scale),
            inner: TouchDownGrab {
                start_data,
                touch_points: 1,
            },
            offset,
            ui_scale,
        }
    }

    fn adjust(&self, location: Point<f64, Logical>) -> Point<f64, Logical> {
        self.offset + (location - surface_offset(location, self.origin, self.ui_scale))
    }
}

impl<D: SeatHandler + 'static> TouchGrab<D> for UiScaleTouchDownGrab<D> {
    fn down(
        &mut self,
        data: &mut D,
        handle: &mut TouchInnerHandle<'_, D>,
        focus: Focus<D>,
        event: &DownEvent,
    ) {
        let mut event = event.clone();
        event.location = self.adjust(event.location);
        self.inner.down(data, handle, focus, &event);
    }

    fn up(&mut self, data: &mut D, handle: &mut TouchInnerHandle<'_, D>, event: &UpEvent) {
        self.inner.up(data, handle, event);
    }

    fn motion(
        &mut self,
        data: &mut D,
        handle: &mut TouchInnerHandle<'_, D>,
        focus: Focus<D>,
        event: &MotionEvent,
    ) {
        let mut event = event.clone();
        event.location = self.adjust(event.location);
        self.inner.motion(data, handle, focus, &event);
    }

    fn frame(&mut self, data: &mut D, handle: &mut TouchInnerHandle<'_, D>) {
        self.inner.frame(data, handle);
    }

    fn cancel(&mut self, data: &mut D, handle: &mut TouchInnerHandle<'_, D>) {
        self.inner.cancel(data, handle);
    }

    fn shape(&mut self, data: &mut D, handle: &mut TouchInnerHandle<'_, D>, event: &ShapeEvent) {
        self.inner.shape(data, handle, event);
    }

    fn orientation(
        &mut self,
        data: &mut D,
        handle: &mut TouchInnerHandle<'_, D>,
        event: &OrientationEvent,
    ) {
        self.inner.orientation(data, handle, event);
    }

    fn start_data(&self) -> &GrabStartData<D> {
        self.inner.start_data()
    }

    fn unset(&mut self, data: &mut D) {
        self.inner.unset(data);
    }
}
