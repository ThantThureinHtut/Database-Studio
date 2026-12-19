use std::ops::Range;

pub(super) fn fold(text: &str) -> String {
    text.to_lowercase()
}

/// Most references are already qualified. Store only one copy of them.
pub(super) fn path_key(kind: &str, location: &str, reference: &str) -> String {
    let mut key = String::with_capacity(kind.len() + location.len() + reference.len() + 2);
    key.push_str(kind);
    key.push(' ');
    key.push_str(location);
    key.push(' ');
    key.push_str(reference);
    if reference.contains(" · ") {
        key.push(' ');
        key.push_str(&reference.replace(" · ", "."));
    }
    if key.is_ascii() {
        key.make_ascii_lowercase();
        key
    } else {
        fold(&key)
    }
}

#[derive(Clone, Copy)]
pub(super) struct Term<'a> {
    raw: &'a str,
    mask: u32,
    leaf_mask: u32,
    qualified: Option<(&'a str, &'a str)>,
}

impl<'a> Term<'a> {
    pub(super) fn new(raw: &'a str) -> Self {
        let qualified = raw
            .rsplit_once('.')
            .filter(|(prefix, tail)| !prefix.is_empty() && !tail.is_empty());
        let mask = letter_mask(raw);
        Self {
            raw,
            qualified,
            mask,
            leaf_mask: qualified.map_or(mask, |(_, leaf)| letter_mask(leaf)),
        }
    }
}

pub(super) fn terms(search: &str) -> impl Iterator<Item = Term<'_>> {
    search
        .split(|c: char| c.is_whitespace() || matches!(c, '/' | '\\'))
        .filter(|s| !s.is_empty())
        .map(Term::new)
}

// The weakest term determines the group. Prefer compact, word-aligned
// matches within a group. The index breaks ties in active connection order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Rank {
    worst: u8,
    total: u16,
    distance: u16,
}

#[derive(Clone, Copy)]
enum Hit {
    Literal(usize),
    Letters {
        start: usize,
        gaps: usize,
        inside: usize,
    },
    Typo(usize),
    Path,
}

fn boundary(name: &str, offset: usize) -> bool {
    offset == 0
        || matches!(
            name.as_bytes()[offset - 1],
            b'_' | b'-' | b'.' | b' ' | b'/'
        )
}

// Locate a subsequence in one pass with no per-candidate allocations.
// Byte offsets always point to complete characters, even in a mixed script.
fn letters(name: &str, term: &str) -> Option<Hit> {
    let mut next = 0;
    let mut start = 0;
    let mut inside = 0;
    if term.is_ascii() {
        let mut wanted = term.bytes();
        let mut ch = wanted.next()?;
        for (offset, byte) in name.bytes().enumerate() {
            if byte != ch {
                continue;
            }
            if next == 0 {
                start = offset;
            }
            if (next == 0 || offset != next) && !boundary(name, offset) {
                inside += 1;
            }
            next = offset + 1;
            let Some(following) = wanted.next() else {
                return Some(Hit::Letters {
                    start,
                    gaps: next - start - term.len(),
                    inside,
                });
            };
            ch = following;
        }
        return None;
    }
    for ch in term.chars() {
        let offset = next + name[next..].find(ch)?;
        if next == 0 {
            start = offset;
        }
        if (next == 0 || offset != next) && !boundary(name, offset) {
            inside += 1;
        }
        next = offset + ch.len_utf8();
    }
    Some(Hit::Letters {
        start,
        gaps: next - start - term.len(),
        inside,
    })
}

