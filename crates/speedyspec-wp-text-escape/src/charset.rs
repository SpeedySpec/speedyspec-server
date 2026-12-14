//! Character sets, as PHP's `htmlspecialchars()` and WordPress's `_canonical_charset()` name them.

use std::borrow::Cow;

/// A character set `htmlspecialchars()` knows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Charset {
    /// UTF-8, which PHP also assumes for any name it does not know.
    Utf8,
    /// A single-byte set: only ASCII's special characters matter, and no byte is invalid.
    SingleByte(SingleByte),
    /// An East Asian multibyte set, whose byte sequences are validated as PHP validates them.
    Multibyte(Multibyte),
}

/// The East Asian multibyte sets in PHP's table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Multibyte {
    Big5,
    Big5Hkscs,
    Gb2312,
    ShiftJis,
    EucJp,
}

/// The single-byte sets in PHP's table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SingleByte {
    Iso8859_1,
    Iso8859_5,
    Iso8859_15,
    Cp866,
    Cp1251,
    Cp1252,
    Koi8R,
    MacRoman,
}

impl Charset {
    /// The set PHP's `htmlspecialchars()` picks for `name`: its charset table, matched ignoring case, and UTF-8 for
    /// an empty or unknown name.
    pub fn from_php_name(name: &str) -> Charset {
        use SingleByte::*;
        enum Set {
            Single(SingleByte),
            Multi(Multibyte),
        }
        const TABLE: &[(&str, Set)] = &[
            ("ISO-8859-1", Set::Single(Iso8859_1)),
            ("ISO8859-1", Set::Single(Iso8859_1)),
            ("ISO-8859-15", Set::Single(Iso8859_15)),
            ("ISO8859-15", Set::Single(Iso8859_15)),
            ("cp1252", Set::Single(Cp1252)),
            ("Windows-1252", Set::Single(Cp1252)),
            ("1252", Set::Single(Cp1252)),
            ("KOI8-R", Set::Single(Koi8R)),
            ("koi8-ru", Set::Single(Koi8R)),
            ("koi8r", Set::Single(Koi8R)),
            ("cp1251", Set::Single(Cp1251)),
            ("Windows-1251", Set::Single(Cp1251)),
            ("win-1251", Set::Single(Cp1251)),
            ("iso8859-5", Set::Single(Iso8859_5)),
            ("iso-8859-5", Set::Single(Iso8859_5)),
            ("cp866", Set::Single(Cp866)),
            ("866", Set::Single(Cp866)),
            ("ibm866", Set::Single(Cp866)),
            ("MacRoman", Set::Single(MacRoman)),
            ("BIG5", Set::Multi(Multibyte::Big5)),
            ("950", Set::Multi(Multibyte::Big5)),
            ("GB2312", Set::Multi(Multibyte::Gb2312)),
            ("936", Set::Multi(Multibyte::Gb2312)),
            ("BIG5-HKSCS", Set::Multi(Multibyte::Big5Hkscs)),
            ("Shift_JIS", Set::Multi(Multibyte::ShiftJis)),
            ("SJIS", Set::Multi(Multibyte::ShiftJis)),
            ("932", Set::Multi(Multibyte::ShiftJis)),
            ("SJIS-win", Set::Multi(Multibyte::ShiftJis)),
            ("CP932", Set::Multi(Multibyte::ShiftJis)),
            ("EUCJP", Set::Multi(Multibyte::EucJp)),
            ("EUC-JP", Set::Multi(Multibyte::EucJp)),
            ("eucJP-win", Set::Multi(Multibyte::EucJp)),
        ];
        TABLE
            .iter()
            .find(|(known, _)| known.eq_ignore_ascii_case(name))
            .map_or(Charset::Utf8, |(_, set)| match set {
                Set::Single(set) => Charset::SingleByte(*set),
                Set::Multi(set) => Charset::Multibyte(*set),
            })
    }
}

impl Multibyte {
    /// Whether every sequence in `text` is valid in this set, as `get_next_char()` in PHP's `ext/standard/html.c`
    /// decides it. No special character (`<` `>` `&` `"` `'`) can be a trail byte in any of these sets.
    pub fn is_valid(self, text: &[u8]) -> bool {
        let mut i = 0;
        while i < text.len() {
            let Some(width) = self.char_width(&text[i..]) else {
                return false;
            };
            i += width;
        }
        true
    }

    /// The byte length of the valid character `text` starts with, or `None` when it starts an invalid one.
    fn char_width(self, text: &[u8]) -> Option<usize> {
        let c = text[0];
        let next = text.get(1).copied();
        let in_range = |b: Option<u8>, lo: u8, hi: u8| b.is_some_and(|b| (lo..=hi).contains(&b));
        match self {
            Multibyte::Big5 | Multibyte::Big5Hkscs => {
                if (0x81..=0xFE).contains(&c) {
                    (in_range(next, 0x40, 0x7E) || in_range(next, 0xA1, 0xFE)).then_some(2)
                } else {
                    Some(1)
                }
            }
            Multibyte::Gb2312 => {
                if (0xA1..=0xFE).contains(&c) {
                    in_range(next, 0xA1, 0xFE).then_some(2)
                } else {
                    // gb2312_lead()
                    (!matches!(c, 0x8E | 0x8F | 0xA0 | 0xFF)).then_some(1)
                }
            }
            Multibyte::ShiftJis => {
                if (0x81..=0x9F).contains(&c) || (0xE0..=0xFC).contains(&c) {
                    // sjis_trail()
                    next.is_some_and(|b| (0x40..0xFD).contains(&b) && b != 0x7F)
                        .then_some(2)
                } else {
                    (c < 0x80 || (0xA1..=0xDF).contains(&c)).then_some(1)
                }
            }
            Multibyte::EucJp => match c {
                0xA1..=0xFE => in_range(next, 0xA1, 0xFE).then_some(2),
                0x8E => in_range(next, 0xA1, 0xDF).then_some(2),
                0x8F => (in_range(next, 0xA1, 0xFE) && in_range(text.get(2).copied(), 0xA1, 0xFE))
                    .then_some(3),
                0xA0 | 0xFF => None,
                _ => Some(1),
            },
        }
    }
}

/// WordPress's `_canonical_charset()`: `UTF-8` for any spelling of UTF-8 WordPress knows, `ISO-8859-1` for its two
/// spellings, and the name unchanged otherwise.
pub fn canonical_charset(name: &str) -> Cow<'_, str> {
    if name.eq_ignore_ascii_case("utf-8") || name.eq_ignore_ascii_case("utf8") {
        Cow::Borrowed("UTF-8")
    } else if name.eq_ignore_ascii_case("iso-8859-1") || name.eq_ignore_ascii_case("iso8859-1") {
        Cow::Borrowed("ISO-8859-1")
    } else {
        Cow::Borrowed(name)
    }
}
