//! Highlighting rules: colors matching text of the visible rows. Display
//! only: the grid, selection, copy and search never see these colors.
//!
//! Every rule becomes one `regex::Regex` (plain text is escaped). Matching
//! runs per visible row on its text, so the output path (`feed`) costs
//! nothing; results are cached by row text because most rows do not change
//! between frames.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use regex::{Regex, RegexBuilder};

use super::snapshot::{Rgb, rgb};
use crate::model::{HighlightRule, HlColor};

/// Longest pattern a rule may have (characters).
pub const MAX_PATTERN: usize = 256;
/// Upper bound for one compiled rule, so a pathological pattern cannot eat
/// memory (the regex crate matches in linear time, so no ReDoS).
const SIZE_LIMIT: usize = 256 * 1024;
/// Cached rows before the cache starts over.
const CACHE_MAX: usize = 2048;

/// Why a rule cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RuleError {
    Empty,
    TooLong,
    /// The regex crate's message (English, shown as detail).
    Invalid(String),
}

/// A colored byte range of a row's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub color: HlColor,
}

/// A rule ready to use.
struct Compiled {
    re: Regex,
    /// Checked on each match ([`word_bounded`]). `\b` in the pattern would fail
    /// for rules that begin or end with a sign, such as `[ok]`.
    whole_word: bool,
    color: HlColor,
}

