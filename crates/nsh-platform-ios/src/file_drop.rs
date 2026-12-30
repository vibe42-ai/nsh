//! File drops (`onFileDragEnter`, `onFileDragLeave`, `onFileDrop`) and text
//! drops (`onTextDrop`) on iOS: a `UIDropInteraction` on each view that
//! listens to either, whose delegate is the surface's
//! [`crate::target::EventTarget`].
//!
//! UIKit routes a drag to the deepest view under it with a drop interaction
//! that can handle the session, so the closest listener takes the files, as
//! the desktop backends' hit testing gives them. A text input keeps the text
//! drags that come to it; a drag of files is no text, and goes to the
//! listener around the input.
//!
//! A drag of another app's items carries no file URLs: an item offers its
//! data in types (a photo as `public.jpeg`, a document as `com.adobe.pdf`),
//! read only when it is dropped. So `onFileDragEnter` reports the files' MIME
//! types and no URLs here, and the drop copies each item's file into the app's
//! temporary directory (the provider deletes its own copy when the read
//! returns), then reports those copies' `file:` URLs and the web links, in the
//! drag's order. An item is a file, a link or text ([`file_type_of`],
//! [`is_link`]).

use std::{
    ffi::CStr,
    sync::{Arc, Mutex},
};

use block2::RcBlock;
use objc2::{
    msg_send,
    rc::{Allocated, Retained},
    runtime::{AnyClass, AnyObject},
};
use objc2_foundation::{NSArray, NSData, NSError, NSString, NSURL};

/// `UIDropOperationCopy`.
const COPY: isize = 2;
/// `UIDropOperationForbidden`.
const FORBIDDEN: isize = 1;

fn class(name: &CStr) -> Option<&'static AnyClass> {
    AnyClass::get(name)
}

/// A drop interaction whose delegate is `delegate` (the surface's event
/// target), for a view that listens to `onFileDrop`.
pub(crate) fn interaction(delegate: &AnyObject) -> Option<Retained<AnyObject>> {
    let class = class(c"UIDropInteraction")?;
    // SAFETY: UIDropInteraction's documented initializer (iOS 11); it holds
    // its delegate weakly, and the event target outlives the surface's views.
    unsafe {
        let alloc: Allocated<AnyObject> = msg_send![class, alloc];
        msg_send![alloc, initWithDelegate: delegate]
    }
}

/// The type identifier of the file `provider` offers, if it is one
/// ([`file_type_of`]).
fn file_type(provider: &AnyObject) -> Option<Retained<NSString>> {
    file_type_of(&types(provider), suggested_name(provider).is_some())
}

/// The types `provider` offers, in its order.
fn types(provider: &AnyObject) -> Retained<NSArray<NSString>> {
    // SAFETY: NSItemProvider's documented API (iOS 11).
    unsafe { msg_send![provider, registeredTypeIdentifiers] }
}

/// The name `provider` suggests for its file, if it suggests one.
fn suggested_name(provider: &AnyObject) -> Option<String> {
    // SAFETY: NSItemProvider's `suggestedName` (iOS 11).
    let name: Option<Retained<NSString>> = unsafe { msg_send![provider, suggestedName] };
    name.map(|name| name.to_string())
        .filter(|name| !name.trim().is_empty())
}

/// The type of the file an item of a drag or a pasteboard is, if it is one,
/// from the types it offers (`types`, in its order) and whether it has a
/// file's name (`named`). An image is a file, whatever else comes with it. A
/// named item is a file even when its type is text (a `.csv` or `.txt` of
/// the Files app offers `public.comma-separated-values-text` or
/// `public.plain-text`) and gives its first type that is data but no link;
/// a link's name is its page's title, not a file's. An unnamed item that
/// offers text is that text, even with data beside it (a page's selection
/// also offers `com.apple.webarchive`); any other gives its first file type
/// ([`is_file_type`]).
pub(crate) fn file_type_of(types: &NSArray<NSString>, named: bool) -> Option<Retained<NSString>> {
    let any = |to: &str| types.iter().any(|kind| conforms(&kind, to));
    if !any("public.image") {
        if named && !offers_link(types) {
            return types
                .iter()
                .find(|kind| conforms(kind, "public.data") && !conforms(kind, "public.url"));
        }
        if any("public.text") {
            return None;
        }
    }
    types.iter().find(|kind| is_file_type(kind))
}

