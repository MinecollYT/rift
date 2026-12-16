//! The UI language and the number formats that go with it.
//!
//! The texts live in `locales/<code>.yml` and are read with `rust_i18n::t!`.
//! [`LANGUAGES`] lists every language with its name, number format, date order
//! and UI font; everything that offers or matches languages reads that table.
//! This file also picks the language at startup and after a change in the
//! settings ([`init`]), and it formats and parses numbers the way that language
//! writes them. The tests below keep the locale files in step with each other
//! and with the keys used in `src/`.
//!
//! To add a language: a [`Language`] variant, a row in [`LANGUAGES`] and a
//! locale file.

use crate::model::Language;

/// One language Rift is translated into.
pub struct Lang {
    /// Name of the locale file, and what config.toml stores.
    pub code: &'static str,
    pub language: Language,
    /// The language's own name. Never translated, so everybody finds theirs.
    pub name: &'static str,
    /// English name, for the search in the command palette.
    pub english: &'static str,
    decimal: &'static str,
    group: &'static str,
    /// Separator of day, month and year; `None` writes ISO dates, which are
    /// unambiguous in English and usual in East Asia.
    date: Option<char>,
    /// UI font where the Windows one has no glyphs. These ship with Windows and
    /// have the Latin letters of Segoe UI. Naming the family also settles the
    /// regional shape of characters that Chinese and Japanese share.
    font: Option<&'static str>,
}

/// Every UI language, in menu order. The first one is the fallback. Simplified
/// Chinese stands before Traditional, see [`resolve`].
#[rustfmt::skip]
pub const LANGUAGES: &[Lang] = &[
    Lang { code: "en", language: Language::En, name: "English", english: "English", decimal: ".", group: ",", date: None, font: None },
    Lang { code: "de", language: Language::De, name: "Deutsch", english: "German", decimal: ",", group: ".", date: Some('.'), font: None },
    Lang { code: "es", language: Language::Es, name: "Español", english: "Spanish", decimal: ",", group: ".", date: Some('/'), font: None },
    Lang { code: "fr", language: Language::Fr, name: "Français", english: "French", decimal: ",", group: "\u{202f}", date: Some('/'), font: None },
    Lang { code: "pt-BR", language: Language::PtBr, name: "Português (Brasil)", english: "Portuguese (Brazil)", decimal: ",", group: ".", date: Some('/'), font: None },
    Lang { code: "ru", language: Language::Ru, name: "Русский", english: "Russian", decimal: ",", group: "\u{a0}", date: Some('.'), font: None },
    Lang { code: "zh-CN", language: Language::ZhCn, name: "简体中文", english: "Chinese (Simplified)", decimal: ".", group: ",", date: None, font: Some("Microsoft YaHei UI") },
    Lang { code: "zh-TW", language: Language::ZhTw, name: "繁體中文", english: "Chinese (Traditional)", decimal: ".", group: ",", date: None, font: Some("Microsoft JhengHei UI") },
    Lang { code: "ja", language: Language::Ja, name: "日本語", english: "Japanese", decimal: ".", group: ",", date: None, font: Some("Yu Gothic UI") },
    Lang { code: "ko", language: Language::Ko, name: "한국어", english: "Korean", decimal: ".", group: ",", date: None, font: Some("Malgun Gothic") },
];

/// The active language.
pub fn current() -> &'static Lang {
    let code = rust_i18n::locale();
    LANGUAGES
        .iter()
        .find(|l| *l.code == *code)
        .unwrap_or(&LANGUAGES[0])
}

/// The row of `language`, `None` for "System".
pub fn find(language: Language) -> Option<&'static Lang> {
    LANGUAGES.iter().find(|l| l.language == language)
}

/// The options of a language dropdown: "System" under the label given, then
/// every language under its own name.
pub fn choices(system: String) -> Vec<(Language, String)> {
    std::iter::once((Language::System, system))
        .chain(LANGUAGES.iter().map(|l| (l.language, l.name.to_string())))
        .collect()
}

