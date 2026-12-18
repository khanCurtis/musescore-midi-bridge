// SPDX-License-Identifier: GPL-3.0-or-later
//! End-to-end: run the `mmb` binary on a generated e-kit take.

use std::path::{Path, PathBuf};

use std::process::Command;

use mmb_core::midly::num::{u4, u7, u15};
use mmb_core::midly::{Format, Header, MetaMessage, MidiMessage, Smf, Timing, TrackEventKind};
use mmb_core::smf::{self, to_absolute, to_delta};

fn mmb(args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_mmb"))
        .args(args)
        .output()
        .unwrap();
    let text =
        String::from_utf8_lossy(&out.stdout).into_owned() + &String::from_utf8_lossy(&out.stderr);
    (out.status.success(), text)
}

/// A scratch folder for one test, removed when the test ends.
struct Scratch(PathBuf);

impl Scratch {
    fn new(test: &str) -> Self {
        let d = std::env::temp_dir().join(format!("mmb-test-{}-{test}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Scratch(d)
    }
    fn join(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn profile(name: &str) -> String {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../profiles/drums")
        .join(name)
        .display()
        .to_string()
}

/// One bar of a GM-style kit: kick, snare, hats with the pedal moving, and a
/// pad the GM profile doesn't know (note 27).
fn write_take(path: &Path) {
    let ch = u4::new(9);
    let note = |k: u8, v: u8| TrackEventKind::Midi {
        channel: ch,
        message: MidiMessage::NoteOn {
            key: u7::new(k),
            vel: u7::new(v),
        },
    };
    let pedal = |v: u8| TrackEventKind::Midi {
        channel: ch,
        message: MidiMessage::Controller {
            controller: u7::new(4),
            value: u7::new(v),
        },
    };
    let mut ev = vec![(
        0,
        TrackEventKind::Meta(MetaMessage::TrackName(b"E-kit take")),
    )];
    ev.push((0, pedal(127)));
    for beat in 0..4u64 {
        let t = beat * 480;
        if beat == 2 {
            ev.push((t, pedal(0)));
        }
        ev.push((t, note(46, 90)));
        ev.push((t, note(if beat % 2 == 0 { 36 } else { 38 }, 100)));
        ev.push((t + 120, note(46, 0)));
        ev.push((t + 120, note(if beat % 2 == 0 { 36 } else { 38 }, 0)));
    }
    ev.push((1800, note(27, 80)));
    ev.push((1900, note(27, 0)));
    ev.push((1920, TrackEventKind::Meta(MetaMessage::EndOfTrack)));
    let mut file = Smf::new(Header::new(
        Format::SingleTrack,
        Timing::Metrical(u15::new(480)),
    ));
    file.tracks.push(to_delta(ev));
    smf::save(&file, path).unwrap();
}

#[test]
fn inspect_and_remap_a_take() {
    let d = Scratch::new("remap");
    let take = d.join("take.mid");
    write_take(&take);

    let (ok, text) = mmb(&["inspect", take.to_str().unwrap()]);
    assert!(ok, "{text}");
    assert!(text.contains("\"E-kit take\""), "{text}");
    assert!(text.contains("channel 10: 9 notes"), "{text}");
    assert!(text.contains("CC4×2"), "{text}");

    let out = d.join("clean.mid");
    let (ok, text) = mmb(&[
        "drums",
        "remap",
        take.to_str().unwrap(),
        "--profile",
        &profile("gm.yaml"),
        "--out",
        out.to_str().unwrap(),
    ]);
    assert!(ok, "{text}");
    assert!(
        text.contains("hi-hat: 2 closed, 0 half-open, 2 open"),
        "{text}"
    );
    assert!(text.contains("27 ×1"), "{text}");
    assert!(
        text.contains("2 pedal controller messages removed"),
        "{text}"
    );

    // The result keeps the track name and has open hats on beats 3 and 4.
    let bytes = smf::read(&out).unwrap();
    let file = smf::parse(&bytes, "clean").unwrap();
    let ev = to_absolute(&file.tracks[0]);
    assert!(ev.iter().any(|(_, k)| matches!(k,
        TrackEventKind::Meta(MetaMessage::TrackName(n)) if *n == b"E-kit take")));
    let hats: Vec<(u64, u8)> = ev
        .iter()
        .filter_map(|(t, k)| match k {
            TrackEventKind::Midi {
                message: MidiMessage::NoteOn { key, vel },
                ..
            } if vel.as_int() > 0 && [42, 46].contains(&key.as_int()) => Some((*t, key.as_int())),
            _ => None,
        })
        .collect();
    assert_eq!(hats, vec![(0, 42), (480, 42), (960, 46), (1440, 46)]);

    // Never overwrites its input.
    let (ok, text) = mmb(&[
        "drums",
        "remap",
        take.to_str().unwrap(),
        "--profile",
        &profile("gm.yaml"),
        "--out",
        take.to_str().unwrap(),
    ]);
    assert!(!ok);
    assert!(text.contains("refusing to overwrite"), "{text}");
}

#[test]
fn profiles_check_and_errors_are_readable() {
    let (ok, text) = mmb(&["drums", "check", &profile("template.json")]);
    assert!(ok, "{text}");
    assert!(text.contains("is valid"), "{text}");

    let d = Scratch::new("check");
    let bad = d.join("bad.yaml");
    std::fs::write(&bad, "name: x\noutput_channel: 0\n").unwrap();
    let (ok, text) = mmb(&["drums", "check", bad.to_str().unwrap()]);
    assert!(!ok);
    assert!(text.contains("output_channel must be 1-16"), "{text}");

    let (ok, text) = mmb(&["inspect", bad.to_str().unwrap()]);
    assert!(!ok);
    assert!(text.contains("not a valid MIDI file"), "{text}");

    let (ok, text) = mmb(&["inspect", d.join("missing.mid").to_str().unwrap()]);
    assert!(!ok);
    assert_eq!(
        text.matches("No such file").count() + text.matches("cannot find").count(),
        1,
        "{text}"
    );
}

#[test]
fn instrument_positions() {
    let (ok, text) = mmb(&["instruments", "--instrument", "banjo5", "--note", "A4"]);
    assert!(ok, "{text}");
    assert!(text.contains("string 5 fret 7"), "{text}");
    let (ok, text) = mmb(&[
        "instruments",
        "--instrument",
        "guitar6",
        "--tuning",
        "E4 B3 G3 D3 A2 D2",
        "--note",
        "D2",
    ]);
    assert!(ok, "{text}");
    assert!(text.contains("D2: string 6 fret 0"), "{text}");
}
