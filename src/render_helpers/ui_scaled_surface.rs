use smithay::backend::renderer::element::{Element, Id, Kind, RenderElement, UnderlyingStorage};
use smithay::backend::renderer::gles::{GlesError, GlesFrame, GlesRenderer};
use smithay::backend::renderer::utils::{CommitCounter, DamageSet, OpaqueRegions};
use smithay::utils::user_data::UserDataMap;
use smithay::utils::{Buffer, Physical, Point, Rectangle, Scale, Transform};

use super::blend::BlendSurfaceRenderElement;
use super::renderer::NiriRenderer;
use crate::backend::tty::{TtyFrame, TtyRenderer, TtyRendererError};

/// A client surface drawn at its window's `scale-factor`.
///
/// Works like smithay's `RescaleRenderElement`, but keeps its parts accessible so that
/// `ClippedSurfaceRenderElement` can clip it to the window geometry.
#[derive(Debug)]
pub struct UiScaledSurfaceRenderElement<R: NiriRenderer> {
    inner: BlendSurfaceRenderElement<R>,
    origin: Point<i32, Physical>,
    rescale: Scale<f64>,
}

impl<R: NiriRenderer> UiScaledSurfaceRenderElement<R> {
    /// Scales `inner` by `rescale` around `origin`.
    pub fn new(
        inner: BlendSurfaceRenderElement<R>,
        origin: Point<i32, Physical>,
        rescale: Scale<f64>,
    ) -> Self {
        Self {
            inner,
            origin,
            rescale,
        }
    }

    /// Scales a client surface by its window's `scale-factor` around `origin`.
    ///
    /// When the client rendered at the scale niri asked for, its buffer is within a pixel or
    /// two of the scaled size; in that case the scale is nudged per axis so that buffer pixels
    /// map 1:1 to output pixels instead of being resampled by a rounding error.
    pub fn from_surface(
        inner: BlendSurfaceRenderElement<R>,
        origin: Point<i32, Physical>,
        scale: Scale<f64>,
        ui_scale: f64,
    ) -> Self {
        let mut rescale = Scale::from(ui_scale);

        if inner.transform() == Transform::Normal {
            let geo = inner.geometry(scale).size.to_f64();
            let buf = inner.src().size;
            let snap = |geo: f64, buf: f64| {
                (geo > 0. && (buf - geo * ui_scale).abs() <= 2.).then(|| buf / geo)
            };
            if let Some(x) = snap(geo.w, buf.w) {
                rescale.x = x;
            }
            if let Some(y) = snap(geo.h, buf.h) {
                rescale.y = y;
            }
        }

        Self::new(inner, origin, rescale)
    }

    pub fn into_parts(
        self,
    ) -> (
        BlendSurfaceRenderElement<R>,
        Point<i32, Physical>,
        Scale<f64>,
    ) {
        (self.inner, self.origin, self.rescale)
    }
}

/// Geometry of an element scaled by `rescale` around `origin`.
pub fn rescale_geometry(
    geo: Rectangle<i32, Physical>,
    origin: Point<i32, Physical>,
    rescale: Scale<f64>,
) -> Rectangle<i32, Physical> {
    let mut geo = geo;
    geo.loc -= origin;
    let mut geo = geo.to_f64().upscale(rescale).to_i32_round();
    geo.loc += origin;
    geo
}

impl<R: NiriRenderer> Element for UiScaledSurfaceRenderElement<R> {
    fn id(&self) -> &Id {
        self.inner.id()
    }

    fn current_commit(&self) -> CommitCounter {
        self.inner.current_commit()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        rescale_geometry(self.inner.geometry(scale), self.origin, self.rescale)
    }

    fn src(&self) -> Rectangle<f64, Buffer> {
        self.inner.src()
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        self.inner
            .damage_since(scale, commit)
            .into_iter()
            .map(|rect| rect.to_f64().upscale(self.rescale).to_i32_up())
            .collect()
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        self.inner
            .opaque_regions(scale)
            .into_iter()
            .map(|rect| rect.to_f64().upscale(self.rescale).to_i32_round())
            .collect()
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for UiScaledSurfaceRenderElement<GlesRenderer> {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), GlesError> {
        RenderElement::draw(&self.inner, frame, src, dst, damage, opaque_regions, cache)
    }

    fn underlying_storage(&self, renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        self.inner.underlying_storage(renderer)
    }
}

impl<'render> RenderElement<TtyRenderer<'render>>
    for UiScaledSurfaceRenderElement<TtyRenderer<'render>>
{
    fn draw(
        &self,
        frame: &mut TtyFrame<'render, '_, '_>,
        src: Rectangle<f64, Buffer>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
        cache: Option<&UserDataMap>,
    ) -> Result<(), TtyRendererError<'render>> {
        RenderElement::draw(&self.inner, frame, src, dst, damage, opaque_regions, cache)
    }

    fn underlying_storage(
        &self,
        renderer: &mut TtyRenderer<'render>,
    ) -> Option<UnderlyingStorage<'_>> {
        self.inner.underlying_storage(renderer)
    }
}