/// Maps a locale name such as "de-AT" or "zh-Hant-HK" to the code of one of
/// [`LANGUAGES`]. Only the language counts, so every "pt" gets Brazilian
/// Portuguese. Chinese goes by the script, or by the region if none is named.
/// Unknown languages get English.
pub fn resolve(locale_name: &str) -> &'static str {
    let name = locale_name.to_ascii_lowercase();
    let mut parts = name.split(['-', '_']);
    let lang = parts.next().unwrap_or("");
    let rest: Vec<&str> = parts.collect();
    if lang == "zh"
        && !rest.contains(&"hans")
        && rest.iter().any(|p| ["hant", "tw", "hk", "mo"].contains(p))
    {
        return "zh-TW";
    }
    LANGUAGES
        .iter()
        .find(|l| l.code.split('-').next() == Some(lang))
        .unwrap_or(&LANGUAGES[0])
        .code
}

/// The Windows display language of the user, e.g. "de-DE" (the language
/// Windows itself shows, not the regional format). Falls back to the user
/// locale. Empty if unavailable.
#[cfg(windows)]
fn system_locale_name() -> String {
    use windows_sys::Win32::Globalization::{
        GetUserDefaultLocaleName, GetUserPreferredUILanguages, MUI_LANGUAGE_NAME,
    };
    // The call fills in a list of languages, the preferred one first. Only that
    // one counts, so the buffer does not need room for a long list.
    let mut buf = [0u16; 256];
    let (mut count, mut len) = (0u32, buf.len() as u32);
    // SAFETY: buf is valid for `len` u16 writes; the call writes a
    // double-NUL terminated list of language names into it.
    let ok = unsafe {
        GetUserPreferredUILanguages(MUI_LANGUAGE_NAME, &mut count, buf.as_mut_ptr(), &mut len)
    };
    if ok != 0 && count > 0 {
        let first: Vec<u16> = buf.iter().copied().take_while(|c| *c != 0).collect();
        if !first.is_empty() {
            return String::from_utf16_lossy(&first);
        }
    }
    // No usable answer: take the user's regional format instead.
    let mut buf = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
    // SAFETY: buf is valid for 85 u16 writes, matching the length passed.
    let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    // `n` counts the closing NUL, so 1 would be an empty name.
    if n > 1 {
        String::from_utf16_lossy(&buf[..n as usize - 1])
    } else {
        String::new()
    }
}

/// Rift only runs on Windows. Other targets have no language to ask for, which
/// gives English.
#[cfg(not(windows))]
fn system_locale_name() -> String {
    String::new()
}

/// Sets the language of every following `t!` call. `override_code` is the
/// user's choice in the settings ("de", "pt-BR"), `None` means "System" and
/// follows the Windows display language. Texts that are already on screen
/// change with the next render.
pub fn init(override_code: Option<&str>) {
    let code = match override_code {
        Some(c) => resolve(c),
        None => resolve(&system_locale_name()),
    };
    rust_i18n::set_locale(code);
}

/// The font for UI text in the active language, `None` for the one Windows
/// uses itself.
pub fn ui_font() -> Option<&'static str> {
    current().font
}

/// Decimal separator of the UI language ("," in German).
pub fn decimal_sep() -> &'static str {
    current().decimal
}

/// `v` with `places` decimals in the UI language ("4,0" in German).
pub fn decimal(v: f64, places: usize) -> String {
    current().decimal(v, places)
}

/// `v` for a number field: `places` decimals in the UI language, whole
/// numbers with thousands separators ("10.000" in German).
pub fn number(v: f64, places: usize) -> String {
    current().number(v, places)
}

/// A date in the UI language ("31.12.2026" in German, "2026-12-31" in English).
pub fn date(y: i64, m: u32, d: u32) -> String {
    current().date(y, m, d)
}

impl Lang {
    fn decimal(&self, v: f64, places: usize) -> String {
        format!("{v:.places$}").replace('.', self.decimal)
    }

    fn number(&self, v: f64, places: usize) -> String {
        if places == 0 {
            integer_with(v.round() as i64, self.group)
        } else {
            self.decimal(v, places)
        }
    }

