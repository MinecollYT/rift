//! Command palette logic: fuzzy matching, ranking and the recently used
//! list. The dialog and its entries live in `ui::palette`.

/// How many recently used commands are remembered.
const RECENT_CAP: usize = 30;

/// Commands run from the palette, most recent first (kept for the running
/// app only).
#[derive(Debug, Default, Clone)]
pub struct Recent(Vec<String>);

impl Recent {
    /// Marks command `id` as just used.
    pub fn touch(&mut self, id: &str) {
        self.0.retain(|r| r != id);
        self.0.insert(0, id.to_string());
        self.0.truncate(RECENT_CAP);
    }

    /// 0 for the most recent command, `None` if `id` was not used.
    pub fn position(&self, id: &str) -> Option<usize> {
        self.0.iter().position(|r| r == id)
    }
}

/// What the ranking looks at of one command.
#[derive(Debug, Clone, Copy)]
pub struct Item<'a> {
    /// Stable id, used for the recent list.
    pub id: &'a str,
    pub label: &'a str,
    /// Second line (host, origin); matched with less weight.
    pub detail: &'a str,
}

/// Fuzzy score of `query` against `text`: `None` unless every non-space
/// character of `query` appears in `text` in order (case-insensitive).
/// Higher is better: hits at the start, at word starts and in runs score
/// more; gaps cost a little.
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
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let word_start = |i: usize| {
        i == 0 || {
            let (prev, c) = (chars[i - 1], chars[i]);
            !prev.is_alphanumeric() || (prev.is_lowercase() && c.is_uppercase())
        }
    };
    // Greedy subsequence, scored per hit.
    let mut total = 0;
    let mut last: Option<usize> = None;
    let mut from = 0;
    for qc in &q {
        let i = (from..lower.len()).find(|&i| lower[i] == *qc)?;
        total += 1;
        if i == 0 {
            total += 8;
        } else if word_start(i) {
            total += 5;
        }
        match last {
            Some(l) if l + 1 == i => total += 4,
            Some(l) => total -= ((i - l - 1) as i32).min(5),
            None => total -= (i as i32).min(5),
        }
        last = Some(i);
        from = i + 1;
    }
    // A contiguous hit beats a scattered one.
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

/// Indexes of `items` to show for `query`, best first. Empty query: the
/// recently used ones in recency order, then the rest as given. Otherwise
/// only matches, by score (recent ones get a bonus); on a tie grouped by
/// category (the detail), then shorter labels first, then as given.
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
    hits.into_iter().map(|(_, i)| i).collect()
}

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
