use std::ops::Range;

pub(super) fn fold(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

pub(super) fn terms(search: &str) -> impl Iterator<Item = &str> {
    search
        .split(|character: char| {
            character.is_whitespace() || character == '/' || character == std::path::MAIN_SEPARATOR
        })
        .filter(|term| !term.is_empty())
}

fn fuzzy_positions<'a>(text: &'a str, term: &'a str) -> impl Iterator<Item = (usize, char)> + 'a {
    let mut wanted = term.chars().peekable();
    text.char_indices().filter(move |&(_, character)| {
        if wanted.peek() == Some(&character) {
            wanted.next();
            true
        } else {
            false
        }
    })
}

// Every term must match. A contiguous name match beats a fuzzy name match or
// a path match. The second score breaks ties when several terms are present.
pub(super) fn rank(name: &str, path: &str, terms: &[&str]) -> Option<(u8, usize)> {
    let mut worst = 0;
    let mut total = 0;
    for term in terms {
        let score = if name == *term {
            0
        } else if name.starts_with(term) {
            1
        } else if name.contains(term) {
            2
        } else if fuzzy_positions(name, term).count() == term.chars().count() {
            if term
                .chars()
                .next()
                .is_some_and(|first| name.starts_with(first))
            {
                3
            } else {
                4
            }
        } else if path.contains(term) {
            5
        } else {
            return None;
        };
        worst = worst.max(score);
        total += usize::from(score);
    }
    Some((worst, total))
}

pub(super) fn highlights(name: &str, folded_name: &str, terms: &[&str]) -> Vec<Range<usize>> {
    let mut matches = Vec::new();
    for term in terms {
        if let Some(start) = folded_name.find(term) {
            matches.push(start..start + term.len());
        } else {
            let positions: Vec<_> = fuzzy_positions(folded_name, term).collect();
            if positions.len() == term.chars().count() {
                matches.extend(positions.into_iter().map(|(i, ch)| i..i + ch.len_utf8()));
            }
        }
    }
    let mut ranges: Vec<Range<usize>> = Vec::new();
    if matches.is_empty() {
        return ranges;
    }
    let mut folded_start = 0;
    for (start, character) in name.char_indices() {
        let folded_end = folded_start + character.to_lowercase().map(char::len_utf8).sum::<usize>();
        if matches
            .iter()
            .any(|range| range.start < folded_end && range.end > folded_start)
        {
            let end = start + character.len_utf8();
            if let Some(previous) = ranges.last_mut().filter(|range| range.end == start) {
                previous.end = end;
            } else {
                ranges.push(start..end);
            }
        }
        folded_start = folded_end;
    }
    ranges
}

#[cfg(test)]
mod tests {
    use super::{fold, highlights, rank, terms};

    #[test]
    fn exact_prefix_contiguous_fuzzy_and_path_matches_rank_in_that_order() {
        let terms = ["rep"];
        let paths = "local queries/reports";
        assert_eq!(rank("rep", paths, &terms), Some((0, 0)));
        assert_eq!(rank("report.sql", paths, &terms), Some((1, 1)));
        assert_eq!(rank("monthly_report.sql", paths, &terms), Some((2, 2)));
        assert_eq!(rank("reconcile_payments.sql", paths, &terms), Some((3, 3)));
        assert_eq!(rank("monthlyreport.sql", paths, &["mr"]), Some((3, 3)));
        assert_eq!(rank("externalimport.sql", paths, &["mr"]), Some((4, 4)));
        assert_eq!(rank("summary.sql", paths, &terms), Some((5, 5)));
        assert_eq!(rank("summary.sql", "local queries/yearly", &terms), None);
    }

    #[test]
    fn highlights_use_original_unicode_boundaries_and_merge_overlaps() {
        for (name, query, expected) in [
            ("İnvoice.sql", "i inv", vec!["İnv"]),
            ("Monthly_Report.sql", "mr sql", vec!["M", "R", "sql"]),
            ("Report.sql", "rep port", vec!["Report"]),
        ] {
            let folded = fold(name);
            let ranges = highlights(name, &folded, &terms(query).collect::<Vec<_>>());
            let actual: Vec<_> = ranges.into_iter().map(|range| &name[range]).collect();
            assert_eq!(actual, expected);
        }
    }
}
