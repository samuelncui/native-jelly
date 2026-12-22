//! The one content coding the app asks a server for, and how a response head names one.

/// The one request header line that asks a server for a compressed answer. Both transports report
/// the answer's [`ContentCoding`] to a caller that sent it; neither decompresses.
pub const ACCEPT_GZIP: &str = "Accept-Encoding: gzip";

/// What the `Content-Encoding` lines of a response head name, taken together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum ContentCoding {
    /// No line, or `identity`.
    #[default]
    Identity = 0,
    Gzip,
    /// Anything else, including a second coding on top of gzip.
    Other,
}

impl ContentCoding {
    /// Fold in one response head line; lines other than `Content-Encoding` change nothing.
    pub(crate) fn with_header_line(self, line: &[u8]) -> Self {
        let Some(colon) = line.iter().position(|&b| b == b':') else { return self };
        if !line[..colon].eq_ignore_ascii_case(b"content-encoding") {
            return self;
        }
        let value = line[colon + 1..].trim_ascii();
        if value.is_empty() || value.eq_ignore_ascii_case(b"identity") {
            self
        } else if self == Self::Identity && value.eq_ignore_ascii_case(b"gzip") {
            Self::Gzip
        } else {
            Self::Other
        }
    }
}
