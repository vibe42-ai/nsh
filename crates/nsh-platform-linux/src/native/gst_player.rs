//! Plays a video at a speed other than its own ([`RatePlayer`]), which GTK's
//! media streams cannot: a `playbin3` of our own, through [`crate::gst`].
//!
//! The sound goes through `scaletempo`, which keeps its pitch, and the
//! picture to `gtk4paintablesink`, whose paintable a `gtk::Picture` shows as
//! it does a stream. GStreamer changes the speed with a seek, so a new rate
//! and a seek are one operation: play on from there at the rate set, exactly
//! (`ACCURATE`), dropping what is queued (`FLUSH`). While one is under way
//! only the last asked after it is kept.
//!
//! The pipeline opens paused. Once it has data (`ASYNC_DONE`) it seeks to
//! where it is to start, and the host hears [`RateEvent::Shown`] when that is
//! done and the picture is there: until then a video already playing keeps
//! its old picture. Everything runs on the main thread; the bus is watched
//! there.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use gtk4::{self as gtk, gdk, glib, prelude::*};

use super::{RateEvent, RateOptions};
use crate::gst::{self, BusMessage, Object};

/// How far a player is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// It waits for the first data.
    Opening,
    /// It seeks to where it starts.
    Starting,
    /// It plays, or is paused.
    Ready,
    /// It failed, and does nothing any more.
    Failed,
}

/// Hears what a player tells its video.
type Events = Box<dyn Fn(&RatePlayer, RateEvent)>;

/// A `playbin3` that plays one file at a rate. Times are in microseconds, as
/// GTK's streams give them.
pub(super) struct RatePlayer {
    playbin: Object,
    /// What draws the picture: `gtk4paintablesink`, or `fakevideosink`.
    sink: Object,
    /// The picture; `None` for what is known to have none.
    paintable: Option<gdk::Paintable>,
    resized: RefCell<Option<glib::SignalHandlerId>>,
    watch: RefCell<Option<gst::Watch>>,
    events: Events,
    stage: Cell<Stage>,
    shown: Cell<bool>,
    /// The rate asked for, and the one the pipeline was last given.
    rate: Cell<f64>,
    given: Cell<f64>,
    looped: Cell<bool>,
    /// Playing is asked for.
    playing: Cell<bool>,
    ended: Cell<bool>,
    /// A source with no data to wait for, which cannot seek either.
    live: Cell<bool>,
    /// Enough is loaded to play on.
    filled: Cell<bool>,
    /// The time a seek under way goes to, and the one asked after it.
    seeking: Cell<Option<i64>>,
    next: Cell<Option<i64>>,
    /// The last time known.
    time: Cell<i64>,
}

impl RatePlayer {
    /// Opens what `options` say, paused; `events` hears of it on the main
    /// loop. Fails when GStreamer or one of the elements is not installed.
    pub(super) fn open(
        options: RateOptions<'_>,
        events: impl Fn(&RatePlayer, RateEvent) + 'static,
    ) -> Result<Rc<RatePlayer>, String> {
        gst::api()?;
        let playbin = Object::element("playbin3")?;
        let tempo = Object::element("scaletempo")?;
        let (sink, paintable) = if options.video {
            let sink = Object::element("gtk4paintablesink")?;
            let paintable = sink
                .object("paintable")
                .and_then(|p| p.downcast::<gdk::Paintable>().ok())
                .ok_or("the GStreamer element `gtk4paintablesink` has no paintable")?;
            clear_background(&paintable);
            // Ready on this, the main thread: it looks for the display there,
            // and `playbin3` would make it so on one of its own.
            if sink.set_state(gst::STATE_READY).is_err() {
                let _ = sink.set_state(gst::STATE_NULL);
                return Err("the GStreamer element `gtk4paintablesink` did not start".to_owned());
            }
            (sink, Some(paintable))
        } else {
            (Object::element("fakevideosink")?, None)
        };
        let gl = paintable
            .as_ref()
            .filter(|paintable| draws_with_gl(paintable))
            .and_then(|_| Object::element("glsinkbin").ok());
        let video_sink = match gl {
            // Uploads the frames for a sink that takes GL textures.
            Some(bin) => {
                bin.set_object("sink", &sink);
                bin
            }
            None => sink.clone(),
        };
        let player = Rc::new(RatePlayer {
            playbin,
            sink,
            paintable,
            resized: RefCell::default(),
            watch: RefCell::default(),
            events: Box::new(events),
            stage: Cell::new(Stage::Opening),
            shown: Cell::new(false),
            rate: Cell::new(options.rate),
            given: Cell::new(1.0),
            looped: Cell::new(false),
            playing: Cell::new(false),
            ended: Cell::new(options.ended),
            live: Cell::new(false),
            filled: Cell::new(true),
            seeking: Cell::new(None),
            next: Cell::new(None),
            time: Cell::new(options.position.max(0)),
        });
        let playbin = &player.playbin;
        playbin.set_object("video-sink", &video_sink);
        playbin.set_object("audio-filter", &tempo);
        playbin.set("uri", options.uri);
        if let Some(paintable) = &player.paintable {
            let weak = Rc::downgrade(&player);
            let id = paintable.connect_invalidate_size(move |_| {
                if let Some(player) = weak.upgrade() {
                    player.show_when_ready();
                }
            });
            *player.resized.borrow_mut() = Some(id);
        }
        let bus = playbin.bus().ok_or("the pipeline has no bus")?;
        let weak: Weak<RatePlayer> = Rc::downgrade(&player);
        let watch = bus.watch(move |message| {
            if let Some(player) = weak.upgrade() {
                player.message(&message);
            }
        });
        *player.watch.borrow_mut() = Some(watch.ok_or("the pipeline's bus is watched already")?);
        // A failure to open is reported on the bus, with what failed.
        player.live.set(
            playbin
                .change_state(gst::STATE_PAUSED)
                .is_ok_and(|live| live),
        );
        Ok(player)
    }

