//! Blocking HTTP with ureq + rustls: kishi's User-Agent, retries for 429/5xx/connection
//! errors (at most 2, with backoff and `retry-after`), streaming bodies, and errors
//! reduced to one line.

use std::io::Read;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::Value;

use crate::{Error, Result};

pub fn user_agent() -> String {
    format!("kishi/{}", crate::VERSION)
}

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .user_agent(user_agent())
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(180)))
        .max_redirects(3)
        .build()
        .new_agent()
});

pub const MAX_RETRIES: u32 = 2;

#[derive(Clone, Debug)]
pub struct Request {
    pub method: &'static str,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

impl Request {
    pub fn get(url: impl Into<String>) -> Self {
        Self { method: "GET", url: url.into(), headers: Vec::new(), body: None }
    }
    pub fn post_json(url: impl Into<String>, body: &Value) -> Self {
        Self {
            method: "POST",
            url: url.into(),
            headers: vec![("content-type".into(), "application/json".into())],
            body: Some(serde_json::to_vec(body).expect("serialize body")),
        }
    }
    pub fn post_form(url: impl Into<String>, fields: &[(&str, &str)]) -> Self {
        let body = fields
            .iter()
            .map(|(k, v)| format!("{}={}", form_encode(k), form_encode(v)))
            .collect::<Vec<_>>()
            .join("&");
        Self {
            method: "POST",
            url: url.into(),
            headers: vec![("content-type".into(), "application/x-www-form-urlencoded".into())],
            body: Some(body.into_bytes()),
        }
    }
    pub fn header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_string(), value.into()));
        self
    }
}