/// Whether an item offers the address of a link among its `types` (a file's
/// own URL is none).
fn offers_link(types: &NSArray<NSString>) -> bool {
    types
        .iter()
        .any(|kind| conforms(&kind, "public.url") && !conforms(&kind, "public.file-url"))
}

/// Whether `provider` offers a link and no file.
fn is_link(provider: &AnyObject) -> bool {
    offers_link(&types(provider)) && file_type(provider).is_none()
}

/// The uniform type `identifier` names (a `UTType`), when the framework
/// loads and knows it.
fn uniform_type(identifier: &str) -> Option<Retained<AnyObject>> {
    let type_class = crate::picker::uniform_types()
        .then(|| class(c"UTType"))
        .flatten()?;
    let identifier = NSString::from_str(identifier);
    // SAFETY: UTType's documented API (iOS 14).
    unsafe { msg_send![type_class, typeWithIdentifier: &*identifier] }
}

/// Whether the type `identifier` conforms to the type `to` (false when
/// either is unknown).
pub(crate) fn conforms(identifier: &NSString, to: &str) -> bool {
    let (Some(kind), Some(to)) = (uniform_type(&identifier.to_string()), uniform_type(to)) else {
        return false;
    };
    // SAFETY: UTType's documented API (iOS 14).
    unsafe { msg_send![&kind, conformsToType: &*to] }
}

/// Whether the type `identifier` is a file's: data, but not text or a link.
pub(crate) fn is_file_type(identifier: &NSString) -> bool {
    conforms(identifier, "public.data")
        && !conforms(identifier, "public.text")
        && !conforms(identifier, "public.url")
}

/// The MIME type of a file of type `identifier` (`application/octet-stream`
/// when the type has none) and the file name extension the type prefers.
pub(crate) fn mime_and_extension(identifier: &NSString) -> (String, Option<String>) {
    let kind = uniform_type(&identifier.to_string());
    // SAFETY: UTType's documented getters (iOS 14).
    let (mime, extension) = kind.map_or((None, None), |kind| unsafe {
        let mime: Option<Retained<NSString>> = msg_send![&kind, preferredMIMEType];
        let extension: Option<Retained<NSString>> = msg_send![&kind, preferredFilenameExtension];
        (
            mime.map(|m| m.to_string()),
            extension.map(|e| e.to_string()),
        )
    });
    (
        mime.unwrap_or_else(|| "application/octet-stream".into()),
        extension,
    )
}

/// The type identifier a file named `name` of MIME type `mime` has: the
/// type of its extension, else of its MIME type, else `public.data`.
#[cfg(feature = "dev")]
pub(crate) fn type_of_file(name: &str, mime: &str) -> String {
    let found = crate::picker::uniform_types()
        .then(|| class(c"UTType"))
        .flatten()
        .and_then(|type_class| {
            let extension = std::path::Path::new(name)
                .extension()
                .map(|e| NSString::from_str(&e.to_string_lossy()));
            let mime = NSString::from_str(mime);
            // SAFETY: UTType's documented API (iOS 14).
            unsafe {
                let by_extension: Option<Retained<AnyObject>> = match &extension {
                    Some(extension) => {
                        msg_send![type_class, typeWithFilenameExtension: &**extension]
                    }
                    None => None,
                };
                let found = match by_extension {
                    Some(found) => Some(found),
                    None => msg_send![type_class, typeWithMIMEType: &*mime],
                };
                // A dynamic type (`dyn.…`) is no type another app reads.
                found
                    .map(|found| -> Retained<NSString> { msg_send![&found, identifier] })
                    .map(|identifier| identifier.to_string())
                    .filter(|identifier| !identifier.starts_with("dyn."))
            }
        });
    found.unwrap_or_else(|| "public.data".into())
}

