//! Glyphs drawn from small pictures of our own, where Direct2D's
//! `DrawGlyphRun` cannot draw them as asked:
//!
//! - **Fitted** ([`fit_with`]): grayscale glyphs whose heights the app's
//!   [`GlyphFitter`] moves onto rows of pixels. Their outlines are taken from
//!   DirectWrite, moved, and filled by the share of each pixel they cover; the
//!   masks are drawn in the text's brush.
//! - **Subpixel** (`fontSmoothing: "subpixel-antialiased"`): ClearType, with
//!   the monitor's tuning. Direct2D has it only on an opaque target outside
//!   any layer with alpha, which a window over a system backdrop, a rounded
//!   clip or a fading scroll view is not, and falls back to grayscale there.
//!
//! ClearType covers the three subpixels of a pixel differently, and a picture
//! has one alpha for them. Over a known color it can be drawn exactly all the
//! same: with the text's color `C`, the ground's `B` and the coverage `c` of
//! each channel, the alpha is the largest coverage `a` and the premultiplied
//! channel `C·c + B·(a − c)`, so that drawn over `B` each channel is
//! `C·c + B·(1 − c)`. The result is an ordinary premultiplied picture: it
//! fades, clips and composes as any other. Over another color than `B` each
//! channel is off by `(a − c)` of the difference, so a ground known only
//! roughly (the system's blur under a tinted window) still gives its text
//! the right weight and fringes too faint to see. Text over what has no one
//! color (an image) is drawn in grayscale.
//!
//! Pictures are made once for each glyph, size, place in a pixel and, for
//! ClearType, pair of colors, and kept in one bitmap a kind.

use std::{cell::RefCell, rc::Rc, sync::OnceLock};

use nsh_core::{Color, FaceHeights, FontSmoothing, GlyphFit, GlyphFitter, geometry::ScaledPixels};
use rustc_hash::FxHashMap;
use windows::{
    Win32::{
        Foundation::{HWND, RECT},
        Graphics::{
            Direct2D::{
                Common::{
                    D2D_RECT_F, D2D_RECT_U, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED,
                    D2D1_BEZIER_SEGMENT, D2D1_FIGURE_BEGIN, D2D1_FIGURE_END, D2D1_FILL_MODE,
                    D2D1_PATH_SEGMENT, D2D1_PIXEL_FORMAT, ID2D1SimplifiedGeometrySink,
                    ID2D1SimplifiedGeometrySink_Impl,
                },
                D2D1_ANTIALIAS_MODE_ALIASED, D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1,
                D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_UNIT_MODE_PIXELS, ID2D1Bitmap1,
                ID2D1Brush, ID2D1DeviceContext,
            },
            DirectWrite::{
                DWRITE_GLYPH_OFFSET, DWRITE_GLYPH_RUN, DWRITE_GRID_FIT_MODE_DEFAULT,
                DWRITE_MEASURING_MODE_NATURAL, DWRITE_OUTLINE_THRESHOLD_ANTIALIASED,
                DWRITE_PIXEL_GEOMETRY_BGR, DWRITE_RENDERING_MODE_ALIASED,
                DWRITE_RENDERING_MODE_DEFAULT, DWRITE_RENDERING_MODE_OUTLINE,
                DWRITE_TEXT_ANTIALIAS_MODE_CLEARTYPE, DWRITE_TEXTURE_CLEARTYPE_3x1,
                IDWriteFontFace, IDWriteFontFace2, IDWriteRenderingParams,
            },
            Dxgi::Common::{DXGI_FORMAT, DXGI_FORMAT_A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM},
            Gdi::HMONITOR,
        },
    },
    core::{Interface, Result, implement},
};
use windows_numerics::{Matrix3x2, Vector2};

/// Glyphs larger than this (pixels to an em) are drawn by Direct2D: their
/// edges are too few pixels of them for a subpixel to matter.
const MAX_SIZE: f32 = 64.0;
/// The side of a kind's first bitmap, doubled up to the second when full.
const PAGE: u32 = 1024;
const MAX_PAGE: u32 = 2048;
/// Empty pixels around each picture, so that none samples its neighbor.
const GAP: u32 = 1;

/// The app's rule for small glyphs, for every window of the process.
static FITTER: OnceLock<GlyphFitter> = OnceLock::new();

/// Fits small grayscale glyphs with `fitter`; the first one stays.
pub(super) fn fit_with(fitter: GlyphFitter) {
    let _ = FITTER.set(fitter);
}

/// Whether text of this `smoothing` may be drawn here at all.
pub(super) fn draws(smoothing: Option<FontSmoothing>) -> bool {
    smoothing == Some(FontSmoothing::SubpixelAntialiased) || FITTER.get().is_some()
}

/// What is under a text view's glyphs, for ClearType.
#[derive(Clone, Default)]
pub(super) struct Under {
    /// The color under the text; `None` when it has no one color.
    pub(super) ground: Option<Color>,
    /// The selected characters (UTF-16) and the highlight behind them.
    pub(super) selected: Option<(u32, u32, Color)>,
    /// The monitor's ClearType; `None` when it draws none.
    pub(super) tuning: Option<Rc<Tuning>>,
}

