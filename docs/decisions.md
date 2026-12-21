# Decisions

Answers to the brief's open questions, and choices made while building.
Newest last. Each says what was decided and why, so it can be revisited.

## D1. Open source under GPL-3.0-or-later (2026-12-18)

The project is open source from the start, licensed GPL-3.0. We use
**GPL-3.0-or-later** rather than GPL-3.0-only: MuseScore Studio is GPL-3.0,
and "or later" code can still be moved into a GPL-3.0-only fork if Phase 3
decides to fork. The reverse would not be possible.

Dependencies must be GPL-3.0 compatible (MIT, Apache-2.0, BSD, MPL-2.0 are
fine). Proprietary pieces such as MuseSounds or MuseHub are never bundled.

## D2. Platforms: Linux, macOS and Windows; DAWs: REAPER and Logic (2026-12-18)

Everything must work on all three desktop systems. DAW handoff targets
REAPER (all three) and Logic Pro (macOS), with Jamstik Studio as a possible
extra target. Handoff is through files (MIDI, MusicXML) first, since that's
what every one of these reads; deeper integration (e.g. REAPER scripts)
comes later if it's worth it.

CI builds and tests on all three systems on every push.

## D3. Rust, as a companion tool beside MuseScore (2026-12-18)

The goal was "whatever will be least buggy and can work with all the OSes
and programs", choosing between Rust and C++ (MuseScore's language).

Rust, because:
- Its compiler rules out the memory and threading bugs that cause most
  crashes in C++, which matters most in live MIDI capture.
- One codebase builds for Linux, macOS and Windows with `cargo`. `midir`
  covers ALSA, CoreMIDI and WinMM for live MIDI.
- MuseScore is used through its file formats and command line, so the tool
  doesn't need to share its language.

C++ would only pay off if we fork MuseScore, which the brief defers to
Phase 3. If we fork, the Rust core can still be linked in (C ABI) or run
as a helper process.

## D4. No hardware yet: build and test with MIDI files (2026-12-18)

There's no e-kit or MIDI guitar to test against yet. Phase 1 is built and
tested with generated MIDI files. Kit-specific drum profiles and
guitar-specific settings get added when the hardware (or a recording from
it) is available. Profiles never guess a brand's note map.

## D5. Keep text events intact (2026-12-18)

`midly::Smf::to_static()` blanks every text event (track names, lyrics,
markers) and SysEx. Files are therefore parsed borrowing their bytes, never
converted with `to_static`, so nothing the user recorded is lost.

## D6. Hi-hat pedal thresholds read "higher = more closed" (2026-12-18)

Kits differ in which end of CC 4 means "pedal down". Profiles set
`inverted: true` for kits that send 0 when closed; the `closed_at` and
`open_at` thresholds are always written as if higher means more closed.
GM has no half-open hi-hat, so half-open hits are written as open unless a
profile sets `half_open_note`.

## D7. Desktop app: Tauri, with a plain HTML/CSS/JS window (2026-12-18)

A GUI makes the tool usable by non-technical musicians. Tauri was chosen
over egui and Slint for the friendliest look and proper installers on all
three systems (.deb/.rpm/AppImage, .dmg, .msi). The window is plain HTML,
CSS and JavaScript with no framework or npm build step: fewer moving parts
to break, and anyone can edit it. All logic lives in Rust; the window only
calls commands.

The display name is "MIDI Bridge for MuseScore": it names MuseScore as what
it works with, without presenting itself as a MuseScore product.

Live recording moved into `mmb-core` (feature `live`) so the app and `mmb`
share one recorder. Each recording runs on its own thread that owns the
port connection, which is safe on every MIDI backend.

## D8. Hand files to MuseScore by launching it; test the import with it (2026-12-21)

Phase 0's MIDI import check is in [musescore-import.md](musescore-import.md).
In short, drums import cleanly after a remap; guitars don't yet. A
per-string capture becomes six piano staves, and strums smear. Guitar
handoff will need MusicXML (string and fret per note), not just MIDI.

To hand a file over, the app and `mmb open` start MuseScore Studio with
the file. They don't use a plugin or talk to a running copy. This works
on all three systems without anything installed into MuseScore.
`mmb_core::musescore` finds the executable: `MMB_MUSESCORE`, then
`PATH`, then the usual install folders per OS (including Flatpak and Snap
on Linux).

The import is tested by converting with MuseScore's own command line and
reading the MusicXML back. The test skips when MuseScore isn't installed,
which is the case on CI for now.

## Still open

- **Accuracy bar** (brief §5.3): how much manual cleanup is acceptable per
  instrument, especially banjo and 7-string. Needed before Phase 2 exit.
- **Rest of Phase 0**: the multi-instrument `.mscz` template, VST3
  checks, and MuseScore on macOS and Windows.
- **Guitar handoff**: merging per-string channels into one part, lining up
  strums, and writing MusicXML with strings and frets (see
  [musescore-import.md](musescore-import.md)).
- **Flams** in drum takes: fold them into the main hit, or write MusicXML
  grace notes.
