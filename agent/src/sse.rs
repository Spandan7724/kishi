//! A server-sent events parser following the WHATWG spec: `event:`/`data:` fields,
//! multi-line data, comments, and LF / CR / CRLF line endings, fed in arbitrary chunks.

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Event {
    /// The `event:` field; empty means the default type ("message").
    pub event: String,
    pub data: String,
}

impl Event {
    /// `data: [DONE]`, the end marker of OpenAI-style streams.
    pub fn is_done(&self) -> bool {
        self.data == "[DONE]"
    }
}

#[derive(Default)]
pub struct Parser {
    line: Vec<u8>,
    /// The previous chunk ended in `\r`; a `\n` at the start of the next one belongs to it.
    after_cr: bool,
    event: String,
    data: String,
    has_data: bool,
}

impl Parser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed bytes; complete events are pushed to `out`.
    pub fn feed(&mut self, bytes: &[u8], out: &mut Vec<Event>) {
        for &b in bytes {
            if self.after_cr {
                self.after_cr = false;
                if b == b'\n' {
                    continue;
                }
            }
            match b {
                b'\n' => self.end_line(out),
                b'\r' => {
                    self.end_line(out);
                    self.after_cr = true;
                }
                _ => self.line.push(b),
            }
        }
    }

    /// End of stream: a final event without a trailing blank line is dispatched too
    /// (lenient; some servers omit it before closing).
    pub fn finish(&mut self, out: &mut Vec<Event>) {
        if !self.line.is_empty() {
            self.end_line(out);
        }
        self.dispatch(out);
    }

    fn end_line(&mut self, out: &mut Vec<Event>) {
        let line = std::mem::take(&mut self.line);
        if line.is_empty() {
            self.dispatch(out);
            return;
        }
        let line = String::from_utf8_lossy(&line);
        if line.starts_with(':') {
            return; // comment
        }
        let (field, value) = match line.find(':') {
            Some(i) => {
                let v = &line[i + 1..];
                (&line[..i], v.strip_prefix(' ').unwrap_or(v))
            }
            None => (&line[..], ""),
        };
        match field {
            "event" => self.event = value.to_string(),
            "data" => {
                if self.has_data {
                    self.data.push('\n');
                }
                self.data.push_str(value);
                self.has_data = true;
            }
            _ => {} // id, retry and unknown fields are ignored
        }
    }

    fn dispatch(&mut self, out: &mut Vec<Event>) {
        if self.has_data {
            out.push(Event { event: std::mem::take(&mut self.event), data: std::mem::take(&mut self.data) });
        }
        self.event.clear();
        self.data.clear();
        self.has_data = false;
    }
}

/// Read events from a byte stream, calling `on_event` for each. Stops early (returning
/// `Ok(false)`) when `cancel` is set or `on_event` returns `false`; `Ok(true)` at EOF.
pub fn read_events<R: Read>(
    mut reader: R,
    cancel: &AtomicBool,
    mut on_event: impl FnMut(Event) -> crate::Result<bool>,
) -> crate::Result<bool> {
    let mut parser = Parser::new();
    let mut buf = [0u8; 8192];
    let mut events = Vec::new();
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(false);
        }
        let n = match reader.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(crate::Error::new(format!("the connection broke: {e}"))),
        };
        if n == 0 {
            parser.finish(&mut events);
        } else {
            parser.feed(&buf[..n], &mut events);
        }
        for ev in events.drain(..) {
            if cancel.load(Ordering::SeqCst) {
                return Ok(false);
            }
            if !on_event(ev)? {
                return Ok(false);
            }
        }
        if n == 0 {
            return Ok(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_chunks(chunks: &[&[u8]]) -> Vec<Event> {
        let mut p = Parser::new();
        let mut out = Vec::new();
        for c in chunks {
            p.feed(c, &mut out);
        }
        p.finish(&mut out);
        out
    }

    fn ev(event: &str, data: &str) -> Event {
        Event { event: event.into(), data: data.into() }
    }

    #[test]
    fn basic_and_named_events() {
        let out = parse_chunks(&[b"data: hello\n\nevent: ping\ndata: {}\n\n"]);
        assert_eq!(out, vec![ev("", "hello"), ev("ping", "{}")]);
    }

    #[test]
    fn split_at_every_byte() {
        let src = b"event: message_start\r\ndata: {\"a\":1}\r\n\r\ndata: x\n\n";
        let chunks: Vec<&[u8]> = src.chunks(1).collect();
        assert_eq!(parse_chunks(&chunks), vec![ev("message_start", "{\"a\":1}"), ev("", "x")]);
    }

    #[test]
    fn crlf_split_between_chunks() {
        let out = parse_chunks(&[b"data: a\r", b"\n\r", b"\ndata: b\r\n\r\n"]);
        assert_eq!(out, vec![ev("", "a"), ev("", "b")]);
    }

    #[test]
    fn bare_cr_line_endings() {
        assert_eq!(parse_chunks(&[b"data: a\r\rdata: b\r\r"]), vec![ev("", "a"), ev("", "b")]);
    }

    #[test]
    fn multi_line_data_and_comments() {
        let out = parse_chunks(&[b": keep-alive\ndata: one\ndata:two\ndata\n\n"]);
        assert_eq!(out, vec![ev("", "one\ntwo\n")]);
    }

    #[test]
    fn utf8_split_mid_character() {
        let s = "data: héllo ✓\n\n".as_bytes();
        let (a, b) = s.split_at(9); // inside "é"/"l" boundary region
        let out = parse_chunks(&[a, b]);
        assert_eq!(out, vec![ev("", "héllo ✓")]);
    }

    #[test]
    fn done_marker_and_missing_final_blank_line() {
        let out = parse_chunks(&[b"data: {\"x\":1}\n\ndata: [DONE]"]);
        assert_eq!(out.len(), 2);
        assert!(out[1].is_done());
    }

    #[test]
    fn event_without_data_is_not_dispatched() {
        assert!(parse_chunks(&[b"event: x\n\n"]).is_empty());
    }

    #[test]
    fn read_events_stops_on_cancel() {
        let cancel = AtomicBool::new(false);
        let mut seen = 0;
        let src: &[u8] = b"data: 1\n\ndata: 2\n\ndata: 3\n\n";
        let finished = read_events(src, &cancel, |_| {
            seen += 1;
            if seen == 2 {
                cancel.store(true, Ordering::SeqCst);
            }
            Ok(true)
        })
        .unwrap();
        assert!(!finished);
        assert_eq!(seen, 2);
    }
}
