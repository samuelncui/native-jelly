//! gzip for the Jellyfin API. A request asks by carrying [`nj_net::coding::ACCEPT_GZIP`]
//! (`Client::jf_send` adds it while the setting is on); the transports hand back the bytes as sent
//! and [`decoded`] turns them into the answer, one decoder for both.
use std::cell::RefCell;
use std::io::Read;
use std::time::{Duration, Instant};

use nj_net::coding::ContentCoding;
use serde::de::DeserializeOwned;

use super::{Origin, Reply};

/// The servers that have sent a compressed answer nobody can decode, for the rest of this run. What
/// gets one wrong, a server or a proxy, gets them all wrong.
static DAMAGED: std::sync::Mutex<Vec<Origin>> = std::sync::Mutex::new(Vec::new());

/// May a request to `origin` ask for a compressed answer?
pub(crate) fn worth_asking(origin: &Origin) -> bool {
    !DAMAGED.lock().unwrap_or_else(|e| e.into_inner()).contains(origin)
}

/// `origin` has just sent one that cannot be decoded. Said once in the log.
pub(super) fn give_up_on(origin: &Origin) {
    let mut damaged = DAMAGED.lock().unwrap_or_else(|e| e.into_inner());
    if !damaged.contains(origin) {
        damaged.push(origin.clone());
        nj_base::eventlog::log(&format!(
            "http: the compressed answers of {} cannot be read — no longer asking it for them", origin.log_form()));
    }
}

/// The most an API answer may decompress to. Uncompressed API answers carry no limit of their own;
/// this one keeps a small compressed answer from expanding without bound.
pub(super) const MAX_API_BYTES: usize = 64 * 1024 * 1024;

/// What one exchange cost, for the developer-build measurement line.
#[derive(Default)]
pub(super) struct Cost {
    pub coding: ContentCoding,
    /// Body bytes as received: compressed, without chunk framing.
    pub wire: usize,
    /// Request start to the last body byte.
    pub transfer: Duration,
    pub inflate: Duration,
}

/// Why an answer that was asked for in gzip cannot be used.
pub(super) enum Refused {
    /// A coding that was not asked for, or a truncated or damaged stream. A server or proxy that
    /// gets compression wrong does this, so asking again without it can still answer.
    Undecodable,
    /// More than `max` bytes of output, however it is sent.
    TooLarge,
}

/// `reply` with its body decompressed.
pub(super) fn decoded(mut reply: Reply, coding: ContentCoding, max: usize) -> Result<Reply, Refused> {
    // Nothing to decode: these statuses have no body, and the plaintext transport does not read
    // a refused request's.
    let bodyless = matches!(reply.status, 204 | 304) || !reply.ok();
    if reply.body.is_empty() && bodyless {
        return Ok(reply);
    }
    match coding {
        ContentCoding::Identity => Ok(reply),
        ContentCoding::Gzip => {
            reply.body = gunzip(&reply.body, max)?;
            Ok(reply)
        }
        ContentCoding::Other => {
            nj_base::eventlog::log("http: answer in a content coding that was not asked for");
            Err(Refused::Undecodable)
        }
    }
}

fn gunzip(packed: &[u8], max: usize) -> Result<Vec<u8>, Refused> {
    let mut out = Vec::new();
    // One byte past the ceiling tells an exactly-full answer from one that is too large. Reading
    // to the end is what checks each member's length and checksum.
    let read = flate2::bufread::MultiGzDecoder::new(packed)
        .take((max as u64).saturating_add(1))
        .read_to_end(&mut out);
    if let Err(e) = read {
        nj_base::eventlog::log(&format!("http: bad gzip answer — {e}"));
        return Err(Refused::Undecodable);
    }
    if out.len() > max {
        nj_base::eventlog::log("http: response exceeded body limit");
        return Err(Refused::TooLarge);
    }
    Ok(out)
}

/// Developer builds only: this thread's last API endpoint, which [`parse`] names.
const MEASURE: bool = cfg!(feature = "devtools");

thread_local! {
    static LAST_ENDPOINT: RefCell<String> = const { RefCell::new(String::new()) };
}

/// Log one API answer (developer builds). `path` is server-relative; its query is dropped, and
/// with it every credential.
pub(super) fn log_answer(method: &str, path: &str, reply: &Reply, cost: &Cost) {
    if !MEASURE {
        return;
    }
    let endpoint = path.split('?').next().unwrap_or(path);
    LAST_ENDPOINT.with(|e| endpoint.clone_into(&mut e.borrow_mut()));
    nj_base::eventlog::log(&format!(
        "api: {method} {endpoint} status={} gzip={} wire={} decoded={} ttlb_ms={:.1} inflate_ms={:.1}",
        reply.status,
        u8::from(cost.coding == ContentCoding::Gzip),
        cost.wire,
        reply.body.len(),
        ms(cost.transfer),
        ms(cost.inflate),
    ));
}

/// `serde_json::from_slice` for an API answer, timed in developer builds. Call it on the thread
/// that made the request.
pub(crate) fn parse<T: DeserializeOwned>(body: &[u8]) -> serde_json::Result<T> {
    if !MEASURE {
        return serde_json::from_slice(body);
    }
    let started = Instant::now();
    let parsed = serde_json::from_slice(body);
    let took = started.elapsed();
    LAST_ENDPOINT.with(|e| {
        nj_base::eventlog::log(&format!(
            "api: parse {} decoded={} parse_ms={:.1}",
            e.borrow(),
            body.len(),
            ms(took),
        ));
    });
    parsed
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}
