// SPDX-License-Identifier: GPL-3.0-or-later
//! Round trip through MuseScore Studio: remap an e-kit take with `mmb`, have
//! MuseScore import it and export MusicXML, and check every hit landed on the
//! right drum. Catches MuseScore updates that change how drum MIDI imports.
//!
//! Skipped (with a note) when MuseScore isn't installed, unless
//! MMB_REQUIRE_MUSESCORE is set, which makes a missing MuseScore a failure.
//! See docs/musescore-import.md for what this covers and what it doesn't.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

use mmb_core::midly::num::{u4, u7, u15};
use mmb_core::midly::{Format, Header, MidiMessage, Smf, Timing, TrackEventKind};
use mmb_core::musescore::MuseScore;
use mmb_core::smf::{self, to_delta};

fn musescore() -> Option<MuseScore> {
    let ms = MuseScore::find();
    if ms.is_none() {
        if std::env::var_os("MMB_REQUIRE_MUSESCORE").is_some() {
            panic!("MMB_REQUIRE_MUSESCORE is set but MuseScore Studio wasn't found");
        }
        eprintln!("MuseScore Studio not found: skipping the round trip");
    }
    ms
}

struct Scratch(PathBuf);
impl Scratch {
    fn new(test: &str) -> Self {
        let d = std::env::temp_dir().join(format!("mmb-ms-test-{}-{test}", std::process::id()));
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

const BAR: u64 = 1920;
const EIGHTH: u64 = 240;

/// Four bars on channel 10: closed, half-open and open hats over kick and
/// snare (the pedal on CC 4 decides which), pedal chicks, then two bars
/// with one hit on every drum the GM profile maps.
fn write_take(path: &Path) -> Vec<u8> {
    let ch = u4::new(9);
    let mut ev = Vec::new();
    let mut hits = Vec::new();
    let mut hit = |ev: &mut Vec<_>, t: u64, k: u8| {
        hits.push(k);
        ev.push((
            t,
            TrackEventKind::Midi {
                channel: ch,
                message: MidiMessage::NoteOn {
                    key: u7::new(k),
                    vel: u7::new(100),
                },
            },
        ));
        ev.push((
            t + 120,
            TrackEventKind::Midi {
                channel: ch,
                message: MidiMessage::NoteOff {
                    key: u7::new(k),
                    vel: u7::new(0),
                },
            },
        ));
    };
    let pedal = |v: u8| TrackEventKind::Midi {
        channel: ch,
        message: MidiMessage::Controller {
            controller: u7::new(4),
            value: u7::new(v),
        },
    };
    for (bar, value) in [(0, 127), (1, 60), (2, 0)] {
        ev.push((bar * BAR, pedal(value)));
        for i in 0..8 {
            hit(&mut ev, bar * BAR + i * EIGHTH, 46);
        }
        hit(&mut ev, bar * BAR, 36);
        hit(&mut ev, bar * BAR + BAR / 2, 38);
    }
    ev.push((3 * BAR, pedal(127)));
    for beat in 0..4 {
        hit(&mut ev, 3 * BAR + beat * 480, 44);
    }
    let kit = [
        49, 51, 53, 55, 52, 57, 59, 37, 38, 50, 48, 47, 45, 43, 41, 36,
    ];
    for (i, k) in kit.into_iter().enumerate() {
        hit(&mut ev, 4 * BAR + i as u64 * EIGHTH, k);
    }
    let mut file = Smf::new(Header::new(
        Format::SingleTrack,
        Timing::Metrical(u15::new(480)),
    ));
    file.tracks.push(to_delta(ev));
    smf::save(&file, path).unwrap();
    hits
}

/// Pulls one element's text out of a chunk of XML.
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let start = xml.find(&format!("<{name}"))?;
    let rest = &xml[start..];
    let open_end = rest.find('>')? + 1;
    let close = rest.find(&format!("</{name}>"))?;
    Some(rest[open_end..close].trim())
}

fn attr<'a>(xml: &'a str, element: &str, name: &str) -> Option<&'a str> {
    let start = xml.find(&format!("<{element} "))?;
    let rest = &xml[start..];
    let rest = &rest[..rest.find('>')?];
    let a = rest.find(&format!("{name}=\""))? + name.len() + 2;
    Some(&rest[a..a + rest[a..].find('"')?])
}

