//! What an app sets the characters of a text block in, by their script.
//!
//! The family a text asks for has the characters of a few scripts; the
//! system draws the rest in its own fonts, each at its own idea of a weight
//! and its own height in the em square. An app that wants them to look like
//! one text gives its UI set a [`BlockFonts`]
//! ([`Registry::block_fonts_from`](crate::element::Registry::block_fonts_from)),
//! which the core asks for the language of each block, for the font of each
//! run of a script in it, and how high each font the engine then draws the
//! run in sits.
//!
//! Which font that is only the engine knows: it depends on the device, the
//! language, the weight and the size. It says so by a [`FontFace`], which an
//! app measures once and keeps what it found under, never a name an app
//! would have to know in advance.
//!
//! A run's size and line height are not its to change: lines stay where
//! their text's style puts them, whatever font their characters are in.

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::{Arc, Mutex},
};

use super::{AttributedText, CjkFont, ResolvedTextStyle, TextCoverage};
use crate::{
    geometry::Points,
    platform::{Languages, Locale},
    style::{FontFamily, TextTransform},
};

/// A font an engine draws characters in ([`TextFace`]): one face of one
/// file, at one setting of its axes. Two characters in the same one have
/// outlines of the same design and weight. Interned, so it costs nothing to
/// copy, compare and keep things under; it means the same everywhere in the
/// process.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct FontFace(u32);

#[derive(Default)]
struct FaceNames {
    names: Vec<Arc<str>>,
    faces: HashMap<Arc<str>, u32>,
}

static FACES: Mutex<Option<FaceNames>> = Mutex::new(None);

impl FontFace {
    /// The face an engine calls `name`: all that tells it from others of its
    /// family (the file or PostScript name, the axes, a synthesized bold).
    pub fn new(name: &str) -> FontFace {
        let mut faces = FACES.lock().unwrap_or_else(|e| e.into_inner());
        let faces = faces.get_or_insert_default();
        if let Some(&face) = faces.faces.get(name) {
            return FontFace(face);
        }
        let face = faces.names.len() as u32;
        let name: Arc<str> = name.into();
        faces.names.push(name.clone());
        faces.faces.insert(name, face);
        FontFace(face)
    }

    /// What the engine calls it, to show or to log. Engines name fonts each
    /// in a way of their own.
    pub fn name(self) -> Arc<str> {
        let faces = FACES.lock().unwrap_or_else(|e| e.into_inner());
        faces
            .as_ref()
            .and_then(|faces| faces.names.get(self.0 as usize).cloned())
            .unwrap_or_default()
    }
}

impl std::fmt::Debug for FontFace {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "FontFace({:?})", self.name())
    }
}

/// Characters of a line and the font they are drawn in
/// ([`TextEngine::faces`](super::TextEngine::faces)).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextFace {
    /// Where they start (UTF-16 units, inclusive).
    pub start: u32,
    /// Where they end (UTF-16 units, exclusive).
    pub end: u32,
    /// The font.
    pub face: FontFace,
}

/// The characters of a run, as the core tells them apart in a block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum TextScript {
    /// Chinese and Japanese: ideographs, kana and the punctuation beside
    /// them.
    ChineseJapanese,
    /// Korean: Hangul and the spaces between its words.
    Hangul,
    /// Everything else.
    Other,
}

/// A block of text as [`BlockFonts::language`] is asked for it.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct TextBlock<'a> {
    /// All of its text, its nested spans' too; empty for an input, whose
    /// one font does not change with what is typed.
    pub text: &'a str,
    /// The language text is set in: the one the app was set to show in, else
    /// the one of its translations the user reads, else the system's.
    pub language: Locale,
    /// The user's preferred languages, most preferred first.
    pub languages: Languages,
}

/// A run of one script in a block, as [`BlockFonts::font`] is asked for it.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct TextRun {
    /// What [`BlockFonts::language`] said of its block.
    pub language: Locale,
    /// Its characters.
    pub script: TextScript,
    /// Its font size.
    pub size: Points,
    /// It is italic.
    pub italic: bool,
}

impl TextRun {
    /// An upright run: what a test of a [`BlockFonts`] asks it about.
    pub fn new(language: Locale, script: TextScript, size: Points) -> Self {
        TextRun {
            language,
            script,
            size,
            italic: false,
        }
    }
}

/// What [`BlockFonts`] decides of a run.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RunFont {
    /// The font family (`None`: the system's font).
    pub family: Option<FontFamily>,
    /// The font weight, 1 to 1000.
    pub weight: u16,
    /// How far above the baseline its glyphs are drawn, in ems of its size
    /// (negative: below it). Drawing only
    /// ([`ResolvedTextStyle::glyph_raise`]).
    pub raise: f32,
}

/// What a [`BlockFonts`] may ask of the engine that draws its text.
#[derive(Clone, Copy)]
pub struct FontProbe<'a> {
    draw: &'a dyn Fn(&AttributedText) -> Option<TextCoverage>,
    faces: &'a dyn Fn(&AttributedText) -> Vec<TextFace>,
}

