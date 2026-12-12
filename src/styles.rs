//! Optional local, deterministic text transformations. Never call a network service.
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Style {
    #[default]
    Plain,
    Clean,
    Checklist,
}

static COMMAND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)[ \t]*\b(new paragraph|new line|question mark|exclamation mark|full stop|comma|semicolon|colon)\b[.,?!;:]*[ \t]*"
).expect("fixed punctuation grammar")
});
static HESITATION: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:um+|uh+|erm+)\b[,;:]?[ \t]*").expect("fixed disfluency grammar")
});
static BREAK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([.!?])\s+").expect("fixed sentence grammar"));

fn commands(s: &str) -> String {
    let mut changed = String::with_capacity(s.len());
    let mut cursor = 0;
    for c in COMMAND.captures_iter(s) {
        let m = c.get(0).unwrap();
        changed.push_str(&s[cursor..m.start()]);
        let sep = match c[1].to_ascii_lowercase().as_str() {
            "new paragraph" => "\n\n",
            "new line" => "\n",
            "question mark" => "? ",
            "exclamation mark" => "! ",
            "full stop" => ". ",
            "comma" => ", ",
            "semicolon" => "; ",
            _ => ": ",
        };
        while changed.ends_with([' ', '\t']) {
            changed.pop();
        }
        if !sep.starts_with('\n') && changed.ends_with(['.', ',', '!', '?', ';', ':']) {
            changed.pop();
        }
        changed.push_str(sep);
        cursor = m.end();
    }
    changed.push_str(&s[cursor..]);
    changed.trim().to_owned()
}

fn clean(s: &str) -> String {
    let reduced = HESITATION.replace_all(s, "");
    if !reduced.chars().any(char::is_alphanumeric) {
        return s.to_owned();
    }
    let mut start = true;
    let mut output = String::new();
    for c in reduced.trim().chars() {
        if start && c.is_alphabetic() {
            output.extend(c.to_uppercase());
        } else {
            output.push(c);
        }
        if !c.is_whitespace() {
            start = matches!(c, '.' | '!' | '?');
        }
        if c == '\n' {
            start = true;
        }
    }
    output
}

pub fn shape(text: &str, style: Style, spoken: bool) -> String {
    let source = if spoken {
        commands(text)
    } else {
        text.to_owned()
    };
    match style {
        Style::Plain => source,
        Style::Clean => clean(&source),
        Style::Checklist => BREAK
            .replace_all(&source, |m: &Captures<'_>| format!("{}\n", &m[1]))
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(|l| format!("- [ ] {l}"))
            .collect::<Vec<_>>()
            .join("\n"),
    }
}
