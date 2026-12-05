//! The wire's words ([`Access`](crate::Access), [`Level`](crate::Level) and
//! the rest): each enum's words declared once, [`UnknownWord`] for one it
//! does not know, and [`lenient`], how a frame reads one without losing the
//! frame.

/// A word a wire word type does not know: what its `FromStr` and its serde
/// refuse.
///
/// Its text names the type, the word and the words there are:
/// `unknown access "admin" (watch, command)`.
///
/// ```
/// use haest_wire::Access;
///
/// assert_eq!("command".parse::<Access>(), Ok(Access::Command));
/// let said = "admin".parse::<Access>().map_err(|e| e.to_string());
/// assert_eq!(said, Err(r#"unknown access "admin" (watch, command)"#.to_string()));
/// ```
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown {what} \"{word}\" ({})", expected.join(", "))]
#[non_exhaustive]
pub struct UnknownWord {
    /// What the words name (`"access"`, `"level"`).
    pub what: &'static str,
    /// The word, as written.
    pub word: String,
    /// Every word the type knows, in its order.
    pub expected: &'static [&'static str],
}

/// Declares an enum whose values are words: the enum, `as_str`, `Display`,
/// `FromStr` and serde (the bare word), all from one list, so the JSON, the
/// text and the parser cannot drift apart. `$what` names the type in
/// [`UnknownWord`]; `unknown`, where given, is the variant a frame's reader
/// takes a word this haest does not know as ([`Unknown`]). The enum must
/// derive `Clone` and `Copy`, and not serde.
macro_rules! word_enum {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident ($what:literal, unknown = $unknown:ident) {
            $($(#[$vmeta:meta])* $variant:ident = $word:literal),+ $(,)?
        }
    ) => {
        $crate::words::word_enum! {
            $(#[$meta])*
            $vis enum $name ($what) {
                $($(#[$vmeta])* $variant = $word),+
            }
        }

        impl $crate::words::Unknown for $name {
            const UNKNOWN: Self = $name::$unknown;
        }
    };
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident ($what:literal) {
            $($(#[$vmeta:meta])* $variant:ident = $word:literal),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        $vis enum $name {
            $($(#[$vmeta])* $variant,)+
        }

        impl $name {
            /// Every word, in the order declared.
            const WORDS: &'static [&'static str] = &[$($word),+];

            /// The word on the wire, as `Display` writes it and `FromStr` reads it.
            pub fn as_str(self) -> &'static str {
                match self {
                    $($name::$variant => $word,)+
                }
            }
        }

        /// The word; a width pads it (`{:7}`).
        impl ::std::fmt::Display for $name {
            fn fmt(&self, f: &mut ::std::fmt::Formatter<'_>) -> ::std::fmt::Result {
                f.pad(self.as_str())
            }
        }

        impl ::std::str::FromStr for $name {
            type Err = $crate::UnknownWord;

            fn from_str(s: &str) -> Result<Self, Self::Err> {
                match s {
                    $($word => Ok($name::$variant),)+
                    _ => Err($crate::UnknownWord {
                        what: $what,
                        word: s.to_string(),
                        expected: Self::WORDS,
                    }),
                }
            }
        }

        impl ::serde::Serialize for $name {
            fn serialize<S: ::serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                s.serialize_str(self.as_str())
            }
        }

        impl<'de> ::serde::Deserialize<'de> for $name {
            fn deserialize<D: ::serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
                let word = <String as ::serde::Deserialize>::deserialize(d)?;
                word.parse().map_err(<D::Error as ::serde::de::Error>::custom)
            }
        }
    };
}

pub(crate) use word_enum;

/// What a frame's reader takes a word this haest does not know (a newer
/// haest's) as, named where the type is declared (`word_enum!`'s
/// `unknown`): the reading that claims no more than the newer haest said.
pub(crate) trait Unknown {
    /// That reading.
    const UNKNOWN: Self;
}

/// A frame's word field, read so a newer haest's word never loses the frame
/// (RS-INT-11): a word this haest knows as itself, any other as its type's
/// [`Unknown::UNKNOWN`]. Only a value that is not a string is refused. The
/// type's own `FromStr` and serde stay strict: a word in a settings file,
/// or an answer haest acts on, is refused, never guessed.
pub(crate) fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: std::str::FromStr + Unknown,
{
    let word = <String as serde::Deserialize>::deserialize(d)?;
    Ok(read(&word))
}

/// [`lenient`], for a word a frame may leave out (absent or `null`: None).
pub(crate) fn lenient_opt<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: std::str::FromStr + Unknown,
{
    let word = <Option<String> as serde::Deserialize>::deserialize(d)?;
    Ok(word.as_deref().map(read))
}

/// A frame's word field where no word is safe to read an unknown one as:
/// None for a word this haest does not know (a newer haest's), so the frame
/// is kept and its reader says it does not know. Only a value that is not a
/// string is refused.
pub(crate) fn known<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: std::str::FromStr,
{
    let word = <String as serde::Deserialize>::deserialize(d)?;
    Ok(word.parse().ok())
}

/// `word` as its type knows it, else the type's [`Unknown::UNKNOWN`].
fn read<T: std::str::FromStr + Unknown>(word: &str) -> T {
    word.parse().unwrap_or(T::UNKNOWN)
}
