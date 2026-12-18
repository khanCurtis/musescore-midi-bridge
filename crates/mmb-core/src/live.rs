// SPDX-License-Identifier: GPL-3.0-or-later
//! Recording from a live MIDI input (feature `live`).
//!
//! Uses `midir`, which talks to ALSA on Linux, CoreMIDI on macOS and WinMM
//! on Windows. Each recording runs on its own thread that owns the port
//! connection (whether a connection may move between threads differs by
//! backend), so a [`Recording`] can be held by a GUI or a CLI alike.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::capture::Stamped;

/// A problem with MIDI ports.
#[derive(Debug, thiserror::Error)]
pub enum LiveError {
    #[error("couldn't open the MIDI system: {0}")]
    System(String),
    #[error("no MIDI inputs found")]
    NoPorts,
    #[error("several MIDI inputs: pick one")]
    Ambiguous,
    #[error("there's no input {0}")]
    NoSuchPort(String),
    #[error("{0:?} matches several inputs: use its number")]
    SeveralMatch(String),
    #[error("couldn't connect to {port}: {message}")]
    Connect { port: String, message: String },
}

fn open() -> Result<midir::MidiInput, LiveError> {
    let mut input = midir::MidiInput::new("musescore-midi-bridge")
        .map_err(|e| LiveError::System(e.to_string()))?;
    // Clock, active sensing and SysEx aren't needed for a take.
    input.ignore(midir::Ignore::All);
    Ok(input)
}

/// Names of the MIDI inputs, in port order.
pub fn input_ports() -> Result<Vec<String>, LiveError> {
    let input = open()?;
    Ok(input
        .ports()
        .iter()
        .map(|p| input.port_name(p).unwrap_or_else(|_| "(unnamed)".into()))
        .collect())
}

/// Picks a port by number or by part of its name. With no query, the only
/// port is picked when there's exactly one.
pub fn find_port(names: &[String], query: Option<&str>) -> Result<usize, LiveError> {
    match query {
        None if names.len() == 1 => Ok(0),
        None if names.is_empty() => Err(LiveError::NoPorts),
        None => Err(LiveError::Ambiguous),
        Some(q) => {
            if let Ok(i) = q.parse::<usize>() {
                return if i < names.len() {
                    Ok(i)
                } else {
                    Err(LiveError::NoSuchPort(q.into()))
                };
            }
            let q_low = q.to_lowercase();
            let hits: Vec<usize> = names
                .iter()
                .enumerate()
                .filter(|(_, n)| n.to_lowercase().contains(&q_low))
                .map(|(i, _)| i)
                .collect();
            match hits.as_slice() {
                [i] => Ok(*i),
                [] => Err(LiveError::NoSuchPort(q.into())),
                _ => Err(LiveError::SeveralMatch(q.into())),
            }
        }
    }
}

/// How a recording is going.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub messages: usize,
    /// Note-ons per channel (index 0 = channel 1).
    pub notes_per_channel: [usize; 16],
}

/// A recording in progress. Call [`Recording::stop`] to end it.
pub struct Recording {
    pub port_name: String,
    started: Instant,
    stop: Arc<AtomicBool>,
    progress: Arc<Mutex<Progress>>,
    thread: JoinHandle<Vec<Stamped>>,
}

impl Recording {
    /// Starts recording input `port` (an index into [`input_ports`]).
    /// Returns once the port is connected, or with the reason it couldn't be.
    pub fn start(port: usize) -> Result<Recording, LiveError> {
        let stop = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(Mutex::new(Progress::default()));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<String, LiveError>>();
        let thread = {
            let stop = stop.clone();
            let progress = progress.clone();
            std::thread::Builder::new()
                .name("mmb-recording".into())
                .spawn(move || record(port, stop, progress, ready_tx))
                .map_err(|e| LiveError::System(e.to_string()))?
        };
        match ready_rx.recv() {
            Ok(Ok(port_name)) => Ok(Recording {
                port_name,
                started: Instant::now(),
                stop,
                progress,
                thread,
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => Err(LiveError::System("the recording thread stopped".into())),
        }
    }

    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }

    pub fn progress(&self) -> Progress {
        self.progress.lock().map(|p| p.clone()).unwrap_or_default()
    }

    /// Ends the recording and returns everything received.
    pub fn stop(self) -> Vec<Stamped> {
        self.stop.store(true, Ordering::SeqCst);
        self.thread.join().unwrap_or_default()
    }
}

fn record(
    port: usize,
    stop: Arc<AtomicBool>,
    progress: Arc<Mutex<Progress>>,
    ready: mpsc::Sender<Result<String, LiveError>>,
) -> Vec<Stamped> {
    let setup = || -> Result<(midir::MidiInputConnection<()>, String, mpsc::Receiver<Stamped>), LiveError> {
        let input = open()?;
        let ports = input.ports();
        let p = ports
            .get(port)
            .ok_or_else(|| LiveError::NoSuchPort(port.to_string()))?;
        let name = input.port_name(p).unwrap_or_else(|_| "(unnamed)".into());
        let (tx, rx) = mpsc::channel();
        let conn = input
            .connect(
                p,
                "mmb-capture",
                move |micros, bytes, _| {
                    let _ = tx.send(Stamped {
                        micros,
                        bytes: bytes.to_vec(),
                    });
                },
                (),
            )
            .map_err(|e| LiveError::Connect {
                port: name.clone(),
                message: e.to_string(),
            })?;
        Ok((conn, name, rx))
    };
    let (conn, name, rx) = match setup() {
        Ok(x) => x,
        Err(e) => {
            let _ = ready.send(Err(e));
            return Vec::new();
        }
    };
    let _ = ready.send(Ok(name));

    let mut messages = Vec::new();
    let note = |m: &Stamped, messages: &mut Vec<Stamped>| {
        if let Ok(mut p) = progress.lock() {
            p.messages += 1;
            if let [status, _, vel, ..] = m.bytes[..]
                && status & 0xF0 == 0x90
                && vel > 0
            {
                p.notes_per_channel[usize::from(status & 0x0F)] += 1;
            }
        }
        messages.push(m.clone());
    };
    while !stop.load(Ordering::SeqCst) {
        if let Ok(m) = rx.recv_timeout(Duration::from_millis(20)) {
            note(&m, &mut messages);
        }
    }
    conn.close();
    for m in rx.try_iter() {
        note(&m, &mut messages);
    }
    messages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picking_ports() {
        let names: Vec<String> = ["Midi Through Port-0", "Jamstik Studio MIDI", "TD-17 MIDI"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(find_port(&names, Some("1")).unwrap(), 1);
        assert_eq!(find_port(&names, Some("td-17")).unwrap(), 2);
        assert!(matches!(
            find_port(&names, Some("9")),
            Err(LiveError::NoSuchPort(_))
        ));
        assert!(matches!(
            find_port(&names, Some("midi")),
            Err(LiveError::SeveralMatch(_))
        ));
        assert!(matches!(find_port(&names, None), Err(LiveError::Ambiguous)));
        assert_eq!(find_port(&names[..1], None).unwrap(), 0);
        assert!(matches!(find_port(&[], None), Err(LiveError::NoPorts)));
    }
}
