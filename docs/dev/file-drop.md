# Native file drop

## Scope

Desktop views accept local files and directories dragged from another app, as
well as web links (`http:` / `https:`) dragged from a browser on AppKit, GTK
and Win32. AppKit, GTK, Win32 and the GPUI backend use the same events and
payload (the GPUI backend delivers local files only for now); Rust applications
need no JavaScript runtime. Ordinary pointer drags and title-bar dragging
retain their existing behavior. The application decides how to consume dropped
files and links.

iOS (`UIDropInteraction`) and Android (`View.DRAG_FLAG_GLOBAL` drags from
another app in split screen or a freeform window) deliver the same events. Their
drags carry no local paths and no addresses until the drop, so
`on_file_drag_enter` reports no URLs and no links there (UIKit does tell the
files' types, in `mime_types`), and the drop copies each file into the app's
temporary directory and reports those copies' `file:` URLs, with the web links
in `links`.

A drag of text is an event of its own, `onTextDrop` (`EventKind::TextDrop`), on
all of these but the GPUI backend ("Text drops" below).

The web backend hands over contents instead of paths, and also delivers web
links from `text/uri-list` when a drop carries no `Files`. A browser gives a
page only each item's kind and MIME type while a drag hovers (names, contents
and link URLs arrive at the drop, never as local paths), so its events carry
`EventPayload::FileContents`: file item types on entry (with `links` empty),
the read files in `files` or classified web links in `links` at the drop, and
`uris` empty.

## Contract

- `Interactive::on_file_drag_enter(listener)` receives
  `FileDragEvent { uris, mime_types, links, file_count }` for the active drop destination
  (unit listeners still work); `on_file_drag_leave(listener)` receives a unit
  event.
- `Interactive::on_file_drop(listener)` receives
  `FileDropEvent { uris, mime_types, page_position, files, links }`.
  `page_position` is where the files were let go, in the coordinates of a mouse
  event's `page_position` (the root view of the window, in points): a drop
  carries it as `EventPayload::FileDropAt` (or `FileContents` with a point);
  entry carries none. AppKit converts `draggingLocation` (window base
  coordinates) to the flipped event root as its mouse events do; Win32
  converts `IDropTarget::Drop`'s screen pixels with `ScreenToClient` and
  divides by the surface's scale; GTK, UIKit, Android and the browser use the
  drop point their pointer input uses. The GPUI backend sends no point yet.
- `mime_types` is derived from each URL's file name in `nsh-core`
  (`platform::file_mime_type`), when a payload is decoded for Rust or JS: the
  platforms send only URLs, no file is read, and every backend reports the
  same type for a name (`""` when the name says none, as `File.type`). On
  `EventPayload::FileContents`, `FileContents::mime_types` describes `files`
  only, and `nsh-core` prepends the name-derived types of `FileContents::uris`
  when decoding. `uris` stays `file:`-only, preserving spaces and escaped
  filenames. Native code converts the platform's local file list; the app can
  use its existing URL parser to obtain paths. AppKit resolves Finder's file
  reference URLs (`file:///.file/id=…`) to the path's URL
  (`file_drop::local_file_uri`), for drops, pastes and `Clipboard.readFiles`
  alike.
- `file_count` (TSX `fileCount`, on entry) is how many files the drag offers:
  the length of the decoded `mime_types`, links left out, so 0 for links alone.
  `FileContents::uncounted` makes it `None` where the platform tells before the
  drop only that there are files: Android's `ClipDescription` lists each type
  once, however many files have it, and a browser may list no items
  (`nsh.js` sends `uncounted` when the types hold `Files` and no item is one).
  An Android drag whose types tell of an address alone counts as links (0).
