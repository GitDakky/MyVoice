//! Local recognition hints and one-pass literal replacements.
use crate::Settings;
use anyhow::{ensure, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};

const FILE_LIMIT: usize = 1024 * 1024;

/// Only these fields may travel between profiles. Never serialize Settings here.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dictionary {
    version: u8,
    pub rules: String,
    pub vocabulary: Vocabulary,
}

impl Dictionary {
    pub fn check(cfg: &Settings) -> Result<()> {
        Self::encode(cfg).map(drop)
    }

    fn encode(cfg: &Settings) -> Result<Vec<u8>> {
        if cfg.vocabulary.is_empty() {
            validate(cfg, &rules(cfg)?)?;
        }
        crate::format_text("", cfg)?;
        let data = serde_json::to_vec_pretty(&Self {
            version: 1,
            rules: cfg.rules.clone(),
            vocabulary: cfg.vocabulary.clone(),
        })?;
        ensure!(data.len() <= FILE_LIMIT, "Dictionary exceeds 1 MiB");
        Ok(data)
    }

    pub fn export(cfg: &Settings, path: &Path) -> Result<()> {
        let data = Self::encode(cfg)?;
        let parent = path.parent().context("Choose a dictionary file")?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        temp.write_all(&data)?;
        temp.as_file().sync_all()?;
        temp.persist_noclobber(path)
            .context("Choose an unused, writable file name")?;
        Ok(())
    }

    pub fn read(path: &Path) -> Result<Self> {
        ensure!(path.is_file(), "Choose a local dictionary file");
        let mut data = Vec::new();
        File::open(path)?
            .take(FILE_LIMIT as u64 + 1)
            .read_to_end(&mut data)?;
        ensure!(data.len() <= FILE_LIMIT, "Dictionary exceeds 1 MiB");
        let dictionary: Self = serde_json::from_slice(&data).map_err(|e| {
            anyhow::anyhow!(
                "Invalid dictionary at line {}, column {}",
                e.line(),
                e.column()
            )
        })?;
        ensure!(dictionary.version == 1, "Unsupported dictionary version");
        dictionary.merge(&Settings::default())?;
        Ok(dictionary)
    }

