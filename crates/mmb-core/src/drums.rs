// SPDX-License-Identifier: GPL-3.0-or-later
//! E-kit to drum-staff remapping.
//!
//! Electronic kits rarely match General MIDI one to one: extra pads, rim and
//! edge zones get their own notes, and the hi-hat usually sends a single note
//! plus a pedal position on a controller (CC 4). MuseScore Studio's drum
//! staff follows the General MIDI percussion map, so a [`DrumProfile`] maps
//! each kit note to a GM note and turns pedal position into closed, half-open
//! or open hi-hat hits.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use midly::num::{u4, u7};
use midly::{MidiMessage, Smf, TrackEventKind};
use serde::{Deserialize, Serialize};

use crate::smf::{to_absolute, to_delta};
use crate::{Error, Result};

/// How a kit's notes become drum-staff notes. Load with [`DrumProfile::load`].
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct DrumProfile {
    pub name: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Only remap this MIDI channel (1-16). Other channels pass through
    /// untouched. Leave out to treat every channel as drums.
    #[serde(default)]
    pub input_channel: Option<u8>,
    /// Channel the drum notes are written on (1-16). GM drums use 10.
    #[serde(default = "default_output_channel")]
    pub output_channel: u8,
    /// Kit note -> General MIDI drum note.
    #[serde(default)]
    pub map: BTreeMap<u8, u8>,
    #[serde(default)]
    pub hihat: Option<HiHat>,
    /// What to do with notes that aren't in `map` or `hihat`.
    #[serde(default)]
    pub unmapped: Unmapped,
}

/// Hi-hat handling: the note played depends on the pedal position when the
/// hi-hat is struck.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct HiHat {
    /// Kit notes that are hi-hat strikes (bow, edge...).
    pub notes: Vec<u8>,
    /// Kit notes sent when the pedal is stepped on ("chick").
    #[serde(default)]
    pub pedal_notes: Vec<u8>,
    /// Controller carrying the pedal position. GM foot controller is 4.
    #[serde(default = "default_pedal_cc")]
    pub pedal_cc: u8,
    /// Pedal value (0-127, higher = more closed) at or above which the hat
    /// counts as closed.
    #[serde(default = "default_closed_at")]
    pub closed_at: u8,
    /// Pedal value at or below which the hat counts as open. Between the
    /// two it's half-open.
    #[serde(default = "default_open_at")]
    pub open_at: u8,
    /// Set when the kit sends 0 for a fully closed pedal instead of 127.
    /// The thresholds above still read "higher = more closed": values are
    /// flipped before they're compared.
    #[serde(default)]
    pub inverted: bool,
    #[serde(default = "default_closed_note")]
    pub closed_note: u8,
    /// GM has no half-open hi-hat; by default it's written as open.
    #[serde(default)]
    pub half_open_note: Option<u8>,
    #[serde(default = "default_open_note")]
    pub open_note: u8,
    #[serde(default = "default_pedal_note")]
    pub pedal_note: u8,
    /// Drop the pedal controller messages from the output. MuseScore has no
    /// use for them once the hits carry the open/closed state.
    #[serde(default = "yes")]
    pub drop_pedal_cc: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Unmapped {
    /// Write the note unchanged (on the output channel).
    #[default]
    Keep,
    /// Leave the note out.
    Drop,
}

fn default_output_channel() -> u8 {
    10
}
fn default_pedal_cc() -> u8 {
    4
}
fn default_closed_at() -> u8 {
    90
}
fn default_open_at() -> u8 {
    30
}
fn default_closed_note() -> u8 {
    42
}
fn default_open_note() -> u8 {
    46
}
fn default_pedal_note() -> u8 {
    44
}
fn yes() -> bool {
    true
}

impl DrumProfile {
    /// Reads a profile from a `.yaml`/`.yml` or `.json` file, and checks it.
    pub fn load(path: &Path) -> Result<Self> {
        let name = path.display().to_string();
        let text = std::fs::read_to_string(path).map_err(|source| Error::Io {
            path: name.clone(),
            source,
        })?;
        let json = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"));
        Self::from_str(&text, json).map_err(|message| Error::Profile {
            path: name,
            message,
        })
    }