impl Under {
    /// Whether the character at `index` is selected.
    pub(super) fn selects(&self, index: u32) -> bool {
        self.selected
            .is_some_and(|(start, end, _)| (start..end).contains(&index))
    }

    /// The color under a character with the span background `background`,
    /// selected or not.
    fn at(&self, background: Option<Color>, selected: bool) -> Option<Color> {
        let mut ground = self.ground?;
        if let Some(color) = background {
            ground = over(color, ground);
        }
        match self.selected {
            Some((_, _, color)) if selected => Some(over(color, ground)),
            _ => Some(ground),
        }
    }
}

/// `top` drawn over the opaque `below`.
pub(crate) fn over(top: Color, below: Color) -> Color {
    let ([r, g, b, a], [br, bg, bb, _]) = (channels(top), channels(below));
    let mix = |t: f32, b: f32| ((t * a + b * (1.0 - a)) * 255.0).round() as u8;
    Color::rgba(mix(r, br), mix(g, bg), mix(b, bb), 255)
}

/// Red, green, blue and alpha, `0..=1`.
fn channels(c: Color) -> [f32; 4] {
    c.0.to_be_bytes().map(|v| f32::from(v) / 255.0)
}

/// A monitor's ClearType: DirectWrite's params with what the ClearType Text
/// Tuner set.
pub(super) struct Tuning {
    params: IDWriteRenderingParams,
    /// Blue is the first subpixel.
    bgr: bool,
}

impl Tuning {
    /// The tuning of `monitor` (null: the system's own); `None` where text
    /// is not smoothed.
    pub(super) fn of(monitor: HMONITOR) -> Option<Rc<Tuning>> {
        if !super::font_smoothing_enabled() {
            return None;
        }
        let params = super::monitor_params(monitor)?;
        // SAFETY: COM calls on live rendering params.
        let (mode, geometry) = unsafe { (params.GetRenderingMode(), params.GetPixelGeometry()) };
        (mode != DWRITE_RENDERING_MODE_ALIASED).then(|| {
            Rc::new(Tuning {
                bgr: geometry == DWRITE_PIXEL_GEOMETRY_BGR,
                params,
            })
        })
    }
}

/// A run's glyphs, in the coordinates of the painter that draws them.
pub(super) struct Glyphs<'a> {
    pub(super) face: &'a IDWriteFontFace,
    pub(super) size: f32,
    pub(super) glyphs: &'a [u16],
    pub(super) advances: &'a [f32],
    pub(super) offsets: &'a [DWRITE_GLYPH_OFFSET],
    pub(super) rtl: bool,
    /// The pen's start and the baseline.
    pub(super) origin: (f32, f32),
    pub(super) color: Color,
    pub(super) smoothing: Option<FontSmoothing>,
    /// Its span's own background.
    pub(super) background: Option<Color>,
    pub(super) selected: bool,
}

/// Draws `run` from pictures, or `false`: Direct2D is to draw it. `scale` is
/// that of the target, `brush` has the run's color.
pub(super) fn draw(
    dc: &ID2D1DeviceContext,
    brush: &ID2D1Brush,
    run: &Glyphs<'_>,
    under: &Under,
    scale: f32,
) -> bool {
    let subpixel = run.smoothing == Some(FontSmoothing::SubpixelAntialiased);
    let look = if subpixel {
        let ground = under.at(run.background, run.selected);
        let (Some(tuning), Some(ground)) = (&under.tuning, ground) else {
            return false;
        };
        Look::Subpixel(tuning, run.color, ground)
    } else if FITTER.get().is_some() {
        Look::Fitted
    } else {
        return false;
    };
    let mut to_pixels = Matrix3x2::identity();
    let (mut dpi_x, mut dpi_y) = (96.0f32, 96.0f32);
    // SAFETY: COM calls on the live context with local out values.
    unsafe {
        dc.GetTransform(&mut to_pixels);
        dc.GetDpi(&mut dpi_x, &mut dpi_y);
    }
    let (kx, ky) = (dpi_x / 96.0, dpi_y / 96.0);
    let m = &Matrix3x2 {
        M11: to_pixels.M11 * kx,
        M12: to_pixels.M12 * ky,
        M21: to_pixels.M21 * kx,
        M22: to_pixels.M22 * ky,
        M31: to_pixels.M31 * kx,
        M32: to_pixels.M32 * ky,
    };
    let upright = m.M12.abs() < 1e-5 && m.M21.abs() < 1e-5;
    // While a view zooms every frame has another size: Direct2D's own cache
    // is made for that.
    let still = (m.M11 - scale).abs() < 1e-3 && (m.M22 - scale).abs() < 1e-3;
    let size = run.size * m.M11;
    if !upright || !still || !(1.0..=MAX_SIZE).contains(&size) {
        return false;
    }
    SPRITES.with(|sprites| {
        let Ok(mut sprites) = sprites.try_borrow_mut() else {
            return false;
        };
        sprites
            .draw(dc, brush, run, look, size, m)
            .is_ok_and(|drawn| drawn)
    })
}

