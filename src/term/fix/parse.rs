//! A shell command line as words with their byte ranges, so a correction can
//! change one word and leave every other byte alone. Deliberately partial:
//! whatever is not a plain list of simple commands (substitutions, groups,
//! here-documents, loops, comments) is refused, and then nothing is suggested.

/// One word of the line.
#[derive(Clone)]
pub struct Word {
    /// Byte range in the line, quotes included.
    pub start: usize,
    pub end: usize,
    /// The word without its quotes and escapes.
    pub text: String,
    /// Written without quotes, escapes, variables or wildcards: the raw text
    /// is the value.
    pub plain: bool,
}

/// A simple command: everything between two operators.
#[derive(Clone)]
pub struct Part {
    /// Never empty. Redirections and their targets are left out.
    pub words: Vec<Word>,
    /// The command itself, after assignments and `sudo`, `time` and the like.
    pub cmd: usize,
    /// Index of `sudo` or `doas`.
    pub sudo: Option<usize>,
    /// Standard output into a file: where the operator starts, the target, and
    /// whether it appends (`>>`).
    pub redirect: Option<(usize, Word, bool)>,
    /// Number of redirections of any kind.
    pub redirects: usize,
    /// Part of a pipeline or run in the background.
    pub piped: bool,
    /// Follows `||`.
    pub after_or: bool,
}

/// Words that start or continue a compound command. A line with one of them in
/// command position is refused.
const KEYWORDS: &str =
    " if then else elif fi for while until do done case esac function select [[ { } ! ";

/// Operators, the longer ones first. `(` is here because it is refused.
const OPERATORS: &[&str] = &["&&", "||", "|&", "&>>", "&>", ";", "|", "&", ">", "<", "("];

/// `NAME=value` in front of a command.
fn is_assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

impl Part {
    /// Finds the command behind assignments and wrappers such as `sudo -u me`.
    /// `None` for an empty command or a shell keyword.
    fn new(words: Vec<Word>) -> Option<Self> {
        let (mut cmd, mut sudo) = (0, None);
        while cmd + 1 < words.len() {
            let w = words[cmd].text.as_str();
            let is_sudo = matches!(w, "sudo" | "doas");
            if is_sudo {
                sudo = Some(cmd);
            } else if !is_assignment(w)
                && !matches!(w, "time" | "nohup" | "env" | "command" | "exec")
            {
                break;
            }
            cmd += 1;
            if is_assignment(w) {
                continue;
            }
            // Options of the wrapper, with their values in the case of sudo.
            while cmd + 1 < words.len() && words[cmd].text.starts_with('-') {
                let takes_value =
                    is_sudo && matches!(words[cmd].text.as_str(), "-u" | "-g" | "-h" | "-p" | "-C");
                cmd += 1 + usize::from(takes_value && cmd + 2 < words.len());
            }
        }
        if words.is_empty() || KEYWORDS.contains(&format!(" {} ", words[cmd].text)) {
            return None;
        }
        Some(Self {
            words,
            cmd,
            sudo,
            redirect: None,
            redirects: 0,
            piped: false,
            after_or: false,
        })
    }

    /// The command's name without its folder (and `.exe`).
    pub fn name(&self) -> &str {
        let w = self.words[self.cmd].text.as_str();
        let base = w.rsplit(['/', '\\']).next().unwrap_or(w);
        base.strip_suffix(".exe").unwrap_or(base)
    }

    /// Index of the first argument that is not an option.
    pub fn sub(&self) -> Option<usize> {
        (self.cmd + 1..self.words.len()).find(|&i| !self.words[i].text.starts_with('-'))
    }

    /// Text of [`Self::sub`], or "".
    pub fn sub_text(&self) -> &str {
        self.sub().map_or("", |i| &self.words[i].text)
    }

    /// Index of the argument that reads `text`.
    pub fn arg(&self, text: &str) -> Option<usize> {
        (self.cmd + 1..self.words.len()).find(|&i| self.words[i].text == text)
    }

    /// Indexes of the arguments after `i` that are not options.
    pub fn operands(&self, i: usize) -> Vec<usize> {
        (i + 1..self.words.len())
            .filter(|&i| !self.words[i].text.starts_with('-'))
            .collect()
    }
}