/// The name of a pasted file: the one its item suggests (no folder in it),
/// else `file`, given the extension of its type when it has none.
pub(crate) fn pasted_name(suggested: Option<&str>, extension: Option<&str>) -> String {
    let suggested = suggested.unwrap_or_default().trim().replace('/', "_");
    let name = if suggested.is_empty() {
        "file".to_owned()
    } else {
        suggested
    };
    match extension {
        Some(extension) if std::path::Path::new(&name).extension().is_none() => {
            format!("{name}.{extension}")
        }
        _ => name,
    }
}

/// The item providers of `session`'s items (a `UIDropSession`).
fn providers(session: &AnyObject) -> Vec<Retained<AnyObject>> {
    // SAFETY: UIDragDropSession's `items`, UIDragItem's `itemProvider`.
    unsafe {
        let items: Retained<NSArray<AnyObject>> = msg_send![session, items];
        items
            .iter()
            .map(|item| msg_send![&item, itemProvider])
            .collect()
    }
}

/// The MIME type of each file `session` offers, in the drag's order.
pub(crate) fn mime_types(session: &AnyObject) -> Vec<String> {
    providers(session)
        .iter()
        .filter_map(|p| file_type(p))
        .map(|kind| mime_and_extension(&kind).0)
        .collect()
}

/// Whether `provider` offers plain text (HTML or a link alone is none).
fn has_text(provider: &AnyObject) -> bool {
    let text = NSString::from_str("public.plain-text");
    // SAFETY: NSItemProvider's documented API (iOS 11).
    unsafe { msg_send![provider, hasItemConformingToTypeIdentifier: &*text] }
}

/// What a drag gives a view: its files and links when it offers some and the
/// view listens to `onFileDrop`, or its text when it offers no file and the
/// view listens to `onTextDrop`. A link that also offers its address as text
/// is that text to a view that takes no links (`RichEditor` inserts it).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Offer {
    Files,
    Text,
}

/// What `session` gives a view that listens to `events`, if anything.
pub(crate) fn offer(session: &AnyObject, events: nsh_core::EventMask) -> Option<Offer> {
    use nsh_core::EventKind;
    let providers = providers(session);
    let files = providers.iter().any(|p| file_type(p).is_some());
    if events.contains(EventKind::FileDrop) && (files || providers.iter().any(|p| is_link(p))) {
        Some(Offer::Files)
    } else if !files
        && events.contains(EventKind::TextDrop)
        && providers.iter().any(|p| has_text(p))
    {
        Some(Offer::Text)
    } else {
        None
    }
}

/// The proposal for a drag over a listener: copy what it offers it.
pub(crate) fn proposal(offered: bool) -> Option<Retained<AnyObject>> {
    let operation = if offered { COPY } else { FORBIDDEN };
    let class = class(c"UIDropProposal")?;
    // SAFETY: UIDropProposal's documented initializer (iOS 11).
    unsafe {
        let alloc: Allocated<AnyObject> = msg_send![class, alloc];
        msg_send![alloc, initWithDropOperation: operation]
    }
}

/// Where `session` is, in the window's coordinates, or `None` once
/// `interaction`'s view is gone. A drop session takes no nil view
/// (`locationInView:` raises), so the point is read in the view's
/// coordinates and converted.
pub(crate) fn location(
    interaction: &AnyObject,
    session: &AnyObject,
) -> Option<objc2_core_foundation::CGPoint> {
    // SAFETY: UIInteraction's `view` (weak), UIDragDropSession's
    // `locationInView:` with that view.
    unsafe {
        let view: Option<Retained<objc2_ui_kit::UIView>> = msg_send![interaction, view];
        let view = view?;
        let local: objc2_core_foundation::CGPoint = msg_send![session, locationInView: &*view];
        Some(view.convertPoint_toView(local, crate::touch::window_of(&view).as_deref()))
    }
}

/// The directory the copies of one drop or paste go to: a new one in the
/// app's temporary directory, so files of the same name do not collide.
pub(crate) fn drop_directory() -> Option<std::path::PathBuf> {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join("nsh-drops").join(format!(
        "{}-{n}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis())
    ));
    std::fs::create_dir_all(&dir).ok().map(|()| dir)
}

