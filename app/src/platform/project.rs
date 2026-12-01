//! Finding the coding project behind a selection, with methods that work for any app.
//! Tried in order, within a total budget of about 200 ms:
//! 1. the window process's working folders (deepest child first) → the project root
//! 2. file names in the window title → files with that name, confirmed by the selection
//! 3. the selection's most distinctive line → a literal search under the search roots
//! 4. the project found most recently (within 10 minutes), offered as optional context
//!
//! Only step 1 is Linux-specific (`/proc`).

#[cfg(target_os = "linux")]
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime};

use kishi_agent::{ProjectContext, ProjectHow};

pub const BUDGET: Duration = Duration::from_millis(200);
const RECENT_FOR: Duration = Duration::from_secs(10 * 60);
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024;

static RECENT: Mutex<Option<(ProjectContext, Instant)>> = Mutex::new(None);

pub fn home() -> PathBuf {
    std::env::home_dir().unwrap_or_else(|| PathBuf::from("/"))
}

/// The project root above `dir`: the nearest folder with `.git`, else the nearest with a
/// project manifest. Home and `/` are never projects.
pub fn project_root(dir: &Path, home: &Path) -> Option<PathBuf> {
    const MARKERS: [&str; 8] = ["Cargo.toml", "package.json", "pyproject.toml", "go.mod", "setup.py", "pom.xml", "build.gradle", "CMakeLists.txt"];
    let mut manifest = None;
    for d in dir.ancestors() {
        if d == home || d == Path::new("/") {
            break;
        }
        if d.join(".git").exists() {
            return Some(d.to_path_buf());
        }
        if manifest.is_none() && MARKERS.iter().any(|m| d.join(m).is_file()) {
            manifest = Some(d.to_path_buf());
        }
    }
    manifest
}

/// The working folders of `pid` and the processes below it, deepest first. Linux reads
/// them from `/proc`; other systems don't report them yet.
#[cfg(target_os = "linux")]
fn working_dirs(pid: i64) -> Vec<PathBuf> {
    descendants(pid).into_iter().chain(std::iter::once(pid)).filter_map(|p| std::fs::read_link(format!("/proc/{p}/cwd")).ok()).collect()
}

#[cfg(not(target_os = "linux"))]
fn working_dirs(_pid: i64) -> Vec<PathBuf> {
    Vec::new()
}

/// Process ids below `pid`, deepest first.
#[cfg(target_os = "linux")]
fn descendants(pid: i64) -> Vec<i64> {
    let mut parent: HashMap<i64, i64> = HashMap::new();
    if let Ok(dir) = std::fs::read_dir("/proc") {
        for e in dir.flatten() {
            let Some(p) = e.file_name().to_str().and_then(|s| s.parse::<i64>().ok()) else { continue };
            if let Ok(stat) = std::fs::read_to_string(format!("/proc/{p}/stat"))
                && let Some(after) = stat.rfind(')').map(|i| &stat[i + 2..])
                && let Some(pp) = after.split_whitespace().nth(1).and_then(|s| s.parse().ok())
            {
                parent.insert(p, pp);
            }
        }
    }
    let depth = |mut p: i64| {
        let mut d = 0;
        while p != pid {
            match parent.get(&p) {
                Some(&pp) if pp > 1 && d < 64 => {
                    p = pp;
                    d += 1;
                }
                _ => return None,
            }
        }
        Some(d)
    };
    let mut found: Vec<(usize, i64)> = parent.keys().filter_map(|&p| depth(p).filter(|d| *d > 0).map(|d| (d, p))).collect();
    found.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    found.into_iter().map(|(_, p)| p).collect()
}

/// Method 1: the working folders of the window's process and its children.
pub fn by_process(pid: i64, title: &str, home: &Path) -> Option<PathBuf> {
    if pid <= 1 {
        return None;
    }
    let mut roots: Vec<PathBuf> = Vec::new();
    for cwd in working_dirs(pid) {
        if let Some(root) = project_root(&cwd, home)
            && !roots.contains(&root)
        {
            roots.push(root);
        }
    }
    match roots.len() {
        0 => None,
        1 => roots.pop(),
        // Several projects under one process (one editor, several windows): keep the one
        // the title names, if any.
        _ => roots.into_iter().find(|r| r.file_name().is_some_and(|n| title_names(title, &n.to_string_lossy()))),
    }
}

