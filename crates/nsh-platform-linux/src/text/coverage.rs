//! What a line of text covers (`TextEngine::rasterize`), drawn on the engine
//! thread from the layout the engine makes of it, so its fonts, fallbacks
//! and language are those of the same text in a view.
//!
//! The outlines come from the fonts' HarfBuzz faces and cairo fills them as
//! plain paths. Neither goes through cairo's FreeType backend, which the
//! engine thread stays out of ([`super::measure_font_map`]). Color glyphs
//! have no outline and draw nothing.

use std::{
    ffi::{c_int, c_void},
    ptr::null_mut,
};

use gtk4::{glib::translate::ToGlibPtr, prelude::*};
use nsh_core::TextCoverage;
use pangocairo::cairo;

use super::{GLYPH_EMPTY, GLYPH_UNKNOWN_FLAG, SCALE, fc_pattern, fontconfig, from_pango};

/// The most pixels drawn.
const MAX_PIXELS: usize = 1 << 25;

/// The first line of `layout` at `scale` pixels per point; `None` when it
/// draws nothing.
pub(super) fn first_line(layout: &pango::Layout, scale: f32) -> Option<TextCoverage> {
    // The line's outlines, from its left edge on its baseline, in points.
    let path = cairo::ImageSurface::create(cairo::Format::A8, 1, 1).ok()?;
    let path = cairo::Context::new(&path).ok()?;
    let pen = Pen::new();
    let line = layout.line_readonly(0)?;
    let (mut x, mut em) = (0.0f32, 0.0f32);
    for run in line.runs() {
        let font = run.item().analysis().font();
        em = em.max(from_pango(font.describe_with_absolute_size().size()));
        let outlines = Outlines::new(&font);
        for glyph in run.glyph_string().glyph_info() {
            let geometry = glyph.geometry();
            let id = glyph.glyph();
            if id != GLYPH_EMPTY && id & GLYPH_UNKNOWN_FLAG == 0 {
                path.save().ok()?;
                path.translate(
                    f64::from(x + from_pango(geometry.x_offset())),
                    f64::from(from_pango(geometry.y_offset())),
                );
                // HarfBuzz draws in Pango units, up from the baseline.
                path.scale(1.0 / f64::from(SCALE), -1.0 / f64::from(SCALE));
                pen.draw(&path, &outlines, id);
                path.restore().ok()?;
            }
            x += from_pango(geometry.width());
        }
    }
    let (left, top, right, bottom) = path.fill_extents().ok()?;
    if left >= right || top >= bottom {
        return None;
    }
    let mut lines = layout.iter();
    let baseline = lines.baseline();
    let (_, line_box) = lines.line_extents();
    let above = f64::from(from_pango(baseline - line_box.y()));
    let below = f64::from(from_pango(line_box.y() + line_box.height() - baseline));
    // Half an em clear around the ink and the line's box, the baseline on a
    // whole pixel.
    let (margin, scale) = (f64::from(em) / 2.0, f64::from(scale));
    let left = ((left.min(0.0) - margin) * scale).floor();
    let top = ((top.min(-above) - margin) * scale).floor();
    let width = ((right.max(x.into()) + margin) * scale).ceil() - left;
    let height = ((bottom.max(below) + margin) * scale).ceil() - top;
    if !(width >= 1.0 && height >= 1.0 && width * height <= MAX_PIXELS as f64) {
        return None;
    }
    let mut surface =
        cairo::ImageSurface::create(cairo::Format::A8, width as i32, height as i32).ok()?;
    let cr = cairo::Context::new(&surface).ok()?;
    cr.translate(-left, -top);
    cr.scale(scale, scale);
    cr.append_path(&path.copy_path().ok()?);
    cr.fill().ok()?;
    drop(cr);
    let (width, height) = (width as usize, height as usize);
    let stride = usize::try_from(surface.stride()).ok()?;
    let data = surface.data().ok()?;
    let mut alpha = Vec::with_capacity(width * height);
    for row in data.chunks(stride).take(height) {
        alpha.extend_from_slice(row.get(..width)?);
    }
    Some(TextCoverage {
        width,
        height,
        baseline: -top as f32,
        scale: scale as f32,
        alpha,
    })
}

type LineTo = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, f32, f32, *mut c_void);
type CubicTo = unsafe extern "C" fn(
    *mut c_void,
    *mut c_void,
    *mut c_void,
    f32,
    f32,
    f32,
    f32,
    f32,
    f32,
    *mut c_void,
);
type Close = unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void, *mut c_void);
type Destroy = Option<unsafe extern "C" fn(*mut c_void)>;