/// Forgets every picture and face (the device was lost, the surface closed,
/// the monitor's settings changed).
pub(super) fn clear() {
    let _ = SPRITES.try_with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            *s = Sprites::default();
        }
    });
}

thread_local! {
    static SPRITES: RefCell<Sprites> = RefCell::new(Sprites::default());
}

#[derive(Clone, Copy)]
enum Look<'a> {
    Fitted,
    Subpixel(&'a Rc<Tuning>, Color, Color),
}

impl Look<'_> {
    /// The places in a pixel a glyph may start at, those Direct2D has:
    /// quarters for grayscale, sixths (half a subpixel) for ClearType.
    fn steps(self) -> u8 {
        match self {
            Look::Fitted => 4,
            Look::Subpixel(..) => 6,
        }
    }
}

#[derive(Default)]
struct Sprites {
    /// The device the bitmaps are of.
    generation: u64,
    faces: FxHashMap<usize, Face>,
    masks: Page,
    colored: Page,
}

/// A face seen, held so that its address stays its own.
struct Face {
    face: IDWriteFontFace,
    /// The fit at each size asked for (its bits).
    fits: FxHashMap<u32, Option<Rc<GlyphFit>>>,
}

/// A glyph's picture: the face's address, the size's bits, the glyph, the
/// place in a pixel it starts at ([`Look::steps`]), and the colors baked in.
type Key = (usize, u32, u16, u8, (u32, u32));

/// The pictures of one kind, in one bitmap filled row by row.
struct Page {
    bitmap: Option<ID2D1Bitmap1>,
    side: u32,
    pen: (u32, u32),
    row: u32,
    /// `None`: nothing to draw (a space).
    slots: FxHashMap<Key, Option<Slot>>,
}

impl Default for Page {
    fn default() -> Self {
        Page {
            bitmap: None,
            side: PAGE,
            pen: (0, 0),
            row: 0,
            slots: FxHashMap::default(),
        }
    }
}

/// Where a picture is in its bitmap, and its corner relative to the pixel the
/// glyph starts in.
#[derive(Clone, Copy)]
struct Slot {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    left: i32,
    top: i32,
}

/// A picture made: its place relative to the glyph's pixel, and its bytes.
struct Picture {
    left: i32,
    top: i32,
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl Sprites {
    fn draw(
        &mut self,
        dc: &ID2D1DeviceContext,
        brush: &ID2D1Brush,
        run: &Glyphs<'_>,
        look: Look<'_>,
        size: f32,
        m: &Matrix3x2,
    ) -> Result<bool> {
        let generation = crate::gfx::generation();
        if self.generation != generation {
            *self = Sprites {
                generation,
                ..Sprites::default()
            };
        }
        let address = run.face.as_raw() as usize;
        let face = self.faces.entry(address).or_insert_with(|| Face {
            face: run.face.clone(),
            fits: FxHashMap::default(),
        });
        let bits = size.to_bits();
        let fit = match look {
            Look::Fitted => {
                let fit = face
                    .fits
                    .entry(bits)
                    .or_insert_with(|| fit_of(&face.face, size).map(Rc::new))
                    .clone();
                // Drawn as it is, which Direct2D does as well.
                let Some(fit) = fit else { return Ok(false) };
                Some(fit)
            }
            Look::Subpixel(..) => None,
        };
        let (page, format, colors) = match look {
            Look::Fitted => (&mut self.masks, DXGI_FORMAT_A8_UNORM, (0, 0)),
            Look::Subpixel(_, text, ground) => (
                &mut self.colored,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                (text.0, ground.0),
            ),
        };
        // All of the run is made before any of it is drawn: a run is drawn by
        // one way, and what makes room for a glyph takes no other's.
        let mut placed: Vec<(Slot, i32, i32)> = Vec::with_capacity(run.glyphs.len());
        'made: for attempt in 0..2 {
            placed.clear();
            let mut pen = run.origin.0;
            for (i, &glyph) in run.glyphs.iter().enumerate() {
                let advance = run.advances.get(i).copied().unwrap_or_default();
                let offset = run.offsets.get(i).copied().unwrap_or_default();
                let left = if run.rtl {
                    pen - advance - offset.advanceOffset
                } else {
                    pen + offset.advanceOffset
                };
                pen += if run.rtl { -advance } else { advance };
                let steps = look.steps();
                let at = ((left * m.M11 + m.M31) * f32::from(steps)).round() as i64;
                let (x, phase) = (
                    at.div_euclid(steps.into()) as i32,
                    at.rem_euclid(steps.into()) as u8,
                );
                let y = ((run.origin.1 - offset.ascenderOffset) * m.M22 + m.M32).round() as i32;
                let key = (address, bits, glyph, phase, colors);
                let slot = match page.slots.get(&key) {
                    Some(slot) => *slot,
                    None => {
                        let shift = f32::from(phase) / f32::from(steps);
                        let drawn = match (look, &fit) {
                            (Look::Subpixel(tuning, text, ground), _) => {
                                subpixel(run.face, glyph, size, shift, tuning, text, ground)?
                            }
                            (Look::Fitted, Some(fit)) => mask(run.face, glyph, size, shift, fit),
                            (Look::Fitted, None) => Drawn::Refused,
                        };
                        let Drawn::Picture(picture) = drawn else {
                            return Ok(false);
                        };
                        match page.add(dc, format, key, picture)? {
                            Added::At(slot) => slot,
                            Added::Full if attempt == 0 => {
                                page.start_over();
                                continue 'made;
                            }
                            Added::Full => return Ok(false),
                        }
                    }
                };
                if let Some(slot) = slot {
                    placed.push((slot, x, y));
                }
            }
            break;
        }
        let Some(bitmap) = &page.bitmap else {
            // Spaces alone.
            return Ok(true);
        };
        // SAFETY: COM calls on the live context between BeginDraw and EndDraw;
        // its transform, unit and antialiasing are put back.
        unsafe {
            let mut transform = Matrix3x2::identity();
            dc.GetTransform(&mut transform);
            let unit = dc.GetUnitMode();
            dc.SetUnitMode(D2D1_UNIT_MODE_PIXELS);
            dc.SetTransform(&Matrix3x2::identity());
            let antialias = dc.GetAntialiasMode();
            if matches!(look, Look::Fitted) {
                // What `FillOpacityMask` takes; the masks lie on whole pixels.
                dc.SetAntialiasMode(D2D1_ANTIALIAS_MODE_ALIASED);
            }
            for (slot, x, y) in &placed {
                let (x, y) = ((x + slot.left) as f32, (y + slot.top) as f32);
                let (w, h) = (slot.width as f32, slot.height as f32);
                let to = D2D_RECT_F {
                    left: x,
                    top: y,
                    right: x + w,
                    bottom: y + h,
                };
                let (sx, sy) = (slot.x as f32, slot.y as f32);
                let from = D2D_RECT_F {
                    left: sx,
                    top: sy,
                    right: sx + w,
                    bottom: sy + h,
                };
                match look {
                    Look::Fitted => dc.FillOpacityMask(bitmap, brush, Some(&to), Some(&from)),
                    Look::Subpixel(..) => dc.DrawBitmap(
                        bitmap,
                        Some(&to),
                        1.0,
                        D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                        Some(&from),
                        None,
                    ),
                }
            }
            dc.SetAntialiasMode(antialias);
            dc.SetUnitMode(unit);
            dc.SetTransform(&transform);
        }
        Ok(true)
    }
}

