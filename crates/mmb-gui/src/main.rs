// SPDX-License-Identifier: GPL-3.0-or-later
//! Desktop app for musescore-midi-bridge.
//!
//! The window (ui/) calls the commands below. Each one wraps the same
//! mmb-core code the `mmb` command line uses, and returns plain data the
//! page can show.

// No console window behind the app on Windows release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use mmb_core::capture::{CaptureSettings, Stamped, to_smf};
use mmb_core::drums::{DrumProfile, HatState, Unmapped, gm_drum_name, remap as remap_drums};
use mmb_core::instruments::{Instrument, parse_note};
use mmb_core::live::{self, Recording};
use mmb_core::musescore::MuseScore;
use mmb_core::smf::{self, note_name, summarize};
use serde::{Deserialize, Serialize};
use tauri::State;

type Res<T> = Result<T, String>;

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

// ---- Built-in drum profiles ----

/// Profiles shipped inside the app, so they work wherever it's installed.
const BUILTIN_PROFILES: &[(&str, &str, bool)] = &[
    ("gm", include_str!("../../../profiles/drums/gm.yaml"), false),
    (
        "template",
        include_str!("../../../profiles/drums/template.json"),
        true,
    ),
];

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "lowercase")]
enum ProfileSource {
    Builtin(String),
    File(String),
}

fn load_profile(src: &ProfileSource) -> Res<DrumProfile> {
    match src {
        ProfileSource::Builtin(id) => {
            let (_, text, json) = BUILTIN_PROFILES
                .iter()
                .find(|(i, ..)| i == id)
                .ok_or_else(|| format!("no built-in profile {id:?}"))?;
            DrumProfile::from_str(text, *json)
        }
        ProfileSource::File(path) => DrumProfile::load(Path::new(path)).map_err(err),
    }
}

#[derive(Serialize)]
struct ProfileInfo {
    id: String,
    name: String,
    description: Option<String>,
}

#[tauri::command]
fn builtin_profiles() -> Vec<ProfileInfo> {
    BUILTIN_PROFILES
        .iter()
        .filter_map(|(id, text, json)| {
            let p = DrumProfile::from_str(text, *json).ok()?;
            Some(ProfileInfo {
                id: id.to_string(),
                name: p.name,
                description: p.description,
            })
        })
        .collect()
}

#[derive(Serialize)]
struct MapRow {
    from: u8,
    to: u8,
    to_name: String,
}

#[derive(Serialize)]
struct ProfileView {
    name: String,
    description: Option<String>,
    input_channel: Option<u8>,
    output_channel: u8,
    map: Vec<MapRow>,
    hihat: Option<String>,
    unmapped: String,
}

/// What a profile does, in words, for showing before a remap.
#[tauri::command]
fn describe_profile(source: ProfileSource) -> Res<ProfileView> {
    let p = load_profile(&source)?;
    Ok(ProfileView {
        map: p
            .map
            .iter()
            .map(|(f, t)| MapRow {
                from: *f,
                to: *t,
                to_name: gm_drum_name(*t).unwrap_or("not a GM drum").into(),
            })
            .collect(),
        hihat: p.hihat.as_ref().map(|h| {
            format!(
                "Hi-hat notes {} follow the pedal (CC {}): closed at {}+, open at {} or below{}",
                h.notes
                    .iter()
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join(", "),
                h.pedal_cc,
                h.closed_at,
                h.open_at,
                if h.inverted { " (pedal inverted)" } else { "" }
            )
        }),
        unmapped: match p.unmapped {
            Unmapped::Keep => "kept as they are".into(),
            Unmapped::Drop => "left out".into(),
        },
        name: p.name,
        description: p.description,
        input_channel: p.input_channel,
        output_channel: p.output_channel,
    })
}

// ---- Drums ----

#[derive(Serialize)]
struct CountRow {
    note: u8,
    name: String,
    count: usize,
}

#[derive(Serialize)]
struct RemapResult {
    output: String,
    profile: String,
    hits: usize,
    mapped: Vec<(u8, u8, String, usize)>,
    hihat_closed: usize,
    hihat_half: usize,
    hihat_open: usize,
    pedal_cc_dropped: usize,
    unmapped: Vec<CountRow>,
    unmapped_dropped: bool,
}

/// Where a cleaned-up file goes by default: beside the input.
#[tauri::command]
fn default_output(input: String) -> String {
    Path::new(&input)
        .with_extension("drums.mid")
        .display()
        .to_string()
}