// Limit corrections to a single edit in an identifier or filename stem.
// Never guess at a database qualifier or a short abbreviation.
fn correction(name: &str, term: &str) -> Option<usize> {
    if !(5..=64).contains(&term.len()) || !term.is_ascii() {
        return None;
    }
    // A valid correction shares at least one of the first two letters.
    let (a, b) = (name.as_bytes(), term.as_bytes());
    if a.len() < 2 || (a[0] != b[0] && a[0] != b[1] && a[1] != b[0] && a[1] != b[1]) {
        return None;
    }
    let word = if name.len().abs_diff(term.len()) <= 1 {
        name
    } else {
        let at = (term.len() - 1..=term.len() + 1)
            .find(|&i| matches!(a.get(i), Some(b'.' | b'_' | b'-' | b' ')))?;
        &name[..at]
    };
    if word.len().abs_diff(term.len()) > 1 || !word.is_ascii() {
        return None;
    }
    let at = word
        .bytes()
        .zip(term.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let a = &word.as_bytes()[at..];
    let b = &term.as_bytes()[at..];
    let matches = match a.len().cmp(&b.len()) {
        std::cmp::Ordering::Less => a == &b[1..],
        std::cmp::Ordering::Greater => &a[1..] == b,
        std::cmp::Ordering::Equal => {
            !a.is_empty()
                && (a[1..] == b[1..]
                    || (a.len() >= 2 && a[0] == b[1] && a[1] == b[0] && a[2..] == b[2..]))
        }
    };
    matches.then_some(word.len())
}

// A missing bit proves that a byte is absent. Collisions only cost an
// extra comparison. One missing bit may still be a one-letter correction.
pub(super) fn letter_mask(text: &str) -> u32 {
    text.bytes().fold(0, |mask, b| mask | (1u32 << (b & 31)))
}
fn name_hit(name: &str, term: &str, missing: u32) -> Option<Hit> {
    if missing != 0 {
        return if missing.is_power_of_two() {
            correction(name, term).map(Hit::Typo)
        } else {
            None
        };
    }
    if name.starts_with(term) {
        return Some(Hit::Literal(0));
    }
    if term.len() == 1 {
        return name
            .bytes()
            .position(|c| c == term.as_bytes()[0])
            .map(Hit::Literal);
    }
    if name.len() >= term.len() && name.contains(term) {
        return name.find(term).map(Hit::Literal);
    }
    if let Some(len) = correction(name, term) {
        return Some(Hit::Typo(len));
    }
    (name.len() >= term.len())
        .then(|| letters(name, term))
        .flatten()
}

fn hit<'a>(name: &str, path: &str, mask: u32, term: Term<'a>) -> Option<(Hit, &'a str)> {
    if let Some((prefix, tail)) = term.qualified {
        // A file extension belongs to the name. For a qualified object,
        // match the schema literally and allow fuzziness only in the leaf.
        if name.as_bytes().contains(&b'.') {
            if let Some(found) = name_hit(name, term.raw, term.mask & !mask) {
                return Some((found, term.raw));
            }
        } else if let Some(parent) = path.strip_suffix(name).and_then(|s| s.strip_suffix('.'))
            && parent
                .strip_suffix(prefix)
                .is_some_and(|rest| rest.is_empty() || rest.ends_with(['.', ' ']))
        {
            return name_hit(name, tail, term.leaf_mask & !mask).map(|found| (found, tail));
        }
    } else if let Some(found) = name_hit(name, term.raw, term.mask & !mask) {
        return Some((found, term.raw));
    }
    path.contains(term.raw).then_some((Hit::Path, term.raw))
}

