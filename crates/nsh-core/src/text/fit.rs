//! Small glyphs fitted to the pixel grid by a rule of the app's.
//!
//! An engine that draws glyphs as the share of each pixel their outlines
//! cover keeps their shapes at every size, and small ones soft: the tops of
//! `x` and `o` rarely end where a row of pixels does. How they should be
//! fitted is a matter of taste (Core Text has a rule of its own, a font's
//! hinting another), so a UI set brings it: a [`GlyphFitter`]
//! ([`Registry::fit_glyphs_with`](crate::element::Registry::fit_glyphs_with)),
//! asked once for each face and size. It moves heights alone: advances, and
//! with them line breaks, stay what they were.

use crate::geometry::ScaledPixels;

/// How high the glyphs of a face reach, for a [`GlyphFitter`] to look at.
pub struct FaceHeights<'a> {
    extent: &'a dyn Fn(char) -> Option<(f32, f32)>,
}

impl<'a> FaceHeights<'a> {
    /// The heights `extent` tells: the bottom and top of a character's
    /// outline above the baseline, in ems; `None` for one the face lacks or
    /// that has no outline.
    pub fn new(extent: &'a dyn Fn(char) -> Option<(f32, f32)>) -> Self {
        FaceHeights { extent }
    }

    /// The bottom and top of `c`'s outline above the baseline, in ems;
    /// `None` when the face has no such character, or nothing to draw for it.
    pub fn of(&self, c: char) -> Option<(f32, f32)> {
        (self.extent)(c)
    }
}

/// Where the heights of a face's glyphs go at one size: heights between two
/// stops are spread between where those go, heights beyond the outermost ones
/// move with them.
#[derive(Clone, Debug, PartialEq)]
pub struct GlyphFit {
    /// From and to, above the baseline; both ascend.
    stops: Vec<(ScaledPixels, ScaledPixels)>,
}

impl GlyphFit {
    /// A fit through `stops`, each a height above the baseline and where it
    /// goes. `None` unless there is one, all are finite, and both sides
    /// ascend.
    pub fn new(stops: Vec<(ScaledPixels, ScaledPixels)>) -> Option<Self> {
        let finite = stops
            .iter()
            .all(|(a, b)| a.0.is_finite() && b.0.is_finite());
        let ascends = stops
            .iter()
            .zip(stops.iter().skip(1))
            .all(|(a, b)| a.0.0 <= b.0.0 && a.1.0 <= b.1.0);
        (!stops.is_empty() && finite && ascends).then_some(GlyphFit { stops })
    }

    /// Where the height `y` goes.
    pub fn apply(&self, y: ScaledPixels) -> ScaledPixels {
        let y = y.0;
        let i = self.stops.partition_point(|s| s.0.0 < y);
        let stop = |i: usize| self.stops.get(i).map(|s| (s.0.0, s.1.0));
        let (Some(above), Some(below)) = (stop(i), i.checked_sub(1).and_then(stop)) else {
            let edge = stop(i).or_else(|| stop(i.checked_sub(1)?));
            return ScaledPixels(edge.map_or(y, |s| y + s.1 - s.0));
        };
        let span = above.0 - below.0;
        ScaledPixels(if span <= f32::EPSILON {
            above.1
        } else {
            below.1 + (y - below.0) * (above.1 - below.1) / span
        })
    }
}

/// Fits a face's glyphs, drawn at a size (that of an em), to the pixel grid;
/// `None` leaves them as they are.
pub type GlyphFitter = fn(&FaceHeights<'_>, ScaledPixels) -> Option<GlyphFit>;

#[cfg(test)]
mod tests {
    use super::*;

    fn fit(stops: &[(f32, f32)]) -> Option<GlyphFit> {
        let px = |&(a, b): &(f32, f32)| (ScaledPixels(a), ScaledPixels(b));
        GlyphFit::new(stops.iter().map(px).collect())
    }

    #[test]
    fn heights_go_where_the_stops_say() {
        let three = fit(&[(0.0, 0.0), (6.5, 7.0), (9.0, 9.0)]).unwrap();
        for (from, to) in [
            (-2.0, -2.0),
            (0.0, 0.0),
            (3.25, 3.5),
            (6.5, 7.0),
            (7.75, 8.0),
            (9.0, 9.0),
            (11.0, 11.0),
        ] {
            assert!(
                (three.apply(ScaledPixels(from)).0 - to).abs() < 1e-5,
                "{from}"
            );
        }
        // Beyond the last stop a height moves as far as it.
        let raised = fit(&[(0.0, 0.0), (6.5, 7.0)]).unwrap();
        assert_eq!(raised.apply(ScaledPixels(8.0)), ScaledPixels(8.5));
    }

    #[test]
    fn stops_that_make_no_fit_are_refused() {
        assert_eq!(fit(&[]), None);
        assert_eq!(fit(&[(0.0, f32::NAN)]), None);
        assert_eq!(fit(&[(2.0, 2.0), (1.0, 3.0)]), None);
        assert_eq!(fit(&[(1.0, 2.0), (2.0, 1.0)]), None);
    }
}