/// Splits `line`. `windows`: PowerShell or cmd, where `\` is no escape.
/// `None`: not a plain list of simple commands.
pub fn parse(line: &str, windows: bool) -> Option<Vec<Part>> {
    let b = line.as_bytes();
    let mut parts: Vec<Part> = Vec::new();
    let mut words: Vec<Word> = Vec::new();
    let mut redirect = None;
    let mut redirects = 0;
    // The next word is the target of this redirection: where it starts, whether
    // it appends, and whether it is the standard output, which rules care about.
    let mut target: Option<(usize, bool, bool)> = None;
    let (mut piped, mut after_or) = (false, false);
    let mut i = 0;
    loop {
        while i < b.len() && matches!(b[i], b' ' | b'\t') {
            i += 1;
        }
        let op = if i >= b.len() {
            ""
        } else {
            let rest = &line[i..];
            OPERATORS
                .iter()
                .copied()
                .find(|op| rest.starts_with(op))
                .unwrap_or("word")
        };
        // "" is the end of the line, "word" anything that is no operator.
        match op {
            "(" => return None,
            ">" | "<" | "&>" | "&>>" => {
                if target.is_some() || line[i..].starts_with("<<") || line[i..].starts_with("<(") {
                    return None;
                }
                // `2>`: the digit belongs to the operator.
                let mut keep = op == ">";
                let mut start = i;
                if words
                    .last()
                    .is_some_and(|w| w.end == i && w.text.bytes().all(|c| c.is_ascii_digit()))
                {
                    let fd = words.pop()?;
                    start = fd.start;
                    keep &= fd.text == "1";
                }
                // `>>` appends; `>&` and `>|` are one operator as well.
                i += op.len();
                let append = op == ">" && b.get(i) == Some(&b'>');
                i += usize::from(append);
                if matches!(b.get(i), Some(b'&' | b'|')) {
                    i += 1;
                }
                redirects += 1;
                target = Some((start, append, keep));
            }
            "word" => {
                let (word, next) = read_word(line, i, windows)?;
                i = next;
                match target.take() {
                    Some((start, append, true)) => redirect = Some((start, word, append)),
                    Some(_) => {}
                    None => words.push(word),
                }
            }
            // An operator between commands, or the end: this part is complete.
            _ => {
                if target.is_some() {
                    return None;
                }
                let pipe = matches!(op, "|" | "|&");
                if words.is_empty() {
                    // A trailing `;` or `&` is fine, `a && && b` is not.
                    if !(op.is_empty() && !parts.is_empty() && redirects == 0) {
                        return None;
                    }
                } else {
                    let mut p = Part::new(std::mem::take(&mut words))?;
                    p.redirect = redirect.take();
                    p.redirects = std::mem::take(&mut redirects);
                    p.piped = piped || pipe || op == "&";
                    p.after_or = after_or;
                    parts.push(p);
                }
                if op.is_empty() {
                    return Some(parts);
                }
                // `a || b && c`: c may run after b as well as after a.
                piped = pipe;
                after_or = op == "||" || (after_or && op == "&&");
                i += op.len();
            }
        }
    }
}

/// Reads the word that starts at byte `start` and returns it with the position
/// after it. `None` if it holds a substitution, a comment or an open quote.
fn read_word(line: &str, start: usize, windows: bool) -> Option<(Word, usize)> {
    let mut text = String::new();
    let mut plain = true;
    let mut quote: Option<char> = None;
    let mut chars = line[start..].char_indices().peekable();
    let mut end = line.len();
    while let Some((at, c)) = chars.next() {
        match (quote, c) {
            // Substitutions: what runs is not visible here.
            (None | Some('"'), '`') => return None,
            (None | Some('"'), '$') if matches!(chars.peek(), Some((_, '(' | '{' | '\''))) => {
                return None;
            }
            (Some(q), _) if c == q => quote = None,
            (Some('"') | None, '\\') if !windows => {
                plain = false;
                text.push(chars.next()?.1);
            }
            (Some(_), _) => text.push(c),
            (None, '\'' | '"') => {
                plain = false;
                quote = Some(c);
            }
            (None, ' ' | '\t' | ';' | '|' | '&' | '<' | '>') => {
                end = start + at;
                break;
            }
            (None, '(' | ')') => return None,
            (None, '#') if at == 0 => return None,
            (None, _) => {
                // The shell expands these, so the program saw something else.
                // Only a lone `$` (a copied prompt) stands for itself.
                if matches!(c, '$' | '*' | '?' | '[' | '{' | '!') && line[start..].len() > 1 {
                    plain &= c == '$' && line[start + at + 1..].starts_with(' ');
                }
                text.push(c);
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    Some((
        Word {
            start,
            end,
            text,
            plain,
        },
        end,
    ))
}