    fn date(&self, y: i64, m: u32, d: u32) -> String {
        match self.date {
            Some(sep) => format!("{d:02}{sep}{m:02}{sep}{y:04}"),
            None => format!("{y:04}-{m:02}-{d:02}"),
        }
    }
}

/// Whole number with `sep` between the thousands.
fn integer_with(v: i64, sep: &str) -> String {
    let digits = v.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if v < 0 {
        out.push('-');
    }
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push_str(sep);
        }
        out.push(c);
    }
    out
}

/// Parses what the user typed into a number field. Both separators work in
/// every language ("1,2" and "1.2"). With `places == 0` (a whole-number
/// field) "." "," and spaces, also the no-break ones of French and Russian, are
/// thousands separators ("10.000").
pub fn parse_number(text: &str, places: usize) -> Option<f64> {
    let t: String = text
        .trim()
        .chars()
        .filter(|c| !matches!(c, ' ' | '\u{a0}' | '\u{202f}' | '\''))
        .collect();
    if t.is_empty() {
        return None;
    }
    let t = if places == 0 {
        t.replace(['.', ','], "")
    } else {
        // The last separator is the decimal one, earlier ones group.
        match t.rfind(['.', ',']) {
            Some(i) => format!("{}.{}", t[..i].replace(['.', ','], ""), &t[i + 1..]),
            // No separator at all, so this is a whole number already.
            None => t,
        }
    };
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// How many decimals a number field shows when its buttons step by `step`: as
/// many as the step itself has (0.1 gives 1, 1000 gives 0).
pub fn places_for_step(step: f64) -> usize {
    let s = step.to_string();
    s.split('.').nth(1).map_or(0, str::len)
}

/// Translates the language setting into the argument of [`init`].
pub fn code_for(language: Language) -> Option<&'static str> {
    find(language).map(|l| l.code)
}

