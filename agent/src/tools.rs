//! The agent's tools. Read-only by construction: there is no write tool
//! and no shell. Every path is canonicalized and must stay inside the project folder.

use std::fmt::Write as _;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::message::{ToolCall, ToolSpec};

pub const READ_MAX_LINES: usize = 400;
pub const READ_MAX_BYTES: usize = 50 * 1024;
pub const LIST_MAX: usize = 300;
pub const SEARCH_MAX: usize = 100;
const SEARCH_MAX_FILE_BYTES: u64 = 1024 * 1024;
const WALK_MAX_FILES: usize = 20_000;

pub const PROPOSE_REPLACEMENT: &str = "propose_replacement";

fn file_tools() -> Vec<ToolSpec> {
    vec![
        ToolSpec {
            name: "read_file",
            description: "Read a text file from the learner's project. Returns numbered lines. \
                          Paths are relative to the project folder.",
            schema: json!({
                "type": "object",
                "properties": {
                    "path": {"type": "string", "description": "File path relative to the project folder"},
                    "offset": {"type": ["integer", "null"], "description": "First line to read (1-based); null for the start"},
                    "limit": {"type": ["integer", "null"], "description": "Number of lines (at most 400); null for the default"}
                },
                "required": ["path", "offset", "limit"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "list_files",
            description: "List files in the learner's project (gitignored files are skipped).",
            schema: json!({
                "type": "object",
                "properties": {
                    "glob": {"type": ["string", "null"], "description": "Optional glob such as \"src/**/*.rs\"; null for all files"}
                },
                "required": ["glob"],
                "additionalProperties": false
            }),
        },
        ToolSpec {
            name: "search",
            description: "Search the learner's project for a regular expression. Returns matching \
                          lines as path:line: text.",
            schema: json!({
                "type": "object",
                "properties": {
                    "pattern": {"type": "string", "description": "Regular expression (Rust regex syntax)"},
                    "glob": {"type": ["string", "null"], "description": "Optional glob to limit the files; null for all"}
                },
                "required": ["pattern", "glob"],
                "additionalProperties": false
            }),
        },
    ]
}

fn replacement_tool() -> ToolSpec {
    ToolSpec {
        name: PROPOSE_REPLACEMENT,
        description: "Offer a drop-in replacement for the learner's exact selection. Call it only when \
                      the learner asked for a fix and the fix replaces exactly the selected text. Keep \
                      the selection's original indentation. At most once per answer.",
        schema: json!({
            "type": "object",
            "properties": {
                "text": {"type": "string", "description": "The full replacement for the selected text"}
            },
            "required": ["text"],
            "additionalProperties": false
        }),
    }
}

/// The tools offered for a request: file tools only with a project attached;
/// `propose_replacement` only when there is a selection to replace.
pub fn specs(has_project: bool, has_selection: bool) -> Vec<ToolSpec> {
    let mut v = if has_project { file_tools() } else { Vec::new() };
    if has_selection {
        v.push(replacement_tool());
    }
    v
}

/// The project folder the file tools are confined to.
pub struct Sandbox {
    root: PathBuf,
}

impl Sandbox {
    pub fn new(root: &Path) -> std::io::Result<Self> {
        Ok(Self { root: root.canonicalize()? })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Resolve a model-supplied path; `..`, absolute paths outside and symlinks that lead
    /// out of the project are rejected.
    pub fn resolve(&self, path: &str) -> Result<PathBuf, String> {
        let p = Path::new(path.trim());
        let joined = if p.is_absolute() { p.to_path_buf() } else { self.root.join(p) };
        let canon = joined.canonicalize().map_err(|_| format!("{path}: no such file in the project"))?;
        if !canon.starts_with(&self.root) {
            return Err(format!("{path}: outside the project folder"));
        }
        Ok(canon)
    }

    /// The path relative to the project, with `/` between parts on every system, so the
    /// model sees and sends back the same form everywhere (Windows accepts `/` too).
    fn rel(&self, p: &Path) -> String {
        let rel = p.strip_prefix(&self.root).unwrap_or(p);
        rel.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
    }

    fn walk(&self, glob: Option<&str>) -> Result<impl Iterator<Item = PathBuf> + '_, String> {
        let matcher = match glob.filter(|g| !g.trim().is_empty()) {
            Some(g) => Some(
                globset::GlobBuilder::new(g.trim().trim_start_matches("./"))
                    .literal_separator(false)
                    .build()
                    .map_err(|e| format!("invalid glob: {e}"))?
                    .compile_matcher(),
            ),
            None => None,
        };
        let walk = ignore::WalkBuilder::new(&self.root).follow_links(false).require_git(false).sort_by_file_name(|a, b| a.cmp(b)).build();
        Ok(walk
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
            .take(WALK_MAX_FILES)
            .map(|e| e.into_path())
            .filter(move |p| matcher.as_ref().is_none_or(|m| m.is_match(self.rel(p)) || p.file_name().is_some_and(|n| m.is_match(n)))))
    }

    pub fn read_file(&self, path: &str, offset: Option<usize>, limit: Option<usize>) -> Result<String, String> {
        let p = self.resolve(path)?;
        if p.is_dir() {
            return Err(format!("{path} is a folder; use list_files"));
        }
        let mut bytes = Vec::new();
        std::fs::File::open(&p).and_then(|f| f.take(8 * 1024 * 1024).read_to_end(&mut bytes)).map_err(|e| format!("{path}: {e}"))?;
        if bytes.iter().take(8192).any(|&b| b == 0) {
            return Err(format!("{path} is a binary file"));
        }
        let text = String::from_utf8_lossy(&bytes);
        let start = offset.unwrap_or(1).max(1);
        let limit = limit.unwrap_or(READ_MAX_LINES).clamp(1, READ_MAX_LINES);
        let total = text.lines().count();
        let mut out = String::new();
        let mut shown = 0;
        for (i, line) in text.lines().enumerate().skip(start - 1).take(limit) {
            if out.len() + line.len() > READ_MAX_BYTES {
                let _ = writeln!(out, "[cut at {} KB]", READ_MAX_BYTES / 1024);
                break;
            }
            let _ = writeln!(out, "{:>5}  {}", i + 1, line);
            shown += 1;
        }
        let end = start - 1 + shown;
        if total == 0 {
            out.push_str("[empty file]\n");
        } else if end < total {
            let _ = writeln!(out, "[lines {start}-{end} of {total}; use offset to read more]");
        }
        Ok(out)
    }

    pub fn list_files(&self, glob: Option<&str>) -> Result<String, String> {
        let mut out = String::new();
        let mut n = 0;
        for p in self.walk(glob)? {
            if n == LIST_MAX {
                let _ = writeln!(out, "[more files not shown; narrow the glob]");
                break;
            }
            let _ = writeln!(out, "{}", self.rel(&p));
            n += 1;
        }
        if n == 0 {
            out.push_str("[no files]\n");
        }
        Ok(out)
    }

    pub fn search(&self, pattern: &str, glob: Option<&str>) -> Result<String, String> {
        let re = regex::RegexBuilder::new(pattern)
            .size_limit(1 << 20)
            .build()
            .or_else(|_| regex::Regex::new(&regex::escape(pattern)))
            .map_err(|e| format!("invalid pattern: {e}"))?;
        let mut out = String::new();
        let mut n = 0;
        'files: for p in self.walk(glob)? {
            if std::fs::metadata(&p).map(|m| m.len() > SEARCH_MAX_FILE_BYTES).unwrap_or(true) {
                continue;
            }
            let Ok(bytes) = std::fs::read(&p) else { continue };
            if bytes.iter().take(8192).any(|&b| b == 0) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            for (i, line) in text.lines().enumerate() {
                if re.is_match(line) {
                    if n == SEARCH_MAX {
                        let _ = writeln!(out, "[more matches not shown]");
                        break 'files;
                    }
                    let shown: String = line.chars().take(240).collect();
                    let _ = writeln!(out, "{}:{}: {}", self.rel(&p), i + 1, shown.trim_end());
                    n += 1;
                }
            }
        }
        if n == 0 {
            out.push_str("[no matches]\n");
        }
        Ok(out)
    }
}

fn opt_str<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}
fn opt_usize(args: &Value, key: &str) -> Option<usize> {
    args.get(key).and_then(Value::as_u64).map(|v| v as usize)
}

/// Run a read-only tool call. `propose_replacement` is handled by the session.
pub fn run(sandbox: Option<&Sandbox>, call: &ToolCall) -> Result<String, String> {
    let args = call.args()?;
    let Some(sb) = sandbox else {
        return Err(format!("{}: no project is attached, so file tools aren't available", call.name));
    };
    match call.name.as_str() {
        "read_file" => {
            let path = opt_str(&args, "path").ok_or("read_file needs a path")?;
            sb.read_file(path, opt_usize(&args, "offset"), opt_usize(&args, "limit"))
        }
        "list_files" => sb.list_files(opt_str(&args, "glob")),
        "search" => {
            let pattern = opt_str(&args, "pattern").ok_or("search needs a pattern")?;
            sb.search(pattern, opt_str(&args, "glob"))
        }
        other => Err(format!("unknown tool {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> (tempdir::Dir, Sandbox) {
        let d = tempdir::Dir::new("tools");
        let r = d.path();
        std::fs::create_dir_all(r.join("src")).unwrap();
        std::fs::create_dir_all(r.join("target")).unwrap();
        std::fs::write(r.join(".gitignore"), "target/\n*.log\n").unwrap();
        std::fs::write(r.join("src/main.rs"), "fn main() {\n    let task = args[2];\n}\n").unwrap();
        std::fs::write(r.join("target/out.rs"), "let task = hidden;\n").unwrap();
        std::fs::write(r.join("debug.log"), "let task = log;\n").unwrap();
        std::fs::write(r.join("big.txt"), (1..=1000).map(|i| format!("line {i}\n")).collect::<String>()).unwrap();
        std::fs::create_dir_all(r.join(".git")).unwrap();
        let sb = Sandbox::new(r).unwrap();
        (d, sb)
    }

    #[test]
    fn rejects_paths_outside() {
        let (d, sb) = project();
        assert!(sb.resolve("../").unwrap_err().contains("outside"));
        assert!(sb.resolve("src/../../").unwrap_err().contains("outside"));
        assert!(sb.resolve("/etc/hostname").is_err());
        let outside = tempdir::Dir::new("outside");
        std::fs::write(outside.path().join("secret"), "s").unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(outside.path().join("secret"), d.path().join("link")).unwrap();
            assert!(sb.resolve("link").unwrap_err().contains("outside"));
            assert!(sb.read_file("link", None, None).is_err());
        }
        let inside = d.path().join("src/main.rs");
        assert!(sb.resolve(inside.to_str().unwrap()).is_ok());
    }

    #[test]
    fn read_file_numbers_and_caps() {
        let (_d, sb) = project();
        let out = sb.read_file("src/main.rs", None, None).unwrap();
        assert!(out.contains("    2      let task = args[2];"), "{out}");
        let big = sb.read_file("big.txt", None, Some(5000)).unwrap();
        assert_eq!(big.lines().filter(|l| l.contains("line ")).count(), READ_MAX_LINES);
        assert!(big.contains("[lines 1-400 of 1000"));
        let mid = sb.read_file("big.txt", Some(998), None).unwrap();
        assert!(mid.contains("  998  line 998") && mid.contains(" 1000  line 1000"));
    }

    #[test]
    fn list_and_search_respect_gitignore() {
        let (_d, sb) = project();
        let list = sb.list_files(None).unwrap();
        assert!(list.contains("src/main.rs"));
        assert!(!list.contains("target/out.rs") && !list.contains("debug.log"));
        let hits = sb.search("let task", None).unwrap();
        assert_eq!(hits.trim(), "src/main.rs:2:     let task = args[2];");
        assert!(sb.list_files(Some("*.rs")).unwrap().contains("src/main.rs"));
        assert!(sb.list_files(Some("*.py")).unwrap().contains("[no files]"));
        // an invalid regex falls back to a literal search
        assert!(sb.search("args[2", None).unwrap().contains("src/main.rs:2"));
    }

    #[test]
    fn search_cap() {
        let (_d, sb) = project();
        let out = sb.search("line", Some("big.txt")).unwrap();
        assert_eq!(out.lines().count(), SEARCH_MAX + 1);
        assert!(out.ends_with("[more matches not shown]\n"));
    }

    #[test]
    fn no_project_no_file_tools() {
        let names: Vec<_> = specs(false, true).iter().map(|t| t.name).collect();
        assert_eq!(names, vec![PROPOSE_REPLACEMENT]);
        assert!(specs(false, false).is_empty());
        assert_eq!(specs(true, true).len(), 4);
        let call = ToolCall { id: "1".into(), name: "read_file".into(), arguments: r#"{"path":"x"}"#.into() };
        assert!(run(None, &call).unwrap_err().contains("no project"));
    }

    #[test]
    fn schemas_are_strict_compatible() {
        for t in specs(true, true) {
            let props = t.schema["properties"].as_object().unwrap();
            let req: Vec<_> = t.schema["required"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
            assert_eq!(props.len(), req.len(), "{}", t.name);
            assert!(props.keys().all(|k| req.contains(&k.as_str())));
            assert_eq!(t.schema["additionalProperties"], false);
        }
    }
}

/// A tiny temporary-directory helper for tests (no extra dependency).
#[cfg(test)]
pub(crate) mod tempdir {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};

    pub struct Dir(PathBuf);
    static N: AtomicU32 = AtomicU32::new(0);

    impl Dir {
        pub fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("kishi-test-{tag}-{}-{}", std::process::id(), N.fetch_add(1, Ordering::SeqCst)));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        pub fn path(&self) -> &Path {
            &self.0
        }
    }
    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