    /// What shows its picture.
    pub(super) fn paintable(&self) -> Option<&gdk::Paintable> {
        self.paintable.as_ref()
    }

    /// The size of its picture in pixels; zero without one.
    pub(super) fn size(&self) -> (i32, i32) {
        self.paintable
            .as_ref()
            .map_or((0, 0), |p| (p.intrinsic_width(), p.intrinsic_height()))
    }

    /// Whether playing is asked for: also while it waits for data.
    pub(super) fn is_playing(&self) -> bool {
        self.playing.get()
    }

    pub(super) fn is_ended(&self) -> bool {
        self.ended.get()
    }

    /// Whether it waits for data.
    pub(super) fn is_buffering(&self) -> bool {
        !self.filled.get()
    }

    /// Plays or pauses. What ended plays again from the start.
    pub(super) fn set_playing(&self, playing: bool) {
        if self.stage.get() == Stage::Failed {
            return;
        }
        self.playing.set(playing);
        if playing && self.ended.replace(false) {
            self.go(0);
        }
        self.apply();
    }

    pub(super) fn set_audio(&self, muted: bool, volume: f64, looped: bool) {
        self.looped.set(looped);
        self.playbin
            .set("mute", if muted { "true" } else { "false" });
        // GTK's streams give the volume's cube, as loud at each step as it
        // is heard to be: the same here, or a new rate would change it.
        self.playbin.set("volume", &volume.powi(3).to_string());
    }

    /// Plays at `rate` from where it is.
    pub(super) fn set_rate(&self, rate: f64) {
        self.rate.set(rate);
        // Not while it ended: it would no longer have. The next seek has it.
        if self.stage.get() == Stage::Ready && !self.ended.get() && rate != self.given.get() {
            self.go(self.timestamp());
        }
    }

    /// Plays on, or stays paused, at `time`.
    pub(super) fn seek(&self, time: i64) {
        self.ended.set(false);
        self.go(time.max(0));
    }

    /// Where it is.
    pub(super) fn timestamp(&self) -> i64 {
        if let Some(time) = self.next.get().or(self.seeking.get()) {
            return time;
        }
        // Before it is ready the pipeline is not where it is to start.
        if self.stage.get() == Stage::Ready
            && let Some(time) = self.playbin.position()
        {
            self.time.set(time / 1000);
        }
        self.time.get()
    }

    /// How long it is, 0 when that is not known (as GTK's streams say).
    pub(super) fn duration(&self) -> i64 {
        self.playbin.duration().unwrap_or(0) / 1000
    }

    /// Seeks to `time` at the rate asked for, once the player is ready and
    /// the seek under way is done.
    fn go(&self, time: i64) {
        match self.stage.get() {
            Stage::Failed => {}
            Stage::Ready if self.seeking.get().is_none() => {
                self.start_seek(time);
            }
            _ => self.next.set(Some(time)),
        }
    }

    /// Seeks now. Whether the pipeline took it: `ASYNC_DONE` ends it then.
    fn start_seek(&self, time: i64) -> bool {
        let rate = self.rate.get();
        self.given.set(rate);
        let taken = self.playbin.seek(rate, time.saturating_mul(1000));
        if taken {
            self.time.set(time);
            self.seeking.set(Some(time));
        } else {
            log::warn!(target: "js", "a video cannot seek: it keeps its place and its speed");
        }
        taken
    }

    /// Gives the pipeline the state asked for.
    fn apply(&self) {
        if self.stage.get() != Stage::Ready {
            return;
        }
        let state = if self.playing.get() && self.filled.get() {
            gst::STATE_PLAYING
        } else {
            gst::STATE_PAUSED
        };
        // A failure is reported on the bus.
        let _ = self.playbin.set_state(state);
    }