    /// Parses YAML (or JSON when `json` is set) and checks the result.
    pub fn from_str(text: &str, json: bool) -> std::result::Result<Self, String> {
        let p: Self = if json {
            serde_json::from_str(text).map_err(|e| e.to_string())?
        } else {
            serde_yaml_ng::from_str(text).map_err(|e| e.to_string())?
        };
        p.validate()?;
        Ok(p)
    }

    /// Checks channels and notes are in range, and that no kit note is
    /// claimed twice.
    pub fn validate(&self) -> std::result::Result<(), String> {
        let channel = |c: u8, what: &str| {
            if (1..=16).contains(&c) {
                Ok(())
            } else {
                Err(format!("{what} must be 1-16, got {c}"))
            }
        };
        let note = |n: u8, what: &str| {
            if n <= 127 {
                Ok(())
            } else {
                Err(format!("{what}: note {n} is past 127"))
            }
        };
        if let Some(c) = self.input_channel {
            channel(c, "input_channel")?;
        }
        channel(self.output_channel, "output_channel")?;
        for (k, v) in &self.map {
            note(*k, "map")?;
            note(*v, "map")?;
        }
        if let Some(h) = &self.hihat {
            if h.notes.is_empty() {
                return Err("hihat.notes is empty".into());
            }
            for n in h.notes.iter().chain(&h.pedal_notes) {
                note(*n, "hihat")?;
                if self.map.contains_key(n) {
                    return Err(format!("note {n} is in both map and hihat: pick one"));
                }
            }
            for n in [h.closed_note, h.open_note, h.pedal_note]
                .into_iter()
                .chain(h.half_open_note)
            {
                note(n, "hihat output")?;
            }
            note(h.pedal_cc, "hihat.pedal_cc")?;
            if h.closed_at > 127 || h.open_at > 127 {
                return Err("hihat thresholds must be 0-127".into());
            }
            if h.open_at >= h.closed_at {
                return Err("hihat.open_at must be below closed_at".into());
            }
        }
        Ok(())
    }
}

/// Hi-hat state when a hit lands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HatState {
    Closed,
    HalfOpen,
    Open,
}

impl HiHat {
    /// Which state a pedal value means.
    pub fn state(&self, pedal: u8) -> HatState {
        // Normalize so higher always means more closed.
        let v = if self.inverted {
            127 - pedal.min(127)
        } else {
            pedal
        };
        if v >= self.closed_at {
            HatState::Closed
        } else if v <= self.open_at {
            HatState::Open
        } else {
            HatState::HalfOpen
        }
    }

    fn note_for(&self, s: HatState) -> u8 {
        match s {
            HatState::Closed => self.closed_note,
            HatState::HalfOpen => self.half_open_note.unwrap_or(self.open_note),
            HatState::Open => self.open_note,
        }
    }
}

/// What a remap did, for the user to check the profile against.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct RemapReport {
    /// (kit note, written note) -> hits.
    pub mapped: BTreeMap<(u8, u8), usize>,
    /// Kit notes with no mapping, and how often they were hit.
    pub unmapped: BTreeMap<u8, usize>,
    /// Hi-hat hits by pedal state.
    pub hihat: BTreeMap<HatState, usize>,
    /// Pedal controller messages removed.
    pub pedal_cc_dropped: usize,
    /// Whether unmapped notes were kept or dropped.
    pub unmapped_policy: Unmapped,
}

impl RemapReport {
    pub fn hits(&self) -> usize {
        self.mapped.values().sum::<usize>() + self.unmapped.values().sum::<usize>()
    }
}