fn title_names(title: &str, name: &str) -> bool {
    title.split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_' || c == '.')).any(|w| w == name)
}

/// File names in a window title (`main.rs`, `browser_test.py`), excluding things that
/// look like domains.
pub fn title_files(title: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for raw in title.split(|c: char| c.is_whitespace() || "—–|:()[]<>\"'·•,/\\".contains(c)) {
        let w = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '_');
        let Some((stem, ext)) = w.rsplit_once('.') else { continue };
        let ext_ok = (1..=6).contains(&ext.len()) && ext.chars().all(|c| c.is_ascii_alphanumeric()) && ext.chars().any(|c| c.is_ascii_lowercase());
        let domain = ["com", "org", "net", "io", "dev", "html", "ai", "app", "co"].contains(&ext) && !stem.contains('_');
        if !stem.is_empty() && ext_ok && !domain && !out.contains(&w.to_string()) {
            out.push(w.to_string());
        }
    }
    out
}

/// Where in `text` the selection starts (1-based line), matching on its first
/// non-empty line, trimmed.
pub fn line_of(text: &str, selection: &str) -> Option<usize> {
    let first = selection.lines().map(str::trim).find(|l| !l.is_empty())?;
    text.lines().position(|l| l.contains(first)).map(|i| i + 1)
}

fn walk(roots: &[PathBuf], deadline: Instant) -> impl Iterator<Item = PathBuf> + '_ {
    roots.iter().filter(|r| r.is_dir()).flat_map(move |r| {
        ignore::WalkBuilder::new(r)
            .max_depth(Some(10))
            .follow_links(false)
            .build()
            .take_while(move |_| Instant::now() < deadline)
            .filter_map(Result::ok)
            .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
            .map(|e| e.into_path())
    })
}

fn read_small(p: &Path) -> Option<String> {
    let meta = std::fs::metadata(p).ok()?;
    if meta.len() > MAX_FILE_BYTES {
        return None;
    }
    let bytes = std::fs::read(p).ok()?;
    if bytes.iter().take(4096).any(|&b| b == 0) {
        return None;
    }
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn mtime(p: &Path) -> SystemTime {
    std::fs::metadata(p).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH)
}

/// Method 2: a file named in the title, confirmed by the selection's content.
pub fn by_title(title: &str, selection: Option<&str>, roots: &[PathBuf], home: &Path, deadline: Instant) -> Option<ProjectContext> {
    let names = title_files(title);
    if names.is_empty() {
        return None;
    }
    let candidates: Vec<PathBuf> = walk(roots, deadline).filter(|p| p.file_name().is_some_and(|n| names.iter().any(|x| x.as_str() == n))).collect();
    if candidates.is_empty() {
        return None;
    }
    // Prefer files in a project the title names, then files containing the selection.
    let named = |p: &PathBuf| {
        project_root(p.parent().unwrap_or(p), home).and_then(|r| r.file_name().map(|n| title_names(title, &n.to_string_lossy()))).unwrap_or(false)
    };
    let mut confirmed: Vec<(PathBuf, usize)> = Vec::new();
    if let Some(sel) = selection {
        for p in &candidates {
            if let Some(line) = read_small(p).and_then(|t| line_of(&t, sel)) {
                confirmed.push((p.clone(), line));
            }
        }
    }
    let pick = if !confirmed.is_empty() {
        confirmed.sort_by_key(|(p, _)| (!named(p), std::cmp::Reverse(mtime(p))));
        let (p, line) = confirmed.swap_remove(0);
        (p, Some(line))
    } else {
        // Unsaved code: the most recently modified match.
        let mut c = candidates;
        c.sort_by_key(|p| (!named(p), std::cmp::Reverse(mtime(p))));
        (c.swap_remove(0), None)
    };
    let root = project_root(pick.0.parent()?, home)?;
    Some(ProjectContext { root, file: Some(pick.0), line: pick.1, how: ProjectHow::TitleFile })
}

