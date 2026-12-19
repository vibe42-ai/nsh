use std::{
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use super::*;
use crate::access::{Access, Capabilities};

/// A handler that answers every request with `head` and `chunks`, on a
/// thread of its own, and hands each request it got to `seen`.
struct Fake {
    head: HostHead,
    chunks: Vec<Vec<u8>>,
    seen: Mutex<mpsc::Sender<HostRequest>>,
}

impl HostSchemeHandler for Fake {
    fn open(&self, request: HostRequest, mut reply: HostReply) {
        let _ = self.seen.lock().unwrap().send(request);
        let (head, chunks) = (self.head.clone(), self.chunks.clone());
        std::thread::spawn(move || {
            if !reply.respond(head) {
                return;
            }
            for chunk in chunks {
                if !reply.chunk(chunk) {
                    return;
                }
            }
            reply.finish();
        });
    }
}

fn fake(scheme: &str, head: HostHead, chunks: Vec<Vec<u8>>) -> mpsc::Receiver<HostRequest> {
    let (tx, rx) = mpsc::channel();
    let handler = Fake {
        head,
        chunks,
        seen: Mutex::new(tx),
    };
    register(scheme, Arc::new(handler)).unwrap();
    rx
}

fn access(capabilities: serde_json::Value, granted: Option<serde_json::Value>) -> Access {
    Access {
        declared: Capabilities::from_json(&capabilities).unwrap(),
        granted: granted.map(|g| Capabilities::from_json(&g).unwrap()),
    }
}

#[test]
fn registers_a_valid_scheme_once() {
    fake("hs-register", HostHead::default(), vec![]);
    let again = register(
        "HS-Register",
        Arc::new(Fake {
            head: HostHead::default(),
            chunks: vec![],
            seen: Mutex::new(mpsc::channel().0),
        }),
    );
    assert!(again.is_err());
    for bad in ["http", "file", "data", "asset", "blob", "1st", "a b", ""] {
        let handler = Arc::new(Fake {
            head: HostHead::default(),
            chunks: vec![],
            seen: Mutex::new(mpsc::channel().0),
        });
        assert!(register(bad, handler).is_err(), "{bad:?}");
    }
    assert_eq!(
        registered_scheme("HS-REGISTER://a/b").as_deref(),
        Some("hs-register")
    );
    assert_eq!(registered_scheme("hs-unregistered://a"), None);
    assert_eq!(registered_scheme("no-colon"), None);
}

#[test]
fn vm_ids_are_never_given_twice() {
    let (a, b) = (VmId::next(), VmId::next());
    assert_ne!(a, b);
    assert!(a.get() > 0 && b.get() > 0);
    assert_eq!(VmId::default().get(), 0);
}

#[test]
fn reads_one_byte_range() {
    let range = |start, end| Some(ByteRange::new(start, end));
    assert_eq!(ByteRange::parse("bytes=0-1023"), range(0, Some(1023)));
    assert_eq!(ByteRange::parse(" Bytes = 4096- "), range(4096, None));
    assert_eq!(ByteRange::parse("bytes=5-5"), range(5, Some(5)));
    for other in [
        "bytes=-500",
        "bytes=0-1,4-5",
        "bytes=9-3",
        "items=0-1",
        "bytes=a-b",
        "",
    ] {
        assert_eq!(ByteRange::parse(other), None, "{other:?}");
    }
}

#[test]
fn heads_make_their_http_headers() {
    let mut head = HostHead::new(206);
    head.mime = Some("video/mp4".into());
    head.length = Some(100);
    head.total = Some(1000);
    head.headers = vec![
        ("Cache-Control".into(), "no-store".into()),
        ("bad name".into(), "x".into()),
        ("x-split".into(), "a\r\nb".into()),
    ];
    let headers = head.http_headers(Some(ByteRange::new(200, Some(299))));
    let get = |name: &str| {
        let found = headers.iter().find(|(n, _)| n.eq_ignore_ascii_case(name));
        found.map(|(_, v)| v.as_str())
    };
    assert_eq!(get("content-type"), Some("video/mp4"));
    assert_eq!(get("content-length"), Some("100"));
    assert_eq!(get("content-range"), Some("bytes 200-299/1000"));
    assert_eq!(get("accept-ranges"), Some("bytes"));
    assert_eq!(get("cache-control"), Some("no-store"));
    assert_eq!(get("bad name"), None);
    assert_eq!(get("x-split"), None);

    let mut unsatisfiable = HostHead::new(416);
    unsatisfiable.total = Some(1000);
    let headers = unsatisfiable.http_headers(Some(ByteRange::new(5000, None)));
    assert!(headers.contains(&("content-range".into(), "bytes */1000".into())));

    let mut own = HostHead::new(206);
    own.length = Some(10);
    own.headers = vec![("Content-Range".into(), "bytes 0-9/*".into())];
    let headers = own.http_headers(Some(ByteRange::new(0, None)));
    let ranges: Vec<_> = headers
        .iter()
        .filter(|(n, _)| n.eq_ignore_ascii_case("content-range"))
        .collect();
    assert_eq!(
        ranges,
        [&("Content-Range".to_owned(), "bytes 0-9/*".to_owned())]
    );
}

#[test]
fn replies_hand_on_in_order_and_fail_unfinished() {
    let record = || {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        let (reply, cancel) = HostReply::new(move |event| {
            sink.lock().unwrap().push(format!("{event:?}"));
            true
        });
        (reply, cancel, events)
    };
    let (mut reply, _, events) = record();
    assert!(reply.respond(HostHead::new(200)));
    assert!(reply.chunk(b"ab".to_vec()));
    reply.finish();
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 3);
    assert!(events[0].starts_with("Head"));
    assert_eq!(events[1], "Chunk([97, 98])");
    assert_eq!(events[2], "End");

    let (reply, _, events) = record();
    drop(reply);
    assert!(events.lock().unwrap()[0].starts_with("Failed"));

    let (mut reply, _, events) = record();
    assert!(!reply.chunk(b"early".to_vec()));
    assert!(!reply.respond(HostHead::default()));
    reply.finish();
    let events = events.lock().unwrap();
    assert_eq!(events.len(), 1);
    assert!(events[0].starts_with("Failed"));

    let (mut reply, cancel, events) = record();
    assert!(reply.respond(HostHead::default()));
    cancel.cancel();
    assert!(reply.is_cancelled());
    assert!(!reply.chunk(b"late".to_vec()));
    reply.finish();
    assert_eq!(events.lock().unwrap().len(), 1);
}

