// SPDX-License-Identifier: GPL-3.0-or-later
//! Helpers for Standard MIDI Files.

use std::collections::BTreeMap;
use std::path::Path;

use midly::num::u28;
use midly::{MetaMessage, MidiMessage, Smf, Timing, TrackEvent, TrackEventKind};

use crate::{Error, Result};

/// Reads a file's bytes. Parse them with [`parse`]; the parsed file borrows
/// them, which keeps track names, lyrics, markers and SysEx intact (midly's
/// `to_static` would blank them).
pub fn read(path: &Path) -> Result<Vec<u8>> {
    std::fs::read(path).map_err(|source| Error::Io {
        path: path.display().to_string(),
        source,
    })
}

/// Parses MIDI bytes. `name` is used in errors.
pub fn parse<'a>(bytes: &'a [u8], name: &str) -> Result<Smf<'a>> {
    Smf::parse(bytes).map_err(|e| Error::Midi {
        path: name.to_string(),
        message: e.to_string(),
    })
}

/// Writes a MIDI file. Every track is written ending with End of Track,
/// which the MIDI standard requires: MuseScore Studio rejects a file without
/// it ("bad midifile: unexpected EOF"), and files from other tools sometimes
/// leave it out.
pub fn save(smf: &Smf, path: &Path) -> Result<()> {
    let io = |source| Error::Io {
        path: path.display().to_string(),
        source,
    };
    if smf.tracks.iter().all(|t| ends_track(t)) {
        return smf.save(path).map_err(io);
    }
    let mut fixed = Smf::new(smf.header);
    for t in &smf.tracks {
        let mut t = t.clone();
        if !ends_track(&t) {
            t.push(TrackEvent {
                delta: u28::new(0),
                kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
            });
        }
        fixed.tracks.push(t);
    }
    fixed.save(path).map_err(io)
}

fn ends_track(track: &[TrackEvent]) -> bool {
    matches!(
        track.last(),
        Some(TrackEvent {
            kind: TrackEventKind::Meta(MetaMessage::EndOfTrack),
            ..
        })
    )
}

/// A track's events with absolute tick times instead of deltas.
pub fn to_absolute<'a>(track: &[TrackEvent<'a>]) -> Vec<(u64, TrackEventKind<'a>)> {
    let mut t = 0u64;
    track
        .iter()
        .map(|e| {
            t += u64::from(e.delta.as_int());
            (t, e.kind)
        })
        .collect()
}

/// Back to delta times. Events must be sorted by time; ties keep their order.
/// Gaps too long for one delta are bridged so no time is lost.
pub fn to_delta<'a>(events: Vec<(u64, TrackEventKind<'a>)>) -> Vec<TrackEvent<'a>> {
    let max = u64::from(u28::max_value().as_int());
    let mut out = Vec::with_capacity(events.len());
    let mut last = 0u64;
    for (t, kind) in events {
        let mut gap = t.saturating_sub(last);
        // A delta holds 28 bits. Longer gaps get an empty marker in between.
        while gap > max {
            out.push(TrackEvent {
                delta: u28::new(max as u32),
                kind: TrackEventKind::Meta(MetaMessage::Marker(b"")),
            });
            gap -= max;
        }
        out.push(TrackEvent {
            delta: u28::new(gap as u32),
            kind,
        });
        last = t;
    }
    out
}

/// What's in a MIDI file, for `mmb inspect`.
#[derive(Debug, Default)]
pub struct Summary {
    pub format: String,
    pub ticks_per_beat: Option<u16>,
    pub tracks: Vec<TrackSummary>,
    /// First tempo found, in beats per minute.
    pub bpm: Option<f64>,
}

#[derive(Debug, Default)]
pub struct TrackSummary {
    pub name: Option<String>,
    pub events: usize,
    pub length_ticks: u64,
    /// Per channel (1-16): note count and lowest/highest note.
    pub channels: BTreeMap<u8, ChannelSummary>,
}

