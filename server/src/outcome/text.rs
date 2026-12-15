//! What an agent's last message comes down to on a card: its first sentence
//! or two, and the question it ends on, if any ("Want me to open the PR?"),
//! so a "Done" that really waits on you isn't missed.

use crate::transcript::clip;

/// How long "said" gets.
const SAID_CHARS: usize = 240;
/// Past this, "said" stops at one sentence.
const SAID_ENOUGH: usize = 90;
const ASKS_CHARS: usize = 200;

/// The message's first sentence or two, as plain text.
pub fn said(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut sentences = 0;
    for line in prose(text) {
        // A heading over the text says less than the text.
        if line.starts_with('#') || is_rule(line) || line.starts_with('|') {
            continue;
        }
        let line = plain(strip_bullet(line));
        for sentence in sentences_of(&line) {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(sentence);
            sentences += 1;
            if sentences >= 2 || out.chars().count() >= SAID_ENOUGH {
                return Some(clip(&out, SAID_CHARS));
            }
        }
        if !out.is_empty() && line.ends_with(':') {
            break; // "Here's what changed:" leads into a list
        }
    }
    (!out.is_empty()).then(|| clip(&out, SAID_CHARS))
}

/// The open question the message ends on: its last line, or the line just
/// before a closing list of options.
pub fn asks(text: &str) -> Option<String> {
    let lines: Vec<&str> = prose(text).collect();
    let mut candidates = Vec::new();
    if let Some(last) = lines.last() {
        candidates.push(*last);
    }
    // "Which do you want?" followed by "1. …", "2. …".
    if let Some(before) = lines.iter().rev().find(|l| !is_list_item(l)) {
        candidates.push(before);
    }
    candidates.into_iter().find_map(|line| {
        let line = plain(strip_bullet(line));
        let line = line.trim_end_matches([')', '*', '_', ' ']);
        if !line.ends_with('?') {
            return None;
        }
        let question = sentences_of(line).last()?.to_string();
        Some(clip(&question, ASKS_CHARS))
    })
}

/// The message's non-empty lines outside code blocks, trimmed.
fn prose(text: &str) -> impl Iterator<Item = &str> {
    let mut fenced = false;
    text.lines().filter_map(move |line| {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
            return None;
        }
        (!fenced && !line.is_empty()).then_some(line)
    })
}

fn is_rule(line: &str) -> bool {
    line.len() >= 3 && line.chars().all(|c| matches!(c, '-' | '*' | '_' | ' '))
}

fn is_list_item(line: &str) -> bool {
    strip_bullet(line).len() != line.len()
}

/// `- x`, `* x`, `1. x`, `2) x` → `x`.
fn strip_bullet(line: &str) -> &str {
    for bullet in ["- ", "* ", "+ ", "> "] {
        if let Some(rest) = line.strip_prefix(bullet) {
            return rest.trim_start();
        }
    }
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && digits < 4 {
        if let Some(rest) = line[digits..].strip_prefix(". ").or_else(|| line[digits..].strip_prefix(") ")) {
            return rest.trim_start();
        }
    }
    line
}

/// Inline Markdown as plain text: emphasis and code marks dropped, a link
/// as its words.
fn plain(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        // [words](url) → words
        let after = &rest[open + 1..];
        match after.find("](").and_then(|close| after[close + 2..].find(')').map(|end| (close, close + 2 + end))) {
            Some((close, end)) if !after[..close].contains('[') => {
                out.push_str(&rest[..open]);
                out.push_str(&after[..close]);
                rest = &after[end + 1..];
            }
            _ => {
                out.push_str(&rest[..open + 1]);
                rest = after;
            }
        }
    }
    out.push_str(rest);
    out.replace("**", "").replace("__", "").replace('`', "")
}

/// Splits prose after `.`, `!` or `?` followed by a space, keeping the mark.
/// Abbreviations like "e.g." don't end one.
fn sentences_of(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let bytes = line.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if !matches!(b, b'.' | b'!' | b'?') || bytes.get(i + 1) != Some(&b' ') {
            continue;
        }
        let word = line[start..=i].rsplit(' ').next().unwrap_or("");
        if matches!(word.to_ascii_lowercase().as_str(), "e.g." | "i.e." | "etc." | "vs." | "approx." | "no.") {
            continue;
        }
        let sentence = line[start..=i].trim();
        if !sentence.is_empty() {
            out.push(sentence);
        }
        start = i + 1;
    }
    let tail = line[start..].trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn said_is_the_first_sentence_or_two() {
        assert_eq!(
            said("Done. PR #15 is open and its checks pass.\n\n## Summary\n- a\n- b").as_deref(),
            Some("Done. PR #15 is open and its checks pass.")
        );
        assert_eq!(
            said("## Summary\n\nThe inbox now shows **what a finished session did** without opening it, from its transcript and git. Tests pass.").as_deref(),
            Some("The inbox now shows what a finished session did without opening it, from its transcript and git.")
        );
        assert_eq!(said("Here's what changed:\n- the parser\n- the tests").as_deref(), Some("Here's what changed:"));
        assert_eq!(said("```\ncode only\n```").as_deref(), None);
        assert_eq!(
            said("See [the PR](https://github.com/o/r/pull/3), e.g. the tests. More.").as_deref(),
            Some("See the PR, e.g. the tests. More.")
        );
    }

    #[test]
    fn asks_finds_the_question_a_message_ends_on() {
        assert_eq!(asks("All done; tests pass.\n\nWant me to open the PR?").as_deref(), Some("Want me to open the PR?"));
        assert_eq!(asks("Fixed it. **Should I also update the docs?**").as_deref(), Some("Should I also update the docs?"));
        assert_eq!(asks("Two ways to go. Which do you prefer?\n\n1. Keep it\n2. Cut it").as_deref(), Some("Which do you prefer?"));
        assert_eq!(asks("Why did it fail? The cache was stale. Fixed now.").as_deref(), None);
        assert_eq!(asks("Done.\n```\nwhat?\n```").as_deref(), None);
        assert_eq!(asks("Pushed.").as_deref(), None);
    }
}