/// The selection's most distinctive line: the longest one with enough real characters.
pub fn distinctive_line(selection: &str) -> Option<&str> {
    selection.lines().map(str::trim).filter(|l| l.chars().filter(|c| c.is_alphanumeric()).count() >= 8).max_by_key(|l| l.len())
}

fn looks_like_code(s: &str) -> bool {
    s.chars().any(|c| "(){}[];=<>&|".contains(c)) || s.contains("::") || s.contains("->") || s.contains("def ") || s.contains("fn ")
}

/// Method 3: search the search roots for the selection's most distinctive line.
pub fn by_content(selection: &str, roots: &[PathBuf], home: &Path, deadline: Instant) -> Option<ProjectContext> {
    if !looks_like_code(selection) {
        return None;
    }
    let needle = distinctive_line(selection)?;
    for p in walk(roots, deadline) {
        if let Some(text) = read_small(&p)
            && let Some(i) = text.lines().position(|l| l.contains(needle))
        {
            let root = project_root(p.parent()?, home)?;
            return Some(ProjectContext { root, file: Some(p), line: Some(i + 1), how: ProjectHow::Content });
        }
    }
    None
}

pub fn remember(p: &ProjectContext) {
    *RECENT.lock().unwrap() = Some((p.clone(), Instant::now()));
}

pub fn recent() -> Option<ProjectContext> {
    let r = RECENT.lock().unwrap();
    r.as_ref().filter(|(_, at)| at.elapsed() < RECENT_FOR).map(|(p, _)| ProjectContext { how: ProjectHow::Recent, ..p.clone() })
}

