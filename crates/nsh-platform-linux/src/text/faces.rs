//! The fonts a line of text is drawn in (`TextEngine::faces`), read from the
//! layout the engine makes of it.

use std::{
    ffi::{c_int, c_uint, c_void},
    fmt::Write as _,
};

use gtk4::glib::translate::ToGlibPtr;
use nsh_core::{FontFace, TextFace};

use super::{GLYPH_EMPTY, GLYPH_UNKNOWN_FLAG, coverage, fc_pattern, font_file_of, fontconfig};

#[link(name = "harfbuzz")]
unsafe extern "C" {
    fn hb_font_get_var_coords_normalized(font: *mut c_void, length: *mut c_uint) -> *const c_int;
    fn hb_font_get_synthetic_slant(font: *mut c_void) -> f32;
}

/// The fonts of the characters in the first line of `layout`, in their order;
/// `utf16` has the UTF-16 offset of each byte of its text.
pub(super) fn first_line(layout: &pango::Layout, utf16: &[u32]) -> Vec<TextFace> {
    let mut faces: Vec<TextFace> = Vec::new();
    let Some(line) = layout.line_readonly(0) else {
        return faces;
    };
    // Pango gives each CJK character a run of its own, in one font object.
    let mut last: Option<(pango::Font, Option<FontFace>)> = None;
    for run in line.runs() {
        let item = run.item();
        let font = item.analysis().font();
        let face = match &last {
            Some((known, face)) if *known == font => *face,
            _ => {
                let face = font_face(&font);
                last = Some((font, face));
                face
            }
        };
        let Some(face) = face else { continue };
        let glyphs = run.glyph_string();
        // Where the characters of each glyph start, and whether it is one of
        // the font's: a character no font has is a box Pango draws.
        let mut clusters: Vec<(i32, bool)> = glyphs
            .log_clusters()
            .iter()
            .zip(glyphs.glyph_info())
            .map(|(&start, glyph)| {
                let id = glyph.glyph();
                (start, id == GLYPH_EMPTY || id & GLYPH_UNKNOWN_FLAG == 0)
            })
            .collect();
        // Right-to-left runs have them in reverse.
        clusters.sort_unstable();
        let offset = |byte: i32| {
            let byte = usize::try_from(item.offset() + byte).ok()?;
            utf16.get(byte).copied()
        };
        for (i, &(start, known)) in clusters.iter().enumerate() {
            let next = clusters.get(i + 1).map_or(item.length(), |&(next, _)| next);
            // Of a cluster's glyphs the last tells: one the font has, if any.
            if !known || next <= start {
                continue;
            }
            if let (Some(start), Some(end)) = (offset(start), offset(next)) {
                faces.push(TextFace { start, end, face });
            }
        }
    }
    faces.sort_unstable_by_key(|face| face.start);
    faces.dedup_by(|next, face| {
        let goes_on = next.face == face.face && next.start == face.end;
        if goes_on {
            face.end = next.end;
        }
        goes_on
    });
    faces
}

/// Which font `font` is, whatever its size: its file, its place in a
/// collection, where it is on its axes (a named instance is one such place,
/// so its own name would tell it from itself) and what is synthesized of it.
/// `None` for a font without a file.
pub(crate) fn font_face(font: &pango::Font) -> Option<FontFace> {
    let pattern = fc_pattern(font)?;
    let mut name = font_file_of(font)?;
    let mut index = 0;
    // SAFETY: the pattern of the live `font`; the out pointer is a local.
    unsafe { fontconfig::FcPatternGetInteger(pattern, c"index".as_ptr(), 0, &mut index) };
    // The high half is the named instance.
    let _ = write!(name, "#{}", index & 0xFFFF);
    // SAFETY: the HarfBuzz font is owned by the live `font`, as are the
    // coordinates, whose count it writes to a local.
    let (coordinates, slant) = unsafe {
        let hb = pango::ffi::pango_font_get_hb_font(font.to_glib_none().0);
        let hb: *mut c_void = hb.cast_mut().cast();
        let mut length = 0;
        let coordinates = hb_font_get_var_coords_normalized(hb, &mut length);
        let coordinates = if coordinates.is_null() {
            &[]
        } else {
            std::slice::from_raw_parts(coordinates, length as usize)
        };
        (coordinates, hb_font_get_synthetic_slant(hb))
    };
    for (i, coordinate) in coordinates.iter().enumerate() {
        let _ = write!(name, "{}{coordinate}", if i == 0 { '@' } else { ',' });
    }
    if coverage::emboldened(font) {
        name.push_str(" bold");
    }
    if slant != 0.0 {
        let _ = write!(name, " oblique {slant}");
    }
    Some(FontFace::new(&name))
}