impl<'a> FontProbe<'a> {
    /// A probe that answers with `draw` and `faces`: the core's with its
    /// engine's, a test's with its own.
    pub fn new(
        draw: &'a dyn Fn(&AttributedText) -> Option<TextCoverage>,
        faces: &'a dyn Fn(&AttributedText) -> Vec<TextFace>,
    ) -> Self {
        FontProbe { draw, faces }
    }

    /// `text`, a line in one style, as its glyphs cover pixels
    /// ([`TextEngine::rasterize`](super::TextEngine::rasterize)); `None`
    /// when the engine cannot.
    pub fn draw(&self, text: &AttributedText) -> Option<TextCoverage> {
        (self.draw)(text)
    }

    /// The fonts the characters of `text`, a line, are drawn in
    /// ([`TextEngine::faces`](super::TextEngine::faces)); empty when the
    /// engine cannot tell.
    pub fn faces(&self, text: &AttributedText) -> Vec<TextFace> {
        (self.faces)(text)
    }
}

/// An app's fonts for the text of its blocks, one for each engine.
///
/// It is asked while a block's text is gathered, before it is laid out:
/// again when the text, its style, the languages or the fonts change, and
/// not otherwise. What it works out with the [`FontProbe`] is its own to
/// keep, under the [`FontFace`] it is true of.
pub trait BlockFonts: 'static {
    /// The language `block` is set in: its characters take that language's
    /// forms and fallback fonts. The block's own, unless it says otherwise.
    fn language(&mut self, block: &TextBlock<'_>) -> Locale {
        block.language
    }

    /// The font of `run`, which has `font` from its style and the theme.
    fn font(&mut self, run: &TextRun, font: RunFont, probe: FontProbe<'_>) -> RunFont;

    /// How far above the baseline `text` of a Chinese, Japanese or Korean
    /// `run` is drawn, in ems ([`RunFont::raise`]). The engine draws it in
    /// `face`, given the `font` that [`font`](Self::font) answered with:
    /// characters a font lacks come from another one, asked about on its
    /// own. `None`: the engine cannot tell, and `text` is all of the run.
    fn raise(
        &mut self,
        run: &TextRun,
        font: RunFont,
        face: Option<FontFace>,
        text: &str,
        probe: FontProbe<'_>,
    ) -> f32 {
        let _ = (run, face, text, probe);
        font.raise
    }

    /// The same request may be drawn in another font now, as one was
    /// registered or the interface zoom changed: every block is asked for
    /// again. What is known of a [`FontFace`] stays true.
    fn fonts_changed(&mut self) {}
}

/// Makes an engine's [`BlockFonts`].
pub type BlockFontsSource = fn() -> Box<dyn BlockFonts>;

/// An app's [`BlockFonts`] and the fonts the engine draws characters in, as
/// far as it was asked.
pub(crate) struct EngineFonts {
    fonts: RefCell<Box<dyn BlockFonts>>,
    faces: RefCell<HashMap<FaceRequest, HashMap<char, Option<FontFace>>>>,
}

/// All that decides which font a character is drawn in.
type FaceRequest = (Option<FontFamily>, u16, u32, bool, Locale);

/// How many requests are remembered: apps use a few dozen, and one that
/// animates a font size makes a new one each frame.
const MAX_REQUESTS: usize = 256;

impl EngineFonts {
    pub(crate) fn new(fonts: Box<dyn BlockFonts>) -> Self {
        EngineFonts {
            fonts: RefCell::new(fonts),
            faces: RefCell::default(),
        }
    }

    pub(crate) fn language(&self, block: &TextBlock<'_>) -> Locale {
        match self.fonts.try_borrow_mut() {
            Ok(mut fonts) => fonts.language(block),
            Err(_) => block.language,
        }
    }

    pub(crate) fn changed(&self) {
        self.faces.borrow_mut().clear();
        if let Ok(mut fonts) = self.fonts.try_borrow_mut() {
            fonts.fonts_changed();
        }
    }

    /// `s` in `style`, cut where the font its characters are drawn in
    /// changes. A cluster goes with its first character, and spaces, which
    /// show nothing, with what is before them.
    fn cut(
        &self,
        app: &AppFonts<'_>,
        s: &str,
        style: &ResolvedTextStyle,
        mut each: impl FnMut(&str, Option<FontFace>),
    ) {
        let request = (
            style.font_family,
            style.font_weight,
            style.font_size.0.to_bits(),
            style.italic,
            app.language,
        );
        let mut requests = self.faces.borrow_mut();
        if requests.len() >= MAX_REQUESTS && !requests.contains_key(&request) {
            requests.clear();
        }
        let known = requests.entry(request).or_default();
        let clusters = || {
            let mut at = 0;
            std::iter::from_fn(move || {
                let first = s.get(at..)?.chars().next()?;
                let start = at;
                at = crate::text_edit::next_cluster(s, at);
                Some((start, first))
            })
        };
        let mut unknown = String::new();
        for (_, c) in clusters() {
            if !c.is_whitespace() && !known.contains_key(&c) {
                known.insert(c, None);
                unknown.push(c);
            }
        }
        if !unknown.is_empty() {
            let faces = app.probe.faces(&line(&unknown, style, app.language));
            let mut faces = faces.into_iter().peekable();
            let mut at = 0;
            for c in unknown.chars() {
                while faces.next_if(|face| face.end <= at).is_some() {}
                if let Some(face) = faces.peek().filter(|face| face.start <= at) {
                    known.insert(c, Some(face.face));
                }
                at += c.len_utf16() as u32;
            }
        }
        let mut run: Option<(usize, Option<FontFace>)> = None;
        for (at, c) in clusters() {
            if c.is_whitespace() && run.is_some() {
                continue;
            }
            let face = known.get(&c).copied().flatten();
            match run {
                Some((start, before)) if before != face => {
                    each(&s[start..at], before);
                    run = Some((at, face));
                }
                Some(_) => {}
                None => run = Some((at, face)),
            }
        }
        if let Some((start, face)) = run {
            each(&s[start..], face);
        }
    }
}

