// SPDX-License-Identifier: GPL-3.0-or-later
//! Core of musescore-midi-bridge: a companion pipeline that sits beside
//! MuseScore Studio and turns raw MIDI captures into clean, staff-ready MIDI.
//!
//! - [`drums`]: profile-based remapping of e-kit notes to the General MIDI
//!   drum notes MuseScore's drum staff uses, including hi-hat pedal states.
//! - [`capture`]: turns timestamped live MIDI into a Standard MIDI File,
//!   keeping every channel (MIDI guitars send one string per channel).
//! - [`instruments`]: tunings and fret positions for the target fretted
//!   instruments (groundwork for the string/fret solver).
//! - `live` (feature `live`): recording from a MIDI input port.
//! - [`musescore`]: finding MuseScore Studio, opening files in it and
//!   converting with its command line.
//! - [`smf`]: small helpers over [`midly`] for reading, writing and
//!   inspecting MIDI files.

pub mod capture;
pub mod drums;
pub mod instruments;
#[cfg(feature = "live")]
pub mod live;
pub mod musescore;
pub mod smf;

pub use midly;

/// Errors from the core library.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("couldn't read or write {path}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },
    #[error("{path} is not a valid MIDI file: {message}")]
    Midi { path: String, message: String },
    #[error("profile {path}: {message}")]
    Profile { path: String, message: String },
}

pub type Result<T> = std::result::Result<T, Error>;