/// Remaps a MIDI file's drum notes with a profile. Timing, velocities and
/// every non-drum event (text, SysEx included) are kept.
pub fn remap<'a>(smf: &Smf<'a>, profile: &DrumProfile) -> (Smf<'a>, RemapReport) {
    let mut report = RemapReport {
        unmapped_policy: profile.unmapped,
        ..Default::default()
    };
    let out_ch = u4::new(profile.output_channel - 1);
    let mut out = Smf::new(smf.header);

    for track in &smf.tracks {
        // Pedal position per input channel; a hat starts closed (pedal down
        // is the usual resting state on e-kits).
        let mut pedal: HashMap<u8, u8> = HashMap::new();
        // Note-offs must follow their note-on's mapping, which for the hat
        // depends on the pedal when it was struck.
        let mut sounding: HashMap<(u8, u8), Option<u8>> = HashMap::new();
        let mut events = Vec::new();

        for (t, kind) in to_absolute(track) {
            let TrackEventKind::Midi { channel, message } = kind else {
                events.push((t, kind));
                continue;
            };
            let ch = channel.as_int() + 1;
            if profile.input_channel.is_some_and(|c| c != ch) {
                events.push((t, kind));
                continue;
            }
            let write =
                |key: u8, message: fn(u7, u7) -> MidiMessage, vel: u7| TrackEventKind::Midi {
                    channel: out_ch,
                    message: message(u7::new(key), vel),
                };
            let note_on = |key, vel| MidiMessage::NoteOn { key, vel };
            let note_off = |key, vel| MidiMessage::NoteOff { key, vel };

            match message {
                MidiMessage::Controller { controller, value } => {
                    if let Some(h) = &profile.hihat
                        && controller.as_int() == h.pedal_cc
                    {
                        pedal.insert(ch, value.as_int());
                        if h.drop_pedal_cc {
                            report.pedal_cc_dropped += 1;
                            continue;
                        }
                    }
                    events.push((
                        t,
                        TrackEventKind::Midi {
                            channel: out_ch,
                            message,
                        },
                    ));
                }
                MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                    let k = key.as_int();
                    let target =
                        target_note(profile, k, *pedal.get(&ch).unwrap_or(&127), &mut report);
                    sounding.insert((ch, k), target);
                    if let Some(n) = target {
                        events.push((t, write(n, note_on, vel)));
                    }
                }
                // Note-off, or note-on with velocity 0 (same thing).
                MidiMessage::NoteOn { key, vel } | MidiMessage::NoteOff { key, vel } => {
                    let k = key.as_int();
                    let target = match sounding.remove(&(ch, k)) {
                        Some(t) => t,
                        // An off with no on (e.g. capture started mid-note):
                        // map it the plain way, without counting a hit.
                        None => quiet_target(profile, k),
                    };
                    if let Some(n) = target {
                        let off = if matches!(message, MidiMessage::NoteOn { .. }) {
                            write(n, note_on, vel)
                        } else {
                            write(n, note_off, vel)
                        };
                        events.push((t, off));
                    }
                }
                other => events.push((
                    t,
                    TrackEventKind::Midi {
                        channel: out_ch,
                        message: other,
                    },
                )),
            }
        }
        out.tracks.push(to_delta(events));
    }
    (out, report)
}

/// Where one kit note goes when struck; None means it's dropped.
fn target_note(p: &DrumProfile, key: u8, pedal: u8, report: &mut RemapReport) -> Option<u8> {
    if let Some(h) = &p.hihat {
        if h.notes.contains(&key) {
            let s = h.state(pedal);
            *report.hihat.entry(s).or_default() += 1;
            let n = h.note_for(s);
            *report.mapped.entry((key, n)).or_default() += 1;
            return Some(n);
        }
        if h.pedal_notes.contains(&key) {
            *report.mapped.entry((key, h.pedal_note)).or_default() += 1;
            return Some(h.pedal_note);
        }
    }
    if let Some(n) = p.map.get(&key) {
        *report.mapped.entry((key, *n)).or_default() += 1;
        return Some(*n);
    }
    *report.unmapped.entry(key).or_default() += 1;
    match p.unmapped {
        Unmapped::Keep => Some(key),
        Unmapped::Drop => None,
    }
}

fn quiet_target(p: &DrumProfile, key: u8) -> Option<u8> {
    let mut scratch = RemapReport::default();
    target_note(p, key, 127, &mut scratch)
}

