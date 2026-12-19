//! URL schemes the embedding app serves itself: content the app shows
//! (`<Image src>`, `fetch`, `<WebView src>` and its pages' subresources)
//! comes from the embedding app's own code, never through JS.
//!
//! The embedding app registers a handler for a scheme ([`register`]),
//! once per process, before it starts any UI. An app reaches a scheme only
//! when its `nsh.json` declares it (`"capabilities": { "hostSchemes":
//! ["myfiles"] }`) and the embedding app's grant, if it gives one, lists it
//! too; nothing grants one by default. A URL of a scheme nobody registered
//! is read as before.
//!
//! Every request names the VM that made it ([`HostRequest::requester`]:
//! the VM of the image's, the `fetch`'s or the web view's app), so the
//! embedding app can answer from what it gave that VM alone. Its handler
//! gets the URL as written and answers with a [`HostReply`]: the status
//! and headers, the body in chunks, then the end, from any thread, now or
//! later. Who asked may stop waiting at any time ([`HostReply::chunk`]
//! returns `false`): the handler then stops.
//!
//! The image loader of the desktops reads a scheme's bytes on its own
//! threads, within its limits (`image::loader::MAX_BYTES`, its timeout),
//! and keeps them in memory for the VM that asked only. `fetch` streams the
//! body and passes a single `Range` on ([`ByteRange`]). Web views get each
//! granted scheme as one of theirs (`web_resource`), answered whole. iOS
//! and Android image views, videos, Android's web views and the web
//! runtime load none: their sources fail with
//! `ERR_FEATURE_UNAVAILABLE_ON_PLATFORM`.

use std::{
    fmt,
    sync::{
        Arc, PoisonError, RwLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

/// One app run in the process (a JS VM, or a Rust app's run): given once,
/// never again while the process runs. [`VmId::default`] is no VM's (0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct VmId(u64);

impl VmId {
    /// A new id, unlike any given before in this process.
    #[doc(hidden)]
    pub fn next() -> Self {
        static LAST: AtomicU64 = AtomicU64::new(0);
        VmId(LAST.fetch_add(1, Ordering::Relaxed) + 1)
    }

    /// Its number: 1 and up, 0 for none.
    pub fn get(self) -> u64 {
        self.0
    }
}

/// What answers the requests of a scheme ([`register`]).
pub trait HostSchemeHandler: Send + Sync {
    /// Answers `request` with `reply`, now or later, from any thread. It
    /// returns at once: slow work goes to a thread of the handler's own.
    fn open(&self, request: HostRequest, reply: HostReply);
}

/// The HTTP method of a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HostMethod {
    /// The resource.
    #[default]
    Get,
    /// Its head alone: a body given is dropped.
    Head,
}

/// The one range of bytes a request asks for (its `Range` header): from
/// `start` to `end`, both included, or to the end of the resource.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct ByteRange {
    /// The first byte.
    pub start: u64,
    /// The last byte, included; `None`: the last of the resource.
    pub end: Option<u64>,
}

impl ByteRange {
    /// Bytes `start` to `end` (included; `None`: to the end).
    pub fn new(start: u64, end: Option<u64>) -> Self {
        Self { start, end }
    }

    /// The range of a `Range` header (`bytes=0-1023`, `bytes=4096-`).
    /// Anything else (several ranges, a suffix, an end before the start,
    /// another unit) is `None`: the request is for the whole resource, as
    /// a server that ignores the header answers it.
    pub fn parse(header: &str) -> Option<Self> {
        let (unit, spec) = header.trim().split_once('=')?;
        if !unit.trim().eq_ignore_ascii_case("bytes") || spec.contains(',') {
            return None;
        }
        let (start, end) = spec.trim().split_once('-')?;
        let start = start.trim().parse().ok()?;
        let end = match end.trim() {
            "" => None,
            end => Some(end.parse().ok()?),
        };
        end.is_none_or(|end| end >= start)
            .then_some(Self { start, end })
    }
}

/// A request for a URL of a registered scheme.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct HostRequest {
    /// The URL, as the app wrote it (`fetch`'s as it parsed it).
    pub url: String,
    /// GET or HEAD.
    pub method: HostMethod,
    /// The range a `fetch` asked for with a `Range` header.
    pub range: Option<ByteRange>,
    /// The VM whose image, `fetch` or web view asks.
    pub requester: VmId,
}

