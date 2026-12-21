# musescore-midi-bridge

A companion to [MuseScore Studio](https://musescore.org) that captures MIDI
from e-drums and MIDI guitars (and later, audio) and turns it into clean
parts ready for MuseScore's drum, tab and notation staves.

MuseScore already handles playback, engraving, tab and file exchange. This
project adds what it's missing in between: capture, kit- and
instrument-aware cleanup, and handoff to MuseScore and DAWs (REAPER, Logic).
See the [project brief](docs/brief.md) and the [decisions](docs/decisions.md).

Status: **early, Phase 1**. Built for Linux, macOS and Windows; so far
tested on Linux (CI covers all three once pushed).

## The app

**MIDI Bridge for MuseScore** is the desktop app, for anyone who'd rather
not use a terminal. It has four pages:

- **Record**: pick your input, press the big red button, play, press it
  again, save the take.
- **Clean up drums**: choose a recording (or drop it on the window), choose
  your kit's profile, then open it in MuseScore in one click (or just
  save it). It shows what changed and which pads the profile doesn't
  cover yet.
- **Look inside a file**: tracks, channels and every note played.
- **Fretboard**: every place a note can be played on guitar, bass or banjo,
  with capo and alternate tunings.

Run it from the source:

```sh
cargo install tauri-cli --version "^2" --locked   # once
cd crates/mmb-gui
cargo tauri dev        # run it
cargo tauri build      # make an installer for this OS
```

`cargo tauri build` makes `.deb`, `.rpm` and AppImage on Linux, `.dmg`/`.app`
on macOS, and `.msi`/`.exe` installers on Windows. Each installer has to
be built on its own OS.

On Linux, the app also needs WebKitGTK (`webkit2gtk-4.1` on Arch,
`libwebkit2gtk-4.1-dev` on Debian/Ubuntu).

## The `mmb` command

| Command | What it does |
| --- | --- |
| `mmb ports` | Lists MIDI inputs. |
| `mmb capture` | Records a MIDI input to a `.mid` file. Every channel is kept, so a MIDI guitar in per-string mode keeps its strings. |
| `mmb inspect <file>` | Tracks, channels, note ranges, controllers; `--notes` lists every note hit. |
| `mmb drums remap <file> -p <profile>` | Maps e-kit notes to the General MIDI drums MuseScore's drum staff uses. Turns the hi-hat pedal (CC 4) into closed, half-open and open hits, and lists notes the profile doesn't cover. `--open` opens the result in MuseScore. |
| `mmb drums check <profile>` | Validates a profile and shows what it does. |
| `mmb drums gm` | Lists the GM drum notes. |
| `mmb open <file>` | Opens a file in MuseScore Studio (a MIDI file is imported). |
| `mmb musescore` | Shows which MuseScore Studio is used. Set `MMB_MUSESCORE` to point at one it doesn't find. |
| `mmb instruments --note <note>` | Where a note can be played on 6/7-string guitar, 4/5-string bass and 5-string banjo, with `--capo` and `--tuning`. |

### Quick start

```sh
cargo build --release
./target/release/mmb ports
./target/release/mmb capture --port 1 --seconds 10 --out take.mid
./target/release/mmb inspect take.mid --notes
./target/release/mmb drums remap take.mid -p profiles/drums/gm.yaml -o drums.mid --open
```

`--open` hands `drums.mid` straight to MuseScore Studio. Drums import
cleanly; guitar parts don't yet (see
[how MuseScore imports our MIDI](docs/musescore-import.md)).

On Linux, building needs the ALSA headers (`alsa-lib` on Arch,
`libasound2-dev` on Debian/Ubuntu).

### Drum profiles

A profile maps your kit's notes to GM drum notes. Start from
[`profiles/drums/gm.yaml`](profiles/drums/gm.yaml), which is commented line
by line; JSON works too ([`template.json`](profiles/drums/template.json)).
Remap a short test take and the report lists any kit notes the profile
doesn't cover yet.

## Testing

```sh
cargo test --all                                # every test
cargo clippy --all-targets --all-features -- -D warnings
```

Without hardware, on Linux you can loop a MIDI file into a recording through
the built-in "Midi Through" port:

```sh
mmb capture --port "Midi Through" --seconds 5 --out take.mid &
aplaymidi -p 14:0 some-song.mid
```

(The app's Record page works the same way: pick "Midi Through", press
record, then run the `aplaymidi` line.) GitHub Actions runs the tests on
Linux, macOS and Windows for every push.

With MuseScore Studio installed, `tests/musescore.rs` also imports a
remapped take into MuseScore and checks every drum hit landed on the right
line. It's skipped when MuseScore isn't found (as on CI for now);
`MMB_REQUIRE_MUSESCORE=1` makes that a failure instead.

## Roadmap

| Phase | Goal | State |
| --- | --- | --- |
| 0 | MuseScore templates, MIDI/MusicXML round-trips, VST3 checks | MIDI import checked on Linux: drums good, guitar needs work ([findings](docs/musescore-import.md)); template and VST3 to do |
| 1 | E-kit remapper, live MIDI capture | Remapper and capture done; kit-specific profiles wait for hardware |
| 2 | String/fret solver (7-string, bass, banjo), audio-to-MIDI drafts | Instrument models and positions done |
| 3 | Batching, cross-device and DAW export checks; fork or not | Not started |

## Layout

- `crates/mmb-core`: the library (MIDI files, drums, capture, instruments,
  finding and driving MuseScore).
- `crates/mmb-cli`: the `mmb` command.
- `crates/mmb-gui`: the desktop app (Tauri; the window is plain HTML/CSS/JS
  in `ui/`).
- `profiles/`: drum profiles.
- `docs/`: brief, decisions, and how MuseScore imports our files.

## License

GPL-3.0-or-later. See [LICENSE](LICENSE).