/// Compiles one rule (also used by the settings dialog to validate).
pub fn compile(rule: &HighlightRule) -> Result<Regex, RuleError> {
    let text = if rule.regex {
        rule.text.as_str()
    } else {
        rule.text.trim()
    };
    if text.is_empty() {
        return Err(RuleError::Empty);
    }
    if text.chars().count() > MAX_PATTERN {
        return Err(RuleError::TooLong);
    }
    let pattern = if rule.regex {
        text.to_string()
    } else {
        regex::escape(text)
    };
    RegexBuilder::new(&pattern)
        .case_insensitive(!rule.case_sensitive)
        .size_limit(SIZE_LIMIT)
        .dfa_size_limit(SIZE_LIMIT)
        .build()
        .map_err(|e| RuleError::Invalid(e.to_string()))
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Whether `text[start..end]` stands alone: no word character touches it.
fn word_bounded(text: &str, start: usize, end: usize) -> bool {
    let before = text[..start].chars().next_back();
    let after = text[end..].chars().next();
    !before.is_some_and(is_word) && !after.is_some_and(is_word)
}

/// Theme-aware text color of a rule: light shades on dark backgrounds,
/// dark ones on light backgrounds (all at least 4.5:1 on the default bg).
pub fn color(c: HlColor, dark: bool) -> Rgb {
    let hex = match (c, dark) {
        (HlColor::Red, true) => 0xf87171,
        (HlColor::Orange, true) => 0xfb923c,
        (HlColor::Yellow, true) => 0xfacc15,
        (HlColor::Green, true) => 0x4ade80,
        (HlColor::Teal, true) => 0x2dd4bf,
        (HlColor::Blue, true) => 0x60a5fa,
        (HlColor::Purple, true) => 0xc084fc,
        (HlColor::Pink, true) => 0xf472b6,
        (HlColor::Gray, true) => 0x9ca3af,
        (HlColor::Red, false) => 0xb91c1c,
        (HlColor::Orange, false) => 0xc2410c,
        (HlColor::Yellow, false) => 0x8a5a00,
        (HlColor::Green, false) => 0x15803d,
        (HlColor::Teal, false) => 0x0f766e,
        (HlColor::Blue, false) => 0x1d4ed8,
        (HlColor::Purple, false) => 0x7e22ce,
        (HlColor::Pink, false) => 0xbe185d,
        (HlColor::Gray, false) => 0x4b5563,
    };
    rgb(hex)
}

/// The compiled rules of the settings plus a per-row cache.
#[derive(Default)]
pub struct Highlighter {
    rules: Vec<Compiled>,
    /// Row text to its colors.
    cache: RefCell<HashMap<String, Rc<[Span]>>>,
}

impl Highlighter {
    /// Enabled, valid rules in list order; broken ones (hand-edited config)
    /// are skipped.
    pub fn new(rules: &[HighlightRule]) -> Self {
        let rules = rules
            .iter()
            .filter(|r| r.enabled)
            .filter_map(|r| {
                compile(r).ok().map(|re| Compiled {
                    re,
                    whole_word: r.whole_word,
                    color: r.color,
                })
            })
            .collect();
        Self {
            rules,
            cache: RefCell::default(),
        }
    }

    /// Whether there is no usable rule.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Colored ranges of one row, cached by its text.
    pub fn line(&self, text: &str) -> Rc<[Span]> {
        if let Some(hit) = self.cache.borrow().get(text) {
            return hit.clone();
        }
        let spans: Rc<[Span]> = self.find(text).into();
        let mut cache = self.cache.borrow_mut();
        if cache.len() >= CACHE_MAX {
            cache.clear();
        }
        cache.insert(text.to_string(), spans.clone());
        spans
    }

    /// Matches of all rules; where rules overlap the earlier rule wins and
    /// a later one only colors what is still uncolored.
    fn find(&self, text: &str) -> Vec<Span> {
        // Cheap exit for blank rows.
        if text.trim().is_empty() {
            return Vec::new();
        }
        // Color per byte; stays empty (no allocation) without any match.
        let mut owner: Vec<Option<HlColor>> = Vec::new();
        for rule in &self.rules {
            let mut pos = 0;
            while pos <= text.len() {
                let Some(m) = rule.re.find_at(text, pos) else {
                    break;
                };
                let (start, end) = (m.start(), m.end());
                // Next search starts one character later (zero-width and
                // rejected whole-word matches) or after the match.
                let step = text[start..].chars().next().map_or(1, char::len_utf8);
                if start == end || (rule.whole_word && !word_bounded(text, start, end)) {
                    pos = start + step;
                    continue;
                }
                if owner.is_empty() {
                    owner = vec![None; text.len()];
                }
                for slot in &mut owner[start..end] {
                    slot.get_or_insert(rule.color);
                }
                pos = end;
            }
        }
        joined(&owner)
    }
}

/// Neighbouring bytes of the same color as one span each.
fn joined(colors: &[Option<HlColor>]) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for (i, c) in colors.iter().enumerate() {
        let Some(color) = *c else { continue };
        match spans.last_mut() {
            Some(s) if s.end == i && s.color == color => s.end = i + 1,
            _ => spans.push(Span {
                start: i,
                end: i + 1,
                color,
            }),
        }
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::default_highlight_rules;

    fn rule(text: &str, color: HlColor) -> HighlightRule {
        HighlightRule {
            text: text.into(),
            color,
            ..HighlightRule::default()
        }
    }

    fn words(h: &Highlighter, text: &str) -> Vec<(String, HlColor)> {
        h.line(text)
            .iter()
            .map(|s| (text[s.start..s.end].to_string(), s.color))
            .collect()
    }

    #[test]
    fn defaults_match_whole_words_case_insensitive() {
        let h = Highlighter::new(&default_highlight_rules());
        assert_eq!(
            words(&h, "ERROR: build Failed, ok? warnings: 0, Warning!"),
            vec![
                ("ERROR".into(), HlColor::Red),
                ("Failed".into(), HlColor::Red),
                ("ok".into(), HlColor::Green),
                ("Warning".into(), HlColor::Yellow),
            ]
        );
        // Inside other words: no match ("token", "errors", "okay").
        assert!(words(&h, "token errors okay error_code").is_empty());
    }

    #[test]
    fn whole_word_off_matches_inside_words() {
        let mut r = rule("err", HlColor::Red);
        r.whole_word = false;
        let h = Highlighter::new(&[r]);
        assert_eq!(words(&h, "stderr"), vec![("err".into(), HlColor::Red)]);
    }

    #[test]
    fn case_sensitive_rule() {
        let mut r = rule("Error", HlColor::Red);
        r.case_sensitive = true;
        let h = Highlighter::new(&[r]);
        assert_eq!(words(&h, "error Error ERROR").len(), 1);
    }

    #[test]
    fn whole_word_retries_after_a_rejected_match() {
        // First "fail" is part of "failure", the second stands alone.
        let h = Highlighter::new(&[rule("fail", HlColor::Red)]);
        assert_eq!(
            words(&h, "failure then fail."),
            vec![("fail".into(), HlColor::Red)]
        );
        let s = h.line("failure then fail.");
        assert_eq!((s[0].start, s[0].end), (13, 17));
    }

    #[test]
    fn whole_word_with_umlauts_and_punctuation() {
        let h = Highlighter::new(&[rule("fehler", HlColor::Red), rule("[ok]", HlColor::Green)]);
        assert!(words(&h, "Fehlerhaft").is_empty());
        assert_eq!(
            words(&h, "äfehler Fehler: [OK]"),
            vec![
                ("Fehler".into(), HlColor::Red),
                ("[OK]".into(), HlColor::Green)
            ]
        );
    }

    #[test]
    fn regex_rules_and_validation() {
        let mut r = rule(r"\b\d{1,3}(\.\d{1,3}){3}\b", HlColor::Blue);
        r.regex = true;
        r.whole_word = false;
        let h = Highlighter::new(&[r.clone()]);
        assert_eq!(
            words(&h, "from 10.0.0.1 port 22"),
            vec![("10.0.0.1".into(), HlColor::Blue)]
        );
        // Plain text is escaped: "a.c" does not match "abc".
        let h = Highlighter::new(&[rule("a.c", HlColor::Red)]);
        assert!(words(&h, "abc").is_empty());
        assert_eq!(words(&h, "a.c").len(), 1);

        r.text = "(unclosed".into();
        assert!(matches!(compile(&r), Err(RuleError::Invalid(_))));
        r.text = "x".repeat(MAX_PATTERN + 1);
        assert_eq!(compile(&r).unwrap_err(), RuleError::TooLong);
        r.text = "   ".into();
        r.regex = false;
        assert_eq!(compile(&r).unwrap_err(), RuleError::Empty);
        // A huge repetition hits the size limit instead of eating memory.
        r.text = "(a{1000}){1000}".into();
        r.regex = true;
        assert!(compile(&r).is_err());
        // Broken and disabled rules are skipped.
        let mut off = rule("ok", HlColor::Green);
        off.enabled = false;
        assert!(Highlighter::new(&[r, off]).is_empty());
    }

    #[test]
    fn empty_regex_matches_are_ignored() {
        let mut r = rule("x*", HlColor::Red);
        r.regex = true;
        r.whole_word = false;
        let h = Highlighter::new(&[r]);
        assert_eq!(words(&h, "abxxc"), vec![("xx".into(), HlColor::Red)]);
    }

    #[test]
    fn earlier_rules_win_on_overlap() {
        let mut long = rule("connection failed", HlColor::Orange);
        long.whole_word = true;
        let h = Highlighter::new(&[
            long,
            rule("failed", HlColor::Red),
            rule("connection", HlColor::Blue),
        ]);
        assert_eq!(
            words(&h, "connection failed; failed"),
            vec![
                ("connection failed".into(), HlColor::Orange),
                ("failed".into(), HlColor::Red),
            ]
        );
        // Partial overlap: the later rule colors only the rest.
        let mut a = rule("abc", HlColor::Red);
        a.whole_word = false;
        let mut b = rule("bcd", HlColor::Green);
        b.whole_word = false;
        let h = Highlighter::new(&[a, b]);
        assert_eq!(
            words(&h, "abcd"),
            vec![("abc".into(), HlColor::Red), ("d".into(), HlColor::Green)]
        );
    }

    #[test]
    fn cache_returns_same_result() {
        let h = Highlighter::new(&default_highlight_rules());
        let a = h.line("fatal: x");
        let b = h.line("fatal: x");
        assert!(Rc::ptr_eq(&a, &b));
    }

    #[test]
    fn theme_shades_differ() {
        assert_ne!(color(HlColor::Yellow, true), color(HlColor::Yellow, false));
    }
}