impl HostRequest {
    /// A GET of `url` for `requester`.
    pub fn new(url: impl Into<String>, requester: VmId) -> Self {
        Self {
            url: url.into(),
            requester,
            ..Self::default()
        }
    }
}

/// The status and headers of an answer, before its body.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct HostHead {
    /// The HTTP status (200 by default; 206 for a range, 404, 416, ...).
    pub status: u16,
    /// The MIME type of the body (`Content-Type`).
    pub mime: Option<String>,
    /// The length of this body in bytes (`Content-Length`).
    pub length: Option<u64>,
    /// The length of the whole resource, when the body is a range of it or
    /// a range of it could be asked for (`Content-Range`, `Accept-Ranges`).
    pub total: Option<u64>,
    /// More headers (`Content-Security-Policy`, `Cache-Control`, ...); a
    /// header named here wins over the one the fields above make, and one
    /// with a control character in its value or a name that is no HTTP
    /// token is left out.
    pub headers: Vec<(String, String)>,
}

impl Default for HostHead {
    fn default() -> Self {
        Self::new(200)
    }
}

impl HostHead {
    /// A head of `status`, with nothing else known.
    pub fn new(status: u16) -> Self {
        Self {
            status,
            mime: None,
            length: None,
            total: None,
            headers: Vec::new(),
        }
    }

    /// The headers of an HTTP response with this head, to a request of
    /// `range`: the valid ones of [`Self::headers`], then those the fields
    /// make that it does not name.
    #[doc(hidden)]
    pub fn http_headers(&self, range: Option<ByteRange>) -> Vec<(String, String)> {
        let mut headers: Vec<(String, String)> = (self.headers.iter())
            .filter(|(name, value)| valid_header(name, value))
            .cloned()
            .collect();
        let mut add = |name: &str, value: Option<String>| {
            if let Some(value) = value
                && !headers.iter().any(|(n, _)| n.eq_ignore_ascii_case(name))
            {
                headers.push((name.to_owned(), value));
            }
        };
        add(
            "content-type",
            self.mime
                .clone()
                .filter(|m| valid_header("content-type", m)),
        );
        add("content-length", self.length.map(|l| l.to_string()));
        let total = || self.total.map_or_else(|| "*".to_owned(), |t| t.to_string());
        let content_range = match (self.status, range, self.length) {
            (206, Some(range), Some(length)) if length > 0 => {
                let last = range.start.checked_add(length - 1);
                last.map(|last| format!("bytes {}-{last}/{}", range.start, total()))
            }
            (416, _, _) => self.total.map(|t| format!("bytes */{t}")),
            _ => None,
        };
        add("content-range", content_range);
        add("accept-ranges", self.total.map(|_| "bytes".to_owned()));
        headers
    }
}

/// Whether `name: value` can be an HTTP header: the name a token, the
/// value without control characters but tabs.
pub(crate) fn valid_header(name: &str, value: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b))
        && !value.chars().any(|c| c.is_control() && c != '\t')
}

/// What a [`HostReply`] hands on, in order: `Head`, `Chunk`s, then `End`,
/// or `Failed` at any point.
#[doc(hidden)]
#[derive(Debug)]
pub enum HostEvent {
    /// The status and headers.
    Head(HostHead),
    /// Bytes of the body, in order.
    Chunk(Vec<u8>),
    /// The body is complete.
    End,
    /// The request failed.
    Failed(String),
}

/// Where a [`HostReply`]'s events go: `false` when nobody waits any more.
type Sink = Box<dyn FnMut(HostEvent) -> bool + Send>;

/// The answer to a [`HostRequest`]: [`respond`](Self::respond) with the
/// head, [`chunk`](Self::chunk) the body, then [`finish`](Self::finish), or
/// [`fail`](Self::fail) at any point. It may move to any thread. Dropped
/// before it finished, the request fails.
pub struct HostReply {
    sink: Option<Sink>,
    cancelled: Arc<AtomicBool>,
    responded: bool,
}

/// Cancels a [`HostReply`] (the side of who asked). Platform plumbing.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct HostCancel(Arc<AtomicBool>);

