// SPDX-License-Identifier: GPL-3.0-or-later
//! `mmb`: command-line companion to MuseScore Studio.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use mmb_core::capture::{CaptureSettings, Stamped, to_smf};
use mmb_core::drums::{DrumProfile, HatState, Unmapped, gm_drum_name, remap};
use mmb_core::instruments::{Instrument, parse_note};
use mmb_core::smf::{self, note_name, summarize};

#[derive(Parser)]
#[command(
    name = "mmb",
    version,
    about = "Capture and clean up MIDI for MuseScore Studio"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// List MIDI input ports.
    Ports,
    /// Record a MIDI input port to a .mid file. Every channel is kept.
    Capture {
        /// Port number from `mmb ports`, or part of its name. Defaults to the
        /// only port when there's just one.
        #[arg(short, long)]
        port: Option<String>,
        /// Output file. Defaults to take-<time>.mid.
        #[arg(short, long)]
        out: Option<PathBuf>,
        /// Stop after this many seconds (otherwise press Ctrl+C).
        #[arg(short, long)]
        seconds: Option<f64>,
        /// Tempo written to the file.
        #[arg(long, default_value_t = 120.0)]
        bpm: f64,
        /// Ticks per beat.
        #[arg(long, default_value_t = 480)]
        ppq: u16,
    },
    /// Show what's in a MIDI file: tracks, channels, notes, controllers.
    Inspect {
        file: PathBuf,
        /// List every note number with its hit count.
        #[arg(short, long)]
        notes: bool,
    },
    /// Drum tools.
    #[command(subcommand)]
    Drums(DrumsCommand),
    /// Fretted instruments: tunings and where a note can be played.
    Instruments {
        /// Show positions for this note (e.g. E4, C#3).
        #[arg(long)]
        note: Option<String>,
        /// Only this instrument (guitar6, guitar7, bass4, bass5, banjo5).
        #[arg(long)]
        instrument: Option<String>,
        /// Capo fret.
        #[arg(long, default_value_t = 0)]
        capo: u8,
        /// Retune, top string first, e.g. "E4 B3 G3 D3 A2 D2".
        #[arg(long)]
        tuning: Option<String>,
    },
}

#[derive(Subcommand)]
enum DrumsCommand {
    /// Remap an e-kit capture to MuseScore's drum notes with a profile.
    Remap {
        input: PathBuf,
        /// Profile (.yaml or .json). See profiles/drums/.
        #[arg(short, long)]
        profile: PathBuf,
        /// Output file. Defaults to <input>.remapped.mid.
        #[arg(short, long)]
        out: Option<PathBuf>,
    },
    /// Check a profile for mistakes and print what it does.
    Check { profile: PathBuf },
    /// List the General MIDI drum notes MuseScore's drum staff uses.
    Gm,
}