    fn message(&self, message: &BusMessage<'_>) {
        if self.stage.get() == Stage::Failed {
            return;
        }
        match message.kind() {
            gst::MESSAGE_ERROR => {
                self.stage.set(Stage::Failed);
                self.playing.set(false);
                let error = message.error();
                let _ = self.playbin.set_state(gst::STATE_NULL);
                (self.events)(self, RateEvent::Failed(error.message));
            }
            gst::MESSAGE_ASYNC_DONE if message.is_from(&self.playbin) => self.settled(),
            // A live source has nothing to wait for: it is ready once paused.
            gst::MESSAGE_STATE_CHANGED
                if self.live.get()
                    && self.stage.get() == Stage::Opening
                    && message.is_from(&self.playbin)
                    && message.reached() == Some(gst::STATE_PAUSED) =>
            {
                self.ready();
            }
            gst::MESSAGE_BUFFERING if !self.live.get() => {
                let filled = message.buffering() >= 100;
                if self.filled.replace(filled) != filled {
                    self.apply();
                    if self.shown.get() {
                        (self.events)(self, RateEvent::Buffering(!filled));
                    }
                }
            }
            gst::MESSAGE_CLOCK_LOST if self.playing.get() && self.stage.get() == Stage::Ready => {
                // Paused, it takes another clock (an audio device that went).
                let _ = self.playbin.set_state(gst::STATE_PAUSED);
                self.apply();
            }
            // One posted before a seek under way is not the end any more.
            gst::MESSAGE_EOS if self.seeking.get().is_none() => self.end(),
            _ => {}
        }
    }

    /// The pipeline has data where it was last sent.
    fn settled(&self) {
        match self.stage.get() {
            Stage::Opening => {
                self.stage.set(Stage::Starting);
                let start = self.next.take().unwrap_or(self.time.get());
                if (start == 0 && self.rate.get() == 1.0) || !self.start_seek(start) {
                    self.ready();
                }
            }
            Stage::Starting => {
                self.seeking.set(None);
                self.ready();
            }
            Stage::Ready => {
                self.seeking.set(None);
                self.catch_up();
            }
            Stage::Failed => {}
        }
    }

    /// Does the last seek asked for, or gives the pipeline the rate set,
    /// while another seek was under way.
    fn catch_up(&self) {
        if let Some(time) = self.next.take() {
            self.start_seek(time);
        } else if !self.ended.get() && self.rate.get() != self.given.get() {
            self.start_seek(self.timestamp());
        }
    }

    fn ready(&self) {
        self.stage.set(Stage::Ready);
        if self.live.get() {
            self.next.set(None);
        } else {
            self.catch_up();
        }
        self.apply();
        self.show_when_ready();
    }

    /// Reports the player shown, once: ready, with its first frame if it has
    /// a picture.
    fn show_when_ready(&self) {
        if self.stage.get() != Stage::Ready || self.shown.get() {
            return;
        }
        if self.has_picture() && self.size().0 <= 0 {
            return;
        }
        self.show();
    }

    fn show(&self) {
        if !self.shown.replace(true) {
            (self.events)(self, RateEvent::Shown);
        }
    }

    /// Whether the file has a picture: the sink is told its format before the
    /// pipeline has data.
    fn has_picture(&self) -> bool {
        self.paintable.is_some()
            && self
                .sink
                .static_pad("sink")
                .is_some_and(|pad| pad.current_caps().is_some())
    }

    fn end(&self) {
        // It ended before a frame came: there is none to wait for.
        self.show();
        if self.looped.get() && self.start_seek(0) {
            return;
        }
        self.playing.set(false);
        self.ended.set(true);
        self.apply();
        (self.events)(self, RateEvent::Ended);
    }
}

impl Drop for RatePlayer {
    fn drop(&mut self) {
        self.watch.take();
        if let (Some(paintable), Some(id)) = (&self.paintable, self.resized.take()) {
            paintable.disconnect(id);
        }
        let _ = self.playbin.set_state(gst::STATE_NULL);
        // `playbin3` leaves alone a sink nothing came to.
        let _ = self.sink.set_state(gst::STATE_NULL);
    }
}

/// Whether `gtk4paintablesink` draws GL textures here, which it knows once
/// its paintable is made.
fn draws_with_gl(paintable: &gdk::Paintable) -> bool {
    paintable.has_property("gl-context")
        && paintable
            .property_value("gl-context")
            .get::<Option<glib::Object>>()
            .is_ok_and(|context| context.is_some())
}

/// Leaves the view's own background around the picture and before it: the
/// paintable's is black.
fn clear_background(paintable: &gdk::Paintable) {
    let color = paintable
        .find_property("background-color")
        .is_some_and(|p| p.value_type() == u32::static_type());
    if color {
        paintable.set_property("background-color", 0_u32);
    }
}

/// The frame `paintable` shows, kept as it is; `None` when it shows none.
/// The sink's paintable has no `current_image` of its own.
pub(super) fn still(paintable: &gdk::Paintable) -> Option<gdk::Paintable> {
    let (width, height) = (paintable.intrinsic_width(), paintable.intrinsic_height());
    if width <= 0 || height <= 0 {
        return None;
    }
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, f64::from(width), f64::from(height));
    snapshot.to_paintable(Some(&gtk::graphene::Size::new(width as f32, height as f32)))
}
