use myvoice::styles;
use styles::{shape, Style};

#[test]
fn plain_keeps_spoken_commands_and_filler_words() {
    let input = "Um, résumé new paragraph. This is fine, period.";
    assert_eq!(shape(input, Style::Plain, false), input);
}
#[test]
fn punctuation_is_opt_in_and_preserves_real_words() {
    assert_eq!(
        shape(
            "Bonjour comma Zoë full stop new paragraph Ready question mark",
            Style::Plain,
            true
        ),
        "Bonjour, Zoë.\n\nReady?"
    );
    assert_eq!(
        shape(
            "A commando and a periodical. Line new line hello exclamation mark!",
            Style::Plain,
            true
        ),
        "A commando and a periodical. Line\nhello!"
    );
}
#[test]
fn clean_preserves_negations_numbers_and_word_boundaries() {
    assert_eq!(
        shape(
            "Um, please do not pay £1,250.50. Uh, keep the umbrella and the drum.",
            Style::Clean,
            false
        ),
        "Please do not pay £1,250.50. Keep the umbrella and the drum."
    );
    assert_eq!(shape("uh", Style::Clean, false), "uh");
}
#[test]
fn checklist_splits_sentences_without_breaking_decimals() {
    assert_eq!(
        shape(
            "Send £2.40. New line Check the café! Call Alex.",
            Style::Checklist,
            true
        ),
        "- [ ] Send £2.40.\n- [ ] Check the café!\n- [ ] Call Alex."
    );
}