impl HostCancel {
    /// Who asked stops waiting: the reply says so, and what it gives
    /// after that is dropped.
    pub fn cancel(&self) {
        self.0.store(true, Ordering::Release);
    }
}

impl HostReply {
    /// A reply whose events go to `sink` (`false`: nobody waits any more).
    #[doc(hidden)]
    pub fn new(sink: impl FnMut(HostEvent) -> bool + Send + 'static) -> (Self, HostCancel) {
        let cancelled = Arc::new(AtomicBool::new(false));
        (
            Self::with_cancel(cancelled.clone(), sink),
            HostCancel(cancelled),
        )
    }

    /// A reply cancelled with `cancelled` (a web view request's flag).
    pub(crate) fn with_cancel(
        cancelled: Arc<AtomicBool>,
        sink: impl FnMut(HostEvent) -> bool + Send + 'static,
    ) -> Self {
        Self {
            sink: Some(Box::new(sink)),
            cancelled,
            responded: false,
        }
    }

    /// Whether who asked stopped waiting: the handler stops too.
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }

    /// Answers with `head`, once, before the body. `false`: nobody waits
    /// any more (or it was answered already, which fails the request).
    pub fn respond(&mut self, head: HostHead) -> bool {
        if self.responded {
            self.end(HostEvent::Failed("the handler answered twice".into()));
            return false;
        }
        self.responded = true;
        self.send(HostEvent::Head(head))
    }

    /// Hands on the next bytes of the body. `false`: nobody waits any more
    /// (or the head did not come first, which fails the request), so the
    /// handler stops.
    pub fn chunk(&mut self, bytes: Vec<u8>) -> bool {
        if !self.responded {
            self.end(HostEvent::Failed(
                "the handler gave a body before its head".into(),
            ));
            return false;
        }
        if bytes.is_empty() {
            return self.sink.is_some() && !self.is_cancelled();
        }
        self.send(HostEvent::Chunk(bytes))
    }

    /// Ends the body: the request succeeded (without a head first, it
    /// fails).
    pub fn finish(mut self) {
        let event = match self.responded {
            true => HostEvent::End,
            false => HostEvent::Failed("the handler finished without a head".into()),
        };
        self.end(event);
    }

    /// Fails the request (`message` is for logs and the app's error).
    pub fn fail(mut self, message: impl Into<String>) {
        self.end(HostEvent::Failed(message.into()));
    }

    fn send(&mut self, event: HostEvent) -> bool {
        if self.is_cancelled() {
            self.sink = None;
            return false;
        }
        let Some(sink) = &mut self.sink else {
            return false;
        };
        if sink(event) {
            return true;
        }
        self.cancelled.store(true, Ordering::Release);
        self.sink = None;
        false
    }

    fn end(&mut self, event: HostEvent) {
        if let Some(mut sink) = self.sink.take()
            && !self.is_cancelled()
        {
            sink(event);
        }
    }
}

impl Drop for HostReply {
    fn drop(&mut self) {
        self.end(HostEvent::Failed("the handler dropped the request".into()));
    }
}

impl fmt::Debug for HostReply {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HostReply")
            .field("responded", &self.responded)
            .field("cancelled", &self.is_cancelled())
            .finish_non_exhaustive()
    }
}

/// The schemes registered, in lower case, with their handlers.
static HANDLERS: RwLock<Vec<(String, Arc<dyn HostSchemeHandler>)>> = RwLock::new(Vec::new());

/// Some scheme is registered: until then a URL is looked up without a lock.
static ANY: AtomicBool = AtomicBool::new(false);

/// Has `handler` answer the URLs of `scheme` (`"myfiles"`, without the
/// colon) for the whole process, from now on. Call it before any UI starts:
/// a web view serves the schemes registered when its app started. A
/// scheme is a letter followed by letters, digits, `+`, `-` or `.`, in any
/// case, and none of the web's, the system's or NSH's own (`http`,
/// `https`, `file`, `data`, `blob`, `asset`, ...); it is registered once.
/// The error says what is wrong.
pub fn register(scheme: &str, handler: Arc<dyn HostSchemeHandler>) -> Result<(), String> {
    crate::url_scheme::check_scheme(scheme)?;
    let scheme = scheme.to_ascii_lowercase();
    let mut handlers = HANDLERS.write().unwrap_or_else(PoisonError::into_inner);
    if handlers.iter().any(|(s, _)| *s == scheme) {
        return Err(format!("`{scheme}:` has a handler already"));
    }
    handlers.push((scheme, handler));
    ANY.store(true, Ordering::Release);
    Ok(())
}

