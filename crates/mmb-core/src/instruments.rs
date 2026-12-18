// SPDX-License-Identifier: GPL-3.0-or-later
//! Fretted instruments: tunings and where a note can be played.
//!
//! This is the groundwork for the string/fret solver (Phase 2): it lists
//! every playable (string, fret) for a pitch, with capo and the 5-string
//! banjo's short fifth string handled. Choosing the best position across a
//! phrase comes later.

use std::fmt;

/// One string. `start_fret` is where it begins on the neck: 0 for a full
/// string, 5 for the banjo's short fifth string (its nut sits at fret 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StringSpec {
    /// Open pitch, MIDI note number.
    pub open: u8,
    pub start_fret: u8,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instrument {
    pub id: &'static str,
    pub name: &'static str,
    /// Highest-pitched string first, as tab is written (string 1 on top).
    pub strings: Vec<StringSpec>,
    pub frets: u8,
}

/// A place to play a note: string number (1 = top line of the tab) and fret.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Position {
    pub string: u8,
    pub fret: u8,
}

impl fmt::Display for Position {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "string {} fret {}", self.string, self.fret)
    }
}

const fn full(open: u8) -> StringSpec {
    StringSpec {
        open,
        start_fret: 0,
    }
}

impl Instrument {
    /// The target instruments, in standard tuning.
    pub fn presets() -> Vec<Instrument> {
        vec![
            Instrument {
                id: "guitar6",
                name: "6-string guitar (E A D G B E)",
                // E4 B3 G3 D3 A2 E2
                strings: vec![full(64), full(59), full(55), full(50), full(45), full(40)],
                frets: 24,
            },
            Instrument {
                id: "guitar7",
                name: "7-string guitar (B E A D G B E)",
                strings: vec![
                    full(64),
                    full(59),
                    full(55),
                    full(50),
                    full(45),
                    full(40),
                    full(35),
                ],
                frets: 24,
            },
            Instrument {
                id: "bass4",
                name: "4-string bass (E A D G)",
                // G2 D2 A1 E1
                strings: vec![full(43), full(38), full(33), full(28)],
                frets: 24,
            },
            Instrument {
                id: "bass5",
                name: "5-string bass (B E A D G)",
                strings: vec![full(43), full(38), full(33), full(28), full(23)],
                frets: 24,
            },
            Instrument {
                id: "banjo5",
                name: "5-string banjo, open G (g D G B D)",
                // Tab order: 1st D4, 2nd B3, 3rd G3, 4th D3, 5th (short) G4.
                strings: vec![
                    full(62),
                    full(59),
                    full(55),
                    full(50),
                    StringSpec {
                        open: 67,
                        start_fret: 5,
                    },
                ],
                frets: 22,
            },
        ]
    }

    pub fn preset(id: &str) -> Option<Instrument> {
        Self::presets().into_iter().find(|i| i.id == id)
    }

    /// Retunes the strings, top string first, e.g. "D A D G B E" for drop D
    /// is given as `["E4","B3","G3","D3","A2","D2"]`. Fails if the count
    /// doesn't match or a name doesn't parse.
    pub fn with_tuning(mut self, notes: &[&str]) -> Result<Self, String> {
        if notes.len() != self.strings.len() {
            return Err(format!(
                "{} has {} strings, got {} notes",
                self.id,
                self.strings.len(),
                notes.len()
            ));
        }
        for (s, n) in self.strings.iter_mut().zip(notes) {
            s.open = parse_note(n).ok_or_else(|| format!("can't read note {n:?}"))?;
        }
        Ok(self)
    }

    /// Every playable position for `pitch`, with a capo at `capo` (0 = none).
    /// A capo shortens every full-length string; the banjo's fifth string
    /// is usually capoed separately (railroad spikes), so it's left alone.
    /// Frets are as written in tab: counted from the nut, so capo 2 makes
    /// fret 2 the lowest playable on capoed strings.
    pub fn positions(&self, pitch: u8, capo: u8) -> Vec<Position> {
        let mut out = Vec::new();
        for (i, s) in self.strings.iter().enumerate() {
            // Pitch the string would have at fret 0 of the main nut. For the
            // banjo's short string that's below its real open note.
            let nut = i16::from(s.open) - i16::from(s.start_fret);
            let fret = i16::from(pitch) - nut;
            let lowest = if s.start_fret > 0 { s.start_fret } else { capo };
            if fret >= i16::from(lowest) && fret <= i16::from(self.frets) {
                out.push(Position {
                    string: (i + 1) as u8,
                    fret: fret as u8,
                });
            }
        }
        out
    }

