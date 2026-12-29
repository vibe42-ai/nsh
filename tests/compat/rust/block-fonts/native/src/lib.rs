//! A UI set that chooses the language, fonts and heights of text blocks
//! (`Registry::block_fonts_from`), and fits small glyphs to the pixel grid
//! (`Registry::fit_glyphs_with`).

use std::{collections::BTreeSet, sync::Mutex};

use nsh_core::{
    AttributedText, BlockFonts, FaceHeights, FontFace, FontFamily, FontProbe, GlyphFit,
    ResolvedTextStyle, RunFont, TextBlock, TextRun, TextScript, geometry::ScaledPixels,
    platform::Locale, prelude::*,
};

#[native_module("app/native")]
fn native(registry: &mut Registry) {
    registry.module::<Asked>();
    registry.block_fonts_from(|| Box::new(Fonts));
    registry.fit_glyphs_with(fit);
}

/// Lowercase letters end on a whole pixel.
fn fit(face: &FaceHeights<'_>, size: ScaledPixels) -> Option<GlyphFit> {
    let (_, top) = face.of('x')?;
    let top = ScaledPixels(top * size.0);
    let zero = ScaledPixels(0.0);
    GlyphFit::new(vec![(zero, zero), (top, ScaledPixels(top.0.round()))])
}

/// What the runs of text blocks were.
static ASKED: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

/// What [`Fonts`] was asked.
#[module]
pub struct Asked;

#[module]
impl Asked {
    /// The language and script of each run asked about, sorted.
    pub fn runs() -> Vec<String> {
        let asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
        asked.iter().cloned().collect()
    }
}

struct Fonts;

impl BlockFonts for Fonts {
    /// Kana says a block is Japanese.
    fn language(&mut self, block: &TextBlock<'_>) -> Locale {
        let kana = |c| matches!(c, '\u{3041}'..='\u{30FF}');
        Locale::parse("ja")
            .filter(|_| block.text.contains(kana))
            .unwrap_or(block.language)
    }

    fn font(&mut self, run: &TextRun, font: RunFont, _probe: FontProbe<'_>) -> RunFont {
        let script = match run.script {
            TextScript::ChineseJapanese => "ideographs",
            TextScript::Hangul => "hangul",
            _ => return font,
        };
        let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
        asked.insert(format!("{} {script}", run.language.language()));
        RunFont {
            family: Some(FontFamily::new("ui-cjk, sans-serif")),
            ..font
        }
    }

    /// The font the engine names, and its glyphs, are there to look at.
    fn raise(
        &mut self,
        run: &TextRun,
        font: RunFont,
        face: Option<FontFace>,
        text: &str,
        probe: FontProbe<'_>,
    ) -> f32 {
        let mut line = AttributedText {
            locale: Some(run.language),
            ..Default::default()
        };
        line.push(
            text,
            ResolvedTextStyle {
                font_family: font.family,
                font_weight: font.weight,
                font_size: run.size,
                ..Default::default()
            },
        );
        let faces = probe.faces(&line);
        let named = face.is_none_or(|face| faces.iter().any(|run| run.face == face));
        let drawn = probe.draw(&line);
        let sized = drawn.is_none_or(|drawn| drawn.alpha.len() == drawn.width * drawn.height);
        if named && sized { 0.02 } else { f32::NAN }
    }
}
