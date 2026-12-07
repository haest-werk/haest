//! What a cut says of what it leaves out ([`count`]): how much ([`Left`]),
//! and where else it is drawn ([`Above`]).

use super::Part;

/// What a cut leaves out: its characters and its line ends, and whether
/// it is whole lines (it starts and ends at a line's end, so it leaves
/// out one line fewer than line ends).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Left {
    chars: usize,
    ends: usize,
    whole: bool,
}

impl Left {
    /// What leaving out `hidden` leaves out.
    #[must_use]
    pub(super) fn of(hidden: &str) -> Self {
        let ends = hidden.matches('\n').count();
        Self {
            chars: hidden.chars().count() - ends,
            ends,
            whole: ends > 1 && hidden.starts_with('\n') && hidden.ends_with('\n'),
        }
    }

    /// What a count of a cut of `text` says at its longest: it only
    /// shrinks as the cut does, and a cut of whole lines takes two line
    /// ends at least.
    pub(super) fn longest(text: &str) -> Vec<Self> {
        let all = Self::of(text);
        let chars = Self {
            whole: false,
            ..all
        };
        let lines = Self { whole: true, ..all };
        if all.ends > 1 {
            vec![lines, chars]
        } else {
            vec![chars]
        }
    }

    /// How much, as more of the text: `2 more lines, 120061 characters`
    /// for whole lines, else `8931 more characters, 1 line end`, the line
    /// ends at its edges included, so a start that ends a line never reads
    /// as one the cut goes on.
    fn more(self) -> String {
        if self.whole {
            let lines = self.ends.saturating_sub(1);
            format!("{}, {}", more(lines, "line"), of(self.chars, "character"))
        } else {
            format!(
                "{}, {}",
                more(self.chars, "character"),
                of(self.ends, "line end")
            )
        }
    }

    /// How much, as part of `of`, a count's [`Left`]: in lines for whole
    /// lines, else in characters, the word for which said only where `of`
    /// counts in the other (`all but 1923 shown above` of `8931 more
    /// characters`, `all but 2 lines shown above` of them), so a count
    /// saying it still takes one row of 80 columns.
    fn part_of(self, of: Self) -> String {
        let (n, unit) = if self.whole {
            (self.ends.saturating_sub(1), "line")
        } else {
            (self.chars, "character")
        };
        if self.whole == of.whole {
            n.to_string()
        } else {
            self::of(n, unit)
        }
    }
}

/// Where else what a count leaves out is drawn.
#[derive(Debug, Clone, Copy)]
pub enum Above {
    /// It says nothing of that: a line about an ask.
    Nothing,
    /// Nowhere at this terminal: the copy drawn whole, cut at its cap.
    Nowhere,
    /// All of it, in the copy drawn whole above.
    Whole,
    /// All of it above but what the copy drawn whole leaves out, which is
    /// shown nowhere here.
    Part(Left),
}

impl Above {
    /// How much of a part is drawn above, where it is drawn as `whole`.
    #[must_use]
    pub fn of(whole: &Part) -> Self {
        whole.left.map_or(Self::Whole, Self::Part)
    }

    /// As [`Above::of`], for a part an ask may not have.
    #[must_use]
    pub fn of_any(whole: Option<&Part>) -> Self {
        whole.map_or(Self::Nothing, Self::of)
    }

    /// What a count of a cut that leaves out `left` says of it.
    fn said(self, left: Left) -> String {
        match self {
            Self::Nothing => String::new(),
            Self::Nowhere => ", shown nowhere here".to_owned(),
            Self::Whole => ", shown above".to_owned(),
            Self::Part(nowhere) => format!(", all but {} shown above", nowhere.part_of(left)),
        }
    }
}

/// What a count says of a cut that leaves out `left`
/// (`⟨2 more lines, 120061 characters⟩`), then where else that is drawn
/// ([`Above`]).
pub(super) fn count(left: Left, above: Above) -> String {
    format!("⟨{}{}⟩", left.more(), above.said(left))
}

/// `n` more of `what`: `1 more line`, `412 more lines`.
fn more(n: usize, what: &str) -> String {
    format!("{n} more {what}{}", plural(n))
}

/// `n` of `what`: `1 character`, `0 line ends`.
#[must_use]
pub(super) fn of(n: usize, what: &str) -> String {
    format!("{n} {what}{}", plural(n))
}

/// What ends the word for `n` of a thing: nothing for 1, else `s`.
fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}
