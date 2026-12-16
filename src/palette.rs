//! Search logic of the command palette: fuzzy matching, ranking and the list of
//! recently used commands. `ui::palette` shows the dialog, and
//! `ui::app::palette_entries` collects the commands.

/// How many recently used commands are remembered. [`rank`] also uses it as the
/// scale for the bonus of a recent command.
const RECENT_CAP: usize = 30;

/// Ids of the commands run from the palette, most recent first. They are kept
/// only while the app runs: in a file they would be a history of the servers
/// the user connects to.
#[derive(Debug, Default, Clone)]
pub struct Recent(Vec<String>);

impl Recent {
    /// Moves command `id` to the top after it was run.
    pub fn touch(&mut self, id: &str) {
        self.0.retain(|r| r != id);
        self.0.insert(0, id.to_string());
        self.0.truncate(RECENT_CAP);
    }

    /// Place of `id` in the list, 0 for the most recent one. `None` if it was
    /// not used.
    pub fn position(&self, id: &str) -> Option<usize> {
        self.0.iter().position(|r| r == id)
    }
}

/// The parts of a command that ranking looks at.
#[derive(Debug, Clone, Copy)]
pub struct Item<'a> {
    /// Id that stays the same between two openings of the palette, for the list
    /// of recent commands.
    pub id: &'a str,
    pub label: &'a str,
    /// Second text of the entry, such as the host or the category. Only used if
    /// the label does not match, and then with less weight.
    pub detail: &'a str,
}

/// How well `query` fits `text`, higher is better. `None` unless every
/// character of `query` appears in `text` in the same order; case and spaces in
/// the query do not matter.
///
/// Hits at the start of the text, at the start of a word and right after the
/// previous hit score more. Gaps cost points, and so does a hit in the middle
/// of a word that does not continue a run, because scattered letters are a weak
/// match. If the characters fit in several ways, the best one counts.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let q: Vec<char> = query
        .chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect();
    if q.is_empty() {
        return Some(0);
    }
    let chars: Vec<char> = text.chars().collect();
    let lower: Vec<char> = chars
        .iter()
        // Exactly one lower-case character per character, so that an index
        // means the same in `lower` and `chars`.
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    // After a space or punctuation, or at a capital letter as in
    // "OpenSettings".
    let word_start = |i: usize| {
        i == 0 || {
            let (prev, c) = (chars[i - 1], chars[i]);
            !prev.is_alphanumeric() || (prev.is_lowercase() && c.is_uppercase())
        }
    };
    // Points for a hit at `i` when the hit before it was at `prev`. Gaps are
    // capped, so a long text is not punished for its length alone.
    let hit = |i: usize, prev: Option<usize>| -> i32 {
        let run = prev.is_some_and(|p| p + 1 == i);
        let mut v = 1;
        if i == 0 {
            v += 8;
        } else if word_start(i) {
            v += 6;
        } else if !run {
            v -= 3;
        }
        v + match prev {
            Some(_) if run => 5,
            Some(p) => -((i - p - 1) as i32).min(6),
            None => -(i as i32).min(5),
        }
    };
    // best[j] is the best score of the query up to the current character if
    // that character is matched at position j. For the next character every
    // earlier position is tried as predecessor. This is quadratic in the length
    // of the text, which is fine for short labels.
    let n = lower.len();
    let mut best: Vec<Option<i32>> = (0..n)
        .map(|j| (lower[j] == q[0]).then(|| hit(j, None)))
        .collect();
    for qc in &q[1..] {
        let mut next = vec![None; n];
        for j in 0..n {
            if lower[j] != *qc {
                continue;
            }
            next[j] = (0..j)
                .filter_map(|k| best[k].map(|s| s + hit(j, Some(k))))
                .max();
        }
        best = next;
    }
    let mut total = best.into_iter().flatten().max()?;
    // The whole query in one piece beats the same letters spread out, most of
    // all at the start of the text or of a word.
    let needle: String = q.iter().collect();
    let hay: String = lower.iter().collect();
    if let Some(byte) = hay.find(&needle) {
        let at = hay[..byte].chars().count();
        total += 10
            + if at == 0 {
                8
            } else if word_start(at) {
                5
            } else {
                0
            };
    }
    Some(total)
}

