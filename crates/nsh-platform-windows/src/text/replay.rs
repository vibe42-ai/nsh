//! Text another engine draws (a field's, RichEdit's), drawn as
//! [`Text`](super)'s is: its drawing is recorded in a command list, which is
//! played here command by command, its glyphs from [`sprites`] where those
//! draw them and everything else as it was recorded.

use std::cell::{Cell, RefCell};

use nsh_core::{Color, FontSmoothing};
use windows::{
    Win32::Graphics::{
        Direct2D::{
            Common::{D2D_RECT_F, D2D1_COLOR_F, D2D1_COMPOSITE_MODE},
            D2D1_ANTIALIAS_MODE, D2D1_INTERPOLATION_MODE, D2D1_LAYER_PARAMETERS1,
            D2D1_PRIMITIVE_BLEND, D2D1_TEXT_ANTIALIAS_MODE, D2D1_UNIT_MODE, ID2D1Bitmap,
            ID2D1Brush, ID2D1CommandList, ID2D1CommandSink, ID2D1CommandSink_Impl,
            ID2D1CommandSink1, ID2D1CommandSink1_Impl, ID2D1DeviceContext, ID2D1GdiMetafile,
            ID2D1Geometry, ID2D1Image, ID2D1Layer, ID2D1Mesh, ID2D1SolidColorBrush,
            ID2D1StrokeStyle,
        },
        DirectWrite::{
            DWRITE_GLYPH_OFFSET, DWRITE_GLYPH_RUN, DWRITE_GLYPH_RUN_DESCRIPTION,
            DWRITE_MEASURING_MODE, IDWriteRenderingParams,
        },
    },
    core::{Interface, Ref, Result, implement},
};
use windows_numerics::{Matrix3x2, Matrix4x4, Vector2};

use super::sprites;
use crate::render::DrawCx;

/// Draws `list` into `cx`'s target at its transform, its text with
/// `smoothing` over what is under `area` (the view's points). `false` when
/// nothing was drawn: Direct2D is to draw it as an image, which draws its
/// text as recorded.
pub(crate) fn play(
    cx: &DrawCx<'_>,
    list: &ID2D1CommandList,
    smoothing: Option<FontSmoothing>,
    area: &D2D_RECT_F,
) -> bool {
    if !sprites::draws(smoothing) {
        return false;
    }
    let subpixel = smoothing == Some(FontSmoothing::SubpixelAntialiased);
    let under = sprites::Under {
        ground: subpixel
            .then(|| cx.ground_under(&crate::compose::map_bounds(&cx.transform.to_3x2(), area)))
            .flatten(),
        selected: None,
        tuning: subpixel.then(|| sprites::tuning(cx.owner)).flatten(),
    };
    let mut base = Matrix3x2::identity();
    // SAFETY: a COM call on the live context with a local out value.
    unsafe { cx.dc.GetTransform(&mut base) };
    // While it zooms every frame has another size.
    if (base.M11 - cx.scale).abs() > 1e-3 {
        return false;
    }
    // SAFETY: COM calls on the live context between BeginDraw and EndDraw;
    // what the list sets of its state is put back.
    unsafe {
        let (antialias, blend) = (cx.dc.GetAntialiasMode(), cx.dc.GetPrimitiveBlend());
        let text = cx.dc.GetTextAntialiasMode();
        let params = cx.dc.GetTextRenderingParams().ok();
        let player = windows_core::ComObject::new(Player {
            dc: cx.dc.clone(),
            base,
            smoothing,
            under,
            fills: RefCell::default(),
            drew: Cell::new(false),
        });
        let sink: ID2D1CommandSink = player.to_interface();
        let played = list.Stream(&sink);
        cx.dc.SetTransform(&base);
        cx.dc.SetAntialiasMode(antialias);
        cx.dc.SetPrimitiveBlend(blend);
        cx.dc.SetTextAntialiasMode(text);
        cx.dc.SetTextRenderingParams(params.as_ref());
        if let Err(err) = &played {
            log::debug!("text: a recording cannot be played: {err}");
        }
        played.is_ok() || player.drew.get()
    }
}