/// The file name of an item's copy: the provider's suggested name with the
/// extension of the file it wrote, or that file's own name.
fn file_name(suggested: &str, written: &std::path::Path) -> String {
    let own = written
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let suggested = suggested.trim().replace('/', "_");
    if suggested.is_empty() {
        return own;
    }
    match written.extension().map(|e| e.to_string_lossy()) {
        Some(ext) if !suggested.ends_with(&format!(".{ext}")) => format!("{suggested}.{ext}"),
        _ => suggested,
    }
}

/// What an item of a drop is read as.
enum Source {
    /// A file, of this type.
    File(Retained<NSString>),
    Link,
}

/// What an item of a drop was read as.
enum Read {
    /// The `file:` URL of the app's copy.
    File(String),
    /// A web link ([`nsh_core::platform::web_link`]).
    Link(String),
}

/// Takes the URLs of a drop's files and its links.
type Dropped = Box<dyn FnOnce(Vec<String>, Vec<String>) + Send>;

/// The files and links of a drop read so far, by item.
struct Reading {
    items: Vec<Option<Read>>,
    left: usize,
    done: Option<Dropped>,
}

impl Reading {
    /// Item `index` was read as `item`; the last one calls `done` with the
    /// files' and the links' URLs, each in the drag's order.
    fn done_one(reading: &Mutex<Reading>, index: usize, item: Option<Read>) {
        let mut state = reading.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(slot) = state.items.get_mut(index) {
            *slot = item;
        }
        state.left = state.left.saturating_sub(1);
        if state.left == 0
            && let Some(done) = state.done.take()
        {
            let (mut uris, mut links) = (Vec::new(), Vec::new());
            for item in state.items.drain(..).flatten() {
                match item {
                    Read::File(uri) => uris.push(uri),
                    Read::Link(link) => links.push(link),
                }
            }
            drop(state);
            done(uris, links);
        }
    }
}

/// Reads the files `session` offers into the app's temporary directory and
/// the addresses of its links, then calls `done` with the files' `file:` URLs
/// and the `http:` and `https:` links, each in the drag's order (on a queue
/// of the providers'; empty when none could be read).
pub(crate) fn read(
    session: &AnyObject,
    done: impl FnOnce(Vec<String>, Vec<String>) + Send + 'static,
) {
    let mut sources: Vec<_> = providers(session)
        .into_iter()
        .filter_map(|p| {
            let source = file_type(&p)
                .map(Source::File)
                .or_else(|| is_link(&p).then_some(Source::Link))?;
            Some((p, source))
        })
        .collect();
    let is_file = |(_, source): &(_, Source)| matches!(source, Source::File(_));
    let dir = if sources.iter().any(is_file) {
        drop_directory()
    } else {
        None
    };
    if dir.is_none() {
        sources.retain(|source| !is_file(source));
    }
    if sources.is_empty() {
        done(Vec::new(), Vec::new());
        return;
    }
    let reading = Arc::new(Mutex::new(Reading {
        items: sources.iter().map(|_| None).collect(),
        left: sources.len(),
        done: Some(Box::new(done)),
    }));
    for (index, (provider, source)) in sources.into_iter().enumerate() {
        let reading = reading.clone();
        match (source, &dir) {
            (Source::File(kind), Some(dir)) => {
                read_file(&provider, &kind, dir.join(index.to_string()), move |uri| {
                    Reading::done_one(&reading, index, uri.map(Read::File));
                });
            }
            (Source::Link, _) => read_link(&provider, move |link| {
                Reading::done_one(&reading, index, link.map(Read::Link));
            }),
            (Source::File(_), None) => Reading::done_one(&reading, index, None),
        }
    }
}