/// Indexes of the `items` to show for `query`, best first.
///
/// Without a query that is every item: the recently used ones first, then the
/// rest in the given order. With a query only matches are returned, ordered by
/// score, where recent commands get a small bonus. Equal scores are ordered by
/// the detail, then shorter labels first, then as given.
pub fn rank(items: &[Item], query: &str, recent: &Recent) -> Vec<usize> {
    if query.trim().is_empty() {
        let mut order: Vec<usize> = (0..items.len()).collect();
        order.sort_by_key(|&i| recent.position(items[i].id).unwrap_or(usize::MAX));
        return order;
    }
    let mut hits: Vec<(i32, usize)> = items
        .iter()
        .enumerate()
        .filter_map(|(i, item)| {
            let label = score(query, item.label);
            // The detail only counts when the label does not match.
            let detail = score(query, item.detail).map(|s| s / 2 - 10);
            let base = label.or(detail)?;
            let bonus = recent
                .position(item.id)
                .map_or(0, |p| (RECENT_CAP - p) as i32 / 3);
            Some((base + bonus, i))
        })
        .collect();
    hits.sort_by(|(sa, a), (sb, b)| {
        sb.cmp(sa)
            .then_with(|| items[*a].detail.cmp(items[*b].detail))
            .then(
                items[*a]
                    .label
                    .chars()
                    .count()
                    .cmp(&items[*b].label.chars().count()),
            )
            .then(a.cmp(b))
    });
    // With a strong match in the list, scattered letters are noise.
    if let Some(&(top, _)) = hits.first()
        && top >= STRONG
    {
        hits.retain(|(s, _)| *s >= top - WEAK_GAP);
    }
    group_families(items, hits.into_iter().map(|(_, i)| i).collect())
}

/// Keeps entries of one family together, at the place of their best member. A
/// family is everything with the same text before `": "` in the label, such as
/// "Local shell below: PowerShell" and "Local shell below: Ubuntu". `ranked`
/// holds indexes into `items`, best first; labels without `": "` stay put.
fn group_families(items: &[Item], ranked: Vec<usize>) -> Vec<usize> {
    let family = |i: usize| items[i].label.split_once(": ").map(|(f, _)| f);
    let mut out: Vec<usize> = Vec::with_capacity(ranked.len());
    let mut done = vec![false; ranked.len()];
    for a in 0..ranked.len() {
        if done[a] {
            continue;
        }
        let fa = family(ranked[a]);
        for b in a..ranked.len() {
            if !done[b] && (b == a || (fa.is_some() && family(ranked[b]) == fa)) {
                done[b] = true;
                out.push(ranked[b]);
            }
        }
    }
    out
}

/// A match this good (a word or prefix hit) makes far weaker ones noise.
const STRONG: i32 = 15;
/// How far below the best match a hit may score and still be shown.
const WEAK_GAP: i32 = 25;

#[cfg(test)]
mod tests {
    use super::*;