enum Added {
    At(Option<Slot>),
    Full,
}

impl Page {
    /// Keeps `picture` under `key`, copied into the bitmap.
    fn add(
        &mut self,
        dc: &ID2D1DeviceContext,
        format: DXGI_FORMAT,
        key: Key,
        picture: Option<Picture>,
    ) -> Result<Added> {
        let Some(picture) = picture else {
            self.slots.insert(key, None);
            return Ok(Added::At(None));
        };
        let (width, height) = (picture.width, picture.height);
        if self.pen.0 + width + GAP > self.side {
            self.pen = (0, self.pen.1 + self.row);
            self.row = 0;
        }
        if width + GAP > self.side || self.pen.1 + height + GAP > self.side {
            return Ok(Added::Full);
        }
        let bitmap = match &self.bitmap {
            Some(bitmap) => bitmap.clone(),
            None => {
                let side = self.side;
                let empty = vec![0u8; (side * side * bytes(format)) as usize];
                // SAFETY: a COM call with a buffer of the size and pitch told.
                let bitmap = unsafe {
                    dc.CreateBitmap(
                        D2D_SIZE_U {
                            width: side,
                            height: side,
                        },
                        Some(empty.as_ptr().cast()),
                        side * bytes(format),
                        &D2D1_BITMAP_PROPERTIES1 {
                            pixelFormat: D2D1_PIXEL_FORMAT {
                                format,
                                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                            },
                            dpiX: 96.0,
                            dpiY: 96.0,
                            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
                            colorContext: std::mem::ManuallyDrop::new(None),
                        },
                    )?
                };
                self.bitmap.insert(bitmap).clone()
            }
        };
        let (x, y) = self.pen;
        let at = D2D_RECT_U {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        };
        // SAFETY: a COM call with a buffer of the rectangle's size and pitch.
        unsafe {
            bitmap.CopyFromMemory(
                Some(&at),
                picture.data.as_ptr().cast(),
                width * bytes(format),
            )?;
        }
        self.pen.0 += width + GAP;
        self.row = self.row.max(height + GAP);
        let slot = Slot {
            x,
            y,
            width,
            height,
            left: picture.left,
            top: picture.top,
        };
        self.slots.insert(key, Some(slot));
        Ok(Added::At(Some(slot)))
    }

    /// Empties it, into a larger bitmap while there is one. What was drawn
    /// from the old bitmap keeps it until it is on the screen.
    fn start_over(&mut self) {
        *self = Page {
            side: (self.side * 2).min(MAX_PAGE),
            ..Page::default()
        };
    }
}

fn bytes(format: DXGI_FORMAT) -> u32 {
    if format == DXGI_FORMAT_A8_UNORM { 1 } else { 4 }
}

// --- Fitted glyphs --------------------------------------------------------------------