/// Copies the file of type `kind` that `provider` offers into `dir`, then
/// calls `done` with the copy's `file:` URL, on a queue of the provider's.
fn read_file(
    provider: &AnyObject,
    kind: &NSString,
    dir: std::path::PathBuf,
    done: impl Fn(Option<String>) + Send + 'static,
) {
    let suggested = suggested_name(provider).unwrap_or_default();
    let handler = RcBlock::new(move |url: *mut NSURL, _error: *mut NSError| {
        // SAFETY: the URL of the file the provider wrote, valid until
        // this returns (null on failure).
        let url = unsafe { url.as_ref() };
        let uri = url
            .and_then(|url| url.path())
            .and_then(|path| {
                let written = std::path::PathBuf::from(path.to_string());
                let to = dir.join(file_name(&suggested, &written));
                std::fs::create_dir_all(&dir).ok()?;
                std::fs::copy(&written, &to).ok()?;
                Some(to)
            })
            .and_then(|to| {
                let path = NSString::from_str(&to.to_string_lossy());
                NSURL::fileURLWithPath(&path).absoluteString()
            })
            .map(|uri| uri.to_string());
        if uri.is_none() {
            log::warn!("a dropped file could not be read");
        }
        done(uri);
    });
    // SAFETY: NSItemProvider's documented API (iOS 11); the handler runs
    // once on a queue of the provider's.
    let _: Option<Retained<AnyObject>> = unsafe {
        msg_send![provider, loadFileRepresentationForTypeIdentifier: kind, completionHandler: &*handler]
    };
}

/// Reads the address of the link `provider` offers, then calls `done` with
/// it when it is a web link, on a queue of the provider's.
fn read_link(provider: &AnyObject, done: impl Fn(Option<String>) + Send + 'static) {
    let Some(url_class) = class(c"NSURL") else {
        done(None);
        return;
    };
    let handler = RcBlock::new(move |object: *mut AnyObject, _error: *mut NSError| {
        // SAFETY: the NSURL the provider read, valid for this call (null on
        // failure).
        let link = unsafe { object.as_ref() }
            .and_then(|object| object.downcast_ref::<NSURL>())
            .and_then(|url| url.absoluteString())
            .and_then(|url| nsh_core::platform::web_link(&url.to_string()));
        done(link);
    });
    // SAFETY: NSItemProvider's `loadObjectOfClass:completionHandler:`
    // (iOS 11) with NSURL, an NSItemProviderReading class; the handler runs
    // once on a queue of the provider's.
    let _: Option<Retained<AnyObject>> =
        unsafe { msg_send![provider, loadObjectOfClass: url_class, completionHandler: &*handler] };
}

/// Reads the text `session` offers (each item's plain text, and its HTML
/// when it has some, joined by line breaks), then calls `done` with the
/// text and the HTML, on a queue of the providers'.
pub(crate) fn read_text(session: &AnyObject, done: impl FnOnce(String, String) + Send + 'static) {
    let providers: Vec<_> = providers(session)
        .into_iter()
        .filter(|p| has_text(p))
        .collect();
    let Some(string_class) = class(c"NSString").filter(|_| !providers.is_empty()) else {
        done(String::new(), String::new());
        return;
    };
    let html_type = NSString::from_str("public.html");
    let with_html: Vec<bool> = providers
        .iter()
        // SAFETY: NSItemProvider's documented API (iOS 11).
        .map(|p| unsafe { msg_send![&**p, hasItemConformingToTypeIdentifier: &*html_type] })
        .collect();
    let reads = providers.len() + with_html.iter().filter(|&&h| h).count();
    let reading = Arc::new(Mutex::new(TextReading {
        text: vec![None; providers.len()],
        html: vec![None; providers.len()],
        left: reads,
        done: Some(Box::new(done) as Box<dyn FnOnce(String, String) + Send>),
    }));
    for (index, provider) in providers.iter().enumerate() {
        let r = reading.clone();
        let handler = RcBlock::new(move |object: *mut AnyObject, _error: *mut NSError| {
            // SAFETY: the NSString the provider read, valid for this call
            // (null on failure).
            let text = unsafe { object.as_ref() }
                .and_then(|o| o.downcast_ref::<NSString>())
                .map(|s| s.to_string());
            TextReading::done_one(&r, |state| state.text[index] = text);
        });
        // SAFETY: NSItemProvider's `loadObjectOfClass:completionHandler:`
        // (iOS 11) with NSString, an NSItemProviderReading class; the
        // handler runs once on a queue of the provider's.
        let _: Option<Retained<AnyObject>> = unsafe {
            msg_send![&**provider, loadObjectOfClass: string_class, completionHandler: &*handler]
        };
        if with_html[index] {
            let r = reading.clone();
            let handler = RcBlock::new(move |data: *mut NSData, _error: *mut NSError| {
                // SAFETY: the data the provider read, valid for this call
                // (null on failure).
                let html = unsafe { data.as_ref() }
                    .map(|d| String::from_utf8_lossy(&d.to_vec()).into_owned());
                TextReading::done_one(&r, |state| state.html[index] = html);
            });
            // SAFETY: NSItemProvider's documented API (iOS 11); the handler
            // runs once on a queue of the provider's.
            let _: Option<Retained<AnyObject>> = unsafe {
                msg_send![&**provider, loadDataRepresentationForTypeIdentifier: &*html_type, completionHandler: &*handler]
            };
        }
    }
}