/// The registered scheme `url` starts with, and its handler.
fn find(url: &str) -> Option<(String, Arc<dyn HostSchemeHandler>)> {
    if !ANY.load(Ordering::Acquire) {
        return None;
    }
    let (scheme, _) = url.split_once(':')?;
    let handlers = HANDLERS.read().unwrap_or_else(PoisonError::into_inner);
    let found = handlers
        .iter()
        .find(|(s, _)| s.eq_ignore_ascii_case(scheme));
    found.cloned()
}

/// The registered scheme `url` starts with (lower case), if any.
#[doc(hidden)]
pub fn registered_scheme(url: &str) -> Option<String> {
    find(url).map(|(scheme, _)| scheme)
}

/// The handler of the registered scheme `url` starts with.
#[doc(hidden)]
pub fn handler(url: &str) -> Option<Arc<dyn HostSchemeHandler>> {
    find(url).map(|(_, handler)| handler)
}

/// The web view schemes of what `access` grants, each answering for `vm`
/// with its handler: what a web view of that VM serves besides its own.
pub(crate) fn web_schemes(
    access: &crate::access::Access,
    vm: VmId,
) -> Vec<crate::web_resource::WebUrlScheme> {
    let handlers = HANDLERS.read().unwrap_or_else(PoisonError::into_inner);
    (handlers.iter())
        .filter(|(scheme, _)| access.allows_host_scheme(scheme))
        .filter_map(|(scheme, handler)| {
            let handler = handler.clone();
            crate::web_resource::WebUrlScheme::new(scheme, move |request| {
                serve_web(&*handler, request, vm);
            })
            .ok()
        })
        .collect()
}

/// The most bytes a web view's answer gathers, as many as the image loader
/// reads of one source.
const MAX_WEB_BYTES: usize = 64 << 20;

/// Answers a web view's `request` with `handler`, for `vm`: whole, once the
/// body ended, failed past [`MAX_WEB_BYTES`].
fn serve_web(
    handler: &dyn HostSchemeHandler,
    request: crate::web_resource::WebResourceRequest,
    vm: VmId,
) {
    let method = match request.method() {
        m if m.eq_ignore_ascii_case("GET") => HostMethod::Get,
        m if m.eq_ignore_ascii_case("HEAD") => HostMethod::Head,
        _ => return request.fail(),
    };
    let host_request = HostRequest {
        url: request.url().to_owned(),
        method,
        range: None,
        requester: vm,
    };
    let cancelled = request.cancel_flag();
    let mut pending = Some(request);
    let mut head = None;
    let mut body = Vec::new();
    let reply = HostReply::with_cancel(cancelled, move |event| {
        match event {
            HostEvent::Head(h) => head = Some(h),
            HostEvent::Chunk(bytes) if method == HostMethod::Get => {
                if body.len() + bytes.len() <= MAX_WEB_BYTES {
                    body.extend(bytes);
                } else if let Some(request) = pending.take() {
                    log::warn!("web view: {} is over {MAX_WEB_BYTES} bytes", request.url());
                    request.fail();
                }
            }
            HostEvent::Chunk(_) => {}
            HostEvent::End => {
                if let (Some(request), Some(head)) = (pending.take(), head.take()) {
                    let mut resource = crate::web_resource::WebResource::new(
                        head.mime.unwrap_or_default(),
                        std::mem::take(&mut body),
                    );
                    resource.status = head.status;
                    resource.headers = head.headers;
                    request.respond(resource);
                }
            }
            HostEvent::Failed(message) => {
                log::debug!("web view: a host scheme request failed: {message}");
                if let Some(request) = pending.take() {
                    request.fail();
                }
            }
        }
        pending.as_ref().is_some_and(|r| !r.is_cancelled())
    });
    handler.open(host_request, reply);
}

#[cfg(test)]
mod tests;