/// Hits per GM note in MuseScore's MusicXML: each sounding note names a
/// score instrument, whose <midi-unpitched> is its GM note + 1. Rests and
/// the second half of tied notes don't count.
fn drum_hits(xml: &str) -> BTreeMap<u8, usize> {
    let mut gm = HashMap::new();
    for chunk in xml.split("<midi-instrument ").skip(1) {
        let id = &chunk[chunk.find('"').unwrap() + 1..];
        let id = &id[..id.find('"').unwrap()];
        if let Some(n) = tag(chunk, "midi-unpitched") {
            gm.insert(id.to_string(), n.parse::<u8>().unwrap() - 1);
        }
    }
    let mut hits = BTreeMap::new();
    for chunk in xml.split("<note").skip(1) {
        // Only <note> and <note attr=...>, not <notehead>, <notations>...
        if !chunk.starts_with('>') && !chunk.starts_with(' ') {
            continue;
        }
        let body = &chunk[..chunk.find("</note>").unwrap_or(chunk.len())];
        if body.contains("<rest") || body.contains("<tie type=\"stop\"") {
            continue;
        }
        let id = attr(body, "instrument", "id").expect("a drum note without an instrument");
        *hits.entry(gm[id]).or_default() += 1;
    }
    hits
}

#[test]
fn drums_import_on_the_right_lines() {
    let Some(ms) = musescore() else { return };
    let d = Scratch::new("drums");
    let take = d.join("take.mid");
    let clean = d.join("clean.mid");
    let xml = d.join("clean.musicxml");
    let played = write_take(&take);

    let profile = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../profiles/drums/gm.yaml");
    let out = Command::new(env!("CARGO_BIN_EXE_mmb"))
        .args(["drums", "remap"])
        .arg(&take)
        .arg("-p")
        .arg(&profile)
        .arg("-o")
        .arg(&clean)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    ms.export(&clean, &xml).unwrap();
    let got = drum_hits(&std::fs::read_to_string(&xml).unwrap());

    // What the GM profile should have turned the take into: hats follow the
    // pedal (half-open is written as open), everything else passes through.
    let mut want: BTreeMap<u8, usize> = BTreeMap::new();
    for (i, k) in played.iter().enumerate() {
        let k = match *k {
            46 if i < 10 => 42, // first bar: pedal down, closed
            k => k,
        };
        *want.entry(k).or_default() += 1;
    }
    assert_eq!(got, want, "MuseScore placed the drums differently");
}

/// A file MuseScore can't read makes its command line wait on an error
/// dialog: export must give up with an error instead of hanging.
#[test]
fn broken_file_fails_instead_of_hanging() {
    let Some(ms) = musescore() else { return };
    let d = Scratch::new("broken");
    let bad = d.join("bad.mid");
    // A header chunk, then a track chunk that claims more bytes than it has.
    let mut bytes = b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x10".to_vec();
    bytes.extend_from_slice(&[0, 0x99, 36, 100]);
    std::fs::write(&bad, bytes).unwrap();
    let start = std::time::Instant::now();
    let err = ms
        .export_within(
            &bad,
            &d.join("bad.musicxml"),
            std::time::Duration::from_secs(20),
        )
        .unwrap_err();
    assert!(start.elapsed().as_secs() < 30, "{err}");
}

#[test]
fn reading_musicxml() {
    let xml = r#"<score-part id="P1"><midi-instrument id="P1-I43">
        <midi-channel>10</midi-channel><midi-unpitched>43</midi-unpitched></midi-instrument>
        <midi-instrument id="P1-I37"><midi-unpitched>37</midi-unpitched></midi-instrument>
        <note default-x="1"><unpitched/><instrument id="P1-I43"/><notehead>x</notehead></note>
        <note><unpitched/><instrument id="P1-I37"/><tie type="start"/></note>
        <note><unpitched/><instrument id="P1-I37"/><tie type="stop"/></note>
        <note><rest/></note>"#;
    assert_eq!(drum_hits(xml), BTreeMap::from([(42, 1), (36, 1)]));
}