/// The text and HTML of a text drop read so far, by item.
struct TextReading {
    text: Vec<Option<String>>,
    html: Vec<Option<String>>,
    left: usize,
    done: Option<Box<dyn FnOnce(String, String) + Send>>,
}

impl TextReading {
    /// One read finished (`set` keeps what it read); the last one calls
    /// `done` with the items' text and HTML joined by line breaks.
    fn done_one(reading: &Mutex<TextReading>, set: impl FnOnce(&mut TextReading)) {
        let mut state = reading.lock().unwrap_or_else(|e| e.into_inner());
        set(&mut state);
        state.left -= 1;
        if state.left == 0
            && let Some(done) = state.done.take()
        {
            let text: Vec<String> = state.text.drain(..).flatten().collect();
            let html: Vec<String> = state.html.drain(..).flatten().collect();
            drop(state);
            done(text.join("\n"), html.join("\n"));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use objc2_foundation::{NSArray, NSString};

    use super::{file_name, file_type_of};

    #[test]
    fn a_named_item_is_a_file_and_unnamed_text_is_text() {
        let file = |types: &[&str], named: bool| {
            let types: Vec<_> = types.iter().map(|kind| NSString::from_str(kind)).collect();
            file_type_of(&NSArray::from_retained_slice(&types), named).map(|kind| kind.to_string())
        };
        // A document of the Files app, whatever its type.
        for kind in [
            "com.adobe.pdf",
            "public.plain-text",
            "public.comma-separated-values-text",
        ] {
            assert_eq!(
                file(&["public.file-url", kind], true).as_deref(),
                Some(kind)
            );
        }
        // Text selected in a page or a document.
        let selection = [
            "com.apple.webarchive",
            "public.html",
            "public.utf8-plain-text",
        ];
        assert_eq!(file(&selection, false), None);
        // A link, with or without its page's title.
        let link = ["public.url", "public.utf8-plain-text"];
        assert_eq!(file(&link, false), None);
        assert_eq!(file(&link, true), None);
        let offered = |kind: &str| {
            let types = [NSString::from_str(kind)];
            super::offers_link(&NSArray::from_retained_slice(&types))
        };
        assert!(offered("public.url"));
        assert!(!offered("public.file-url") && !offered("public.utf8-plain-text"));
        // An image, beside its address or its text.
        let image = ["public.url", "public.utf8-plain-text", "public.jpeg"];
        assert_eq!(file(&image, false).as_deref(), Some("public.jpeg"));
        assert_eq!(
            file(&["com.adobe.pdf"], false).as_deref(),
            Some("com.adobe.pdf")
        );
    }

    #[test]
    fn copies_keep_the_suggested_name_with_the_written_extension() {
        let written = Path::new("/tmp/x/IMG_0001.jpeg");
        assert_eq!(file_name("Beach", written), "Beach.jpeg");
        assert_eq!(file_name("Beach.jpeg", written), "Beach.jpeg");
        assert_eq!(file_name("", written), "IMG_0001.jpeg");
        assert_eq!(file_name("a/b", written), "a_b.jpeg");
        assert_eq!(file_name("Notes", Path::new("/tmp/x/notes")), "Notes");
    }
}
