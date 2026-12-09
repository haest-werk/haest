//! What a front end does with the turns a stop gave back unread
//! ([`UNREAD`](crate::UNREAD)): [`GivenBack`].

/// Where a front end puts back the texts it sent as turns that came back
/// refused [`UNREAD`](crate::UNREAD): in front of what the human wrote
/// since (the draft), a blank line between each, in the order the turns
/// were sent, however many replies bring them back and in whatever order.
/// Nothing is sent.
///
/// It keeps what it put back so far. Once the draft no longer starts with
/// that (the human sent it, or edited it), the next text starts afresh.
///
/// # Examples
///
/// ```
/// use haest_wire::GivenBack;
///
/// let mut back = GivenBack::default();
/// let mut draft = String::from("typed since");
/// // The second turn sent comes back first, in a reply of its own.
/// for (sent, text) in [(2, "second"), (1, "first")] {
///     let (at, put) = back.place(&draft, sent, text);
///     draft.insert_str(at, &put);
/// }
/// assert_eq!(draft, "first\n\nsecond\n\ntyped since");
/// ```
#[derive(Debug, Clone, Default)]
pub struct GivenBack {
    /// What was put back so far, each with its place in the order sent.
    texts: Vec<(u64, String)>,
}

impl GivenBack {
    /// What goes between two texts given back, and between them and the
    /// draft: a blank line. A front end that puts back text of its own (what
    /// the human typed ahead) puts it between them too.
    pub const BETWEEN: &str = "\n\n";

    /// Where `text`, given back, goes in `draft`: the byte it goes in at,
    /// and what goes in there. `sent` is its turn's place in the order this
    /// front end sent turns (any number that grows with each one sent). A
    /// caret or a selection's end at or past that byte moves on by the
    /// length of what goes in, so it stays where the human was. An empty
    /// `text` puts nothing.
    #[must_use]
    pub fn place(&mut self, draft: &str, sent: u64, text: &str) -> (usize, String) {
        if text.is_empty() {
            return (0, String::new());
        }
        if !self.leads(draft) {
            self.texts.clear();
        }
        let at = self.texts.partition_point(|(s, _)| *s < sent);
        let ahead: usize = (self.texts[..at].iter())
            .map(|(_, t)| t.len() + Self::BETWEEN.len())
            .sum();
        let placed = if self.texts.is_empty() {
            let between = if draft.is_empty() { "" } else { Self::BETWEEN };
            (0, format!("{text}{between}"))
        } else if at < self.texts.len() {
            (ahead, format!("{text}{}", Self::BETWEEN))
        } else {
            (
                ahead - Self::BETWEEN.len(),
                format!("{}{text}", Self::BETWEEN),
            )
        };
        self.texts.insert(at, (sent, text.to_owned()));
        placed
    }

    /// Whether `draft` still opens with what was put back so far, as it
    /// was put there.
    fn leads(&self, draft: &str) -> bool {
        let texts: Vec<&str> = self.texts.iter().map(|(_, t)| t.as_str()).collect();
        let shown = texts.join(Self::BETWEEN);
        match draft.strip_prefix(shown.as_str()) {
            Some(rest) => rest.is_empty() || rest.starts_with(Self::BETWEEN),
            None => false,
        }
    }
}

#[cfg(test)]
mod tests;