/// How the app's rule fits `face` at `size` pixels to an em.
fn fit_of(face: &IDWriteFontFace, size: f32) -> Option<GlyphFit> {
    const EM: f32 = 1000.0;
    let extent = |c: char| {
        let mut glyph = 0u16;
        // SAFETY: a COM call on the live face with one code point and one
        // out value.
        unsafe { face.GetGlyphIndices(&(c as u32), 1, &mut glyph) }.ok()?;
        if glyph == 0 {
            return None;
        }
        let points = outline(face, glyph, EM)?;
        let ys = || points.iter().flatten().map(|p| -p.1 / EM);
        let (bottom, top) = (
            ys().fold(f32::INFINITY, f32::min),
            ys().fold(f32::NEG_INFINITY, f32::max),
        );
        (top >= bottom).then_some((bottom, top))
    };
    FITTER.get()?(&FaceHeights::new(&extent), ScaledPixels(size))
}

/// What a glyph comes to.
enum Drawn {
    /// Its picture; `None` for one without ink (a space).
    Picture(Option<Picture>),
    /// None can be made here: Direct2D is to draw it.
    Refused,
}

/// The mask of `glyph`, its heights moved by `fit`, `shift` pixels right.
fn mask(face: &IDWriteFontFace, glyph: u16, size: f32, shift: f32, fit: &GlyphFit) -> Drawn {
    let Some(mut figures) = outline(face, glyph, size) else {
        return Drawn::Picture(None);
    };
    for p in figures.iter_mut().flatten() {
        *p = (p.0 + shift, -fit.apply(ScaledPixels(-p.1)).0);
    }
    fill(&figures).map_or(Drawn::Refused, |p| Drawn::Picture(Some(p)))
}

/// A glyph's outline as closed figures of straight lines, in pixels, down
/// from the baseline; `None` without any.
fn outline(face: &IDWriteFontFace, glyph: u16, size: f32) -> Option<Vec<Vec<(f32, f32)>>> {
    let sink = windows_core::ComObject::new(Figures::default());
    let geometry: ID2D1SimplifiedGeometrySink = sink.to_interface();
    // SAFETY: a COM call on the live face, the sink outlives it.
    unsafe {
        face.GetGlyphRunOutline(size, &glyph, None, None, 1, false, false, &geometry)
            .ok()?;
    }
    let figures = sink.figures.take();
    (!figures.is_empty()).then_some(figures)
}

/// Collects an outline's figures, its curves as lines.
#[implement(ID2D1SimplifiedGeometrySink)]
#[derive(Default)]
struct Figures {
    figures: RefCell<Vec<Vec<(f32, f32)>>>,
}

impl ID2D1SimplifiedGeometrySink_Impl for Figures_Impl {
    fn SetFillMode(&self, _mode: D2D1_FILL_MODE) {}

    fn SetSegmentFlags(&self, _flags: D2D1_PATH_SEGMENT) {}

    fn BeginFigure(&self, start: &Vector2, _begin: D2D1_FIGURE_BEGIN) {
        self.figures.borrow_mut().push(vec![(start.X, start.Y)]);
    }

    fn AddLines(&self, points: *const Vector2, count: u32) {
        if points.is_null() {
            return;
        }
        // SAFETY: DirectWrite passes `count` points.
        let points = unsafe { std::slice::from_raw_parts(points, count as usize) };
        if let Some(figure) = self.figures.borrow_mut().last_mut() {
            figure.extend(points.iter().map(|p| (p.X, p.Y)));
        }
    }

    fn AddBeziers(&self, beziers: *const D2D1_BEZIER_SEGMENT, count: u32) {
        if beziers.is_null() {
            return;
        }
        // SAFETY: DirectWrite passes `count` segments.
        let beziers = unsafe { std::slice::from_raw_parts(beziers, count as usize) };
        let mut figures = self.figures.borrow_mut();
        let Some(figure) = figures.last_mut() else {
            return;
        };
        for b in beziers {
            let Some(&p0) = figure.last() else { return };
            let [p1, p2, p3] = [&b.point1, &b.point2, &b.point3].map(|p| (p.X, p.Y));
            // Enough lines that none is a twentieth of a pixel off its curve.
            let bend = |a: (f32, f32), b: (f32, f32), c: (f32, f32)| {
                (a.0 - 2.0 * b.0 + c.0).hypot(a.1 - 2.0 * b.1 + c.1)
            };
            let steps = (bend(p0, p1, p2).max(bend(p1, p2, p3)) * 0.75 / 0.05)
                .sqrt()
                .ceil()
                .clamp(1.0, 64.0);
            for i in 1..=steps as u32 {
                let t = i as f32 / steps;
                let u = 1.0 - t;
                let [w0, w1, w2, w3] = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
                figure.push((
                    w0 * p0.0 + w1 * p1.0 + w2 * p2.0 + w3 * p3.0,
                    w0 * p0.1 + w1 * p1.1 + w2 * p2.1 + w3 * p3.1,
                ));
            }
        }
    }

    fn EndFigure(&self, _end: D2D1_FIGURE_END) {}