/// `application/x-www-form-urlencoded` / query-string encoding of one component.
pub fn form_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn form_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                match u8::from_str_radix(std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub struct Response {
    pub status: u16,
    headers: Vec<(String, String)>,
    body: ureq::Body,
}

impl Response {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn reader(self) -> impl Read {
        self.body.into_reader()
    }
    pub fn text(mut self) -> Result<String> {
        self.body
            .with_config()
            .limit(20 * 1024 * 1024)
            .read_to_string()
            .map_err(|e| Error::new(format!("couldn't read the response: {e}")))
    }
    pub fn json(self) -> Result<Value> {
        let text = self.text()?;
        serde_json::from_str(&text).map_err(|e| Error::new(format!("unexpected response ({e})")))
    }
}

/// A failed request: the status (if any) and the body, for provider-specific mapping.
#[derive(Debug)]
pub struct Failure {
    pub status: Option<u16>,
    pub body: String,
    pub message: String,
}

impl Failure {
    /// The message the server put in its JSON error body, if there is one.
    pub fn server_message(&self) -> Option<String> {
        server_message(&self.body)
    }
    pub fn error_code(&self) -> Option<String> {
        let v: Value = serde_json::from_str(&self.body).ok()?;
        let e = v.get("error").unwrap_or(&v);
        e.get("code").or_else(|| e.get("type")).and_then(Value::as_str).map(str::to_string)
    }
}

pub fn server_message(body: &str) -> Option<String> {
    let v: Value = serde_json::from_str(body).ok()?;
    let candidates = [
        v.pointer("/error/message"),
        v.get("error").filter(|e| e.is_string()),
        v.get("message"),
        v.get("detail"),
        v.pointer("/0/error/message"),
    ];
    candidates.into_iter().flatten().find_map(message_text).map(|s| one_line(&s, 200))
}

/// A string, or a list of validation errors (`[{"msg": …}]`) joined with "; ".
fn message_text(m: &Value) -> Option<String> {
    if let Some(s) = m.as_str() {
        return Some(s.to_string());
    }
    let parts: Vec<&str> =
        m.as_array()?.iter().filter_map(|e| e.as_str().or_else(|| e.get("msg")?.as_str()).or_else(|| e.get("message")?.as_str())).collect();
    (!parts.is_empty()).then(|| parts.join("; "))
}

/// Collapse whitespace and cut to `max` chars.
pub fn one_line(s: &str, max: usize) -> String {
    let joined = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if joined.chars().count() > max {
        format!("{}…", joined.chars().take(max).collect::<String>())
    } else {
        joined
    }
}

fn retryable_status(s: u16) -> bool {
    s == 429 || s == 408 || (500..=599).contains(&s)
}

/// Seconds from a `retry-after` header (delta-seconds only; dates are ignored), capped.
fn retry_after(value: Option<&str>) -> Option<Duration> {
    let secs: f64 = value?.trim().parse().ok()?;
    (secs >= 0.).then(|| Duration::from_secs_f64(secs.min(20.)))
}

fn sleep_unless_cancelled(d: Duration, cancel: Option<&AtomicBool>) -> bool {
    let step = Duration::from_millis(50);
    let mut left = d;
    while !left.is_zero() {
        if cancel.is_some_and(|c| c.load(Ordering::SeqCst)) {
            return false;
        }
        let s = left.min(step);
        std::thread::sleep(s);
        left -= s;
    }
    true
}

/// Backoff for retry `n` (0-based) when the server gives no `retry-after`.
/// `KISHI_HTTP_BACKOFF_MS` overrides the base (tests use a few ms).
fn backoff(n: u32) -> Duration {
    let base: u64 = std::env::var("KISHI_HTTP_BACKOFF_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(600);
    Duration::from_millis(base * 2u64.pow(n))
}

fn transport_message(e: &ureq::Error) -> String {
    match e {
        ureq::Error::HostNotFound => "couldn't find the server (check the address or your connection)".into(),
        ureq::Error::ConnectionFailed => "couldn't connect to the server".into(),
        ureq::Error::Timeout(_) => "the server took too long to answer".into(),
        ureq::Error::Io(io) if io.kind() == std::io::ErrorKind::ConnectionRefused => {
            "the server refused the connection".into()
        }
        other => one_line(&other.to_string(), 160),
    }
}

fn transport_retryable(e: &ureq::Error) -> bool {
    matches!(e, ureq::Error::ConnectionFailed | ureq::Error::Timeout(_) | ureq::Error::Io(_))
}

fn run_once(req: &Request) -> std::result::Result<Response, ureq::Error> {
    let mut builder = ureq::http::Request::builder().method(req.method).uri(&req.url);
    for (k, v) in &req.headers {
        builder = builder.header(k.as_str(), v.as_str());
    }
    let request = builder.body(req.body.clone().unwrap_or_default()).map_err(ureq::Error::Http)?;
    let response = AGENT.run(request)?;
    let status = response.status().as_u16();
    let headers = response
        .headers()
        .iter()
        .map(|(k, v)| (k.as_str().to_string(), v.to_str().unwrap_or_default().to_string()))
        .collect();
    Ok(Response { status, headers, body: response.into_body() })
}

/// Send with retries. A non-2xx final status becomes a [`Failure`] with the body read.
pub fn send(req: &Request, cancel: Option<&AtomicBool>) -> std::result::Result<Response, Failure> {
    let mut attempt = 0;
    loop {
        match run_once(req) {
            Ok(resp) if (200..300).contains(&resp.status) => return Ok(resp),
            Ok(resp) => {
                let status = resp.status;
                if retryable_status(status) && attempt < MAX_RETRIES {
                    let wait = retry_after(resp.header("retry-after")).unwrap_or_else(|| backoff(attempt));
                    crate::debug!("HTTP {status} from {}; retrying in {wait:?}", req.url);
                    drop(resp);
                    if !sleep_unless_cancelled(wait, cancel) {
                        return Err(Failure { status: None, body: String::new(), message: "aborted".into() });
                    }
                    attempt += 1;
                    continue;
                }
                let body = resp.text().unwrap_or_default();
                let message = server_message(&body).unwrap_or_else(|| format!("HTTP {status}"));
                return Err(Failure { status: Some(status), body, message });
            }
            Err(e) => {
                if transport_retryable(&e) && attempt < MAX_RETRIES {
                    crate::debug!("request to {} failed ({e}); retrying", req.url);
                    if !sleep_unless_cancelled(backoff(attempt), cancel) {
                        return Err(Failure { status: None, body: String::new(), message: "aborted".into() });
                    }
                    attempt += 1;
                    continue;
                }
                return Err(Failure { status: None, body: String::new(), message: transport_message(&e) });
            }
        }
    }
}

/// The generic one-line error for a provider request. Providers map their special cases
/// first and fall back to this.
pub fn error_line(provider: &str, model: Option<&str>, f: &Failure) -> String {
    let msg = f.server_message();
    match f.status {
        None => format!("{provider}: {}", f.message),
        Some(401) => format!("{provider} rejected the key (401). Check it in settings."),
        Some(403) => match msg {
            Some(m) => format!("{provider}: access denied: {m}"),
            None => format!("{provider}: access denied (403)"),
        },
        Some(404) if model.is_some() && msg.as_deref().is_none_or(|m| m.to_lowercase().contains("model")) => {
            format!("This key has no access to {} on {provider}", model.unwrap())
        }
        Some(429) => format!("Rate limited by {provider}. Try again in a moment."),
        Some(s) => match msg {
            Some(m) => format!("{provider}: {m} ({s})"),
            None => format!("{provider}: HTTP {s}"),
        },
    }
}

/// GET a JSON document (used for model lists and discovery).
pub fn get_json(req: Request) -> std::result::Result<Value, Failure> {
    let resp = send(&req, None)?;
    resp.json().map_err(|e| Failure { status: None, body: String::new(), message: e.0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_round_trip() {
        let s = "a b&c=d/é+";
        assert_eq!(form_decode(&form_encode(s)), s);
        assert_eq!(form_encode("openid profile"), "openid%20profile");
        assert_eq!(form_decode("a+b%2Fc"), "a b/c");
    }

    #[test]
    fn server_message_shapes() {
        assert_eq!(server_message(r#"{"error":{"message":"bad  key\n"}}"#).unwrap(), "bad key");
        assert_eq!(server_message(r#"{"error":"nope"}"#).unwrap(), "nope");
        assert_eq!(server_message(r#"{"type":"error","error":{"type":"x","message":"m"}}"#).unwrap(), "m");
        let inception = r#"{"error":{"message":[{"type":"value_error","msg":"Value error, bad effort"}],"code":"invalid_request_error"}}"#;
        assert_eq!(server_message(inception).unwrap(), "Value error, bad effort");
        assert!(server_message("<html>").is_none());
    }

    #[test]
    fn retry_after_parsing() {
        assert_eq!(retry_after(Some("2")), Some(Duration::from_secs(2)));
        assert_eq!(retry_after(Some("999")), Some(Duration::from_secs(20)));
        assert_eq!(retry_after(Some("Wed, 21 Oct 2015 07:28:00 GMT")), None);
    }

    #[test]
    fn error_lines() {
        let f = |status, body: &str| Failure { status: Some(status), body: body.into(), message: String::new() };
        assert!(error_line("Inception", None, &f(401, "{}")).contains("rejected the key"));
        assert!(error_line("X", Some("m1"), &f(404, r#"{"error":{"message":"model not found"}}"#)).contains("no access to m1"));
        assert!(error_line("X", None, &f(429, "")).starts_with("Rate limited"));
        assert_eq!(error_line("X", None, &f(400, r#"{"error":{"message":"bad"}}"#)), "X: bad (400)");
    }
}
