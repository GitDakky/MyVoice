//! A one-shot comparison requested by the editor. No event listeners or storage.
use crate::{
    vocabulary::{already_used, Dictionary, Replacement},
    Settings,
};
use regex::Regex;
use std::sync::LazyLock;

static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\S+").unwrap());
static WORD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\A[“"‘(]*([\p{L}][\p{L}\p{M}]*(?:['’-]\p{L}[\p{L}\p{M}]*)*)[.,!?;:…)”"’]*\z"#)
        .unwrap()
});
static NUMBER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(?:zero|one|two|three|four|five|six|seven|eight|nine|ten|eleven|twelve|\w+teen|twenty|thirty|forty|fifty|sixty|seventy|eighty|ninety|hundred|thousand|million|billion|trillion|first|second|third)\b"
).unwrap()
});

/// Only suggest an isolated, unique word substitution. Check the entire unchanged
/// prefix and suffix, not just a character diff that could split a name or number.
pub fn suggest(before: &str, after: &str, cfg: &Settings) -> Option<Replacement> {
    let (left, right) = TOKEN
        .find_iter(before)
        .zip(TOKEN.find_iter(after))
        .find(|(a, b)| a.as_str() != b.as_str())?;
    let old = WORD.captures(left.as_str())?.get(1)?;
    let new = WORD.captures(right.as_str())?.get(1)?;
    if before[..left.start() + old.start()] != after[..right.start() + new.start()]
        || before[left.start() + old.end()..] != after[right.start() + new.end()..]
    {
        return None;
    }
    let phrase = old.as_str();
    let text = new.as_str();
    if [phrase, text].iter().any(|s| {
        s.len() > 128 || s.chars().filter(|c| c.is_alphabetic()).count() < 2 || NUMBER.is_match(s)
    }) {
        return None;
    }
    let token = Regex::new(&format!(r"(?i)\b{}\b", regex::escape(phrase))).ok()?;
    if token.find_iter(before).take(2).count() != 1 || already_used(cfg, &token).ok()? {
        return None;
    }
    let idea = Replacement {
        phrase: phrase.into(),
        text: text.into(),
    };
    let mut preview = cfg.clone();
    preview.vocabulary.aliases.push(idea.clone());
    Dictionary::check(&preview).ok()?;
    Some(idea)
}
