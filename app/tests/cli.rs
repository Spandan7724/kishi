//! kishi end to end, without a desktop, credentials or the network: the shipped binary
//! refuses commands, and `kishi-dev` answers from scripts and from a local mock server
//! standing in for an OpenAI-compatible endpoint.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn script(name: &str) -> String {
    repo().join("tests/fixtures").join(name).to_string_lossy().into_owned()
}

/// A fresh, empty kishi home for one test.
struct Home(PathBuf);

impl Home {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!("kishi-cli-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("config")).unwrap();
        Home(dir)
    }

    fn config(&self, toml: &str) {
        std::fs::write(self.0.join("config/config.toml"), toml).unwrap();
    }

    fn cache(&self) -> String {
        std::fs::read_to_string(self.0.join("cache/models.json")).unwrap_or_default()
    }

    fn kishi(&self, args: &[&str]) -> Output {
        self.run(env!("CARGO_BIN_EXE_kishi-dev"), args)
    }

    fn run(&self, exe: &str, args: &[&str]) -> Output {
        let mut cmd = Command::new(exe);
        cmd.args(args).env("KISHI_HOME", &self.0).env("KISHI_NO_KEYRING", "1").env("KISHI_HTTP_BACKOFF_MS", "1");
        for (k, _) in std::env::vars() {
            if k.ends_with("_API_KEY") || k == "KISHI_SCRIPT" || k == "KISHI_DEBUG" {
                cmd.env_remove(k);
            }
        }
        cmd.output().unwrap()
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// Serves `/v1/models` and `/v1/chat/completions` (a recorded stream) until dropped. Every
/// request must carry the key `api_key_cmd` prints (`test-key`), or it gets a 401.
struct MockServer {
    port: u16,
    requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
}

impl MockServer {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let seen = requests.clone();
        let stream_body = std::fs::read_to_string(repo().join("agent/tests/fixtures/chat/text.sse")).unwrap();
        std::thread::spawn(move || {
            for conn in listener.incoming() {
                let Ok(mut conn) = conn else { continue };
                let mut reader = BufReader::new(conn.try_clone().unwrap());
                let mut head = String::new();
                let mut len = 0;
                let mut auth = String::new();
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap_or(0);
                    }
                    if line.to_ascii_lowercase().starts_with("authorization:") {
                        auth = line["authorization:".len()..].trim().to_string();
                    }
                    head.push_str(&line);
                }
                let mut body = vec![0; len];
                let _ = reader.read_exact(&mut body);
                let request_line = head.lines().next().unwrap_or_default().to_string();
                if request_line == "GET /quit HTTP/1.1" {
                    break;
                }
                seen.lock().unwrap().push(format!("{request_line} {}", String::from_utf8_lossy(&body)));
                if auth != "Bearer test-key" {
                    let payload = r#"{"error":{"message":"missing or wrong API key"}}"#;
                    let _ = write!(
                        conn,
                        "HTTP/1.1 401 Unauthorized\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
                        payload.len()
                    );
                    continue;
                }
                let (ctype, payload) = if request_line.starts_with("GET /v1/models") {
                    ("application/json", r#"{"object":"list","data":[{"id":"mock-large"},{"id":"mock-small"}]}"#.to_string())
                } else {
                    ("text/event-stream", stream_body.clone())
                };
                let _ = write!(
                    conn,
                    "HTTP/1.1 200 OK\r\ncontent-type: {ctype}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{payload}",
                    payload.len()
                );
            }
        });
        MockServer { port, requests }
    }

    fn config(&self) -> String {
        format!(
            "model = \"mock/mock-large\"\n\n[[providers]]\nid = \"mock\"\nname = \"Mock\"\nbase_url = \"http://127.0.0.1:{}/v1\"\napi_key_cmd = \"echo test-key\"\n",
            self.port
        )
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        if let Ok(mut c) = std::net::TcpStream::connect(("127.0.0.1", self.port)) {
            let _ = c.write_all(b"GET /quit HTTP/1.1\r\n\r\n");
        }
    }
}

// ---------------------------------------------------------------- the shipped binary