    fn items<'a>(labels: &[&'a str]) -> Vec<Item<'a>> {
        labels
            .iter()
            .map(|l| Item {
                id: l,
                label: l,
                detail: "",
            })
            .collect()
    }

    fn ranked<'a>(labels: &[&'a str], query: &str, recent: &Recent) -> Vec<&'a str> {
        let list = items(labels);
        rank(&list, query, recent)
            .into_iter()
            .map(|i| list[i].label)
            .collect()
    }

    #[test]
    fn subsequence_required_case_insensitive() {
        assert!(score("nwtb", "New tab").is_some());
        assert!(score("NEW", "new tab").is_some());
        assert!(score("tabnew", "New tab").is_none());
        assert!(score("x", "New tab").is_none());
        assert_eq!(score("", "anything"), Some(0));
        assert_eq!(score("   ", "anything"), Some(0));
    }

    #[test]
    fn spaces_in_query_are_ignored() {
        assert!(score("con web", "Connect: web01").is_some());
        assert!(score("conweb", "Connect: web01").is_some());
    }

    #[test]
    fn non_ascii_text() {
        assert!(score("üb", "Über blick").is_some());
        assert!(score("ÜB", "über").is_some());
        assert!(score("spr", "Sprache wechseln").is_some());
    }

    #[test]
    fn prefix_and_word_starts_beat_scattered_hits() {
        let prefix = score("set", "Settings").unwrap();
        let inner = score("set", "Reset zoom").unwrap();
        let scattered = score("set", "Session token").unwrap();
        assert!(prefix > inner, "{prefix} > {inner}");
        assert!(inner > scattered, "{inner} > {scattered}");
        // Word starts: "sr" = Split Right.
        assert!(score("sr", "Split right").unwrap() > score("sr", "Close search").unwrap());
    }

    #[test]
    fn contiguous_beats_gapped() {
        assert!(score("tab", "New tab").unwrap() > score("tab", "Toggle a bar").unwrap());
    }

    #[test]
    fn camel_case_counts_as_word_start() {
        assert!(score("pc", "PuttyConfig").unwrap() > score("pc", "Puttyconfig").unwrap());
    }

    #[test]
    fn rank_filters_and_orders_by_score() {
        let r = Recent::default();
        let got = ranked(
            &["Close tab", "New tab", "Next tab", "Open settings"],
            "nt",
            &r,
        );
        assert_eq!(got, vec!["New tab", "Next tab", "Open settings"]);
        let got = ranked(&["Close tab", "New tab", "Open settings"], "set", &r);
        assert_eq!(got, vec!["Open settings", "Close tab"]);
    }

    #[test]
    fn rank_tie_prefers_shorter_label_then_input_order() {
        let r = Recent::default();
        assert_eq!(
            ranked(&["web server two", "web two"], "web", &r),
            vec!["web two", "web server two"]
        );
        assert_eq!(
            ranked(&["web b", "web a"], "web", &r),
            vec!["web b", "web a"]
        );
    }

    #[test]
    fn rank_tie_groups_by_category() {
        let item = |id, detail| Item {
            id,
            label: "web",
            detail,
        };
        let list = vec![
            item("1", "Settings"),
            item("2", "Connection"),
            item("3", "Settings"),
        ];
        let got: Vec<&str> = rank(&list, "web", &Recent::default())
            .into_iter()
            .map(|i| list[i].id)
            .collect();
        assert_eq!(got, vec!["2", "1", "3"]);
    }

    #[test]
    fn empty_query_puts_recent_first_in_recency_order() {
        let mut r = Recent::default();
        r.touch("C");
        r.touch("A");
        assert_eq!(
            ranked(&["A", "B", "C", "D"], "", &r),
            vec!["A", "C", "B", "D"]
        );
        assert_eq!(
            ranked(&["A", "B", "C", "D"], "  ", &r),
            vec!["A", "C", "B", "D"]
        );
    }

    #[test]
    fn recent_breaks_close_scores() {
        let mut r = Recent::default();
        assert_eq!(
            ranked(&["Connect: web1", "Connect: web2"], "web", &r),
            vec!["Connect: web1", "Connect: web2"]
        );
        r.touch("Connect: web2");
        assert_eq!(
            ranked(&["Connect: web1", "Connect: web2"], "web", &r),
            vec!["Connect: web2", "Connect: web1"]
        );
    }

    #[test]
    fn recent_does_not_bring_back_non_matches() {
        let mut r = Recent::default();
        r.touch("Close tab");
        assert_eq!(
            ranked(&["Close tab", "New tab"], "new", &r),
            vec!["New tab"]
        );
    }

    #[test]
    fn detail_matches_rank_below_label_matches() {
        let list = [
            Item {
                id: "a",
                label: "Connect: prod",
                detail: "root@web.example",
            },
            Item {
                id: "b",
                label: "Connect: web",
                detail: "root@10.0.0.1",
            },
        ];
        let got = rank(&list, "web", &Recent::default());
        assert_eq!(got, vec![1, 0]);
    }

    #[test]
    fn best_alignment_counts_not_the_first() {
        // "st" as the word "start" beats the scattered s, t in "Restart".
        let word = score("st", "Restart: start").unwrap();
        assert!(word > score("st", "Restart").unwrap());
        assert!(score("set", "Session token").unwrap() > score("set", "Nächster Tab").unwrap());
    }

    #[test]
    fn scattered_hits_drop_out_next_to_a_strong_match() {
        let r = Recent::default();
        let got = ranked(&["Nächster Tab", "Settings", "Reset zoom"], "set", &r);
        assert_eq!(got, vec!["Settings", "Reset zoom"]);
        // Without a strong match the weak ones stay.
        assert_eq!(ranked(&["Nächster Tab"], "set", &r), vec!["Nächster Tab"]);
    }

    #[test]
    fn families_stay_together() {
        let r = Recent::default();
        let got = ranked(
            &[
                "Local shell below: PowerShell",
                "Local shell right: PowerShell",
                "Local shell below: Windows PowerShell",
                "Local shell right: Windows PowerShell",
            ],
            "local",
            &r,
        );
        assert_eq!(
            got,
            vec![
                "Local shell below: PowerShell",
                "Local shell below: Windows PowerShell",
                "Local shell right: PowerShell",
                "Local shell right: Windows PowerShell",
            ]
        );
    }

    #[test]
    fn recent_list_moves_to_front_dedups_and_caps() {
        let mut r = Recent::default();
        r.touch("a");
        r.touch("b");
        r.touch("a");
        assert_eq!(r.position("a"), Some(0));
        assert_eq!(r.position("b"), Some(1));
        assert_eq!(r.position("c"), None);
        for i in 0..100 {
            r.touch(&i.to_string());
        }
        assert_eq!(r.position("99"), Some(0));
        assert_eq!(r.position("a"), None);
        assert_eq!(r.0.len(), RECENT_CAP);
    }
}