fn main() {
    if let Err(e) = run(Cli::parse()) {
        eprintln!("error: {e:#}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
    match cli.command {
        Command::Ports => ports(),
        Command::Capture {
            port,
            out,
            seconds,
            bpm,
            ppq,
        } => capture(port, out, seconds, bpm, ppq),
        Command::Inspect { file, notes } => inspect(&file, notes),
        Command::Drums(DrumsCommand::Remap {
            input,
            profile,
            out,
        }) => drums_remap(&input, &profile, out),
        Command::Drums(DrumsCommand::Check { profile }) => drums_check(&profile),
        Command::Drums(DrumsCommand::Gm) => {
            for n in 35..=81 {
                println!("{n:>3}  {}", gm_drum_name(n).unwrap_or("?"));
            }
            Ok(())
        }
        Command::Instruments {
            note,
            instrument,
            capo,
            tuning,
        } => instruments(note, instrument, capo, tuning),
    }
}

// ---- Ports and capture ----

fn midi_in() -> Result<midir::MidiInput> {
    let mut input = midir::MidiInput::new("mmb").context("couldn't open the MIDI system")?;
    // Clock, active sensing and SysEx aren't needed for a take.
    input.ignore(midir::Ignore::All);
    Ok(input)
}

fn ports() -> Result<()> {
    let input = midi_in()?;
    let ports = input.ports();
    if ports.is_empty() {
        println!("No MIDI inputs found. Plug in a device or start a virtual port.");
    }
    for (i, p) in ports.iter().enumerate() {
        println!(
            "{i}: {}",
            input.port_name(p).unwrap_or_else(|_| "(unnamed)".into())
        );
    }
    Ok(())
}

fn capture(
    port: Option<String>,
    out: Option<PathBuf>,
    seconds: Option<f64>,
    bpm: f64,
    ppq: u16,
) -> Result<()> {
    if !(20.0..=400.0).contains(&bpm) {
        bail!("--bpm must be between 20 and 400");
    }
    if ppq == 0 || ppq > 0x7FFF {
        bail!("--ppq must be between 1 and 32767");
    }
    let input = midi_in()?;
    let ports = input.ports();
    let names: Vec<String> = ports
        .iter()
        .map(|p| input.port_name(p).unwrap_or_default())
        .collect();
    let index = match &port {
        None if ports.len() == 1 => 0,
        None if ports.is_empty() => bail!("no MIDI inputs found"),
        None => bail!("several MIDI inputs: pick one with --port (see `mmb ports`)"),
        Some(p) => match p.parse::<usize>() {
            Ok(i) if i < ports.len() => i,
            Ok(i) => bail!("there's no port {i} (see `mmb ports`)"),
            Err(_) => {
                let hits: Vec<usize> = names
                    .iter()
                    .enumerate()
                    .filter(|(_, n)| n.to_lowercase().contains(&p.to_lowercase()))
                    .map(|(i, _)| i)
                    .collect();
                match hits.as_slice() {
                    [i] => *i,
                    [] => bail!("no port name contains {p:?} (see `mmb ports`)"),
                    _ => bail!("{p:?} matches several ports: use its number"),
                }
            }
        },
    };

    let (tx, rx) = mpsc::channel::<Stamped>();
    let conn = input
        .connect(
            &ports[index],
            "mmb-capture",
            move |micros, bytes, _| {
                let _ = tx.send(Stamped {
                    micros,
                    bytes: bytes.to_vec(),
                });
            },
            (),
        )
        .map_err(|e| anyhow::anyhow!("couldn't connect to {}: {e}", names[index]))?;

    let stop = Arc::new(AtomicBool::new(false));
    {
        let stop = stop.clone();
        ctrlc::set_handler(move || stop.store(true, Ordering::SeqCst))
            .context("couldn't set up Ctrl+C")?;
    }
    match seconds {
        Some(s) => eprintln!("Recording from {} for {s} s...", names[index]),
        None => eprintln!("Recording from {}. Press Ctrl+C to stop.", names[index]),
    }
    let started = Instant::now();
    let limit = seconds.map(Duration::from_secs_f64);
    let mut messages = Vec::new();
    while !stop.load(Ordering::SeqCst) && limit.is_none_or(|l| started.elapsed() < l) {
        if let Ok(m) = rx.recv_timeout(Duration::from_millis(50)) {
            messages.push(m);
        }
    }
    conn.close();
    messages.extend(rx.try_iter());

    let out = out.unwrap_or_else(|| {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        PathBuf::from(format!("take-{secs}.mid"))
    });
    let name = out
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Take".into());
    let (file, stats) = to_smf(
        &messages,
        CaptureSettings {
            ticks_per_beat: ppq,
            bpm,
        },
        &name,
    );
    smf::save(&file, &out)?;
    eprintln!(
        "Saved {} ({} messages, {} skipped{}).",
        out.display(),
        stats.kept,
        stats.skipped,
        if stats.invalid > 0 {
            format!(", {} invalid", stats.invalid)
        } else {
            String::new()
        }
    );
    let chans = stats.note_channels();
    if chans.len() > 1 {
        eprintln!(
            "Notes on channels {}: if this is a MIDI guitar in per-string mode, \
             each channel is one string.",
            chans
                .iter()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    Ok(())
}

// ---- Inspect ----

fn inspect(path: &Path, all_notes: bool) -> Result<()> {
    let bytes = smf::read(path)?;
    let file = smf::parse(&bytes, &path.display().to_string())?;
    let s = summarize(&file);
    println!("{}", path.display());
    println!(
        "  format {}, {} track(s), {}{}",
        s.format,
        s.tracks.len(),
        s.ticks_per_beat
            .map_or("SMPTE timing".to_string(), |t| format!(
                "{t} ticks per beat"
            )),
        s.bpm
            .map_or(String::new(), |b| format!(", tempo {b:.1} bpm")),
    );
    for (i, t) in s.tracks.iter().enumerate() {
        println!(
            "  track {}{}: {} events, {} ticks",
            i + 1,
            t.name
                .as_ref()
                .map_or(String::new(), |n| format!(" \"{n}\"")),
            t.events,
            t.length_ticks
        );
        for (ch, c) in &t.channels {
            let drums = *ch == 10;
            print!("    channel {ch:>2}: {} notes", c.notes);
            if c.notes > 0 {
                print!(
                    ", {} to {}",
                    describe(c.lowest, drums),
                    describe(c.highest, drums)
                );
            }
            if !c.controllers.is_empty() {
                let list: Vec<String> = c
                    .controllers
                    .iter()
                    .map(|(cc, n)| format!("CC{cc}×{n}"))
                    .collect();
                print!(", controllers {}", list.join(" "));
            }
            println!();
            if all_notes {
                for (n, hits) in &c.histogram {
                    println!("      {:>3} {:<24} ×{hits}", n, describe(*n, drums));
                }
            }
        }
    }
    Ok(())
}

fn describe(n: u8, drums: bool) -> String {
    match (drums, gm_drum_name(n)) {
        (true, Some(name)) => format!("{n} {name}"),
        _ => format!("{n} {}", note_name(n)),
    }
}

// ---- Drums ----

fn drums_remap(input: &Path, profile: &Path, out: Option<PathBuf>) -> Result<()> {
    let p = DrumProfile::load(profile)?;
    let bytes = smf::read(input)?;
    let file = smf::parse(&bytes, &input.display().to_string())?;
    let (result, report) = remap(&file, &p);
    let out = out.unwrap_or_else(|| input.with_extension("remapped.mid"));
    if out == input {
        bail!("refusing to overwrite the input file; pick another --out");
    }
    smf::save(&result, &out)?;

    println!(
        "{} hits remapped with \"{}\" -> {}",
        report.hits(),
        p.name,
        out.display()
    );
    for ((from, to), n) in &report.mapped {
        println!(
            "  {from:>3} -> {to:>3} {:<20} ×{n}",
            gm_drum_name(*to).unwrap_or("")
        );
    }
    if !report.hihat.is_empty() {
        let get = |s| report.hihat.get(&s).copied().unwrap_or(0);
        println!(
            "  hi-hat: {} closed, {} half-open, {} open",
            get(HatState::Closed),
            get(HatState::HalfOpen),
            get(HatState::Open)
        );
    }
    if report.pedal_cc_dropped > 0 {
        println!(
            "  {} pedal controller messages removed",
            report.pedal_cc_dropped
        );
    }
    if !report.unmapped.is_empty() {
        let verb = match report.unmapped_policy {
            Unmapped::Keep => "kept as they were",
            Unmapped::Drop => "dropped",
        };
        println!("  not in the profile ({verb}):");
        for (n, hits) in &report.unmapped {
            println!(
                "    {n:>3} ×{hits}   add it to `map:` in {}",
                profile.display()
            );
        }
    }
    Ok(())
}

fn drums_check(profile: &Path) -> Result<()> {
    let p = DrumProfile::load(profile)?;
    println!("\"{}\" is valid.", p.name);
    if let Some(d) = &p.description {
        println!("  {d}");
    }
    println!(
        "  reads {}, writes channel {}",
        p.input_channel
            .map_or("every channel".to_string(), |c| format!("channel {c}")),
        p.output_channel
    );
    for (from, to) in &p.map {
        println!(
            "  {from:>3} -> {to:>3} {}",
            gm_drum_name(*to).unwrap_or("(not a GM drum)")
        );
    }
    if let Some(h) = &p.hihat {
        println!(
            "  hi-hat notes {:?}: CC{} >= {} closed ({}), <= {} open ({}), between half-open ({}){}",
            h.notes,
            h.pedal_cc,
            h.closed_at,
            h.closed_note,
            h.open_at,
            h.open_note,
            h.half_open_note.unwrap_or(h.open_note),
            if h.inverted { ", pedal inverted" } else { "" }
        );
        if !h.pedal_notes.is_empty() {
            println!("  pedal notes {:?} -> {}", h.pedal_notes, h.pedal_note);
        }
    }
    println!(
        "  other notes: {}",
        match p.unmapped {
            Unmapped::Keep => "kept",
            Unmapped::Drop => "dropped",
        }
    );
    Ok(())
}

// ---- Instruments ----

fn instruments(
    note: Option<String>,
    only: Option<String>,
    capo: u8,
    tuning: Option<String>,
) -> Result<()> {
    let mut list = Instrument::presets();
    if let Some(id) = &only {
        list.retain(|i| i.id == id);
        if list.is_empty() {
            bail!("no instrument {id:?}: try guitar6, guitar7, bass4, bass5 or banjo5");
        }
    }
    if let Some(t) = &tuning {
        if list.len() != 1 {
            bail!("--tuning needs --instrument");
        }
        let notes: Vec<&str> = t.split_whitespace().collect();
        let i = list
            .remove(0)
            .with_tuning(&notes)
            .map_err(anyhow::Error::msg)?;
        list.push(i);
    }
    let pitch = match &note {
        Some(n) => Some(
            parse_note(n).with_context(|| format!("can't read note {n:?} (try E4, C#3, Bb2)"))?,
        ),
        None => None,
    };
    for i in &list {
        let (lo, hi) = i.range();
        let strings: Vec<String> = i.strings.iter().map(|s| note_name(s.open)).collect();
        println!(
            "{} ({}): {}  [{} to {}, {} frets]",
            i.id,
            i.name,
            strings.join(" "),
            note_name(lo),
            note_name(hi),
            i.frets
        );
        if let Some(p) = pitch {
            let pos = i.positions(p, capo);
            if pos.is_empty() {
                println!(
                    "  {} can't be played{}",
                    note_name(p),
                    if capo > 0 { " with this capo" } else { "" }
                );
            } else {
                let list: Vec<String> = pos.iter().map(|p| p.to_string()).collect();
                println!("  {}: {}", note_name(p), list.join(", "));
            }
        }
    }
    Ok(())
}
