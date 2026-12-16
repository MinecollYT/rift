//! Password generator. Uses the OS random generator (`SysRng`); every
//! chosen character class appears at least once (rejection sampling, so the
//! result stays uniform over all passwords that qualify).

use rand::RngExt as _;
use rand::rand_core::UnwrapErr;
use rand::rngs::SysRng;
use zeroize::Zeroizing;

pub const MIN_LEN: usize = 4;
pub const MAX_LEN: usize = 128;
pub const MIN_WORDS: usize = 4;
pub const MAX_WORDS: usize = 12;
/// Upper bound for the rejection sampling in [`generate_with`].
const MAX_TRIES: usize = 10_000;

/// EFF short wordlist 1 (1296 words, 4 dice; CC BY 3.0, see THIRD_PARTY.md).
/// Lines are `1111<TAB>word`.
static WORDLIST: &str = include_str!("../../assets/wordlists/eff_short_wordlist_1.txt");

fn words() -> &'static [&'static str] {
    static WORDS: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    WORDS.get_or_init(|| {
        WORDLIST
            .lines()
            .filter_map(|l| l.split('\t').nth(1))
            .map(str::trim)
            .filter(|w| !w.is_empty())
            .collect()
    })
}

const LOWER: &str = "abcdefghijklmnopqrstuvwxyz";
const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const DIGITS: &str = "0123456789";
/// No quotes, backslash, backtick or space: those break when pasted into
/// shells or config files.
const SYMBOLS: &str = "!#$%&()*+,-./:;<=>?@[]^_{|}~";
/// Easy to mix up when read or typed.
const SIMILAR: &str = "il1Lo0OI|";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Options {
    pub length: usize,
    pub lower: bool,
    pub upper: bool,
    pub digits: bool,
    pub symbols: bool,
    pub exclude_similar: bool,
    /// Words from the EFF list instead of characters. `upper` then
    /// capitalizes each word, `digits` adds one digit to one word; the
    /// other classes do not apply.
    pub passphrase: bool,
    pub words: usize,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            length: 20,
            lower: true,
            upper: true,
            digits: true,
            symbols: true,
            exclude_similar: false,
            passphrase: false,
            words: 6,
        }
    }
}

impl Options {
    /// The chosen classes, each without the similar characters if wanted.
    fn classes(&self) -> Vec<Vec<char>> {
        [
            (self.lower, LOWER),
            (self.upper, UPPER),
            (self.digits, DIGITS),
            (self.symbols, SYMBOLS),
        ]
        .into_iter()
        .filter(|(on, _)| *on)
        .map(|(_, set)| {
            set.chars()
                .filter(|c| !(self.exclude_similar && SIMILAR.contains(*c)))
                .collect()
        })
        .collect()
    }

    fn length(&self) -> usize {
        self.length.clamp(MIN_LEN, MAX_LEN)
    }

    fn word_count(&self) -> usize {
        self.words.clamp(MIN_WORDS, MAX_WORDS)
    }

    /// Entropy in bits: length * log2(pool size). Requiring every class once
    /// lowers it slightly; the difference is far below one bit for sane
    /// lengths. 0 without any class.
    pub fn entropy_bits(&self) -> f64 {
        if self.passphrase {
            let n = self.word_count() as f64;
            let digit = if self.digits {
                10f64.log2() + n.log2()
            } else {
                0.0
            };
            return n * (words().len() as f64).log2() + digit;
        }
        let pool: usize = self.classes().iter().map(Vec::len).sum();
        if pool == 0 {
            return 0.0;
        }
        self.length() as f64 * (pool as f64).log2()
    }
}

/// No character class chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NoClasses;

/// Generates a password with the OS random generator.
pub fn generate(opts: &Options) -> Result<Zeroizing<String>, NoClasses> {
    generate_with(opts, &mut UnwrapErr(SysRng))
}

pub fn generate_with<R: rand::Rng + ?Sized>(
    opts: &Options,
    rng: &mut R,
) -> Result<Zeroizing<String>, NoClasses> {
    if opts.passphrase {
        return Ok(passphrase(opts, rng));
    }
    let classes = opts.classes();
    if classes.is_empty() {
        return Err(NoClasses);
    }
    let pool: Vec<char> = classes.iter().flatten().copied().collect();
    let len = opts.length();
    let mut out = Zeroizing::new(String::with_capacity(len * 4));
    // With at least 4 characters and at most 4 classes this ends quickly;
    // the bound only guards against a logic error.
    for _ in 0..MAX_TRIES {
        out.clear();
        for _ in 0..len {
            out.push(pool[rng.random_range(0..pool.len())]);
        }
        if classes
            .iter()
            .all(|set| out.chars().any(|c| set.contains(&c)))
        {
            break;
        }
    }
    Ok(out)
}