    /// Lowest and highest playable pitch.
    pub fn range(&self) -> (u8, u8) {
        let low = self.strings.iter().map(|s| s.open).min().unwrap_or(0);
        let high = self
            .strings
            .iter()
            .map(|s| s.open + (self.frets - s.start_fret))
            .max()
            .unwrap_or(0);
        (low, high)
    }
}

/// "E2", "C#4", "Bb3" to MIDI. Middle C is C4 = 60.
pub fn parse_note(s: &str) -> Option<u8> {
    let s = s.trim();
    let mut chars = s.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let base: i16 = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest: String = chars.collect();
    let (shift, octave) = if let Some(r) = rest.strip_prefix('#') {
        (1, r)
    } else if let Some(r) = rest.strip_prefix('b') {
        (-1, r)
    } else {
        (0, rest.as_str())
    };
    let octave: i16 = octave.parse().ok()?;
    let n = (octave + 1) * 12 + base + shift;
    u8::try_from(n).ok().filter(|n| *n <= 127)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pos(i: &Instrument, pitch: &str, capo: u8) -> Vec<(u8, u8)> {
        i.positions(parse_note(pitch).unwrap(), capo)
            .into_iter()
            .map(|p| (p.string, p.fret))
            .collect()
    }

    #[test]
    fn notes_parse() {
        assert_eq!(parse_note("E2"), Some(40));
        assert_eq!(parse_note("C4"), Some(60));
        assert_eq!(parse_note("c#4"), Some(61));
        assert_eq!(parse_note("Bb0"), Some(22));
        assert_eq!(parse_note("B-1"), Some(11));
        assert_eq!(parse_note("H2"), None);
        assert_eq!(parse_note("G9"), Some(127));
        assert_eq!(parse_note("A9"), None);
    }

    #[test]
    fn guitar_positions() {
        let g = Instrument::preset("guitar6").unwrap();
        // E4 can be played open on string 1, or fret 5 on string 2, ...
        assert_eq!(
            pos(&g, "E4", 0),
            vec![(1, 0), (2, 5), (3, 9), (4, 14), (5, 19), (6, 24)]
        );
        assert_eq!(pos(&g, "E2", 0), vec![(6, 0)]);
        assert!(pos(&g, "D2", 0).is_empty());
        // Capo 2: F#2 is fret 2 on the low string; E2 can't be played.
        assert_eq!(pos(&g, "F#2", 2), vec![(6, 2)]);
        assert!(pos(&g, "E2", 2).is_empty());
        assert_eq!(g.range(), (40, 88));
    }

    #[test]
    fn seven_string_and_basses() {
        let g7 = Instrument::preset("guitar7").unwrap();
        assert_eq!(pos(&g7, "B1", 0), vec![(7, 0)]);
        let b5 = Instrument::preset("bass5").unwrap();
        assert_eq!(pos(&b5, "B0", 0), vec![(5, 0)]);
        let b4 = Instrument::preset("bass4").unwrap();
        assert_eq!(pos(&b4, "A1", 0), vec![(3, 0), (4, 5)]);
    }

    #[test]
    fn banjo_short_fifth_string() {
        let b = Instrument::preset("banjo5").unwrap();
        // The open 5th string is G4, written as fret 5 (its nut).
        assert!(pos(&b, "G4", 0).contains(&(5, 5)));
        // A4 is fret 7 on the 5th string.
        assert!(pos(&b, "A4", 0).contains(&(5, 7)));
        // Below its open G4, the 5th string can't play anything.
        assert!(!pos(&b, "F#4", 0).iter().any(|p| p.0 == 5));
        // A capo on the main strings leaves the 5th string alone.
        assert!(pos(&b, "G4", 2).contains(&(5, 5)));
        assert_eq!(pos(&b, "D3", 2), vec![]);
        assert_eq!(b.range().0, 50);
    }

    #[test]
    fn retuning() {
        let drop_d = Instrument::preset("guitar6")
            .unwrap()
            .with_tuning(&["E4", "B3", "G3", "D3", "A2", "D2"])
            .unwrap();
        assert_eq!(pos(&drop_d, "D2", 0), vec![(6, 0)]);
        assert!(
            Instrument::preset("bass4")
                .unwrap()
                .with_tuning(&["E1"])
                .is_err()
        );
    }
}