    /// Return an all-or-nothing candidate. The caller decides when to apply it.
    pub fn merge(&self, current: &Settings) -> Result<Settings> {
        let mut next = current.clone();
        if !self.rules.is_empty() {
            if !next.rules.is_empty() && !next.rules.ends_with('\n') {
                next.rules.push('\n');
            }
            next.rules.push_str(&self.rules);
        }
        next.vocabulary
            .hints
            .extend_from_slice(&self.vocabulary.hints);
        next.vocabulary
            .aliases
            .extend_from_slice(&self.vocabulary.aliases);
        next.vocabulary
            .snippets
            .extend_from_slice(&self.vocabulary.snippets);
        Self::check(&next)?;
        Ok(next)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replacement {
    pub phrase: String,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Vocabulary {
    pub hints: Vec<String>,
    pub aliases: Vec<Replacement>,
    pub snippets: Vec<Replacement>,
}

impl Vocabulary {
    pub fn is_empty(&self) -> bool {
        self.hints.is_empty() && self.aliases.is_empty() && self.snippets.is_empty()
    }

    pub(crate) fn prompt(&self) -> String {
        self.hints.join(", ")
    }
}

fn allowed(c: char) -> bool {
    !c.is_control()
        && !matches!(c, '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{200b}')
}

fn phrase_ok(s: &str) -> bool {
    !s.is_empty() && s.trim() == s && s.len() <= 256 && s.chars().all(allowed)
}

// Use the matcher's own Unicode case folding, including e.g. both lowercase sigmas.
fn unique(names: Vec<&str>, kind: &str) -> Result<()> {
    if names.len() < 2 {
        return Ok(());
    }
    let set = regex::RegexSet::new(
        names
            .iter()
            .map(|s| format!(r"(?i)\A{}\z", regex::escape(s))),
    )?;
    for (i, name) in names.iter().enumerate() {
        if let Some(j) = set.matches(name).iter().find(|&j| j != i) {
            anyhow::bail!("Duplicate {kind} in entries {} and {}", i + 1, j + 1);
        }
    }
    Ok(())
}

struct Rule<'a> {
    phrase: &'a str,
    text: &'a str,
    legacy: bool,
}

fn rules(cfg: &Settings) -> Result<Vec<Rule<'_>>> {
    let mut rules = Vec::new();
    for (i, rule) in cfg.rules.lines().enumerate() {
        if rule.trim().is_empty() {
            continue;
        }
        let (aliases, out) = rule
            .split_once('=')
            .with_context(|| format!("Dictionary line {} needs an = sign", i + 1))?;
        for phrase in aliases.split(',').map(str::trim) {
            ensure!(
                !phrase.is_empty(),
                "Missing phrase on dictionary line {}",
                i + 1
            );
            rules.push(Rule {
                phrase,
                text: out.trim(),
                legacy: true,
            });
        }
    }
    for entry in cfg
        .vocabulary
        .aliases
        .iter()
        .chain(&cfg.vocabulary.snippets)
    {
        rules.push(Rule {
            phrase: &entry.phrase,
            text: &entry.text,
            legacy: false,
        });
    }
    Ok(rules)
}

pub(crate) fn already_used(cfg: &Settings, token: &Regex) -> Result<bool> {
    Ok(rules(cfg)?
        .iter()
        .any(|r| token.is_match(r.phrase) || token.is_match(r.text)))
}

fn validate(cfg: &Settings, rules: &[Rule<'_>]) -> Result<()> {
    let words = &cfg.vocabulary;
    ensure!(
        words.prompt().len() <= 200,
        "Hints exceed 200 UTF-8 bytes including separators"
    );
    for (i, hint) in words.hints.iter().enumerate() {
        ensure!(
            phrase_ok(hint),
            "Invalid hint {}: enter one short line without outer spaces",
            i + 1
        );
    }
    unique(words.hints.iter().map(String::as_str).collect(), "hint")?;
    ensure!(rules.len() <= 512, "Dictionary exceeds 512 phrases");
    for (i, rule) in rules.iter().enumerate() {
        ensure!(
            phrase_ok(rule.phrase),
            "Invalid phrase {}: use one line, up to 256 bytes, without outer spaces",
            i + 1
        );
        let multiline = i >= rules.len() - words.snippets.len();
        ensure!(
            !rule.text.trim().is_empty()
                && rule.text.len() <= 16384
                && rule
                    .text
                    .chars()
                    .all(|c| allowed(c) || multiline && matches!(c, '\n' | '\t')),
            "Invalid output {}: enter visible text up to 16 KiB; use a snippet for line breaks",
            i + 1
        );
    }
    unique(rules.iter().map(|rule| rule.phrase).collect(), "phrase")
}

// A single alternation prevents cascading even across old and new rules.
pub(crate) fn render(text: &str, cfg: &Settings) -> Result<String> {
    let mut rules = rules(cfg)?;
    // Unmodified legacy profiles keep their original permissive parser.
    if !cfg.vocabulary.is_empty() {
        validate(cfg, &rules)?;
    }
    let source = text.trim();
    if rules.is_empty() {
        return Ok(crate::shape(source.into(), cfg));
    }
    let legacy_only = cfg.vocabulary.aliases.is_empty() && cfg.vocabulary.snippets.is_empty();
    rules.sort_by_key(|rule| {
        // Keep legacy-only ordering; case-equivalent Unicode spellings can
        // have different byte lengths, so count characters for new phrases.
        std::cmp::Reverse(if legacy_only {
            rule.phrase.len()
        } else {
            rule.phrase.chars().count()
        })
    });
    let choices = rules
        .iter()
        .map(|rule| {
            let name = regex::escape(rule.phrase);
            if rule.legacy {
                format!(r"\b({name})\b")
            } else {
                // Only the characters *outside* a name have to be non-word.
                format!(r"\b{{start-half}}({name})\b{{end-half}}")
            }
        })
        .collect::<Vec<_>>()
        .join("|");
    let matcher = Regex::new(&format!("(?i){choices}"))?;
    // Protect new literals from paragraph wrapping and spoken punctuation.
    // Use a character absent from both possible sources of unprotected text.
    let delimiter = ('\u{e000}'..='\u{f8ff}')
        .find(|&c| {
            if legacy_only {
                return true;
            }
            !source.contains(c) && !rules.iter().any(|r| r.legacy && r.text.contains(c))
        })
        .context("Cannot isolate literal text")?;
    // A digit counts as content during cleanup but cannot be capitalized.
    let marker = format!("{delimiter}0{delimiter}");
    let mut literals = Vec::new();
    let mut masked = String::new();
    let mut start = 0;
    let mut expanded = 0usize;
    for capture in matcher.captures_iter(source) {
        let matched = capture.get(0).unwrap();
        let index = capture.iter().skip(1).position(|m| m.is_some()).unwrap();
        let rule = &rules[index];
        expanded = expanded.saturating_add(rule.text.len());
        ensure!(
            expanded <= 16 * 1024 * 1024,
            "Expanded dictionary text exceeds 16 MiB"
        );
        masked.push_str(&source[start..matched.start()]);
        if rule.legacy {
            masked.push_str(rule.text);
        } else {
            literals.push(rule.text);
            masked.push_str(&marker);
        }
        start = matched.end();
    }
    masked.push_str(&source[start..]);
    let shaped = crate::shape(masked, cfg);
    if literals.is_empty() {
        return Ok(shaped);
    }
    let mut pieces = shaped.split(&marker);
    let mut result = pieces.next().unwrap().to_owned();
    for literal in literals {
        result.push_str(literal);
        result.push_str(pieces.next().context("Lost a literal during formatting")?);
    }
    Ok(result)
}