#[test]
fn capabilities_grant_declared_schemes_only() {
    fake("hs-granted", HostHead::default(), vec![]);
    fake("hs-other", HostHead::default(), vec![]);
    let declared = access(
        serde_json::json!({ "hostSchemes": ["HS-Granted", "hs-other"] }),
        None,
    );
    assert_eq!(declared.declared.host_schemes, ["hs-granted", "hs-other"]);
    assert!(declared.allows_host_scheme("hs-granted"));
    assert!(
        declared
            .media_url("hs-granted://a/b.png", None, None)
            .is_some()
    );
    let narrowed = access(
        serde_json::json!({ "hostSchemes": ["hs-granted", "hs-other"] }),
        Some(serde_json::json!({ "hostSchemes": ["hs-granted"] })),
    );
    assert!(narrowed.allows_host_scheme("hs-granted"));
    assert!(!narrowed.allows_host_scheme("hs-other"));
    assert!(
        narrowed
            .media_url("hs-other://a/b.png", None, None)
            .is_none()
    );
    let wider = access(
        serde_json::json!({ "hostSchemes": ["hs-granted"] }),
        Some(serde_json::json!({ "hostSchemes": ["hs-granted", "hs-other"] })),
    );
    assert!(!wider.allows_host_scheme("hs-other"));
    let unrestricted = Access::default();
    assert!(unrestricted.is_unrestricted());
    assert!(
        unrestricted
            .media_url("hs-granted://a/b.png", None, None)
            .is_none()
    );
    assert!(!unrestricted.allows_webview("hs-granted://a/index.html"));
    let web = access(
        serde_json::json!({ "webview": { "hosts": [] }, "hostSchemes": ["hs-granted"] }),
        None,
    );
    assert!(web.allows_webview("hs-granted://a/index.html"));
    assert!(!web.allows_webview("hs-other://a/index.html"));
    for bad in [
        r#"{ "hostSchemes": ["http"] }"#,
        r#"{ "hostSchemes": "hs-granted" }"#,
    ] {
        let value: serde_json::Value = serde_json::from_str(bad).unwrap();
        assert!(Capabilities::from_json(&value).is_err(), "{bad}");
    }
    let json = declared.declared.to_json();
    assert_eq!(
        json["hostSchemes"],
        serde_json::json!(["hs-granted", "hs-other"])
    );
    assert_eq!(Capabilities::all().to_json().get("hostSchemes"), None);
}

#[test]
fn web_views_get_whole_answers_for_their_vm() {
    let mut head = HostHead::new(404);
    head.mime = Some("text/html".into());
    head.headers = vec![(
        "Content-Security-Policy".into(),
        "default-src 'self'".into(),
    )];
    let seen = fake("hs-web", head, vec![b"<p>".to_vec(), b"gone</p>".to_vec()]);
    let vm = VmId::next();
    let granted = access(
        serde_json::json!({ "webview": { "hosts": [] }, "hostSchemes": ["hs-web"] }),
        None,
    );
    let schemes = web_schemes(&granted, vm);
    let scheme = schemes.iter().find(|s| s.scheme() == "hs-web").unwrap();
    let ask = |method: &str| {
        let (tx, rx) = mpsc::channel();
        let (request, _cancel) = crate::web_resource::WebResourceRequest::new(
            "hs-web://pages/a.html",
            method,
            move |answer| {
                let _ = tx.send(answer);
            },
        );
        scheme.handle(request);
        rx.recv_timeout(Duration::from_secs(5)).unwrap().unwrap()
    };
    let page = ask("GET");
    assert_eq!(&*page.bytes, b"<p>gone</p>");
    assert_eq!((page.status, &*page.mime_type), (404, "text/html"));
    let headers = page.response_headers();
    assert!(headers.contains(&(
        "Content-Security-Policy".into(),
        "default-src 'self'".into()
    )));
    let request = seen.recv().unwrap();
    assert_eq!((request.requester, request.method), (vm, HostMethod::Get));
    let head_only = ask("HEAD");
    assert!(head_only.bytes.is_empty());
    assert_eq!(seen.recv().unwrap().method, HostMethod::Head);

    let none = access(serde_json::json!({ "webview": { "hosts": [] } }), None);
    assert!(
        web_schemes(&none, vm)
            .iter()
            .all(|s| s.scheme() != "hs-web")
    );
}
