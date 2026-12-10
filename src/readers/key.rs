//! A track's musical key. Every program spells keys its own way (rekordbox "Am", Traktor's Open Key "1m", Camelot
//! "8A", numbered enums), so readers turn theirs into one `Key`, and the page shows it as the user chose
//! (`Notation`): Camelot, the notation DJs mix by (neighbours on its wheel mix well), or note names.

use std::fmt;

/// A key as its place on the Camelot wheel: `number` 1–12, `minor` the A ring (B is major).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Key {
    pub number: u8,
    pub minor: bool,
}

impl Key {
    /// From a pitch class (0 = C, 1 = C♯ … 11 = B) and mode, for programs that store keys as numbers.
    pub fn from_pitch(pitch: u8, minor: bool) -> Key {
        // A minor key sits on its relative major's number (A minor = C major = 8), three semitones up.
        let major_pitch = if minor { (pitch + 3) % 12 } else { pitch % 12 };
        // Each step round the wheel is a fifth (7 semitones); C major is 8B.
        let fifths = (major_pitch as u32 * 7) % 12;
        Key {
            number: ((fifths + 7) % 12 + 1) as u8,
            minor,
        }
    }

    /// A Camelot number 1–12 and ring; None outside the wheel.
    pub fn camelot(number: i64, minor: bool) -> Option<Key> {
        let number = u8::try_from(number).ok().filter(|n| (1..=12).contains(n))?;
        Some(Key { number, minor })
    }

    /// Reads Camelot ("8A", "08a"), Open Key ("1m", "1d") and note names ("Am", "F#m", "B♭", "Ebmin", "C major").
    /// Anything else (empty, "o" for atonal, a typo) is no key: a wrong key would colour a jump wrongly.
    pub fn parse(text: &str) -> Option<Key> {
        let text = text.trim();
        let digits = text.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 {
            let number: u8 = text[..digits].parse().ok().filter(|n| (1..=12).contains(n))?;
            return match text[digits..].trim().to_ascii_lowercase().as_str() {
                "a" => Some(Key { number, minor: true }),
                "b" => Some(Key { number, minor: false }),
                // Open Key 1 is Camelot 8: C major is 1d and 8B
                "m" => Some(Key {
                    number: (number + 6) % 12 + 1,
                    minor: true,
                }),
                "d" => Some(Key {
                    number: (number + 6) % 12 + 1,
                    minor: false,
                }),
                _ => None,
            };
        }
        let mut chars = text.chars();
        let natural = match chars.next()?.to_ascii_uppercase() {
            'C' => 0,
            'D' => 2,
            'E' => 4,
            'F' => 5,
            'G' => 7,
            'A' => 9,
            'B' => 11,
            _ => return None,
        };
        let rest = chars.as_str();
        let (pitch, mode) = match rest.chars().next() {
            Some('#' | '♯') => (natural + 1, &rest[rest.chars().next()?.len_utf8()..]),
            Some('b' | '♭') => (natural + 11, &rest[rest.chars().next()?.len_utf8()..]),
            _ => (natural, rest),
        };
        let minor = match mode.trim().to_ascii_lowercase().as_str() {
            "" | "maj" | "major" => false,
            "m" | "min" | "minor" => true,
            _ => return None,
        };
        Some(Key::from_pitch(pitch % 12, minor))
    }
}

/// Camelot: "8A".
impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}{}", self.number, if self.minor { 'A' } else { 'B' })
    }
}

/// How the page names keys (the `keyNotation` setting).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notation {
    /// "8A"
    Camelot,
    /// "Am", in the spellings Mixxx and ID3 tags use, ASCII so they stay in the bundled mono font
    Musical,
}

const MAJOR: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
const MINOR: [&str; 12] = [
    "Cm", "C#m", "Dm", "Ebm", "Em", "Fm", "F#m", "Gm", "G#m", "Am", "Bbm", "Bm",
];

impl Key {
    pub fn name(self, notation: Notation) -> String {
        match notation {
            Notation::Camelot => self.to_string(),
            Notation::Musical => {
                // back from `from_pitch`: 7 × 7 = 49 ≡ 1 (mod 12), so a fifth's inverse is another fifth
                let fifths = (self.number as u32 + 4) % 12; // 8 → 0: C major
                let major_pitch = (fifths * 7 % 12) as usize;
                if self.minor {
                    MINOR[(major_pitch + 9) % 12].into()
                } else {
                    MAJOR[major_pitch].into()
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Key;

    fn camelot(text: &str) -> Option<String> {
        Key::parse(text).map(|k| k.to_string())
    }

    #[test]
    fn note_names_land_on_the_camelot_wheel() {
        let wheel = [
            ("C", "8B"),
            ("Am", "8A"),
            ("G", "9B"),
            ("Em", "9A"),
            ("F", "7B"),
            ("Dm", "7A"),
            ("B", "1B"),
            ("G#m", "1A"),
            ("Abm", "1A"),
            ("F#", "2B"),
            ("Gb", "2B"),
            ("Ebm", "2A"),
            ("Db", "3B"),
            ("Bbm", "3A"),
            ("A♭", "4B"),
            ("Fm", "4A"),
            ("Eb", "5B"),
            ("Cm", "5A"),
            ("Bb", "6B"),
            ("Gm", "6A"),
            ("D", "10B"),
            ("Bm", "10A"),
            ("A", "11B"),
            ("F♯m", "11A"),
            ("E", "12B"),
            ("C#m", "12A"),
            ("Dbm", "12A"),
        ];
        for (name, want) in wheel {
            assert_eq!(camelot(name).as_deref(), Some(want), "{name}");
        }
    }

    #[test]
    fn spellings_of_the_same_key_agree() {
        for text in ["Am", "am", "A min", "Amin", "A minor", "8A", "08a", " 8A ", "1m"] {
            assert_eq!(camelot(text).as_deref(), Some("8A"), "{text}");
        }
        for text in ["C", "Cmaj", "C major", "8B", "1d"] {
            assert_eq!(camelot(text).as_deref(), Some("8B"), "{text}");
        }
        assert_eq!(camelot("12m").as_deref(), Some("7A")); // Open Key 12m is D minor
    }

    #[test]
    fn anything_else_is_no_key() {
        for text in ["", "o", "13A", "0B", "8C", "H", "Am7", "unknown", "-"] {
            assert_eq!(camelot(text), None, "{text}");
        }
    }

    #[test]
    fn musical_names_read_back_as_the_same_key() {
        use super::Notation::{Camelot, Musical};
        for number in 1..=12 {
            for minor in [false, true] {
                let key = Key::camelot(number, minor).unwrap();
                assert_eq!(Key::parse(&key.name(Musical)), Some(key), "{key}");
                assert_eq!(key.name(Camelot), key.to_string());
            }
        }
        let names: Vec<String> = ["8A", "8B", "11A", "2B", "1A"]
            .iter()
            .map(|c| Key::parse(c).unwrap().name(Musical))
            .collect();
        assert_eq!(names, ["Am", "C", "F#m", "F#", "G#m"]);
    }

    #[test]
    fn pitch_classes_match_note_names() {
        let names = ["C", "C#", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
        for (pitch, name) in names.iter().enumerate() {
            assert_eq!(Key::from_pitch(pitch as u8, false), Key::parse(name).unwrap());
            assert_eq!(
                Key::from_pitch(pitch as u8, true),
                Key::parse(&format!("{name}m")).unwrap()
            );
        }
    }
}