#[tauri::command]
fn remap(input: String, profile: ProfileSource, output: String) -> Res<RemapResult> {
    let p = load_profile(&profile)?;
    let (input, output) = (PathBuf::from(input), PathBuf::from(output));
    if same_file(&input, &output) {
        return Err("Pick a different name to save to: this would replace the original.".into());
    }
    let bytes = smf::read(&input).map_err(err)?;
    let file = smf::parse(&bytes, &input.display().to_string()).map_err(err)?;
    let (result, report) = remap_drums(&file, &p);
    smf::save(&result, &output).map_err(err)?;
    let get = |s| report.hihat.get(&s).copied().unwrap_or(0);
    Ok(RemapResult {
        output: output.display().to_string(),
        profile: p.name.clone(),
        hits: report.hits(),
        mapped: report
            .mapped
            .iter()
            .map(|((f, t), n)| (*f, *t, gm_drum_name(*t).unwrap_or("").to_string(), *n))
            .collect(),
        hihat_closed: get(HatState::Closed),
        hihat_half: get(HatState::HalfOpen),
        hihat_open: get(HatState::Open),
        pedal_cc_dropped: report.pedal_cc_dropped,
        unmapped: report
            .unmapped
            .iter()
            .map(|(n, c)| CountRow {
                note: *n,
                name: gm_drum_name(*n).map_or_else(|| note_name(*n), str::to_string),
                count: *c,
            })
            .collect(),
        unmapped_dropped: report.unmapped_policy == Unmapped::Drop,
    })
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (a.canonicalize(), b.canonicalize()) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}

// ---- Look inside a file ----

#[derive(Serialize)]
struct ChannelView {
    channel: u8,
    notes: usize,
    lowest: String,
    highest: String,
    controllers: Vec<(u8, usize)>,
    hits: Vec<CountRow>,
}

#[derive(Serialize)]
struct TrackView {
    name: Option<String>,
    events: usize,
    length_ticks: u64,
    channels: Vec<ChannelView>,
}

#[derive(Serialize)]
struct FileView {
    path: String,
    format: String,
    ticks_per_beat: Option<u16>,
    bpm: Option<f64>,
    tracks: Vec<TrackView>,
}

fn label(n: u8, drums: bool) -> String {
    match (drums, gm_drum_name(n)) {
        (true, Some(name)) => format!("{n} · {name}"),
        _ => format!("{n} · {}", note_name(n)),
    }
}

#[tauri::command]
fn inspect(path: String) -> Res<FileView> {
    let bytes = smf::read(Path::new(&path)).map_err(err)?;
    let file = smf::parse(&bytes, &path).map_err(err)?;
    let s = summarize(&file);
    Ok(FileView {
        path,
        format: s.format,
        ticks_per_beat: s.ticks_per_beat,
        bpm: s.bpm,
        tracks: s
            .tracks
            .into_iter()
            .map(|t| TrackView {
                name: t.name,
                events: t.events,
                length_ticks: t.length_ticks,
                channels: t
                    .channels
                    .into_iter()
                    .map(|(ch, c)| {
                        let drums = ch == 10;
                        ChannelView {
                            channel: ch,
                            notes: c.notes,
                            lowest: if c.notes > 0 {
                                label(c.lowest, drums)
                            } else {
                                String::new()
                            },
                            highest: if c.notes > 0 {
                                label(c.highest, drums)
                            } else {
                                String::new()
                            },
                            controllers: c.controllers.into_iter().collect(),
                            hits: c
                                .histogram
                                .into_iter()
                                .map(|(n, count)| CountRow {
                                    note: n,
                                    name: label(n, drums),
                                    count,
                                })
                                .collect(),
                        }
                    })
                    .collect(),
            })
            .collect(),
    })
}

// ---- Recording ----

#[derive(Default)]
struct Recorder {
    current: Mutex<Option<Recording>>,
    /// The last take, until it's saved or thrown away.
    take: Mutex<Option<Vec<Stamped>>>,
}

#[tauri::command]
fn list_inputs() -> Res<Vec<String>> {
    live::input_ports().map_err(err)
}

#[tauri::command]
fn start_recording(port: usize, rec: State<Recorder>) -> Res<String> {
    let mut current = rec.current.lock().map_err(err)?;
    if current.is_some() {
        return Err("Already recording.".into());
    }
    let r = Recording::start(port).map_err(err)?;
    let name = r.port_name.clone();
    *current = Some(r);
    Ok(name)
}

#[derive(Serialize)]
struct Status {
    seconds: f64,
    messages: usize,
    notes: usize,
    channels: Vec<u8>,
}

fn channels_with_notes(per: &[usize; 16]) -> Vec<u8> {
    (0..16u8)
        .filter(|c| per[usize::from(*c)] > 0)
        .map(|c| c + 1)
        .collect()
}

#[tauri::command]
fn recording_status(rec: State<Recorder>) -> Res<Option<Status>> {
    let current = rec.current.lock().map_err(err)?;
    Ok(current.as_ref().map(|r| {
        let p = r.progress();
        Status {
            seconds: r.elapsed().as_secs_f64(),
            messages: p.messages,
            notes: p.notes_per_channel.iter().sum(),
            channels: channels_with_notes(&p.notes_per_channel),
        }
    }))
}

#[derive(Serialize)]
struct TakeInfo {
    messages: usize,
    channels: Vec<u8>,
}