/// Words joined by `-`; capitalized and with one digit if chosen.
fn passphrase<R: rand::Rng + ?Sized>(opts: &Options, rng: &mut R) -> Zeroizing<String> {
    let list = words();
    let n = opts.word_count();
    let digit_at = opts.digits.then(|| rng.random_range(0..n));
    let mut out = Zeroizing::new(String::with_capacity(n * 8));
    for i in 0..n {
        if i > 0 {
            out.push('-');
        }
        let w = list[rng.random_range(0..list.len())];
        let mut chars = w.chars();
        if opts.upper
            && let Some(first) = chars.next()
        {
            out.extend(first.to_uppercase());
            out.push_str(chars.as_str());
        } else {
            out.push_str(w);
        }
        if digit_at == Some(i) {
            out.push(char::from(b'0' + rng.random_range(0..10u8)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng as _;
    use rand::rngs::StdRng;

    fn rng() -> StdRng {
        StdRng::seed_from_u64(7)
    }

    #[test]
    fn length_is_clamped() {
        let mut r = rng();
        let o = |length| Options {
            length,
            ..Options::default()
        };
        assert_eq!(
            generate_with(&o(1), &mut r).unwrap().chars().count(),
            MIN_LEN
        );
        assert_eq!(
            generate_with(&o(500), &mut r).unwrap().chars().count(),
            MAX_LEN
        );
        assert_eq!(generate_with(&o(33), &mut r).unwrap().chars().count(), 33);
    }

    #[test]
    fn only_chosen_classes_and_each_present() {
        let mut r = rng();
        let opts = Options {
            length: 4,
            lower: false,
            upper: true,
            digits: true,
            symbols: false,
            exclude_similar: false,
            ..Options::default()
        };
        for _ in 0..500 {
            let p = generate_with(&opts, &mut r).unwrap();
            assert!(
                p.chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
            );
            assert!(p.chars().any(|c| c.is_ascii_uppercase()), "{}", *p);
            assert!(p.chars().any(|c| c.is_ascii_digit()), "{}", *p);
        }
    }

    #[test]
    fn every_class_appears_with_all_four() {
        let mut r = rng();
        let opts = Options {
            length: 4,
            ..Options::default()
        };
        for _ in 0..500 {
            let p = generate_with(&opts, &mut r).unwrap();
            assert!(p.chars().any(|c| c.is_ascii_lowercase()));
            assert!(p.chars().any(|c| c.is_ascii_uppercase()));
            assert!(p.chars().any(|c| c.is_ascii_digit()));
            assert!(p.chars().any(|c| SYMBOLS.contains(c)));
        }
    }

    #[test]
    fn exclude_similar() {
        let mut r = rng();
        let opts = Options {
            length: 128,
            exclude_similar: true,
            ..Options::default()
        };
        for _ in 0..50 {
            let p = generate_with(&opts, &mut r).unwrap();
            assert!(!p.chars().any(|c| SIMILAR.contains(c)), "{}", *p);
        }
    }

    #[test]
    fn no_class_is_an_error() {
        let opts = Options {
            lower: false,
            upper: false,
            digits: false,
            symbols: false,
            ..Options::default()
        };
        assert_eq!(generate_with(&opts, &mut rng()), Err(NoClasses));
        assert_eq!(opts.entropy_bits(), 0.0);
    }

    #[test]
    fn distribution_is_flat() {
        // Digits only: 10 symbols, 200_000 draws; each should be near 10 %.
        let mut r = rng();
        let opts = Options {
            length: 100,
            lower: false,
            upper: false,
            digits: true,
            symbols: false,
            exclude_similar: false,
            ..Options::default()
        };
        let mut counts = [0usize; 10];
        for _ in 0..2000 {
            for c in generate_with(&opts, &mut r).unwrap().chars() {
                counts[c.to_digit(10).unwrap() as usize] += 1;
            }
        }
        let n: usize = counts.iter().sum();
        let expected = n as f64 / 10.0;
        // Chi-square with 9 degrees of freedom; 27.88 is the 0.1 % bound.
        let chi: f64 = counts
            .iter()
            .map(|&c| (c as f64 - expected).powi(2) / expected)
            .sum();
        assert!(chi < 27.88, "chi-square {chi}, counts {counts:?}");
    }

    #[test]
    fn entropy_matches_pool() {
        let opts = Options {
            length: 10,
            lower: false,
            upper: false,
            digits: true,
            symbols: false,
            exclude_similar: false,
            ..Options::default()
        };
        assert!((opts.entropy_bits() - 10.0 * 10f64.log2()).abs() < 1e-9);
        let all = Options::default();
        let pool = (26 + 26 + 10 + SYMBOLS.len()) as f64;
        assert!((all.entropy_bits() - 20.0 * pool.log2()).abs() < 1e-9);
    }

    #[test]
    fn wordlist_is_complete() {
        assert_eq!(words().len(), 1296);
        assert!(words().contains(&"yo-yo"));
    }

    #[test]
    fn passphrase_words_digit_and_caps() {
        let mut r = rng();
        let opts = Options {
            passphrase: true,
            words: 5,
            upper: true,
            digits: true,
            ..Options::default()
        };
        for _ in 0..200 {
            let p = generate_with(&opts, &mut r).unwrap();
            // `yo-yo` contains the separator itself, so count digits and
            // capitals instead of splitting.
            assert_eq!(p.chars().filter(char::is_ascii_digit).count(), 1, "{}", *p);
            assert_eq!(
                p.chars().filter(char::is_ascii_uppercase).count(),
                5,
                "{}",
                *p
            );
        }
        let plain = Options {
            passphrase: true,
            words: 1,
            upper: false,
            digits: false,
            ..Options::default()
        };
        let p = generate_with(&plain, &mut r).unwrap();
        assert!(p.chars().all(|c| c.is_ascii_lowercase() || c == '-'));
        let expected = MIN_WORDS as f64 * 1296f64.log2();
        assert!((plain.entropy_bits() - expected).abs() < 1e-9);
    }

    #[test]
    fn os_rng_works() {
        let a = generate(&Options::default()).unwrap();
        let b = generate(&Options::default()).unwrap();
        assert_ne!(*a, *b);
    }
}