    fn Close(&self) -> Result<()> {
        Ok(())
    }
}

/// The share of each pixel `figures` cover, with the nonzero rule: signed
/// areas are summed along each row, as font-rs does it. `None` for figures
/// too large for a picture or without an area.
fn fill(figures: &[Vec<(f32, f32)>]) -> Option<Picture> {
    let points = || figures.iter().flatten();
    if points().any(|p| !p.0.is_finite() || !p.1.is_finite()) {
        return None;
    }
    let bound = |f: fn(f32, f32) -> f32, start, y: bool| {
        points().fold(start, |b, p| f(b, if y { p.1 } else { p.0 }))
    };
    let (left, top) = (
        bound(f32::min, f32::INFINITY, false).floor(),
        bound(f32::min, f32::INFINITY, true).floor(),
    );
    let (right, bottom) = (
        bound(f32::max, f32::NEG_INFINITY, false).ceil(),
        bound(f32::max, f32::NEG_INFINITY, true).ceil(),
    );
    let (width, height) = (right - left, bottom - top);
    if !(1.0..=4.0 * MAX_SIZE).contains(&width) || !(1.0..=4.0 * MAX_SIZE).contains(&height) {
        return None;
    }
    let (w, h) = (width as usize, height as usize);
    // One column more takes what a line at the right edge carries on.
    let stride = w + 2;
    let mut area = vec![0.0f32; stride * h];
    for figure in figures {
        let ends = figure.iter().cycle().skip(1);
        for (&a, &b) in figure.iter().zip(ends) {
            edge(
                &mut area,
                stride,
                h,
                (a.0 - left, a.1 - top),
                (b.0 - left, b.1 - top),
            );
        }
    }
    let mut data = Vec::with_capacity(w * h);
    for row in area.chunks_exact(stride) {
        let mut sum = 0.0f32;
        data.extend(row.iter().take(w).map(|a| {
            sum += a;
            (sum.abs().min(1.0) * 255.0).round() as u8
        }));
    }
    Some(Picture {
        left: left as i32,
        top: top as i32,
        width: w as u32,
        height: h as u32,
        data,
    })
}

/// Adds what the line from `a` to `b` covers to its right, as the change
/// from each pixel to the next.
fn edge(area: &mut [f32], stride: usize, height: usize, a: (f32, f32), b: (f32, f32)) {
    if a.1 == b.1 {
        return;
    }
    let (sign, from, to) = if a.1 < b.1 { (1.0, a, b) } else { (-1.0, b, a) };
    let slope = (to.0 - from.0) / (to.1 - from.1);
    let mut x = from.0;
    for y in from.1 as usize..(to.1.ceil() as usize).min(height) {
        let tall = ((y + 1) as f32).min(to.1) - (y as f32).max(from.1);
        let next = x + slope * tall;
        let (x0, x1) = (x.min(next).max(0.0), x.max(next).max(0.0));
        x = next;
        let (first, last) = (x0 as usize, (x1.ceil() as usize).max(x0 as usize + 1));
        let mut add = |column: usize, change: f32| {
            if column < stride
                && let Some(a) = area.get_mut(y * stride + column)
            {
                *a += change;
            }
        };
        // The share of the row crossed before this pixel is all right of the
        // line; of the share crossed in it, what is right of its middle.
        let (mut before, mut covered) = (0.0f32, 0.0f32);
        for column in first..last {
            let (l, r) = (x0.max(column as f32), x1.min((column + 1) as f32));
            let crossed = if x1 > x0 { (r - l) / (x1 - x0) } else { 1.0 };
            let now = before + crossed * ((column + 1) as f32 - 0.5 * (l + r));
            add(column, sign * tall * (now - covered));
            before += crossed;
            covered = now;
        }
        add(last, sign * tall * (1.0 - covered));
    }
}

// --- ClearType ------------------------------------------------------------------------