#[tauri::command]
fn stop_recording(rec: State<Recorder>) -> Res<TakeInfo> {
    let r = rec
        .current
        .lock()
        .map_err(err)?
        .take()
        .ok_or("Not recording.")?;
    let messages = r.stop();
    let (_, stats) = to_smf(&messages, CaptureSettings::default(), "");
    let info = TakeInfo {
        messages: stats.kept,
        channels: stats.note_channels(),
    };
    *rec.take.lock().map_err(err)? = Some(messages);
    Ok(info)
}

#[tauri::command]
fn save_take(path: String, bpm: f64, rec: State<Recorder>) -> Res<String> {
    if !(20.0..=400.0).contains(&bpm) {
        return Err("Tempo must be between 20 and 400 BPM.".into());
    }
    let take = rec.take.lock().map_err(err)?;
    let messages = take.as_ref().ok_or("There's no take to save.")?;
    let path = PathBuf::from(path);
    let name = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Take".into());
    let (file, _) = to_smf(
        messages,
        CaptureSettings {
            ticks_per_beat: 480,
            bpm,
        },
        &name,
    );
    smf::save(&file, &path).map_err(err)?;
    Ok(path.display().to_string())
}

#[tauri::command]
fn discard_take(rec: State<Recorder>) -> Res<()> {
    *rec.take.lock().map_err(err)? = None;
    Ok(())
}

// ---- MuseScore ----

/// Where MuseScore Studio is, or None when it isn't installed (the page then
/// explains how to get it instead of offering to open files in it).
#[tauri::command]
fn musescore_path() -> Option<String> {
    MuseScore::find().map(|m| m.path.display().to_string())
}

#[tauri::command]
fn open_in_musescore(path: String) -> Res<()> {
    let file = Path::new(&path);
    if !file.is_file() {
        return Err(format!("{path} doesn't exist any more."));
    }
    let ms = MuseScore::find()
        .ok_or("MuseScore Studio wasn't found. Install it from musescore.org, then try again.")?;
    ms.open(file)
        .map_err(|e| format!("Couldn't start MuseScore Studio: {e}"))
}

// ---- Fretboard ----

#[derive(Serialize)]
struct InstrumentView {
    id: String,
    name: String,
    strings: Vec<String>,
    frets: u8,
    /// Per string, the fret it starts at (5 for the banjo's short string).
    start_frets: Vec<u8>,
}

#[tauri::command]
fn instruments() -> Vec<InstrumentView> {
    Instrument::presets()
        .into_iter()
        .map(|i| InstrumentView {
            id: i.id.into(),
            name: i.name.into(),
            strings: i.strings.iter().map(|s| note_name(s.open)).collect(),
            frets: i.frets,
            start_frets: i.strings.iter().map(|s| s.start_fret).collect(),
        })
        .collect()
}

#[derive(Serialize)]
struct PositionsView {
    note: String,
    strings: Vec<String>,
    positions: Vec<(u8, u8)>,
}

#[tauri::command]
fn positions(
    instrument: String,
    note: String,
    capo: u8,
    tuning: Option<String>,
) -> Res<PositionsView> {
    let mut i = Instrument::preset(&instrument).ok_or("Unknown instrument.")?;
    if let Some(t) = tuning.filter(|t| !t.trim().is_empty()) {
        let notes: Vec<&str> = t.split_whitespace().collect();
        i = i.with_tuning(&notes)?;
    }
    let pitch = parse_note(&note).ok_or_else(|| {
        format!("Can't read the note {note:?}. Try something like E4, C#3 or Bb2.")
    })?;
    Ok(PositionsView {
        note: note_name(pitch),
        strings: i.strings.iter().map(|s| note_name(s.open)).collect(),
        positions: i
            .positions(pitch, capo)
            .into_iter()
            .map(|p| (p.string, p.fret))
            .collect(),
    })
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .manage(Recorder::default())
        .invoke_handler(tauri::generate_handler![
            builtin_profiles,
            describe_profile,
            default_output,
            remap,
            inspect,
            list_inputs,
            start_recording,
            recording_status,
            stop_recording,
            save_take,
            discard_take,
            instruments,
            positions,
            musescore_path,
            open_in_musescore,
        ])
        .run(tauri::generate_context!())
        .expect("couldn't start the app");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_profiles_parse() {
        let list = builtin_profiles();
        assert_eq!(list.len(), BUILTIN_PROFILES.len());
        let v = describe_profile(ProfileSource::Builtin("gm".into())).unwrap();
        assert!(v.hihat.is_some());
        assert!(describe_profile(ProfileSource::Builtin("nope".into())).is_err());
    }

    #[test]
    fn positions_and_errors() {
        let p = positions("banjo5".into(), "A4".into(), 0, None).unwrap();
        assert!(p.positions.contains(&(5, 7)));
        assert!(positions("guitar6".into(), "Q9".into(), 0, None).is_err());
        let d = positions(
            "guitar6".into(),
            "D2".into(),
            0,
            Some("E4 B3 G3 D3 A2 D2".into()),
        )
        .unwrap();
        assert_eq!(d.positions, vec![(6, 0)]);
    }

    #[test]
    fn output_name() {
        assert_eq!(default_output("/x/take.mid".into()), "/x/take.drums.mid");
    }
}
