// SPDX-License-Identifier: GPL-3.0-or-later
//! Live MIDI to a Standard MIDI File.
//!
//! The port handling lives in the CLI (it uses `midir`, which talks to ALSA,
//! CoreMIDI or WinMM). This module only turns timestamped raw messages into
//! a file, so it can be tested without hardware.
//!
//! Every channel is kept as sent. MIDI guitars such as Jamstik or Fishman
//! TriplePlay can send each string on its own channel; keeping channels is
//! what lets the fret solver know which string was played.

use midly::live::LiveEvent;
use midly::num::{u15, u24};
use midly::{Format, Header, MetaMessage, Smf, Timing, TrackEventKind};

use crate::smf::to_delta;

/// One message as it arrived: microseconds since capture started, raw bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stamped {
    pub micros: u64,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
pub struct CaptureSettings {
    pub ticks_per_beat: u16,
    /// Tempo written into the file. Ticks follow wall-clock time at this
    /// tempo, so the take plays back exactly as played.
    pub bpm: f64,
}

impl Default for CaptureSettings {
    fn default() -> Self {
        Self {
            ticks_per_beat: 480,
            bpm: 120.0,
        }
    }
}

/// What was captured, besides the file.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct CaptureStats {
    /// Channel messages written.
    pub kept: usize,
    /// Clock, active sensing, SysEx and other non-channel messages left out.
    pub skipped: usize,
    /// Bytes that weren't valid MIDI.
    pub invalid: usize,
    /// Note-ons per channel (index 0 = channel 1).
    pub notes_per_channel: [usize; 16],
}

impl CaptureStats {
    /// Channels that had notes, 1-16.
    pub fn note_channels(&self) -> Vec<u8> {
        (0..16u8)
            .filter(|c| self.notes_per_channel[usize::from(*c)] > 0)
            .map(|c| c + 1)
            .collect()
    }
}

/// Builds a single-track MIDI file from captured messages. Time zero is the
/// first message, so silence before the first note isn't kept.
pub fn to_smf<'a>(
    messages: &[Stamped],
    settings: CaptureSettings,
    name: &'a str,
) -> (Smf<'a>, CaptureStats) {
    let us_per_beat = (60_000_000.0 / settings.bpm)
        .round()
        .clamp(1.0, 16_777_215.0) as u32;
    let tpb = u64::from(settings.ticks_per_beat);
    let start = messages.first().map_or(0, |m| m.micros);
    let mut stats = CaptureStats::default();

    let mut events = vec![
        (
            0,
            TrackEventKind::Meta(MetaMessage::TrackName(name.as_bytes())),
        ),
        (
            0,
            TrackEventKind::Meta(MetaMessage::Tempo(u24::new(us_per_beat))),
        ),
    ];
    for m in messages {
        let event = match LiveEvent::parse(&m.bytes) {
            Ok(LiveEvent::Midi { channel, message }) => (channel, message),
            Ok(_) => {
                stats.skipped += 1;
                continue;
            }
            Err(_) => {
                stats.invalid += 1;
                continue;
            }
        };
        let (channel, message) = event;
        if let midly::MidiMessage::NoteOn { vel, .. } = message
            && vel.as_int() > 0
        {
            stats.notes_per_channel[usize::from(channel.as_int())] += 1;
        }
        let micros = m.micros.saturating_sub(start);
        // Round to the nearest tick.
        let tick = (u128::from(micros) * u128::from(tpb) + u128::from(us_per_beat) / 2)
            / u128::from(us_per_beat);
        events.push((tick as u64, TrackEventKind::Midi { channel, message }));
        stats.kept += 1;
    }
    let end = events.last().map_or(0, |e| e.0);
    events.push((end, TrackEventKind::Meta(MetaMessage::EndOfTrack)));

    let mut smf = Smf::new(Header::new(
        Format::SingleTrack,
        Timing::Metrical(u15::new(settings.ticks_per_beat)),
    ));
    smf.tracks.push(to_delta(events));
    (smf, stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::smf::{summarize, to_absolute};

    fn m(micros: u64, bytes: &[u8]) -> Stamped {
        Stamped {
            micros,
            bytes: bytes.to_vec(),
        }
    }

    #[test]
    fn wall_clock_becomes_ticks_and_channels_are_kept() {
        // 120 bpm, 480 ticks per beat: one beat = 500 ms = 480 ticks.
        let msgs = [
            m(1_000_000, &[0x90, 40, 100]), // string 6 on channel 1
            m(1_000_000, &[0xF8]),          // clock: skipped
            m(1_250_000, &[0x95, 64, 90]),  // string 1 on channel 6
            m(1_500_000, &[0x80, 40, 0]),
            m(1_500_000, &[0xFE]), // active sensing: skipped
            m(1_600_000, &[0x45]), // stray data byte: invalid
            m(2_000_000, &[0x85, 64, 0]),
        ];
        let (smf, stats) = to_smf(&msgs, CaptureSettings::default(), "Take 1");
        assert_eq!(stats.kept, 4);
        assert_eq!(stats.skipped, 2);
        assert_eq!(stats.invalid, 1);
        assert_eq!(stats.note_channels(), vec![1, 6]);

        let times: Vec<u64> = to_absolute(&smf.tracks[0])
            .into_iter()
            .filter(|(_, k)| matches!(k, TrackEventKind::Midi { .. }))
            .map(|(t, _)| t)
            .collect();
        assert_eq!(times, vec![0, 240, 480, 960]);

        // Round trip through bytes.
        let mut bytes = Vec::new();
        smf.write_std(&mut bytes).unwrap();
        let back = crate::smf::parse(&bytes, "take").unwrap();
        let s = summarize(&back);
        assert_eq!(s.bpm.map(|b| b.round()), Some(120.0));
        assert_eq!(s.tracks[0].name.as_deref(), Some("Take 1"));
        assert_eq!(s.tracks[0].channels[&6].notes, 1);
    }

    #[test]
    fn other_tempos() {
        let msgs = [m(0, &[0x99, 36, 100]), m(1_000_000, &[0x99, 38, 100])];
        let (smf, _) = to_smf(
            &msgs,
            CaptureSettings {
                ticks_per_beat: 960,
                bpm: 90.0,
            },
            "t",
        );
        // 90 bpm: 1 s = 1.5 beats = 1440 ticks.
        let last = to_absolute(&smf.tracks[0])
            .into_iter()
            .rev()
            .find(|(_, k)| matches!(k, TrackEventKind::Midi { .. }))
            .unwrap()
            .0;
        assert_eq!(last, 1440);
    }

    #[test]
    fn empty_capture() {
        let (smf, stats) = to_smf(&[], CaptureSettings::default(), "nothing");
        assert_eq!(stats.kept, 0);
        assert_eq!(smf.tracks[0].len(), 3);
    }
}
