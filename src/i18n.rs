//! UI language selection on top of rust-i18n. Strings live in `locales/*.yml`.

/// Maps a Windows locale name (e.g. "de-AT") to a supported UI language code.
pub fn resolve(locale_name: &str) -> &'static str {
    let lang = locale_name.split(['-', '_']).next().unwrap_or("");
    if lang.eq_ignore_ascii_case("de") {
        "de"
    } else {
        "en"
    }
}

/// The Windows display language of the user, e.g. "de-DE" (the language
/// Windows itself shows, not the regional format). Falls back to the user
/// locale. Empty if unavailable.
#[cfg(windows)]
fn system_locale_name() -> String {
    use windows_sys::Win32::Globalization::{
        GetUserDefaultLocaleName, GetUserPreferredUILanguages, MUI_LANGUAGE_NAME,
    };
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
    let mut buf = [0u16; 85]; // LOCALE_NAME_MAX_LENGTH
    // SAFETY: buf is valid for 85 u16 writes, matching the length passed.
    let n = unsafe { GetUserDefaultLocaleName(buf.as_mut_ptr(), buf.len() as i32) };
    if n > 1 {
        String::from_utf16_lossy(&buf[..n as usize - 1])
    } else {
        String::new()
    }
}

#[cfg(not(windows))]
fn system_locale_name() -> String {
    String::new()
}

/// Sets the global UI language. `override_code` is the explicit user choice
/// ("de" or "en"); `None` means "System" (follow the Windows user locale).
pub fn init(override_code: Option<&str>) {
    let code = match override_code {
        Some(c) => resolve(c),
        None => resolve(&system_locale_name()),
    };
    rust_i18n::set_locale(code);
}

/// Decimal separator of the UI language ("," in German).
pub fn decimal_sep() -> &'static str {
    if rust_i18n::locale().starts_with("de") {
        ","
    } else {
        "."
    }
}

/// `v` with `places` decimals in the UI language ("4,0" in German).
pub fn decimal(v: f64, places: usize) -> String {
    let s = format!("{v:.places$}");
    match decimal_sep() {
        "." => s,
        sep => s.replace('.', sep),
    }
}

/// Maps the configured language to the `init` argument (`System` -> `None`).
pub fn code_for(language: crate::model::Language) -> Option<&'static str> {
    use crate::model::Language;
    match language {
        Language::System => None,
        Language::En => Some("en"),
        Language::De => Some("de"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn language_maps_to_code() {
        use crate::model::Language;
        assert_eq!(code_for(Language::System), None);
        assert_eq!(code_for(Language::En), Some("en"));
        assert_eq!(code_for(Language::De), Some("de"));
    }

    #[test]
    fn system_de_maps_to_de() {
        assert_eq!(resolve("de-AT"), "de");
        assert_eq!(resolve("de"), "de");
    }

    #[test]
    fn unknown_maps_to_en() {
        assert_eq!(resolve("fr-FR"), "en");
        assert_eq!(resolve(""), "en");
    }

    #[test]
    fn init_override_sets_locale() {
        init(Some("de"));
        assert_eq!(&*rust_i18n::locale(), "de");
        init(Some("en"));
        assert_eq!(&*rust_i18n::locale(), "en");
    }

    fn keys(file: &str) -> BTreeSet<String> {
        let text =
            std::fs::read_to_string(format!("{}/locales/{file}", env!("CARGO_MANIFEST_DIR")))
                .unwrap();
        text.lines()
            .filter(|l| !l.starts_with(['#', ' ']) && !l.trim().is_empty())
            .filter_map(|l| l.split_once(':').map(|(k, _)| k.trim().to_string()))
            .filter(|k| k != "_version")
            .collect()
    }

    #[test]
    fn locales_have_same_keys() {
        let (en, de) = (keys("en.yml"), keys("de.yml"));
        assert!(!en.is_empty());
        assert_eq!(en, de);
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
        let en = keys("en.yml");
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
        let unused: Vec<String> = keys("en.yml")
            .into_iter()
            .filter(|k| {
                !all.contains(&format!("\"{k}\"")) && !actions.contains(k) && !icons.contains(k)
            })
            .collect();
        assert!(unused.is_empty(), "locale keys used nowhere: {unused:?}");
    }
}
