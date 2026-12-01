//! A tiny local HTTP/1.1 mock server for tests: routes by method + path to a handler,
//! records every request, and can stream a body in pieces.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug)]
pub struct Recorded {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Recorded {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_str(&self.body).expect("JSON body")
    }
    pub fn form(&self) -> Vec<(String, String)> {
        parse_query(&self.body)
    }
}

pub fn parse_query(q: &str) -> Vec<(String, String)> {
    q.split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (crate::http::form_decode(k), crate::http::form_decode(v))
        })
        .collect()
}

pub struct Reply {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    /// Body pieces, written with `gap` between them (for streaming tests).
    pub chunks: Vec<String>,
    pub gap: Duration,
}

impl Reply {
    pub fn json(status: u16, body: &str) -> Self {
        Self { status, headers: vec![("content-type".into(), "application/json".into())], chunks: vec![body.into()], gap: Duration::ZERO }
    }
    pub fn sse(body: &str) -> Self {
        Self { status: 200, headers: vec![("content-type".into(), "text/event-stream".into())], chunks: vec![body.into()], gap: Duration::ZERO }
    }
    pub fn sse_slow(chunks: Vec<String>, gap: Duration) -> Self {
        Self { status: 200, headers: vec![("content-type".into(), "text/event-stream".into())], chunks, gap }
    }
    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
}

type Handler = dyn Fn(&Recorded, usize) -> Reply + Send + Sync;

pub struct MockServer {
    pub base: String,
    pub requests: Arc<Mutex<Vec<Recorded>>>,
}

impl MockServer {
    /// `handler(request, n)` where `n` counts previous requests to the same path.
    pub fn start(handler: impl Fn(&Recorded, usize) -> Reply + Send + Sync + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests: Arc<Mutex<Vec<Recorded>>> = Arc::default();
        let reqs = requests.clone();
        let handler: Arc<Handler> = Arc::new(handler);
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let reqs = reqs.clone();
                let handler = handler.clone();
                std::thread::spawn(move || {
                    let _ = serve_one(stream, &reqs, &*handler);
                });
            }
        });
        Self { base, requests }
    }

    pub fn requests(&self) -> Vec<Recorded> {
        self.requests.lock().unwrap().clone()
    }
}

fn serve_one(stream: TcpStream, reqs: &Mutex<Vec<Recorded>>, handler: &Handler) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let mut parts = line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let path = parts.next().unwrap_or("").to_string();
        let mut headers = Vec::new();
        loop {
            let mut h = String::new();
            reader.read_line(&mut h)?;
            let h = h.trim_end();
            if h.is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                headers.push((k.trim().to_lowercase(), v.trim().to_string()));
            }
        }
        let len: usize = headers.iter().find(|(k, _)| k == "content-length").and_then(|(_, v)| v.parse().ok()).unwrap_or(0);
        let mut body = vec![0; len];
        reader.read_exact(&mut body)?;
        let rec = Recorded { method, path: path.clone(), headers, body: String::from_utf8_lossy(&body).into_owned() };
        let n = {
            let mut r = reqs.lock().unwrap();
            let n = r.iter().filter(|x| x.path == path).count();
            r.push(rec.clone());
            n
        };
        let reply = handler(&rec, n);
        let mut out = stream.try_clone()?;
        let reason = match reply.status {
            200 => "OK",
            400 => "Bad Request",
            401 => "Unauthorized",
            404 => "Not Found",
            429 => "Too Many Requests",
            _ => "Status",
        };
        let mut head = format!("HTTP/1.1 {} {reason}\r\nconnection: close\r\n", reply.status);
        for (k, v) in &reply.headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        if reply.chunks.len() == 1 {
            head.push_str(&format!("content-length: {}\r\n\r\n", reply.chunks[0].len()));
            out.write_all(head.as_bytes())?;
            out.write_all(reply.chunks[0].as_bytes())?;
        } else {
            head.push_str("transfer-encoding: chunked\r\n\r\n");
            out.write_all(head.as_bytes())?;
            for c in &reply.chunks {
                out.write_all(format!("{:x}\r\n{c}\r\n", c.len()).as_bytes())?;
                out.flush()?;
                std::thread::sleep(reply.gap);
            }
            out.write_all(b"0\r\n\r\n")?;
        }
        out.flush()?;
    }
    Ok(()) // one request per connection (`connection: close`)
}

/// Point kishi's data folders at a per-process temporary directory.
pub fn isolate() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("kishi-test-home-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        unsafe { std::env::set_var("KISHI_HOME", &dir) };
    });
}