/// `glyph` in ClearType, `shift` pixels right, `text` over `ground`.
fn subpixel(
    face: &IDWriteFontFace,
    glyph: u16,
    size: f32,
    shift: f32,
    tuning: &Tuning,
    text: Color,
    ground: Color,
) -> Result<Drawn> {
    let factory = crate::gfx::dwrite();
    let mut mode = DWRITE_RENDERING_MODE_DEFAULT;
    let mut grid_fit = DWRITE_GRID_FIT_MODE_DEFAULT;
    let run = DWRITE_GLYPH_RUN {
        // SAFETY: borrowed without a reference: the run does not outlive
        // `face` and never releases it (`ManuallyDrop`).
        fontFace: unsafe { std::mem::transmute_copy(face) },
        fontEmSize: size,
        glyphCount: 1,
        glyphIndices: &glyph,
        ..Default::default()
    };
    let (mut gamma, mut contrast, mut level) = (1.0f32, 0.0f32, 1.0f32);
    // SAFETY: COM calls on live objects with local out values; the size is in
    // pixels, so the DPI is 96.
    let (analysis, bounds) = unsafe {
        face.cast::<IDWriteFontFace2>()?
            .GetRecommendedRenderingMode(
                size,
                96.0,
                96.0,
                None,
                false,
                DWRITE_OUTLINE_THRESHOLD_ANTIALIASED,
                DWRITE_MEASURING_MODE_NATURAL,
                &tuning.params,
                &mut mode,
                &mut grid_fit,
            )?;
        if mode == DWRITE_RENDERING_MODE_OUTLINE || mode == DWRITE_RENDERING_MODE_ALIASED {
            return Ok(Drawn::Refused);
        }
        let analysis = factory.CreateGlyphRunAnalysis(
            &run,
            None,
            mode,
            DWRITE_MEASURING_MODE_NATURAL,
            grid_fit,
            DWRITE_TEXT_ANTIALIAS_MODE_CLEARTYPE,
            shift,
            0.0,
        )?;
        analysis.GetAlphaBlendParams(&tuning.params, &mut gamma, &mut contrast, &mut level)?;
        let bounds = analysis.GetAlphaTextureBounds(DWRITE_TEXTURE_CLEARTYPE_3x1)?;
        (analysis, bounds)
    };
    if bounds.right <= bounds.left || bounds.bottom <= bounds.top {
        return Ok(Drawn::Picture(None));
    }
    let Some((width, height)) = extent(&bounds) else {
        return Ok(Drawn::Refused);
    };
    let mut coverage = vec![0u8; (width * height * 3) as usize];
    // SAFETY: a COM call with a buffer of the bounds' size.
    unsafe { analysis.CreateAlphaTexture(DWRITE_TEXTURE_CLEARTYPE_3x1, &bounds, &mut coverage)? };
    let blend = Blend::new(gamma, contrast, level, text, ground);
    let mut data = Vec::with_capacity((width * height * 4) as usize);
    for c in coverage.as_chunks::<3>().0 {
        let [r, g, b] = if tuning.bgr { [c[2], c[1], c[0]] } else { *c };
        data.extend_from_slice(&blend.pixel([r, g, b]));
    }
    Ok(Drawn::Picture(Some(Picture {
        left: bounds.left,
        top: bounds.top,
        width,
        height,
        data,
    })))
}

fn extent(r: &RECT) -> Option<(u32, u32)> {
    let side = |a: i32, b: i32| {
        u32::try_from(b.saturating_sub(a))
            .ok()
            .filter(|s| (1..=4 * MAX_SIZE as u32).contains(s))
    };
    Some((side(r.left, r.right)?, side(r.top, r.bottom)?))
}

/// How DirectWrite blends ClearType coverage: the contrast and gamma of the
/// tuner depend on the text's color, not on what is under it. The functions
/// and the table are those of Windows Terminal's `dwrite.hlsl` and
/// `dwrite.cpp` (Copyright Microsoft Corporation, MIT license).
struct Blend {
    text: [f32; 4],
    ground: [f32; 4],
    contrast: f32,
    level: f32,
    /// For each channel, the two factors its intensity gives the gamma.
    gamma: [(f32, f32); 3],
}

impl Blend {
    fn new(gamma: f32, contrast: f32, level: f32, text: Color, ground: Color) -> Blend {
        let text = channels(text);
        let [r, g, b, _] = text;
        // Light text gets less contrast: it looks heavy as it is.
        let dark = (3.0 - 4.0 * (0.30 * r + 0.59 * g + 0.11 * b)).clamp(0.0, 1.0);
        let [g0, g1, g2, g3] = gamma_ratios(gamma);
        Blend {
            text,
            ground: channels(ground),
            contrast: contrast * dark,
            level: level.clamp(0.0, 1.0),
            gamma: [r, g, b].map(|c| (g0 * c + g1, g2 * c + g3)),
        }
    }

    /// The premultiplied BGRA of a pixel covered `c` (red, green, blue).
    fn pixel(&self, c: [u8; 3]) -> [u8; 4] {
        let c = c.map(|c| f32::from(c) / 255.0);
        let gray = (c[0] + c[1] + c[2]) / 3.0;
        let mut covered = [0.0f32; 3];
        for (i, out) in covered.iter_mut().enumerate() {
            let a = gray + (c[i] - gray) * self.level;
            let a = a * (self.contrast + 1.0) / (a * self.contrast + 1.0);
            let (p, q) = self.gamma[i];
            let a = a + a * (1.0 - a) * (p * a + q);
            *out = a.clamp(0.0, 1.0) * self.text[3];
        }
        let alpha = covered.iter().fold(0.0f32, |m, &c| m.max(c));
        let channel = |i: usize| {
            let v = self.text[i] * covered[i] + self.ground[i] * (alpha - covered[i]);
            (v.min(alpha) * 255.0).round() as u8
        };
        [
            channel(2),
            channel(1),
            channel(0),
            (alpha * 255.0).round() as u8,
        ]
    }
}