#[implement(ID2D1CommandSink1, ID2D1CommandSink)]
struct Player {
    dc: ID2D1DeviceContext,
    /// What the recording's transforms go on.
    base: Matrix3x2,
    smoothing: Option<FontSmoothing>,
    under: sprites::Under,
    /// The rectangles filled so far (pixels) and their colors: highlights,
    /// under the text drawn after them.
    fills: RefCell<Vec<(D2D_RECT_F, Option<Color>)>>,
    drew: Cell<bool>,
}

/// The color of `brush`, if it has one.
fn solid(brush: Option<&ID2D1Brush>) -> Option<Color> {
    let brush = brush?.cast::<ID2D1SolidColorBrush>().ok()?;
    // SAFETY: COM calls on a live brush.
    let (c, opacity) = unsafe { (brush.GetColor(), brush.GetOpacity()) };
    let u = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    Some(Color::rgba(u(c.r), u(c.g), u(c.b), u(c.a * opacity)))
}

impl Player {
    fn transform(&self) -> Matrix3x2 {
        let mut m = Matrix3x2::identity();
        // SAFETY: a COM call on the live context with a local out value.
        unsafe { self.dc.GetTransform(&mut m) };
        m
    }

    /// The color under `area`: the view's ground and the fills over it;
    /// `None` when one ends inside it.
    fn ground_under(&self, area: &D2D_RECT_F) -> Option<Color> {
        let mut ground = self.under.ground?;
        for (fill, color) in self.fills.borrow().iter() {
            if !crate::render::intersects(fill, area) {
                continue;
            }
            // A highlight begins and ends where its glyphs' advances do.
            const SLACK: f32 = 1.5;
            let covers = fill.left <= area.left + SLACK && fill.right >= area.right - SLACK;
            ground = super::over(color.filter(|_| covers)?, ground);
        }
        Some(ground)
    }

    /// Draws `run` from pictures; `false` leaves it to Direct2D.
    ///
    /// # Safety
    /// `run` is one Direct2D passes to a sink.
    unsafe fn draw_run(
        &self,
        origin: &Vector2,
        run: &DWRITE_GLYPH_RUN,
        brush: Option<&ID2D1Brush>,
    ) -> bool {
        let n = run.glyphCount as usize;
        let (Some(color), Some(brush), Some(face)) = (solid(brush), brush, run.fontFace.as_ref())
        else {
            return false;
        };
        if n == 0 || run.isSideways.as_bool() || run.glyphIndices.is_null() {
            return false;
        }
        if run.glyphAdvances.is_null() {
            return false;
        }
        // SAFETY: the run's arrays hold `glyphCount` entries for the call.
        let (glyphs, advances) = unsafe {
            (
                std::slice::from_raw_parts(run.glyphIndices, n),
                std::slice::from_raw_parts(run.glyphAdvances, n),
            )
        };
        let offsets = if run.glyphOffsets.is_null() {
            &[][..]
        } else {
            // SAFETY: as above.
            unsafe { std::slice::from_raw_parts::<DWRITE_GLYPH_OFFSET>(run.glyphOffsets, n) }
        };
        let rtl = run.bidiLevel % 2 == 1;
        let width: f32 = advances.iter().sum();
        let left = if rtl { origin.X - width } else { origin.X };
        // RichEdit draws in pixels, another engine may in points.
        let transform = self.transform();
        let area = crate::compose::map_bounds(
            &transform,
            &crate::render::rect_f(left, origin.Y - run.fontEmSize * 0.5, width, 1.0),
        );
        let under = sprites::Under {
            ground: self.ground_under(&area),
            ..self.under.clone()
        };
        sprites::draw(
            &self.dc,
            brush,
            &sprites::Glyphs {
                face,
                size: run.fontEmSize,
                glyphs,
                advances,
                offsets,
                rtl,
                origin: (origin.X, origin.Y),
                color,
                smoothing: self.smoothing,
                background: None,
                selected: false,
            },
            &under,
            transform.M11,
        )
    }
}

// Each forwards its arguments, live for the call, to the live context.
impl ID2D1CommandSink_Impl for Player_Impl {
    fn BeginDraw(&self) -> Result<()> {
        Ok(())
    }

