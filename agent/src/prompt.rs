//! The static teaching prompt and the per-request user message.

use std::fmt::Write as _;

use crate::{ProjectContext, ProjectHow, Selection};

/// Static so providers can cache it.
pub const SYSTEM: &str = include_str!("prompt.md");

pub const EXPLAIN: &str = "Explain this.";

/// A fence longer than any backtick run in `text`, so the selection can't break out.
fn fence_for(text: &str) -> String {
    let mut longest = 0;
    let mut run = 0;
    for c in text.chars() {
        if c == '`' {
            run += 1;
            longest = longest.max(run);
        } else {
            run = 0;
        }
    }
    "`".repeat((longest + 1).max(3))
}

/// The new user message: the app, the title, the project with how it was found, the
/// selection in a fenced block, and the question or "Explain this.".
pub fn user_message(selection: Option<&Selection>, project: Option<&ProjectContext>, question: &str) -> String {
    let mut m = String::new();
    if let Some(sel) = selection {
        if !sel.app_class.is_empty() {
            let _ = writeln!(m, "App: {}", sel.app_class);
        }
        if !sel.window_title.is_empty() {
            let _ = writeln!(m, "Window title: {}", sel.window_title);
        }
    }
    if let Some(p) = project {
        let root = p.root.display();
        match p.how {
            ProjectHow::Recent => {
                let _ = writeln!(
                    m,
                    "Recent project (optional): the learner was working in {root} a few minutes ago. \
                     If the selection is about a programming idea, search that project for where the idea \
                     shows up and connect your answer to that place (file:line). If nothing related is \
                     there, don't mention the project."
                );
            }
            how => {
                let _ = writeln!(m, "Project: {root} (found by: {})", how.as_str());
            }
        }
        if let Some(file) = &p.file {
            let rel = file.strip_prefix(&p.root).unwrap_or(file).display();
            match p.line {
                Some(line) => {
                    let _ = writeln!(m, "The selection is in {rel} at line {line}.");
                }
                None => {
                    let _ = writeln!(m, "The selection is probably in {rel}.");
                }
            }
        }
    }
    match selection {
        Some(sel) if !sel.text.trim().is_empty() => {
            let fence = fence_for(&sel.text);
            let _ = writeln!(m, "\nSelected text:\n{fence}\n{}\n{fence}", sel.text.trim_end_matches('\n'));
        }
        _ => {
            let _ = writeln!(m, "\nNothing is selected.");
        }
    }
    let q = question.trim();
    let _ = write!(m, "\n{}", if q.is_empty() { EXPLAIN } else { q });
    m
}

/// A follow-up in the same popup: just the question (the selection is already in the
/// history).
pub fn follow_up(question: &str) -> String {
    let q = question.trim();
    if q.is_empty() { EXPLAIN.to_string() } else { q.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn explain_message_with_project() {
        let sel = Selection { text: "let task = args[2];".into(), app_class: "dev.zed.Zed".into(), window_title: "todo — main.rs".into() };
        let p = ProjectContext {
            root: PathBuf::from("/c/todo"),
            file: Some(PathBuf::from("/c/todo/src/main.rs")),
            line: Some(17),
            how: ProjectHow::TitleFile,
        };
        let m = user_message(Some(&sel), Some(&p), "");
        assert!(m.contains("App: dev.zed.Zed"));
        assert!(m.contains("Project: /c/todo (found by: title-file)"));
        assert!(m.contains("src/main.rs at line 17"));
        assert!(m.contains("```\nlet task = args[2];\n```"));
        assert!(m.ends_with("Explain this."));
    }

    #[test]
    fn recent_project_is_optional() {
        let p = ProjectContext { root: PathBuf::from("/c/todo"), file: None, line: None, how: ProjectHow::Recent };
        let m = user_message(None, Some(&p), "what is ownership?");
        assert!(m.contains("Recent project (optional)"));
        assert!(m.contains("Nothing is selected."));
        assert!(m.ends_with("what is ownership?"));
    }

    #[test]
    fn fence_outgrows_backticks() {
        let sel = Selection { text: "```rust\nx\n```".into(), ..Default::default() };
        assert!(user_message(Some(&sel), None, "").contains("````\n```rust"));
    }

    #[test]
    fn prompt_is_static_and_teaching() {
        assert!(SYSTEM.contains("Do NOT give corrected code"));
        assert!(SYSTEM.contains("propose_replacement"));
    }
}
