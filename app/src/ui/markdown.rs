//! The small markdown subset answers are rendered with: paragraphs, `inline code`,
//! **bold** and fenced code blocks. Anything else is shown as plain text.

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Span {
    Text(String),
    Code(String),
    Bold(String),
    Italic(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Span>),
    Code(String),
}

/// Inline spans of one paragraph. An unclosed backtick or `**` is kept as text, which
/// matters while an answer is still streaming.
pub fn spans(text: &str) -> Vec<Span> {
    let mut out: Vec<Span> = Vec::new();
    let mut plain = String::new();
    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
            && end > 0
        {
            if !plain.is_empty() {
                out.push(Span::Text(std::mem::take(&mut plain)));
            }
            out.push(Span::Code(after[..end].to_string()));
            rest = &after[end + 1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('*').filter(|a| !a.starts_with('*') && !a.starts_with(' '))
            && let Some(end) = after.find('*')
            && end > 0
            && !after[..end].ends_with(' ')
        {
            if !plain.is_empty() {
                out.push(Span::Text(std::mem::take(&mut plain)));
            }
            out.push(Span::Italic(after[..end].to_string()));
            rest = &after[end + 1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
            && end > 0
        {
            if !plain.is_empty() {
                out.push(Span::Text(std::mem::take(&mut plain)));
            }
            out.push(Span::Bold(after[..end].to_string()));
            rest = &after[end + 2..];
            continue;
        }
        let c = rest.chars().next().unwrap();
        plain.push(c);
        rest = &rest[c.len_utf8()..];
    }
    if !plain.is_empty() {
        out.push(Span::Text(plain));
    }
    out
}

/// Split an answer into blocks. Blank lines separate paragraphs; single newlines inside a
/// paragraph become spaces. An unterminated fence (still streaming) is a code block too.
pub fn parse(text: &str) -> Vec<Block> {
    let mut blocks = Vec::new();
    let mut para: Vec<&str> = Vec::new();
    let mut code: Option<Vec<&str>> = None;
    let flush = |para: &mut Vec<&str>, blocks: &mut Vec<Block>| {
        if !para.is_empty() {
            let joined = para.iter().map(|l| l.trim()).collect::<Vec<_>>().join(" ");
            blocks.push(Block::Paragraph(spans(&joined)));
            para.clear();
        }
    };
    for line in text.lines() {
        let fence = line.trim_start().starts_with("```");
        match &mut code {
            Some(lines) => {
                if fence {
                    blocks.push(Block::Code(lines.join("\n")));
                    code = None;
                } else {
                    lines.push(line);
                }
            }
            None if fence => {
                flush(&mut para, &mut blocks);
                code = Some(Vec::new());
            }
            None if line.trim().is_empty() => flush(&mut para, &mut blocks),
            None => para.push(line),
        }
    }
    flush(&mut para, &mut blocks);
    if let Some(lines) = code {
        blocks.push(Block::Code(lines.join("\n")));
    }
    blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(s: &str) -> Span {
        Span::Text(s.into())
    }
    fn c(s: &str) -> Span {
        Span::Code(s.into())
    }

    #[test]
    fn paragraphs_and_inline_code() {
        let b = parse("`args[2]` reaches into\nthe Vec.\n\nYou can borrow it (`&args[2]`).");
        assert_eq!(
            b,
            vec![
                Block::Paragraph(vec![c("args[2]"), t(" reaches into the Vec.")]),
                Block::Paragraph(vec![t("You can borrow it ("), c("&args[2]"), t(").")]),
            ]
        );
    }

    #[test]
    fn fenced_block() {
        let b = parse("Clone it:\n\n```rust\nlet task = args[2].clone();\n    indented\n```\nDone.");
        assert_eq!(b[1], Block::Code("let task = args[2].clone();\n    indented".into()));
        assert_eq!(b[2], Block::Paragraph(vec![t("Done.")]));
    }

    #[test]
    fn streaming_partials() {
        assert_eq!(spans("half `code"), vec![t("half `code")]);
        assert_eq!(parse("a\n```\nlet x"), vec![Block::Paragraph(vec![t("a")]), Block::Code("let x".into())]);
        assert_eq!(spans("**bold** and ``"), vec![Span::Bold("bold".into()), t(" and ``")]);
        assert_eq!(spans("a *move* b"), vec![t("a "), Span::Italic("move".into()), t(" b")]);
        assert_eq!(spans("2 * 3 * 4"), vec![t("2 * 3 * 4")], "multiplication isn't emphasis");
    }

    #[test]
    fn empty() {
        assert!(parse("").is_empty());
        assert!(parse("\n\n").is_empty());
    }
}