/// `DWrite_GetGammaRatios`: for gammas of 1.0 to 2.2, a tenth apart.
fn gamma_ratios(gamma: f32) -> [f32; 4] {
    const RATIOS: [[f32; 4]; 13] = [
        [0.0000, 0.0000, 0.0000, 0.0000],
        [0.0166, -0.0807, 0.2227, -0.0751],
        [0.0350, -0.1760, 0.4325, -0.1370],
        [0.0543, -0.2821, 0.6302, -0.1876],
        [0.0739, -0.3963, 0.8167, -0.2287],
        [0.0933, -0.5161, 0.9926, -0.2616],
        [0.1121, -0.6395, 1.1588, -0.2877],
        [0.1300, -0.7649, 1.3159, -0.3080],
        [0.1469, -0.8911, 1.4644, -0.3234],
        [0.1627, -1.0170, 1.6051, -0.3347],
        [0.1773, -1.1420, 1.7385, -0.3426],
        [0.1908, -1.2652, 1.8650, -0.3476],
        [0.2031, -1.3864, 1.9851, -0.3501],
    ];
    const NORM_13: f32 = (0x10000 as f64 / (255.0 * 255.0)) as f32;
    const NORM_24: f32 = (0x100 as f64 / 255.0) as f32;
    let step = (gamma * 10.0 + 0.5).clamp(10.0, 22.0) as usize - 10;
    let [a, b, c, d] = RATIOS[step.min(RATIOS.len() - 1)];
    [NORM_13 * a, NORM_24 * b, NORM_13 * c, NORM_24 * d]
}

/// The tuning of the monitor `hwnd` is on, for text drawn now.
pub(super) fn tuning(hwnd: HWND) -> Option<Rc<Tuning>> {
    /// By monitor.
    type Tunings = FxHashMap<isize, Option<Rc<Tuning>>>;
    thread_local! {
        static TUNINGS: RefCell<(u64, Tunings)> = RefCell::new((0, FxHashMap::default()));
    }
    let monitor = super::monitor_of(hwnd);
    TUNINGS.with_borrow_mut(|(generation, tunings)| {
        let now = super::rendering_params_generation();
        if *generation != now {
            tunings.clear();
            *generation = now;
        }
        tunings
            .entry(monitor.0 as isize)
            .or_insert_with(|| Tuning::of(monitor))
            .clone()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coverage_is_the_share_of_each_pixel() {
        // A box over the right half of a column and a quarter of a row more,
        // and a triangle over half of its four pixels.
        let picture = fill(&[vec![(0.5, 0.0), (2.0, 0.0), (2.0, 1.25), (0.5, 1.25)]]).unwrap();
        assert_eq!((picture.width, picture.height), (2, 2));
        assert_eq!(picture.data, [128, 255, 32, 64]);
        let triangle = fill(&[vec![(0.0, 0.0), (2.0, 2.0), (0.0, 2.0)]]).unwrap();
        assert_eq!(triangle.data, [128, 0, 255, 128]);
        // A line that crosses three pixels of one row.
        let slope = fill(&[vec![(0.0, 1.0), (3.0, 0.0), (3.0, 1.0)]]).unwrap();
        assert_eq!(slope.data, [43, 128, 213]);
    }

    /// A glyph's top edge goes where the fit says, and its stem keeps its
    /// place and width.
    #[test]
    fn a_fitted_glyph_ends_on_a_row_of_pixels() {
        let face = crate::text::tests::ui_face();
        let size = 14.0;
        let mut glyph = 0u16;
        // SAFETY: a COM call on a live face with one code point.
        unsafe { face.GetGlyphIndices(&('x' as u32), 1, &mut glyph) }.unwrap();
        let top =
            |figures: &[Vec<(f32, f32)>]| figures.iter().flatten().fold(0.0f32, |t, p| t.max(-p.1));
        let height = top(&outline(&face, glyph, size).unwrap());
        assert!(height.fract() > 0.05, "nothing to fit: {height}");
        let stops = [(0.0, 0.0), (height, height.ceil())];
        let px = |(a, b)| (ScaledPixels(a), ScaledPixels(b));
        let fit = GlyphFit::new(stops.map(px).to_vec()).unwrap();
        let Drawn::Picture(Some(fitted)) = mask(&face, glyph, size, 0.0, &fit) else {
            panic!("no picture");
        };
        assert_eq!(fitted.top, -(height.ceil() as i32));
        let row = |y: u32| {
            let row = &fitted.data[(y * fitted.width) as usize..][..fitted.width as usize];
            row.iter().copied().max().unwrap()
        };
        // Ink fills its first row, as it did not without the fit.
        assert!(row(0) > 200, "{}", row(0));
    }

    #[test]
    fn a_pixel_over_its_ground_blends_each_channel() {
        let (text, ground) = (
            Color::rgba(41, 36, 42, 255),
            Color::rgba(251, 246, 244, 255),
        );
        let blend = Blend::new(1.0, 0.0, 1.0, text, ground);
        let [b, g, r, a] = blend.pixel([255, 128, 0]);
        let shown =
            |c: u8, under: u8| f32::from(c) + f32::from(under) * (1.0 - f32::from(a) / 255.0);
        assert!((shown(r, 251) - 41.0).abs() <= 1.0);
        assert!((shown(g, 246) - (36.0 * 0.502 + 246.0 * 0.498)).abs() <= 1.0);
        assert!((shown(b, 244) - 244.0).abs() <= 1.0);
        assert!(r <= a && g <= a && b <= a, "premultiplied");
    }
}