/// Name of a General MIDI percussion note (35-81), as MuseScore's drumset
/// lists them.
pub fn gm_drum_name(note: u8) -> Option<&'static str> {
    Some(match note {
        35 => "Acoustic Bass Drum",
        36 => "Bass Drum 1",
        37 => "Side Stick",
        38 => "Acoustic Snare",
        39 => "Hand Clap",
        40 => "Electric Snare",
        41 => "Low Floor Tom",
        42 => "Closed Hi-Hat",
        43 => "High Floor Tom",
        44 => "Pedal Hi-Hat",
        45 => "Low Tom",
        46 => "Open Hi-Hat",
        47 => "Low-Mid Tom",
        48 => "Hi-Mid Tom",
        49 => "Crash Cymbal 1",
        50 => "High Tom",
        51 => "Ride Cymbal 1",
        52 => "Chinese Cymbal",
        53 => "Ride Bell",
        54 => "Tambourine",
        55 => "Splash Cymbal",
        56 => "Cowbell",
        57 => "Crash Cymbal 2",
        58 => "Vibraslap",
        59 => "Ride Cymbal 2",
        60 => "Hi Bongo",
        61 => "Low Bongo",
        62 => "Mute Hi Conga",
        63 => "Open Hi Conga",
        64 => "Low Conga",
        65 => "High Timbale",
        66 => "Low Timbale",
        67 => "High Agogo",
        68 => "Low Agogo",
        69 => "Cabasa",
        70 => "Maracas",
        71 => "Short Whistle",
        72 => "Long Whistle",
        73 => "Short Guiro",
        74 => "Long Guiro",
        75 => "Claves",
        76 => "Hi Wood Block",
        77 => "Low Wood Block",
        78 => "Mute Cuica",
        79 => "Open Cuica",
        80 => "Mute Triangle",
        81 => "Open Triangle",
        _ => return None,
    })
}