/// The codes of all languages, for tests that look at every translation.
#[cfg(test)]
pub fn codes() -> impl Iterator<Item = &'static str> {
    LANGUAGES.iter().map(|l| l.code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    /// config.toml stays readable with a language this version does not know.
    #[test]
    fn stored_language_reads_back_and_unknown_is_system() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct Config {
            language: Language,
        }
        let read = |code: &str| {
            toml::from_str::<Config>(&format!("language = \"{code}\""))
                .unwrap()
                .language
        };
        for l in LANGUAGES {
            let stored = toml::to_string(&Config {
                language: l.language,
            })
            .unwrap();
            assert_eq!(stored.trim(), format!("language = \"{}\"", l.code));
            assert_eq!(read(l.code), l.language);
        }
        assert_eq!(read("pt-br"), Language::PtBr);
        assert_eq!(read("system"), Language::System);
        assert_eq!(read("xx"), Language::System);
    }

    /// config.toml stores the code, so the name of a variant and its row in the
    /// table belong together.
    #[test]
    fn settings_store_the_code() {
        #[derive(serde::Serialize, serde::Deserialize)]
        struct S {
            language: Language,
        }
        assert_eq!(code_for(Language::System), None);
        for l in LANGUAGES {
            assert_eq!(code_for(l.language), Some(l.code));
            let text = format!("language = \"{}\"\n", l.code);
            let s: S = toml::from_str(&text).unwrap();
            assert_eq!(s.language, l.language);
            assert_eq!(toml::to_string(&s).unwrap(), text);
        }
    }

    #[test]
    fn languages_are_distinct() {
        let count = |f: fn(&Lang) -> &str| LANGUAGES.iter().map(f).collect::<BTreeSet<_>>().len();
        assert_eq!(count(|l| l.code), LANGUAGES.len());
        assert_eq!(count(|l| l.name), LANGUAGES.len());
        assert_eq!(count(|l| l.english), LANGUAGES.len());
    }

    /// GPUI rescans all fonts for a family it cannot find, so the names have to
    /// be right.
    #[cfg(windows)]
    #[test]
    fn ui_fonts_ship_with_windows() {
        for font in LANGUAGES.iter().filter_map(|l| l.font) {
            assert!(crate::platform::font_family_installed(font), "{font}");
        }
    }

    #[test]
    fn numbers_and_dates_per_language() {
        let check = |code: &str, whole: &str, decimal: &str, date: &str| {
            let l = LANGUAGES.iter().find(|l| l.code == code).unwrap();
            assert_eq!(l.number(-1234567., 0), whole, "{code}");
            assert_eq!(l.number(12.5, 1), decimal, "{code}");
            assert_eq!(l.date(2026, 3, 9), date, "{code}");
        };
        for code in ["en", "zh-CN", "zh-TW", "ja", "ko"] {
            check(code, "-1,234,567", "12.5", "2026-03-09");
        }
        check("de", "-1.234.567", "12,5", "09.03.2026");
        check("es", "-1.234.567", "12,5", "09/03/2026");
        check("pt-BR", "-1.234.567", "12,5", "09/03/2026");
        check("fr", "-1\u{202f}234\u{202f}567", "12,5", "09/03/2026");
        check("ru", "-1\u{a0}234\u{a0}567", "12,5", "09.03.2026");
    }

    /// What a number field shows is read back as the same number.
    #[test]
    fn numbers_round_trip_in_every_language() {
        for l in LANGUAGES {
            for (v, places) in [(0., 0), (-1234567., 0), (10000., 0), (0.5, 1), (1234.25, 2)] {
                let text = l.number(v, places);
                assert_eq!(parse_number(&text, places), Some(v), "{}: {text}", l.code);
            }
        }
    }

    #[test]
    fn numbers_parse_with_either_separator() {
        assert_eq!(parse_number("1,2", 1), Some(1.2));
        assert_eq!(parse_number(" 1.2 ", 1), Some(1.2));
        assert_eq!(parse_number("10.000", 0), Some(10000.));
        assert_eq!(parse_number("10,000", 0), Some(10000.));
        assert_eq!(parse_number("1.000,5", 1), Some(1000.5));
        assert_eq!(parse_number("", 0), None);
        assert_eq!(parse_number("abc", 1), None);
        assert_eq!(places_for_step(0.1), 1);
        assert_eq!(places_for_step(1000.), 0);
        assert_eq!(integer_with(10000, "."), "10.000");
        assert_eq!(integer_with(-1234567, ","), "-1,234,567");
        assert_eq!(integer_with(999, "."), "999");
    }

    #[test]
    fn locale_names_resolve() {
        for (name, code) in [
            ("de", "de"),
            ("de-AT", "de"),
            ("en-GB", "en"),
            ("es-MX", "es"),
            ("fr_CA", "fr"),
            ("pt-BR", "pt-BR"),
            ("pt-PT", "pt-BR"),
            ("ru-RU", "ru"),
            ("ja-JP", "ja"),
            ("ko-KR", "ko"),
            ("zh", "zh-CN"),
            ("zh-CN", "zh-CN"),
            ("zh-SG", "zh-CN"),
            ("zh-Hans-HK", "zh-CN"),
            ("zh-Hant", "zh-TW"),
            ("zh-TW", "zh-TW"),
            ("zh-HK", "zh-TW"),
            ("ZH-mo", "zh-TW"),
            ("it-IT", "en"),
            ("", "en"),
        ] {
            assert_eq!(resolve(name), code, "{name}");
        }
        // `init` sends the codes themselves through it too.
        for code in codes() {
            assert_eq!(resolve(code), code);
        }
    }

    #[test]
    fn init_override_sets_locale() {
        init(Some("de"));
        assert_eq!(&*rust_i18n::locale(), "de");
        init(Some("en"));
        assert_eq!(&*rust_i18n::locale(), "en");
    }

    /// Keys and raw texts (with their quotes) of a locale file. The files are
    /// flat, so every key starts at the beginning of a line; indented lines
    /// continue a text.
    fn texts(code: &str) -> Result<BTreeMap<String, String>, String> {
        let path = format!("{}/locales/{code}.yml", env!("CARGO_MANIFEST_DIR"));
        let file = std::fs::read_to_string(&path).map_err(|e| format!("{code}.yml: {e}"))?;
        let mut out = BTreeMap::new();
        let mut last = String::new();
        for line in file.lines() {
            if line.starts_with('#') || line.trim().is_empty() {
                continue;
            }
            if line.starts_with(' ') {
                if let Some(text) = out.get_mut(&last) {
                    *text += line;
                }
            } else if let Some((key, text)) = line.split_once(':') {
                last = key.trim().to_string();
                out.insert(last.clone(), text.to_string());
            }
        }
        out.remove("_version");
        Ok(out)
    }

    /// The keys of en.yml.
    fn keys() -> BTreeSet<String> {
        texts("en").unwrap().into_keys().collect()
    }

    /// The `%{names}` in a text.
    fn placeholders(text: &str) -> BTreeSet<&str> {
        text.split("%{")
            .skip(1)
            .filter_map(|t| t.split_once('}').map(|(name, _)| name))
            .collect()
    }

    #[test]
    fn every_language_is_complete() {
        let en = texts("en").unwrap();
        assert!(!en.is_empty());
        let mut wrong = Vec::new();
        for code in codes() {
            let other = match texts(code) {
                Ok(t) => t,
                Err(e) => {
                    wrong.push(e);
                    continue;
                }
            };
            for (key, text) in &en {
                match other.get(key) {
                    None => wrong.push(format!("{code}.yml: {key} is missing")),
                    Some(t) if placeholders(t) != placeholders(text) => {
                        wrong.push(format!("{code}.yml: {key} has other placeholders"))
                    }
                    Some(_) => {}
                }
            }
            for key in other.keys().filter(|k| !en.contains_key(*k)) {
                wrong.push(format!("{code}.yml: {key} is not in en.yml"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// Text of every `.rs` file under `src/`.
    fn sources() -> Vec<String> {
        fn walk(dir: &std::path::Path, out: &mut Vec<String>) {
            for entry in std::fs::read_dir(dir).unwrap().flatten() {
                let p = entry.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|e| e == "rs") {
                    out.push(std::fs::read_to_string(&p).unwrap());
                }
            }
        }
        let mut out = Vec::new();
        walk(
            &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut out,
        );
        out
    }

    /// Keys written as a literal in a `t!` call.
    fn literal_keys(src: &str) -> Vec<String> {
        let mut out = Vec::new();
        for (i, _) in src.match_indices("t!(") {
            let before = src[..i].chars().next_back();
            if before.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '"') {
                continue; // format!(, print!(, inside a string
            }
            let rest = src[i + 3..].trim_start();
            if let Some(rest) = rest.strip_prefix('"')
                && let Some(end) = rest.find('"')
            {
                out.push(rest[..end].to_string());
            }
        }
        out
    }

    #[test]
    fn every_literal_key_exists() {
        let en = keys();
        let missing: BTreeSet<String> = sources()
            .iter()
            .flat_map(|s| literal_keys(s))
            .filter(|k| !en.contains(k))
            .collect();
        assert!(
            missing.is_empty(),
            "t!() keys missing in locales: {missing:?}"
        );
    }

    /// Every key is used: quoted somewhere in `src/` (also keys passed
    /// around before `t!(key)`), or built at runtime from an action or
    /// a connection icon id.
    #[test]
    fn no_unused_keys() {
        let all = sources().concat();
        let actions: BTreeSet<String> =
            crate::keymap::preset(crate::model::KeymapPreset::default())
                .into_keys()
                .map(crate::ui::settings::action_key)
                .collect();
        let icons: BTreeSet<String> = crate::ui::conn_icons::CATALOG
            .iter()
            .map(|i| format!("conn_icon.{}", i.id))
            .collect();
        let unused: Vec<String> = keys()
            .into_iter()
            .filter(|k| {
                !all.contains(&format!("\"{k}\"")) && !actions.contains(k) && !icons.contains(k)
            })
            .collect();
        assert!(unused.is_empty(), "locale keys used nowhere: {unused:?}");
    }
}
