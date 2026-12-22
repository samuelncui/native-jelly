//! Compressed API answers over both transports, against loopback servers.
use super::*;
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

const ASK: &str = "Accept-Encoding: gzip";
const JSON: &[u8] = br#"{"Items":[{"Id":"a","Genres":["Drama","Drama","Drama","Drama"]}]}"#;

fn gz(bytes: &[u8]) -> Vec<u8> {
    let mut e = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    e.write_all(bytes).unwrap();
    e.finish().unwrap()
}

fn sized(status: &str, extra: &str, body: &[u8]) -> Vec<u8> {
    let mut r = format!("HTTP/1.1 {status}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes();
    r.extend_from_slice(body);
    r
}

/// `body` in 7-byte chunks, so the gzip stream crosses chunk boundaries everywhere.
fn chunked(extra: &str, body: &[u8]) -> Vec<u8> {
    let mut r = format!("HTTP/1.1 200 OK\r\n{extra}Transfer-Encoding: chunked\r\nConnection: close\r\n\r\n").into_bytes();
    for c in body.chunks(7) {
        r.extend_from_slice(format!("{:x}\r\n", c.len()).as_bytes());
        r.extend_from_slice(c);
        r.extend_from_slice(b"\r\n");
    }
    r.extend_from_slice(b"0\r\n\r\n");
    r
}

const GZIP: &str = "Content-Encoding: gzip\r\n";

#[derive(Clone, Copy, Debug)]
enum Transport { Plain, Tls }

/// The request one plaintext connection sent, after answering it with `reply`.
fn plain_server(reply: Vec<u8>) -> (i32, Arc<Mutex<Vec<u8>>>, std::thread::JoinHandle<()>) {
    let srv = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = srv.local_addr().unwrap().port() as i32;
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    let h = std::thread::spawn(move || {
        if let Ok((mut s, _)) = srv.accept() {
            let mut req = [0u8; 4096];
            let n = s.read(&mut req).unwrap_or(0);
            log.lock().unwrap().extend_from_slice(&req[..n]);
            let _ = s.write_all(&reply);
        }
    });
    (port, seen, h)
}

/// Run `f` against a server answering `reply` over `transport`; `None` without a libcurl.
fn against<R>(transport: Transport, reply: Vec<u8>, f: impl FnOnce(&Origin) -> R) -> Option<(R, String)> {
    match transport {
        Transport::Plain => {
            let (port, seen, h) = plain_server(reply);
            let out = f(&Origin::http("127.0.0.1", port));
            h.join().unwrap();
            let request = String::from_utf8_lossy(&seen.lock().unwrap()).into_owned();
            Some((out, request))
        }
        Transport::Tls => {
            if !nj_net::net::curl_ready() {
                return None;
            }
            let cert = nj_net::net::mint_cert(&["127.0.0.1"]);
            let _ca = nj_net::net::TestCaGuard::install(&cert.pem, "gzip");
            let server = nj_net::net::spawn_replying(Arc::new(cert), reply);
            let origin = Origin::parse(&format!("https://127.0.0.1:{}", server.port)).unwrap();
            let out = f(&origin);
            let request = server.requests.lock().unwrap().first().map(|r| String::from_utf8_lossy(r).into_owned()).unwrap_or_default();
            Some((out, request))
        }
    }
}

/// One API request (the Jellyfin control plane's door) that asks for gzip.
fn api(transport: Transport, reply: Vec<u8>) -> Option<Option<Reply>> {
    against(transport, reply, |o| request_with_body(o, "/Items?limit=1", Method::Get, &[ACCEPT_JSON, ASK], &[], None))
        .map(|(reply, request)| {
            assert_eq!(request.matches(ASK).count(), 1, "{transport:?}: {request}");
            reply
        })
}

fn body_of(transport: Transport, reply: Vec<u8>) -> Option<Option<(i32, Vec<u8>)>> {
    api(transport, reply).map(|r| r.map(|r| (r.status, r.body)))
}

fn each_transport(mut f: impl FnMut(Transport)) {
    let _g = nj_base::testlock::serial();
    nj_net::net::global_init();
    for t in [Transport::Plain, Transport::Tls] {
        f(t);
    }
}

#[test]
fn a_gzip_answer_is_decompressed_with_either_framing() {
    each_transport(|t| {
        for reply in [sized("200 OK", GZIP, &gz(JSON)), chunked(GZIP, &gz(JSON)),
            sized("200 OK", "content-encoding:  GZIP \r\n", &gz(JSON))]
        {
            if let Some(got) = body_of(t, reply) {
                assert_eq!(got, Some((200, JSON.to_vec())), "{t:?}");
            }
        }
    });
}

#[test]
fn an_uncompressed_answer_to_a_gzip_request_is_taken_as_it_is() {
    each_transport(|t| {
        for extra in ["", "Content-Encoding: identity\r\n"] {
            if let Some(got) = body_of(t, sized("200 OK", extra, JSON)) {
                assert_eq!(got, Some((200, JSON.to_vec())), "{t:?} {extra}");
            }
        }
    });
}

#[test]
fn any_other_content_coding_fails_the_request() {
    each_transport(|t| {
        for extra in ["Content-Encoding: br\r\n", "Content-Encoding: deflate\r\n", "Content-Encoding: gzip, br\r\n",
            "Content-Encoding: gzip\r\nContent-Encoding: gzip\r\n"]
        {
            if let Some(got) = body_of(t, sized("200 OK", extra, &gz(JSON))) {
                assert_eq!(got, None, "{t:?} {extra}");
            }
        }
    });
}

#[test]
fn a_truncated_or_damaged_gzip_body_is_a_failed_request() {
    let whole = gz(JSON);
    let cut = whole[..whole.len() - 5].to_vec();
    let mut bad_crc = whole.clone();
    let n = bad_crc.len();
    bad_crc[n - 6] ^= 0xff;
    let mut trailing = whole.clone();
    trailing.extend_from_slice(b"junk");
    // Content-Length promises the whole stream and the connection ends early.
    let mut short = sized("200 OK", GZIP, &whole);
    short.truncate(short.len() - 9);
    let mut short_chunked = chunked(GZIP, &whole);
    short_chunked.truncate(short_chunked.len() - 20);
    let cases = [
        ("cut stream", sized("200 OK", GZIP, &cut)),
        ("cut chunked stream", chunked(GZIP, &cut)),
        ("bad checksum", sized("200 OK", GZIP, &bad_crc)),
        ("trailing bytes", sized("200 OK", GZIP, &trailing)),
        ("not gzip at all", sized("200 OK", GZIP, JSON)),
        ("empty", sized("200 OK", GZIP, b"")),
        ("short of Content-Length", short),
        ("connection lost mid-chunk", short_chunked),
    ];
    each_transport(|t| {
        for (name, reply) in cases.iter() {
            if let Some(got) = body_of(t, reply.clone()) {
                assert_eq!(got, None, "{t:?} {name}");
            }
        }
    });
}

#[test]
fn the_body_limit_counts_decompressed_bytes() {
    let big = vec![b' '; 200_000];
    let packed = gz(&big);
    assert!(packed.len() < 1000);
    each_transport(|t| {
        for (max, fits) in [(big.len(), true), (big.len() - 1, false), (1000, false)] {
            let got = against(t, sized("200 OK", GZIP, &packed), |o| {
                request_probe(o, "/Items", Method::Get, &[ASK], max, 5, None).ok().map(|r| r.body.len())
            });
            if let Some((got, _)) = got {
                assert_eq!(got, fits.then_some(big.len()), "{t:?} max={max}");
            }
        }
    });
}

#[test]
fn an_api_answer_cannot_expand_without_bound() {
    let big = vec![0u8; compression::MAX_API_BYTES + 1];
    let packed = gz(&big);
    let _g = nj_base::testlock::serial();
    if let Some(got) = body_of(Transport::Plain, sized("200 OK", GZIP, &packed)) {
        assert!(got.is_none());
    }
}

#[test]
fn an_error_answer_keeps_its_status_and_decodes_its_body() {
    each_transport(|t| {
        for status in ["401 Unauthorized", "404 Not Found", "500 Internal Server Error"] {
            if let Some(got) = body_of(t, sized(status, GZIP, &gz(JSON))) {
                let code: i32 = status[..3].parse().unwrap();
                // The plaintext arm never reads a refused request's body.
                let body = match t { Transport::Plain => Vec::new(), Transport::Tls => JSON.to_vec() };
                assert_eq!(got, Some((code, body)), "{t:?} {status}");
            }
        }
        if let Some(got) = body_of(t, sized("204 No Content", GZIP, b"")) {
            assert_eq!(got, Some((204, Vec::new())), "{t:?}");
        }
    });
}

#[test]
fn a_request_that_did_not_ask_is_handed_the_bytes_as_sent() {
    let packed = gz(JSON);
    each_transport(|t| {
        let got = against(t, sized("200 OK", GZIP, &packed), |o| {
            request_with_body(o, "/Items", Method::Get, &[ACCEPT_JSON], &[], None).map(|r| r.body)
        });
        if let Some((got, request)) = got {
            assert_eq!(got.as_deref(), Some(packed.as_slice()), "{t:?}");
            assert!(!request.to_ascii_lowercase().contains("accept-encoding"), "{t:?} {request}");
        }
    });
}