/// Kit notes a profile doesn't cover yet among those in a file: handy for
/// growing a profile from a test capture.
pub fn uncovered_notes(report: &RemapReport) -> BTreeSet<u8> {
    report.unmapped.keys().copied().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use midly::num::u15;
    use midly::{Format, Header, Timing, TrackEvent};

    fn ev(ch: u8, message: MidiMessage) -> TrackEventKind<'static> {
        TrackEventKind::Midi {
            channel: u4::new(ch - 1),
            message,
        }
    }
    fn on(ch: u8, k: u8, v: u8) -> TrackEventKind<'static> {
        ev(
            ch,
            MidiMessage::NoteOn {
                key: u7::new(k),
                vel: u7::new(v),
            },
        )
    }
    fn off(ch: u8, k: u8) -> TrackEventKind<'static> {
        ev(
            ch,
            MidiMessage::NoteOff {
                key: u7::new(k),
                vel: u7::new(0),
            },
        )
    }
    fn cc(ch: u8, c: u8, v: u8) -> TrackEventKind<'static> {
        ev(
            ch,
            MidiMessage::Controller {
                controller: u7::new(c),
                value: u7::new(v),
            },
        )
    }
    fn file(events: Vec<(u64, TrackEventKind<'static>)>) -> Smf<'static> {
        let mut smf = Smf::new(Header::new(
            Format::SingleTrack,
            Timing::Metrical(u15::new(480)),
        ));
        smf.tracks.push(to_delta(events));
        smf
    }
    fn notes(smf: &Smf) -> Vec<(u64, u8, u8, bool)> {
        to_absolute(&smf.tracks[0])
            .into_iter()
            .filter_map(|(t, k)| match k {
                TrackEventKind::Midi {
                    channel,
                    message: MidiMessage::NoteOn { key, vel },
                } => Some((t, channel.as_int() + 1, key.as_int(), vel.as_int() > 0)),
                TrackEventKind::Midi {
                    channel,
                    message: MidiMessage::NoteOff { key, .. },
                } => Some((t, channel.as_int() + 1, key.as_int(), false)),
                _ => None,
            })
            .collect()
    }

    const PROFILE: &str = r#"
name: Test kit
input_channel: 10
map:
  38: 38   # snare head
  40: 37   # snare rim -> side stick
  36: 36
hihat:
  notes: [46, 26]   # bow and edge both send these
  pedal_notes: [44]
unmapped: drop
"#;

    #[test]
    fn maps_notes_and_hat_by_pedal() {
        let p = DrumProfile::from_str(PROFILE, false).unwrap();
        let smf = file(vec![
            (0, cc(10, 4, 127)),
            (0, on(10, 46, 90)), // closed
            (60, off(10, 46)),
            (120, cc(10, 4, 60)),
            (240, on(10, 26, 80)), // half-open -> open note by default
            (300, cc(10, 4, 0)),   // pedal lifts while the half-open hit rings
            (360, off(10, 26)),    // its off still uses the note it started with
            (480, on(10, 46, 70)), // open
            (480, on(10, 40, 100)),
            (500, on(10, 99, 100)), // not in the profile: dropped
            (520, on(10, 44, 50)),  // pedal chick
            (600, on(10, 46, 0)),   // note-on velocity 0 = off
        ]);
        let (out, r) = remap(&smf, &p);
        assert_eq!(
            notes(&out),
            vec![
                (0, 10, 42, true),
                (60, 10, 42, false),
                (240, 10, 46, true),
                (360, 10, 46, false),
                (480, 10, 46, true),
                (480, 10, 37, true),
                (520, 10, 44, true),
                (600, 10, 46, false),
            ]
        );
        assert_eq!(r.hihat[&HatState::Closed], 1);
        assert_eq!(r.hihat[&HatState::HalfOpen], 1);
        assert_eq!(r.hihat[&HatState::Open], 1);
        assert_eq!(r.unmapped[&99], 1);
        assert_eq!(r.pedal_cc_dropped, 3);
        assert_eq!(r.mapped[&(40, 37)], 1);
        assert_eq!(r.hits(), 6);
        // The pedal controller is gone from the output.
        assert!(!to_absolute(&out.tracks[0]).iter().any(|(_, k)| matches!(
            k,
            TrackEventKind::Midi {
                message: MidiMessage::Controller { .. },
                ..
            }
        )));
    }

    #[test]
    fn other_channels_pass_through_and_output_channel_moves() {
        let mut p = DrumProfile::from_str(PROFILE, false).unwrap();
        p.input_channel = Some(1);
        p.output_channel = 10;
        let smf = file(vec![
            (0, on(1, 38, 100)),
            (0, on(2, 60, 100)),
            (10, off(1, 38)),
        ]);
        let (out, _) = remap(&smf, &p);
        assert_eq!(
            notes(&out),
            vec![(0, 10, 38, true), (0, 2, 60, true), (10, 10, 38, false)]
        );
    }

    #[test]
    fn unmapped_kept_by_default_and_timing_kept() {
        let p = DrumProfile::from_str("name: Empty\n", false).unwrap();
        let smf = file(vec![(0, on(3, 50, 1)), (1000, off(3, 50))]);
        let (out, r) = remap(&smf, &p);
        assert_eq!(notes(&out), vec![(0, 10, 50, true), (1000, 10, 50, false)]);
        assert_eq!(r.unmapped[&50], 1);
        assert_eq!(
            uncovered_notes(&r).into_iter().collect::<Vec<_>>(),
            vec![50]
        );
    }

    #[test]
    fn inverted_pedal() {
        let h = HiHat {
            notes: vec![46],
            pedal_notes: vec![],
            pedal_cc: 4,
            closed_at: 90,
            open_at: 30,
            inverted: true,
            closed_note: 42,
            half_open_note: Some(23),
            open_note: 46,
            pedal_note: 44,
            drop_pedal_cc: true,
        };
        assert_eq!(h.state(0), HatState::Closed);
        assert_eq!(h.state(127), HatState::Open);
        assert_eq!(h.state(64), HatState::HalfOpen);
        assert_eq!(h.note_for(HatState::HalfOpen), 23);
    }

    #[test]
    fn json_profiles_and_validation() {
        let p = DrumProfile::from_str(r#"{"name":"J","map":{"38":40},"output_channel":10}"#, true)
            .unwrap();
        assert_eq!(p.map[&38], 40);

        let bad = |s: &str| DrumProfile::from_str(s, false).unwrap_err();
        assert!(bad("name: x\noutput_channel: 17\n").contains("1-16"));
        assert!(bad("name: x\nmap: {200: 38}\n").contains("200"));
        assert!(bad("name: x\nmap: {46: 46}\nhihat: {notes: [46]}\n").contains("both"));
        assert!(
            bad("name: x\nhihat: {notes: [46], open_at: 100, closed_at: 50}\n").contains("open_at")
        );
        assert!(bad("name: x\ntypo_field: 1\n").contains("typo_field"));
    }

    #[test]
    fn shipped_profiles_load() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles/drums");
        let mut n = 0;
        for e in std::fs::read_dir(&dir).unwrap() {
            let path = e.unwrap().path();
            if matches!(
                path.extension().and_then(|e| e.to_str()),
                Some("yaml" | "yml" | "json")
            ) {
                DrumProfile::load(&path).unwrap_or_else(|e| panic!("{e}"));
                n += 1;
            }
        }
        assert!(n >= 2);
    }

    #[test]
    fn gm_names() {
        assert_eq!(gm_drum_name(42), Some("Closed Hi-Hat"));
        assert_eq!(gm_drum_name(20), None);
        let _ = TrackEvent {
            delta: 0.into(),
            kind: on(1, 1, 1),
        };
    }
}