/// Run the chain. Returns the project (if any) and logs the method and time.
pub fn detect(window: Option<&super::WindowInfo>, selection: Option<&str>, roots: &[PathBuf]) -> Option<ProjectContext> {
    let start = Instant::now();
    let deadline = start + BUDGET;
    let home = home();
    let title = window.map(|w| w.title.as_str()).unwrap_or("");
    let found = window
        .and_then(|w| by_process(w.pid, title, &home))
        .map(|root| {
            // The file and line too, when the title names a file inside that project.
            let file = title_files(title)
                .into_iter()
                .find_map(|n| walk(std::slice::from_ref(&root), deadline).find(|p| p.file_name().is_some_and(|f| f == n.as_str())));
            let line = file.as_ref().zip(selection).and_then(|(f, s)| read_small(f).and_then(|t| line_of(&t, s)));
            ProjectContext { root, file, line, how: ProjectHow::Process }
        })
        .or_else(|| by_title(title, selection, roots, &home, deadline))
        .or_else(|| selection.and_then(|s| by_content(s, roots, &home, deadline)));
    let result = match found {
        Some(p) => {
            remember(&p);
            Some(p)
        }
        None => recent(),
    };
    crate::debug!(
        "project: {} in {:?}{}",
        result.as_ref().map(|p| p.how.as_str()).unwrap_or("none"),
        start.elapsed(),
        result
            .as_ref()
            .map(|p| format!(
                " → {}{}",
                p.root.display(),
                p.file
                    .as_ref()
                    .map(|f| format!(" ({}{})", f.strip_prefix(&p.root).unwrap_or(f).display(), p.line.map(|l| format!(":{l}")).unwrap_or_default()))
                    .unwrap_or_default()
            ))
            .unwrap_or_default()
    );
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("kishi-project-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn file(&self, rel: &str, text: &str) -> PathBuf {
            let p = self.0.join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(&p, text).unwrap();
            p
        }
        fn git(&self, rel: &str) {
            std::fs::create_dir_all(self.0.join(rel).join(".git")).unwrap();
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn far() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    #[test]
    fn title_parsing() {
        assert_eq!(title_files("todo-cli — main.rs"), vec!["main.rs"]);
        assert_eq!(title_files("auto — src/auto/browser_test.py"), vec!["browser_test.py"]);
        assert_eq!(title_files("nvim lib.rs [+]"), vec!["lib.rs"]);
        assert!(title_files("doc.rust-lang.org — What is ownership? - Zen Browser").is_empty());
        assert!(title_files("Version 1.2.3").is_empty() || !title_files("Version 1.2.3").contains(&"1.2.3".to_string()));
        assert!(title_files("~/code/kishi").is_empty());
    }

    #[test]
    fn roots_and_home() {
        let t = Tmp::new("roots");
        t.git("proj");
        t.file("proj/src/main.rs", "fn main() {}\n");
        t.file("loose/Cargo.toml", "[package]\n");
        assert_eq!(project_root(&t.0.join("proj/src"), Path::new("/nonexistent")).unwrap(), t.0.join("proj"));
        assert_eq!(project_root(&t.0.join("loose"), Path::new("/nonexistent")).unwrap(), t.0.join("loose"));
        assert_eq!(project_root(&t.0.join("proj/src"), &t.0.join("proj")), None, "home is never a project");
    }

    #[test]
    fn content_matching_and_ambiguity() {
        let t = Tmp::new("title");
        t.git("a");
        t.git("todo-cli");
        t.file("a/src/main.rs", "fn main() {\n    println!(\"other\");\n}\n");
        t.file("todo-cli/src/main.rs", "use std::env;\n\nfn main() {\n    let task = args[2];\n}\n");
        let roots = vec![t.0.clone()];
        let home = Path::new("/nonexistent");
        // The file whose content contains the selection wins, with its line.
        let p = by_title("editor — main.rs", Some("let task = args[2];"), &roots, home, far()).unwrap();
        assert_eq!(p.root, t.0.join("todo-cli"));
        assert_eq!(p.line, Some(4));
        assert_eq!(p.how, ProjectHow::TitleFile);
        // Unsaved code (not in any file): the project named in the title wins.
        let p = by_title("a — main.rs", Some("let brand_new = 1;"), &roots, home, far()).unwrap();
        assert_eq!(p.root, t.0.join("a"));
        assert_eq!(p.line, None);
    }

    #[test]
    fn ignored_folders_and_content_search() {
        let t = Tmp::new("content");
        t.git("app");
        t.file("app/.gitignore", "target/\nnode_modules/\n");
        t.file("app/target/debug/gen.rs", "let task = args[2].clone();\n");
        t.file("app/node_modules/x/index.js", "let task = args[2].clone();\n");
        t.file("app/src/cli.rs", "fn run() {\n    let task = args[2].clone();\n}\n");
        let p = by_content("let task = args[2].clone();", std::slice::from_ref(&t.0), Path::new("/nonexistent"), far()).unwrap();
        assert_eq!(p.file.unwrap(), t.0.join("app/src/cli.rs"), "gitignored folders are skipped");
        assert_eq!(p.line, Some(2));
        assert!(
            by_content("Ownership is a set of rules.", std::slice::from_ref(&t.0), Path::new("/nonexistent"), far()).is_none(),
            "prose isn't searched"
        );
    }

    #[test]
    fn time_limit() {
        let t = Tmp::new("deadline");
        t.git("p");
        for i in 0..300 {
            t.file(&format!("p/f{i}.rs"), "fn x() {}\n");
        }
        let start = Instant::now();
        let r = by_content("let needle_never_found = 1;", std::slice::from_ref(&t.0), Path::new("/nonexistent"), Instant::now());
        assert!(r.is_none());
        assert!(start.elapsed() < Duration::from_millis(50), "an expired deadline stops the walk");
    }

    #[test]
    fn recent_is_marked() {
        remember(&ProjectContext { root: PathBuf::from("/c/todo"), file: None, line: None, how: ProjectHow::Process });
        assert_eq!(recent().unwrap().how, ProjectHow::Recent);
    }
}