- Web links (`http:` and `https:`) travel in `links` (always present, empty
  when none). Every backend classifies candidate URLs through
  `nsh_core::platform::web_link(&str) -> Option<String>`, which accepts only
  absolute `http:` / `https:` URLs with a non-empty host (at most
  `open_url::MAX_URL_LEN` bytes) and returns the normalized URL; other schemes
  (`javascript:`, `data:`, `ftp:`, `file:` as a link) and relative URLs are
  dropped silently. Plain text that looks like a URL is not a link but text
  ("Text drops" below): backends
  read only URL drag flavours (AppKit `public.url`, Win32
  `UniformResourceLocatorW` / `UniformResourceLocator`, GTK `GdkFileList` /
  `text/x-moz-url`, Web `text/uri-list`), never plain-text flavours.
- Payload choice and per-item rule: local-file-only drags keep their existing
  payloads (`EventPayload::FileDrop` / `EventPayload::FileDropAt`, or
  `EventPayload::FileContents` for contents/promises). Any drag carrying links
  sends `EventPayload::FileContents` on both entry and drop, carrying local
  `uris` (if any), any `files` (and their `mime_types`), `links`, and
  `page_position` on drop (`None` on entry). When one dragged item offers
  several representations, it arrives as a file only: local file URL >
  promised file > inline image data > web link; across separate items, each
  item arrives in its own field in the drag's order. (GTK takes no picture
  data or file promises and Win32 does not read `FILEDESCRIPTOR`/`FILECONTENTS`,
  so a browser image without a local file arrives as its link there; on Web
  and Win32, the URL flavour carries no per-item association with files, so a
  drag carrying files delivers files only.) A drag offering only web links is
  accepted by a destination listening to `on_file_drop` (Copy operation), and
  `on_file_drag_enter` reports its `links` (the Web, iOS and Android hide drag
  data until drop, so entry leaves `links` empty and a drop with no acceptable
  link emits `on_file_drag_leave` instead of `on_file_drop`).
  A drag with neither acceptable files nor acceptable links remains refused.
- The native destination is the closest eligible ancestor of the hit view.
  It must listen to FileDrop and be enabled. Native modal roots bound the search.
  Native code answers drag acceptance synchronously from mounted state; it
  never waits for a Rust or JS callback.
- Text inputs are part of the destination around them. AppKit offers a drag
  to the deepest view registered for one of its types, and a text view (a
  text area, the field editor of a focused field) registers for files to
  insert their paths: their drag callbacks (`text_input.rs`) send a drag of
  files or web links to the destination hit testing finds (`file_drop::text_*`),
  and leave text drags, and files or links over an input outside any
  destination, to the text view. GTK's text widgets accept strings only and
  the root's capture-phase controller takes the drop first; Win32 and GPUI
  draw their own editors, so hit testing alone routes the drop there.
- Moving between targets emits leave/enter. Leaving the window, cancelling or
  completing the drop clears the active target. Removal/disablement rejects a
  subsequent drop and releases destination state.
- On the GPUI backend the first enter comes with the platform's first move
  report after the drag enters the window, not with the entry itself: the
  layer that receives the drag appears with the drag's next frame.
- The operation is Copy. AppKit also takes the generic operation when the
  source offers no copy, as chat apps and similar sources do when they drag
  a picture as image data; such pictures, and promised files, drop as their
  contents (`files`; see "File drag metadata" in `macos.md`). A Move or Link
  drag operation is refused. Delivery means the user dropped the URI list, not
  that the application accepted or read the files. No transfer starts
  automatically.

## Text drops

- `Interactive::on_text_drop(listener)` (TSX `onTextDrop`) receives
  `TextDrop { text, html, page_position }`: the plain text, never empty, the same
  content as HTML (empty when the drag offers none, and always on GTK, which reads
  the string alone) and where it was let go, as
  `FileDropEvent::page_position`. `RichEditor` listens to it and inserts the text
  where it was let go.
- A drag is one kind only. An item with a local file, a content URI, a file
  name, a picture or a promised file is a file; an `http:` / `https:` link is a
  link; otherwise non-empty plain text is text. The desktops and the Web go by
  the types on offer: a link they do not take (`mailto:`) makes the drag no text
  either. HTML comes with the text and is never the reason to take a drag.
  `on_file_drop` gets no text, so a view listening to files only refuses it.