pub(super) fn rank(name: &str, path: &str, mask: u32, terms: &[Term<'_>]) -> Option<Rank> {
    let mut rank = Rank::default();
    for term in terms {
        let (found, needle) = hit(name, path, mask, *term)?;
        let (group, distance) = match found {
            Hit::Literal(0) if name == needle => (0, 0),
            Hit::Literal(0) => (1, name.len() - needle.len()),
            Hit::Literal(start) => (2, start + if boundary(name, start) { 0 } else { 32 }),
            Hit::Letters {
                start,
                gaps,
                inside,
            } => (if inside == 0 { 3 } else { 5 }, start + gaps + inside * 8),
            Hit::Typo(_) => (4, 0),
            Hit::Path => (6, 0),
        };
        rank.worst = rank.worst.max(group);
        rank.total = rank.total.saturating_add(u16::from(group));
        rank.distance = rank
            .distance
            .saturating_add(distance.min(u16::MAX as usize) as u16);
    }
    Some(rank)
}

pub(super) fn highlights(
    name: &str,
    folded: &str,
    path: &str,
    terms: &[Term<'_>],
) -> Vec<Range<usize>> {
    let mut ranges = Vec::new();
    let mask = letter_mask(folded);
    for &term in terms {
        match hit(folded, path, mask, term) {
            Some((Hit::Literal(start), needle)) => ranges.push(start..start + needle.len()),
            Some((Hit::Typo(len), _)) => ranges.push(0..len),
            Some((Hit::Letters { .. }, needle)) => {
                let mut next = 0;
                for ch in needle.chars() {
                    if let Some(offset) = folded[next..].find(ch) {
                        let start = next + offset;
                        next = start + ch.len_utf8();
                        ranges.push(start..next);
                    }
                }
            }
            _ => {}
        }
    }
    if ranges.is_empty() {
        return ranges;
    }
    ranges.sort_unstable_by_key(|r| r.start);
    if !name.is_ascii() {
        // A lowercase expansion like İ -> i + combining dot changes byte offsets.
        let mut chars = name.char_indices();
        let mut folded_end = 0;
        let mut original = 0..0;
        for range in &mut ranges {
            while folded_end <= range.start
                && let Some((i, ch)) = chars.next()
            {
                original = i..i + ch.len_utf8();
                folded_end += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
            }
            range.start = original.start;
            while folded_end < range.end
                && let Some((i, ch)) = chars.next()
            {
                original = i..i + ch.len_utf8();
                folded_end += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
            }
            range.end = original.end;
        }
    }
    ranges.dedup_by(|b, a| {
        if b.start <= a.end {
            a.end = a.end.max(b.end);
            true
        } else {
            false
        }
    });
    ranges
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rank(name: &str, path: &str, words: &[&str]) -> Option<Rank> {
        super::rank(
            name,
            path,
            letter_mask(name),
            &words.iter().copied().map(Term::new).collect::<Vec<_>>(),
        )
    }

    #[test]
    fn missing_letter_shortcut_agrees_with_full_matching() {
        for name in [
            "customers",
            "customers_summary",
            "event_log",
            "query.sql",
            "顧客情報",
            "δοκιμή",
            "a1b2c3",
        ] {
            let path = format!("table local store.dbo.{name}");
            for query in [
                "c",
                "cstmrs",
                "custxmers",
                "cusotmers",
                "customerss",
                "dbo.custmers",
                "log",
                "table",
                "qry",
                "顧情",
                "δοκ",
                "a1c",
                "xyz",
            ] {
                let words = [Term::new(query)];
                assert_eq!(
                    super::rank(name, &path, letter_mask(name), &words),
                    super::rank(name, &path, u32::MAX, &words),
                    "{name} / {query}"
                );
            }
        }
    }

    #[test]
    fn exact_prefix_word_fragment_initials_and_path_have_stable_priority() {
        let score = |name| rank(name, "reports", &["rep"]).unwrap();
        let ordered = [
            "rep",
            "report.sql",
            "monthly_report.sql",
            "read_export_plan",
            "foreign_reap",
            "summary.sql",
        ];
        for pair in ordered.windows(2) {
            assert!(score(pair[0]) < score(pair[1]), "{pair:?}");
        }
        let gap = |name| rank(name, "", &["csm"]).unwrap();
        assert!(gap("customer") < gap("classroom"));
        assert_eq!(rank("summary.sql", "yearly", &["rep"]), None);
    }

    #[test]
    fn corrects_one_edit_but_never_guesses_short_terms_or_qualifiers() {
        for term in [
            "custmoers",
            "custmers",
            "custommers",
            "custxmers",
            "customerss",
        ] {
            assert!(rank("customers", "", &[term]).is_some(), "{term}");
            assert!(rank("customers.sql", "", &[term]).is_some(), "{term}");
        }
        assert_eq!(rank("customers", "", &["cuztomerz"]), None);
        assert_eq!(rank("users", "", &["usrsx", "nope"]), None);
        assert_eq!(rank("user", "", &["usre"]), None);
        assert_eq!(rank("customers", "dbo.customers", &["dox.customers"]), None);
        assert!(rank("customers", "dbo.customers", &["dbo.cstmrs"]).is_some());
        assert!(rank("customers", "dbo.customers", &["dbo.custmoers"]).is_some());
        assert!(rank("customers", "dbo.customers", &["dbo", "cstmrs"]).is_some());
    }

    #[test]
    fn highlights_use_original_unicode_boundaries_and_merge_overlaps() {
        for (name, query, expected) in [
            ("İnvoice.sql", "i inv", vec!["İnv"]),
            ("Monthly_Report.sql", "mr sql", vec!["M", "R", "sql"]),
            ("Report.sql", "rep port", vec!["Report"]),
            ("顧客情報", "顧情", vec!["顧", "情"]),
            ("customers", "dbo.cstmrs", vec!["c", "st", "m", "rs"]),
            ("customers.sql", "custmoers", vec!["customers"]),
        ] {
            let folded = fold(name);
            let path = format!("dbo.{folded}");
            let ranges = highlights(name, &folded, &path, &terms(query).collect::<Vec<_>>());
            let actual: Vec<_> = ranges.into_iter().map(|range| &name[range]).collect();
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn paths_keep_dotted_aliases_and_support_both_separators() {
        assert_eq!(
            path_key("Table", "Local", "dbo.Orders"),
            "table local dbo.orders"
        );
        let key = path_key("Schema", "Local", "Local · DB · Sales");
        assert!(key.ends_with("local.db.sales"));
        let parts = terms(r"Reports\monthly/orders")
            .map(|t| t.raw)
            .collect::<Vec<_>>();
        assert_eq!(parts, ["Reports", "monthly", "orders"]);
    }
}