#[test]
fn shipped_binary_has_no_command_line() {
    let home = Home::new();
    for args in [&["ask", "x"][..], &["models"], &["--help"], &["toggle"]] {
        let out = home.run(env!("CARGO_BIN_EXE_kishi"), args);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(stderr(&out).starts_with("kishi has no command line."), "{args:?}: {}", stderr(&out));
        assert!(stdout(&out).is_empty());
    }
}

// ---------------------------------------------------------------- scripted answers

#[test]
fn ask_streams_a_scripted_explanation() {
    let home = Home::new();
    let out = home.kishi(&["ask", "--script", &script("explain.json"), "--selection", "args[2]", ""]);
    assert!(out.status.success(), "{}", stderr(&out));
    let text = stdout(&out);
    assert!(text.contains("`args[2]` reaches into the `args` Vec"), "{text}");
    assert!(text.trim_end().ends_with("[done completed]"), "{text}");
}

#[test]
fn ask_prints_a_proposed_replacement() {
    let home = Home::new();
    let out = home.kishi(&["ask", "--script", &script("replace.json"), "fix it"]);
    assert!(out.status.success(), "{}", stderr(&out));
    assert!(stdout(&out).contains("[replacement] REPLACED\n[done completed]"), "{}", stdout(&out));
}

#[test]
fn ask_error_is_one_line_and_fails() {
    let home = Home::new();
    let out = home.kishi(&["ask", "--script", &script("error.json"), "x"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stderr(&out).trim(), "kishi-dev: Rate limited by Inception. Try again in a moment.");
}

// ---------------------------------------------------------------- arguments and setup

#[test]
fn ask_help_and_unknown_options() {
    let home = Home::new();
    let help = home.kishi(&["ask", "--help"]);
    assert_eq!(help.status.code(), Some(1));
    assert!(stderr(&help).contains("usage: kishi-dev ask"), "{}", stderr(&help));
    let bad = home.kishi(&["ask", "--bogus", "x"]);
    assert!(stderr(&bad).contains("unknown option --bogus"), "{}", stderr(&bad));
}

#[test]
fn ask_without_a_model_says_how_to_pick_one() {
    let home = Home::new();
    let out = home.kishi(&["ask", "x"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stderr(&out).contains("no model chosen"), "{}", stderr(&out));
}

// ---------------------------------------------------------------- a custom endpoint over HTTP

#[test]
fn custom_endpoint_lists_models_and_answers() {
    let home = Home::new();
    let server = MockServer::start();
    home.config(&server.config());

    let models = home.kishi(&["models", "mock"]);
    assert!(models.status.success(), "{}", stderr(&models));
    assert_eq!(stdout(&models), "# Mock (mock): 2 models\nmock/mock-large\nmock/mock-small\n");
    assert!(home.cache().contains("mock-large"));

    let ask = home.kishi(&["ask", "--selection", "args[2]", ""]);
    assert!(ask.status.success(), "{}", stderr(&ask));
    assert_eq!(stdout(&ask), "`args[2]` moves it.\n[done completed]\n");
    let requests = server.requests.lock().unwrap().clone();
    let post = requests.iter().find(|r| r.starts_with("POST /v1/chat/completions")).expect("a chat request");
    assert!(post.contains(r#""model":"mock-large""#) && post.contains(r#""stream":true"#), "{post}");
}

#[test]
fn failed_refresh_keeps_the_cached_list() {
    let home = Home::new();
    let server = MockServer::start();
    home.config(&server.config());
    assert!(home.kishi(&["models", "mock"]).status.success());
    let port = server.port;
    drop(server);
    std::thread::sleep(std::time::Duration::from_millis(100));

    // Same provider, nothing listening any more.
    home.config(&format!(
        "[[providers]]\nid = \"mock\"\nname = \"Mock\"\nbase_url = \"http://127.0.0.1:{port}/v1\"\napi_key_cmd = \"echo test-key\"\n"
    ));
    let out = home.kishi(&["models", "mock"]);
    let text = stdout(&out);
    assert!(text.contains("showing the cached list") && text.contains("mock/mock-large"), "{text}");
    assert!(home.cache().contains("mock-large"));
}