- iOS tells a text file from text by the item's name (`file_drop::file_type_of`,
  shared with the paste of files): a named item is a file even when its type is
  text, and an unnamed item with text is that text, even with other data beside
  it (`com.apple.webarchive` of a page's selection). An item with an image stays
  a file, and one with an address (`public.url`) and no file is a link.
- On iOS and Android a link that also offers its address as text goes to the
  closest view that takes either, as the link where that view listens to
  `on_file_drop`, else as the text: `RichEditor` inserts it.
- The closest view around the pointer that listens and is enabled takes the
  text. A text input nearer keeps it: `input::drop_target` on AppKit and Win32,
  `input::drop_target_in` on GTK and `textReceiver` in `nsh.js` stop at one, and
  UIKit gives the input's own drop interaction the drag first.
- There is no enter or leave event. While a drag of text hovers, a backend
  answers the system only whether a view takes it (the copy operation).
- The backends register for text apart from files: a root registered for strings
  while no view listens would take text drags from the views of an embedding
  app, and one registration for both would miss a text listener that comes while
  a file listener stays. The desktops keep two sets of destinations in
  `file_drop::State`. AppKit registers the root views again as either becomes empty
  or stops being so, and GTK has a controller for each, that of text in the bubble
  phase, after GTK's own text inputs.
- On Android the surface's drag listener (`FileDrops.java`) takes a text drag
  that no input took: the drag of another app in split screen or a freeform
  window, or the app's own selected text, which `TextView` drags when held. It
  reads only the text the drag carries (an item's text, or its HTML as text),
  never a content URI.
- Headless, `app.dropText(selector, text, html?)` (`Headless::drop_text`) drops
  text as the platforms route it.

## Implementation sequence

1. Add appended event kinds, a typed payload and Rust callbacks. Keep JS
   declaration/payload conversion and Android event numbering synchronized.
   Verify typed delivery, wrong payload rejection and disabled listeners.
2. Add native destination handling in AppKit, GTK and Win32. Reuse each
   platform's hit testing and modal boundaries; keep file lists off pointer
   move paths. Verify nested targets and target removal.
3. Add Rust/TS examples and matching English/Chinese documentation. Run core,
   engine and workspace checks plus native builds and runtime drag exercises.
   Compare counter trace item counts before/after.
4. Open an upstream PR with every public API and exhaustive-match break listed.
   Omasend continues to use upstream main until this capability is merged.

## Acceptance

Drop one file, several files, directories and filenames containing spaces and
non-ASCII characters. Verify disabled targets, nested targets, modal isolation,
window exit/re-entry and cancellation. Verify that Rust callbacks receive the
same URI list as JS callbacks. AppKit, GTK and Win32 runtime evidence is required
before claiming cross-platform completion; off-platform empty-crate builds do
not count as native validation.

## Current evidence

The shared core and JS protocol tests pass (393 tests); the AppKit crate passes
46 unit tests and two doctests with JavaScript disabled, including local URL
filtering and first/last destination registration. AppKit compilation and strict
Clippy pass. The AppKit destination callbacks are implemented, but a real Finder
drag and native target switching have not been exercised. GTK destination
handling now uses a typed GdkFileList controller, the existing hit testing and
first/last-listener registration. It has not been compiled or exercised on Linux;
no additional tests were run at the user's request. Win32 now implements an OLE
IDropTarget with CF_HDROP delivery, screen-to-client coordinates, modal-bounded
hit testing and destination revocation. It has not been compiled or exercised
on Windows. The Rust gallery includes a file-drop destination, and matching
English/Chinese View reference pages show Rust and TSX callbacks. The new example
has not been compiled or exercised. Complete workspace/platform checks, native
drag exercises and trace comparison remain outstanding. This branch is not ready to merge or consume in Omasend.

The GPUI backend passes its unit tests, including a simulated drag that moves
between nested destinations, leaves the window and drops where nothing listens.
A real Finder drag into a GPUI application was exercised on macOS; real drags
into the GPUI backend on Linux and Windows have not been exercised.