    fn EndDraw(&self) -> Result<()> {
        Ok(())
    }

    fn SetAntialiasMode(&self, mode: D2D1_ANTIALIAS_MODE) -> Result<()> {
        // SAFETY: see the impl.
        unsafe { self.dc.SetAntialiasMode(mode) };
        Ok(())
    }

    fn SetTags(&self, _tag1: u64, _tag2: u64) -> Result<()> {
        Ok(())
    }

    fn SetTextAntialiasMode(&self, mode: D2D1_TEXT_ANTIALIAS_MODE) -> Result<()> {
        // SAFETY: see the impl.
        unsafe { self.dc.SetTextAntialiasMode(mode) };
        Ok(())
    }

    fn SetTextRenderingParams(&self, params: Ref<'_, IDWriteRenderingParams>) -> Result<()> {
        // SAFETY: see the impl.
        unsafe { self.dc.SetTextRenderingParams(params.as_ref()) };
        Ok(())
    }

    fn SetTransform(&self, transform: *const Matrix3x2) -> Result<()> {
        // SAFETY: see the impl; Direct2D passes a valid transform.
        unsafe {
            if let Some(m) = transform.as_ref() {
                self.dc.SetTransform(&(*m * self.base));
            }
        }
        Ok(())
    }

    fn SetPrimitiveBlend(&self, blend: D2D1_PRIMITIVE_BLEND) -> Result<()> {
        // SAFETY: see the impl.
        unsafe { self.dc.SetPrimitiveBlend(blend) };
        Ok(())
    }

    fn SetUnitMode(&self, _mode: D2D1_UNIT_MODE) -> Result<()> {
        Ok(())
    }

    /// The recording is drawn over the view: it clears nothing of it.
    fn Clear(&self, _color: *const D2D1_COLOR_F) -> Result<()> {
        Ok(())
    }

