# How MuseScore Studio imports our MIDI

Phase 0 findings: what happens when MuseScore Studio 4.7.8 (Linux, Arch
package) imports MIDI files the way `mmb` and the app hand them over.
Checked 2026-12-21 with generated takes at 120 BPM, 480 ticks per beat,
converted with `mscore -o out.musicxml in.mid` and `-o out.png`, then
read back note by note.

`crates/mmb-cli/tests/musescore.rs` repeats the drum checks automatically
whenever MuseScore is installed, so a MuseScore update that changes any of
this shows up as a failing test. Set `MMB_REQUIRE_MUSESCORE=1` to make a
missing MuseScore fail the test instead of skipping it.

## Drums: works

After `mmb drums remap` with `profiles/drums/gm.yaml`:

| Take | Result |
| --- | --- |
| Rock beat: eighth-note hats, kick on 1 and 3, snare on 2 and 4 | Correct drum staff, hats up with x noteheads, nothing to fix |
| Hi-hat with the pedal on CC 4: closed, half-open, open, pedal chicks | Closed hats are x, open hats are circled x, chicks are x below the staff. Half-open is written as open (GM has no half-open note) |
| One hit on each of the 16 drums the GM profile maps | Every hit on its own drum line, none lost |
| Hats 7 to 20 ticks off the grid | Snapped to clean sixteenths |
| Sixteenth-note triplets on toms | Detected and written as triplets |

MuseScore picks the drum staff from channel 10 by itself; the track needs
no program change. Each note keeps its GM sound.

## Drums: needs work

- **Flams.** A soft grace hit 30 ticks before the main hit becomes a
  1/128 note plus a 1/64 rest at the end of the previous bar, not a grace
  note. MIDI import has no way to make grace notes. Options: fold a quiet
  hit just before a louder one on the same drum into the main hit, and
  report it; or write MusicXML with `<grace/>`, which MuseScore imports
  as a real flam.
- **Second voice rests.** When kick and hands overlap, MuseScore splits
  them into two voices and fills the gaps with rests. Readable, but busier
  than a drummer would write it. Not ours to fix from MIDI.

## Guitar: needs work

- **One string per channel** (how MIDI guitars send in "mono mode"):
  MuseScore makes **six separate piano staves**, one per channel, in
  treble and bass clef. Before handoff, the strings need merging into one
  guitar track, with the string each note came from kept for the tab.
  That string information can't travel in MIDI to MuseScore; MusicXML
  (`<string>` and `<fret>` in `<technical>`) can.
- **All on one channel, strummed chord:** strings 20 ticks apart (about
  20 ms, a normal strum) become a smear of 1/128 notes, rests and ties.
  Notes that start within a few tens of milliseconds of each other need
  lining up to one chord before handoff.
- **Instrument:** with no program change, MuseScore assumes piano. A
  guitar track should carry program 25-31 (or be handed over as MusicXML)
  so MuseScore picks a guitar staff.

## MuseScore's command line

- `mscore -o file.musicxml file.mid` converts without opening a window.
  On Linux it needs `QT_QPA_PLATFORM=offscreen` when there's no display.
  It takes about 3 seconds per file, mostly start-up.
- **It hangs on a file it can't read.** It tries to show an "Import
  failed" dialog and waits for someone to close it, even with no window.
  `MuseScore::export` therefore gives up after 90 seconds (a test checks
  this). Its logs are in `~/.local/share/MuseScore/MuseScore4/logs/`.
- **Every track must end with End of Track**, as the MIDI standard says.
  A file without it fails with "bad midifile: unexpected EOF". Our own
  captures always had it; `smf::save` now adds it to any track that
  lacks it, so files from other tools that leave it out get fixed when
  `mmb` writes them.
- `-M <file>` takes a MIDI import options file (quantization, voices,
  tuplets...). Not used yet; it's the way to tune the import above if
  needed.

## Not checked yet

- The multi-instrument template (`.mscz`) and dropping takes into it.
- VST3 instruments.
- macOS and Windows MuseScore (the finder looks in their usual install
  folders, but only Linux has been tried).
- A real e-kit or MIDI guitar.