#[derive(Debug, Default, Clone)]
pub struct ChannelSummary {
    pub notes: usize,
    pub lowest: u8,
    pub highest: u8,
    /// How often each note was hit.
    pub histogram: BTreeMap<u8, usize>,
    /// Controller numbers used, with how many messages each.
    pub controllers: BTreeMap<u8, usize>,
}

pub fn summarize(smf: &Smf) -> Summary {
    let mut s = Summary {
        format: format!("{:?}", smf.header.format),
        ticks_per_beat: match smf.header.timing {
            Timing::Metrical(t) => Some(t.as_int()),
            Timing::Timecode(..) => None,
        },
        ..Default::default()
    };
    for track in &smf.tracks {
        let mut ts = TrackSummary {
            events: track.len(),
            ..Default::default()
        };
        for (t, kind) in to_absolute(track) {
            ts.length_ticks = t;
            match kind {
                TrackEventKind::Meta(MetaMessage::TrackName(n)) => {
                    ts.name = Some(String::from_utf8_lossy(n).into_owned());
                }
                TrackEventKind::Meta(MetaMessage::Tempo(us)) if s.bpm.is_none() => {
                    s.bpm = Some(60_000_000.0 / f64::from(us.as_int()));
                }
                TrackEventKind::Midi { channel, message } => {
                    let ch = ts
                        .channels
                        .entry(channel.as_int() + 1)
                        .or_insert(ChannelSummary {
                            lowest: 127,
                            ..Default::default()
                        });
                    match message {
                        MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                            let k = key.as_int();
                            ch.notes += 1;
                            ch.lowest = ch.lowest.min(k);
                            ch.highest = ch.highest.max(k);
                            *ch.histogram.entry(k).or_default() += 1;
                        }
                        MidiMessage::Controller { controller, .. } => {
                            *ch.controllers.entry(controller.as_int()).or_default() += 1;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        s.tracks.push(ts);
    }
    s
}

/// Note name in scientific pitch, MIDI 60 = "C4".
pub fn note_name(n: u8) -> String {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    format!("{}{}", NAMES[usize::from(n % 12)], i16::from(n / 12) - 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use midly::num::{u4, u7};

    fn on(key: u8) -> TrackEventKind<'static> {
        TrackEventKind::Midi {
            channel: u4::new(0),
            message: MidiMessage::NoteOn {
                key: u7::new(key),
                vel: u7::new(100),
            },
        }
    }

    #[test]
    fn absolute_and_back() {
        let events = vec![(0, on(36)), (480, on(38)), (480, on(42)), (960, on(36))];
        let track = to_delta(events.clone());
        let deltas: Vec<u32> = track.iter().map(|e| e.delta.as_int()).collect();
        assert_eq!(deltas, [0, 480, 0, 480]);
        assert_eq!(to_absolute(&track), events);
    }

    #[test]
    fn huge_gaps_are_bridged() {
        let far = 1u64 << 29;
        let track = to_delta(vec![(0, on(36)), (far, on(38))]);
        assert!(track.len() > 2);
        assert_eq!(to_absolute(&track).last().unwrap().0, far);
    }

    #[test]
    fn saved_tracks_end_properly() {
        let path = std::env::temp_dir().join(format!("mmb-eot-{}.mid", std::process::id()));
        let mut smf = Smf::new(midly::Header::new(
            midly::Format::SingleTrack,
            Timing::Metrical(midly::num::u15::new(480)),
        ));
        smf.tracks.push(to_delta(vec![(0, on(36)), (480, on(38))]));
        save(&smf, &path).unwrap();
        let bytes = read(&path).unwrap();
        let back = parse(&bytes, "t").unwrap();
        assert!(ends_track(&back.tracks[0]));
        assert_eq!(back.tracks[0].len(), 3);
        // Saving it again doesn't add a second one.
        save(&back, &path).unwrap();
        let again = read(&path).unwrap();
        assert_eq!(parse(&again, "t").unwrap().tracks[0].len(), 3);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn note_names() {
        assert_eq!(note_name(60), "C4");
        assert_eq!(note_name(40), "E2");
        assert_eq!(note_name(0), "C-1");
        assert_eq!(note_name(127), "G9");
    }
}
