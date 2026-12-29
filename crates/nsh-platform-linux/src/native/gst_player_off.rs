//! Videos at another speed in a runtime built without the feature `sound`
//! (no GStreamer of our own): none opens, so a video keeps its own speed.
//! The same items as `gst_player.rs`.

use std::rc::Rc;

use gtk4::gdk;

use super::{RateEvent, RateOptions};

/// A player at another speed; none exists without the feature.
pub(super) enum RatePlayer {}

impl RatePlayer {
    /// Fails, naming the feature.
    pub(super) fn open(
        _options: RateOptions<'_>,
        _events: impl Fn(&RatePlayer, RateEvent) + 'static,
    ) -> Result<Rc<RatePlayer>, String> {
        Err("built without the feature `sound`".into())
    }

    pub(super) fn paintable(&self) -> Option<&gdk::Paintable> {
        match *self {}
    }

    pub(super) fn size(&self) -> (i32, i32) {
        match *self {}
    }

    pub(super) fn is_playing(&self) -> bool {
        match *self {}
    }

    pub(super) fn is_ended(&self) -> bool {
        match *self {}
    }

    pub(super) fn is_buffering(&self) -> bool {
        match *self {}
    }

    pub(super) fn set_playing(&self, _playing: bool) {
        match *self {}
    }

    pub(super) fn set_audio(&self, _muted: bool, _volume: f64, _looped: bool) {
        match *self {}
    }

    pub(super) fn set_rate(&self, _rate: f64) {
        match *self {}
    }

    pub(super) fn seek(&self, _time: i64) {
        match *self {}
    }

    pub(super) fn timestamp(&self) -> i64 {
        match *self {}
    }

    pub(super) fn duration(&self) -> i64 {
        match *self {}
    }
}

/// The frame `paintable` shows; no player's paintable reaches it.
pub(super) fn still(_paintable: &gdk::Paintable) -> Option<gdk::Paintable> {
    None
}
