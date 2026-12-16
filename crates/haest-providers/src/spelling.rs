//! Close spellings: what a misspelt word was meant to be (a providers.json
//! key, a model alias).

/// How many letters must be added, removed or changed to make `a` into `b`.
pub(crate) fn edit_distance(a: &[u8], b: &[u8]) -> usize {
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut diagonal = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let changed = diagonal + usize::from(ca != cb);
            diagonal = row[j + 1];
            row[j + 1] = changed.min(row[j] + 1).min(diagonal + 1);
        }
    }
    row[b.len()]
}

/// `word` as compared: its letters and digits, lower case, so `baseUrl`,
/// `base_url` and `BASEURL` are one spelling.
pub(crate) fn plain(word: &str) -> Vec<u8> {
    word.bytes()
        .filter(u8::is_ascii_alphanumeric)
        .map(|b| b.to_ascii_lowercase())
        .collect()
}

/// The words of `known` at most `max` edits from `word` (as [`plain`]
/// spells both), nearest first, ties in `known`'s order.
pub(crate) fn nearest<'a>(
    word: &str,
    known: impl IntoIterator<Item = &'a str>,
    max: usize,
) -> Vec<&'a str> {
    let written = plain(word);
    let mut close: Vec<(usize, &str)> = known
        .into_iter()
        .map(|k| (edit_distance(&written, &plain(k)), k))
        .filter(|(distance, _)| *distance <= max)
        .collect();
    close.sort_by_key(|(distance, _)| *distance);
    close.into_iter().map(|(_, k)| k).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nearest_spellings_come_first_and_far_ones_not_at_all() {
        let known = ["haiku", "sonnet", "opus", "header"];
        assert_eq!(nearest("hiaku", known, 2), ["haiku"]);
        assert_eq!(nearest("Base_URL", ["baseURL"], 0), ["baseURL"]);
        assert_eq!(nearest("opsu", known, 2), ["opus"]);
        assert!(nearest("gemini", known, 2).is_empty());
    }
}