    fn DrawGlyphRun(
        &self,
        origin: &Vector2,
        run: *const DWRITE_GLYPH_RUN,
        description: *const DWRITE_GLYPH_RUN_DESCRIPTION,
        brush: Ref<'_, ID2D1Brush>,
        mode: DWRITE_MEASURING_MODE,
    ) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl; Direct2D passes a valid run.
        unsafe {
            if let Some(glyphs) = run.as_ref()
                && !self.draw_run(origin, glyphs, brush.as_ref())
            {
                let description = (!description.is_null()).then_some(description);
                self.dc
                    .DrawGlyphRun(*origin, run, description, brush.as_ref(), mode);
            }
        }
        Ok(())
    }

    fn DrawLine(
        &self,
        from: &Vector2,
        to: &Vector2,
        brush: Ref<'_, ID2D1Brush>,
        width: f32,
        style: Ref<'_, ID2D1StrokeStyle>,
    ) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl.
        unsafe {
            self.dc
                .DrawLine(*from, *to, brush.as_ref(), width, style.as_ref())
        };
        Ok(())
    }

    fn DrawGeometry(
        &self,
        geometry: Ref<'_, ID2D1Geometry>,
        brush: Ref<'_, ID2D1Brush>,
        width: f32,
        style: Ref<'_, ID2D1StrokeStyle>,
    ) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl.
        unsafe {
            self.dc
                .DrawGeometry(geometry.as_ref(), brush.as_ref(), width, style.as_ref())
        };
        Ok(())
    }

    fn DrawRectangle(
        &self,
        rect: *const D2D_RECT_F,
        brush: Ref<'_, ID2D1Brush>,
        width: f32,
        style: Ref<'_, ID2D1StrokeStyle>,
    ) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl.
        unsafe {
            self.dc
                .DrawRectangle(rect, brush.as_ref(), width, style.as_ref())
        };
        Ok(())
    }

    fn DrawBitmap(
        &self,
        bitmap: Ref<'_, ID2D1Bitmap>,
        to: *const D2D_RECT_F,
        opacity: f32,
        interpolation: D2D1_INTERPOLATION_MODE,
        from: *const D2D_RECT_F,
        perspective: *const Matrix4x4,
    ) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl.
        unsafe {
            self.dc.DrawBitmap(
                bitmap.as_ref(),
                (!to.is_null()).then_some(to),
                opacity,
                interpolation,
                (!from.is_null()).then_some(from),
                (!perspective.is_null()).then_some(perspective),
            )
        };
        Ok(())
    }

    fn DrawImage(
        &self,
        image: Ref<'_, ID2D1Image>,
        offset: *const Vector2,
        rect: *const D2D_RECT_F,
        interpolation: D2D1_INTERPOLATION_MODE,
        composite: D2D1_COMPOSITE_MODE,
    ) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl.
        unsafe {
            self.dc.DrawImage(
                image.as_ref(),
                (!offset.is_null()).then_some(offset),
                (!rect.is_null()).then_some(rect),
                interpolation,
                composite,
            )
        };
        Ok(())
    }

    fn DrawGdiMetafile(
        &self,
        metafile: Ref<'_, ID2D1GdiMetafile>,
        offset: *const Vector2,
    ) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl.
        unsafe {
            self.dc
                .DrawGdiMetafile(metafile.as_ref(), (!offset.is_null()).then_some(offset))
        };
        Ok(())
    }

    fn FillMesh(&self, mesh: Ref<'_, ID2D1Mesh>, brush: Ref<'_, ID2D1Brush>) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl.
        unsafe { self.dc.FillMesh(mesh.as_ref(), brush.as_ref()) };
        Ok(())
    }

    fn FillOpacityMask(
        &self,
        mask: Ref<'_, ID2D1Bitmap>,
        brush: Ref<'_, ID2D1Brush>,
        to: *const D2D_RECT_F,
        from: *const D2D_RECT_F,
    ) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl.
        unsafe {
            self.dc.FillOpacityMask(
                mask.as_ref(),
                brush.as_ref(),
                (!to.is_null()).then_some(to),
                (!from.is_null()).then_some(from),
            )
        };
        Ok(())
    }

    fn FillGeometry(
        &self,
        geometry: Ref<'_, ID2D1Geometry>,
        brush: Ref<'_, ID2D1Brush>,
        opacity: Ref<'_, ID2D1Brush>,
    ) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl.
        unsafe {
            self.dc
                .FillGeometry(geometry.as_ref(), brush.as_ref(), opacity.as_ref())
        };
        Ok(())
    }

    fn FillRectangle(&self, rect: *const D2D_RECT_F, brush: Ref<'_, ID2D1Brush>) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl; Direct2D passes a valid rectangle.
        unsafe {
            if let Some(rect) = rect.as_ref() {
                let area = crate::compose::map_bounds(&self.transform(), rect);
                self.fills.borrow_mut().push((area, solid(brush.as_ref())));
            }
            self.dc.FillRectangle(rect, brush.as_ref());
        }
        Ok(())
    }

    fn PushAxisAlignedClip(
        &self,
        rect: *const D2D_RECT_F,
        mode: D2D1_ANTIALIAS_MODE,
    ) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl.
        unsafe { self.dc.PushAxisAlignedClip(rect, mode) };
        Ok(())
    }

    fn PushLayer(
        &self,
        parameters: *const D2D1_LAYER_PARAMETERS1,
        layer: Ref<'_, ID2D1Layer>,
    ) -> Result<()> {
        self.drew.set(true);
        // SAFETY: see the impl.
        unsafe { self.dc.PushLayer(parameters, layer.as_ref()) };
        Ok(())
    }

    fn PopAxisAlignedClip(&self) -> Result<()> {
        // SAFETY: see the impl.
        unsafe { self.dc.PopAxisAlignedClip() };
        Ok(())
    }

    fn PopLayer(&self) -> Result<()> {
        // SAFETY: see the impl.
        unsafe { self.dc.PopLayer() };
        Ok(())
    }
}

impl ID2D1CommandSink1_Impl for Player_Impl {
    fn SetPrimitiveBlend1(&self, blend: D2D1_PRIMITIVE_BLEND) -> Result<()> {
        // SAFETY: see the impl above.
        unsafe { self.dc.SetPrimitiveBlend(blend) };
        Ok(())
    }
}