/// `text` as a line on its own, in the font `style` asks for.
fn line(text: &str, style: &ResolvedTextStyle, language: Locale) -> AttributedText {
    let mut line = AttributedText {
        no_wrap: true,
        max_lines: 1,
        locale: Some(language),
        ..AttributedText::default()
    };
    line.push(
        text,
        ResolvedTextStyle {
            font_family: style.font_family,
            font_weight: style.font_weight,
            font_size: style.font_size,
            italic: style.italic,
            transform: TextTransform::None,
            ..ResolvedTextStyle::default()
        },
    );
    line
}

/// The fonts of the runs of a block by script: the theme's tokens
/// ([`CjkFont`]), then the app's [`BlockFonts`].
#[derive(Clone, Copy, Default)]
pub(crate) struct ScriptFonts<'a> {
    pub(crate) theme: Option<&'a CjkFont>,
    pub(crate) app: Option<AppFonts<'a>>,
}

/// An app's [`BlockFonts`] for one block.
#[derive(Clone, Copy)]
pub(crate) struct AppFonts<'a> {
    pub(crate) fonts: &'a EngineFonts,
    pub(crate) language: Locale,
    pub(crate) probe: FontProbe<'a>,
}

impl AppFonts<'_> {
    fn run(&self, script: TextScript, style: &ResolvedTextStyle) -> TextRun {
        TextRun {
            italic: style.italic,
            ..TextRun::new(self.language, script, style.font_size)
        }
    }
}

/// `raise` ems of `size`, held to an em.
fn raise_of(raise: f32, size: Points) -> Points {
    if raise.is_finite() {
        size * raise.clamp(-1.0, 1.0)
    } else {
        Points::ZERO
    }
}

impl ScriptFonts<'_> {
    /// Whether every character is set as the text around it.
    pub(super) fn is_none(&self) -> bool {
        self.theme.is_none() && self.app.is_none()
    }

    /// `style` for the characters of `script` in a run of it.
    pub(crate) fn style(&self, script: TextScript, style: ResolvedTextStyle) -> ResolvedTextStyle {
        let style = match (self.theme, script) {
            (Some(theme), TextScript::ChineseJapanese) => theme.style(style),
            (Some(theme), TextScript::Hangul) => theme.hangul_style(style).unwrap_or(style),
            _ => style,
        };
        // Borrowed only while it draws text of its own, which asks nothing.
        let Some((app, mut fonts)) = self
            .app
            .and_then(|app| Some((app, app.fonts.fonts.try_borrow_mut().ok()?)))
        else {
            return style;
        };
        let asked = RunFont {
            family: style.font_family,
            weight: style.font_weight,
            raise: 0.0,
        };
        let font = fonts.font(&app.run(script, &style), asked, app.probe);
        ResolvedTextStyle {
            font_family: font.family,
            font_weight: font.weight.clamp(1, 1000),
            glyph_raise: raise_of(font.raise, style.font_size),
            ..style
        }
    }

    /// `s`, characters of `script` in the `style` that [`Self::style`] gave
    /// them, in runs as high as the app has the font each is drawn in.
    pub(super) fn raised(
        &self,
        script: TextScript,
        s: &str,
        style: ResolvedTextStyle,
        mut push: impl FnMut(&str, ResolvedTextStyle),
    ) {
        let Some((app, mut fonts)) = self
            .app
            .filter(|_| !s.is_empty())
            .and_then(|app| Some((app, app.fonts.fonts.try_borrow_mut().ok()?)))
        else {
            push(s, style);
            return;
        };
        let run = app.run(script, &style);
        let font = RunFont {
            family: style.font_family,
            weight: style.font_weight,
            raise: if style.font_size > Points::ZERO {
                style.glyph_raise.0 / style.font_size.0
            } else {
                0.0
            },
        };
        app.fonts.cut(&app, s, &style, |s, face| {
            let raise = fonts.raise(&run, font, face, s, app.probe);
            push(
                s,
                ResolvedTextStyle {
                    glyph_raise: raise_of(raise, style.font_size),
                    ..style
                },
            );
        });
    }
}
