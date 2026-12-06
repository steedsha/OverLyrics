//! Shared HTTP transport contract used by platform implementations and engine providers.

use std::fmt;

/// The browser UA sent with lyric and metadata requests when the caller does not override it.
pub const DEFAULT_UA: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) \
     Chrome/126.0.0.0 Safari/537.36";

/// Minimum byte length for a downloaded motion-cover MP4 to be treated as valid.
pub const MIN_MOTION_ASSET_BYTES: u64 = 50_000;

/// One outgoing HTTP request.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// Already-encoded body bytes (form or JSON).
    pub body: Option<Vec<u8>>,
    pub timeout_ms: u64,
}

impl HttpRequest {
    pub fn get(url: impl Into<String>, timeout_ms: u64) -> Self {
        Self {
            method: "GET".to_string(),
            url: url.into(),
            headers: Vec::new(),
            body: None,
            timeout_ms,
        }
    }

    pub fn post(url: impl Into<String>, body: impl Into<Vec<u8>>, timeout_ms: u64) -> Self {
        Self {
            method: "POST".to_string(),
            url: url.into(),
            headers: Vec::new(),
            body: Some(body.into()),
            timeout_ms,
        }
    }

    pub fn header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.headers.push((name.into(), value.into()));
        self
    }

    /// True when this request already names the header (case-insensitive).
    pub fn has_header(&self, name: &str) -> bool {
        self.headers
            .iter()
            .any(|(n, _)| n.eq_ignore_ascii_case(name))
    }
}

/// A response as the transport hands it back. The body stays bytes because two
/// providers return KRC/QRC ciphertext that is not UTF-8 JSON.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: String,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

/// Why a request produced no usable body.
#[derive(Debug)]
pub enum HttpError {
    /// The budget expired: reported as `请求超时` so a caller can distinguish a
    /// slow network from a refused connection.
    Timeout,
    /// Non-2xx. The LRCLIB adapter retries exactly the 5xx family.
    Status(u16),
    /// Connection, DNS, TLS or header failure.
    Transport(String),
    /// `200` with a body that is not JSON, or JSON of the wrong shape.
    Json(String),
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout => write!(f, "请求超时"),
            Self::Status(status) => write!(f, "HTTP {status}"),
            Self::Transport(reason) => write!(f, "{reason}"),
            Self::Json(reason) => write!(f, "{reason}"),
        }
    }
}

impl std::error::Error for HttpError {}

impl HttpError {
    /// `HTTP 5xx` — the one condition LRCLIB retries.
    pub fn is_server_error(&self) -> bool {
        matches!(self, Self::Status(status) if (500..600).contains(status))
    }
}

/// A blocking HTTP client. Implementations must be safe to call from several
/// threads at once: the search service fans out across providers.
pub trait Transport: Send + Sync {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, HttpError>;
}