#[link(name = "harfbuzz")]
unsafe extern "C" {
    fn hb_font_create_sub_font(font: *mut c_void) -> *mut c_void;
    fn hb_font_destroy(font: *mut c_void);
    fn hb_font_set_synthetic_bold(font: *mut c_void, x: f32, y: f32, in_place: c_int);
    fn hb_font_draw_glyph(font: *mut c_void, glyph: u32, funcs: *mut c_void, data: *mut c_void);
    fn hb_draw_funcs_create() -> *mut c_void;
    fn hb_draw_funcs_destroy(funcs: *mut c_void);
    fn hb_draw_funcs_set_move_to_func(f: *mut c_void, to: LineTo, data: *mut c_void, d: Destroy);
    fn hb_draw_funcs_set_line_to_func(f: *mut c_void, to: LineTo, data: *mut c_void, d: Destroy);
    fn hb_draw_funcs_set_cubic_to_func(f: *mut c_void, to: CubicTo, data: *mut c_void, d: Destroy);
    fn hb_draw_funcs_set_close_path_func(f: *mut c_void, to: Close, data: *mut c_void, d: Destroy);
}

/// A font's outlines: a HarfBuzz font of its own.
struct Outlines(*mut c_void);

impl Outlines {
    fn new(font: &pango::Font) -> Self {
        // SAFETY: `font` is a live `PangoFont`; the font made of its
        // HarfBuzz font holds a reference to it, and a null one gives
        // HarfBuzz's empty font.
        let outlines = unsafe {
            let hb = pango::ffi::pango_font_get_hb_font(font.to_glib_none().0);
            hb_font_create_sub_font(hb.cast_mut().cast())
        };
        if emboldened(font) {
            // As `FT_GlyphSlot_Embolden`, which cairo draws them with.
            // SAFETY: the live font made above.
            unsafe { hb_font_set_synthetic_bold(outlines, 1.0 / 24.0, 1.0 / 24.0, 0) };
        }
        Self(outlines)
    }
}

impl Drop for Outlines {
    fn drop(&mut self) {
        // SAFETY: made in `new`, released once.
        unsafe { hb_font_destroy(self.0) };
    }
}

/// Whether Fontconfig makes `font` a bold of a lighter face.
pub(super) fn emboldened(font: &pango::Font) -> bool {
    let mut embolden = 0;
    // SAFETY: the pattern of the live `font`; the out pointer is a local.
    fc_pattern(font).is_some_and(|pattern| unsafe {
        fontconfig::FcPatternGetBool(pattern, c"embolden".as_ptr(), 0, &mut embolden) == 0
    }) && embolden != 0
}

/// Adds glyphs' outlines to a cairo context's path.
struct Pen(*mut c_void);

impl Pen {
    fn new() -> Self {
        unsafe extern "C" fn move_to(
            _: *mut c_void,
            cr: *mut c_void,
            _: *mut c_void,
            x: f32,
            y: f32,
            _: *mut c_void,
        ) {
            // SAFETY: `draw` passes a live context.
            unsafe { cairo::ffi::cairo_move_to(cr.cast(), x.into(), y.into()) }
        }
        unsafe extern "C" fn line_to(
            _: *mut c_void,
            cr: *mut c_void,
            _: *mut c_void,
            x: f32,
            y: f32,
            _: *mut c_void,
        ) {
            // SAFETY: as above.
            unsafe { cairo::ffi::cairo_line_to(cr.cast(), x.into(), y.into()) }
        }
        unsafe extern "C" fn cubic_to(
            _: *mut c_void,
            cr: *mut c_void,
            _: *mut c_void,
            x1: f32,
            y1: f32,
            x2: f32,
            y2: f32,
            x: f32,
            y: f32,
            _: *mut c_void,
        ) {
            // SAFETY: as above.
            unsafe {
                cairo::ffi::cairo_curve_to(
                    cr.cast(),
                    x1.into(),
                    y1.into(),
                    x2.into(),
                    y2.into(),
                    x.into(),
                    y.into(),
                )
            }
        }
        unsafe extern "C" fn close(
            _: *mut c_void,
            cr: *mut c_void,
            _: *mut c_void,
            _: *mut c_void,
        ) {
            // SAFETY: as above.
            unsafe { cairo::ffi::cairo_close_path(cr.cast()) }
        }
        // SAFETY: functions without data of their own, set on the new
        // object. HarfBuzz draws quadratic curves as cubic ones itself.
        unsafe {
            let funcs = hb_draw_funcs_create();
            hb_draw_funcs_set_move_to_func(funcs, move_to, null_mut(), None);
            hb_draw_funcs_set_line_to_func(funcs, line_to, null_mut(), None);
            hb_draw_funcs_set_cubic_to_func(funcs, cubic_to, null_mut(), None);
            hb_draw_funcs_set_close_path_func(funcs, close, null_mut(), None);
            Self(funcs)
        }
    }

    fn draw(&self, cr: &cairo::Context, font: &Outlines, glyph: u32) {
        // SAFETY: live objects; the functions take the data as the cairo
        // context it is.
        unsafe { hb_font_draw_glyph(font.0, glyph, self.0, cr.to_raw_none().cast()) };
    }
}

impl Drop for Pen {
    fn drop(&mut self) {
        // SAFETY: made in `new`, released once.
        unsafe { hb_draw_funcs_destroy(self.0) };
    }
}
