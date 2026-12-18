## Project Brief: Multi-Instrument MIDI/Audio-to-Tab & Score Pipeline

### 1. Executive Summary & Strategy

We are building a **companion capture-and-translation pipeline** on top of **MuseScore Studio** (rather than starting from scratch or immediately maintaining a full C++ fork). MuseScore Studio already covers multi-track song playback (`.mscz`), notation/tab engraving, MIDI/MusicXML/Guitar Pro exchange, VST3 virtual instruments (including on Linux since 4.6.0), and a beta audio-to-score converter (added in 4.7.6, with limits/caveats). Our project focuses on the **missing ingestion, hardware-aware translation, and batch-handoff layer**—plus a **go/no-go gate** on whether to fork MuseScore later for deeper UI/recording integration.

### 2. Scope & Deliverables

* **Target instruments & staves:** 6-string guitar, 7-string guitar, 4-string bass, 5-string bass, 5-string banjo, and electric drum kit.
* **Capture & import paths:** Live MIDI recording (6-string MIDI guitar + e-kit), MIDI/MusicXML/project transfer across devices, DAW handoff (e.g., REAPER), and audio-to-score/MIDI drafting for rough takes.
* **Playback & output:** Full-song multi-staff playback, individual staff/tab soloing, swappable virtual instruments, and clean MusicXML/MIDI/PDF exports.
* **Core engineering deliverables:**
1. **MIDI Normalization & Drum Remapper:** Profile-based mapping (JSON/YAML) from e-kit pad/cymbal/hi-hat MIDI notes to target drum-staff lines.
2. **String/Fret Translation Layer:** Tuning-, capo-, and hand-position-aware assignment for 6-/7-string guitars, 4-/5-string basses, and 5-string banjo (including per-channel/string metadata preservation where available).
3. **Audio-to-MIDI / Draft Ingestion:** Stem-aware or solo-track transcription wrapper feeding normalized MIDI/MusicXML into song templates.
4. **Project Template & Handoff Automator:** Drops cleaned tracks into a reusable multi-instrument MuseScore template and packages cross-device/DAW exports.



### 3. Recommended Phased Plan

| Phase | Objective | Exit Criteria |
| --- | --- | --- |
| **Phase 0: Spike & Baseline** | Validate MuseScore Studio templates, MIDI/MusicXML round-trips, and VST3 behavior on target OSes | Verified multi-track `.mscz` template + documented import quirks |
| **Phase 1: Ingestion & Maps** | Build e-kit MIDI remapper and DAW/live-MIDI capture workflow | 10-second e-kit & MIDI guitar captures import cleanly with zero manual line-fixing |
| **Phase 2: Tab & Audio Layer** | Add 7-string/bass/banjo fret-cost rules and audio-to-MIDI draft stage | Automated tab drafts pass spot-check on alternate tunings and banjo rolls |
| **Phase 3: Packaging & Fork Review** | Add CLI/UI batching, cross-device sync conventions, and DAW export checks | Decide whether a GPL-3.0 fork is worth rebasing vs. keeping a companion tool |

### 4. Risks & Things We Might Miss (Watchouts)

* **Licensing & packaging (GPL-3.0):** Forking MuseScore Studio means any distributed fork must honor GPL-3.0 obligations; proprietary pieces (such as MuseSounds/MuseHub or hosted services) are outside a source fork.
* **Fork maintenance tax:** MuseScore is a large C++/Qt codebase; rebasing upstream changes can starve feature velocity if we fork too early.
* **MIDI guitar ambiguity:** Standard MIDI often loses physical string/articulation intent (bends, slides, mutes, palm mutes, harmonics), causing awkward auto-frets even after quantization.
* **5-string banjo edge cases:** High short 5th string, drone notes, and roll patterns frequently break generic guitar fret solvers.
* **E-kit articulation drift:** Open/closed/chick hi-hat states, rimshots, and extra pads rarely match General MIDI 1-to-1.
* **Audio-to-score limits:** Built-in beta conversion and open-source transcribers struggle on dense mixes, distorted guitars, and fast polyphony—treat them as drafts, not ground truth.
* **Import regressions & version lock:** Notation importers can drop tuplets, dynamics, or DAW-style quantization controls, and newer score saves may not stay backward-compatible across older builds.
* **Cross-device & DAW drift:** Tempo maps, count-ins, swing, and VST3 plugin availability can shift between machines if we don't standardize export presets.

### 5. Decisions Needed From PM / Stakeholders

1. **Distribution model:** Internal/personal tool first, open-source GPL-3.0 companion, or commercial offering (which affects fork vs. sidecar architecture)?
2. **Primary target OS & DAW:** Lock the reference environment for QA (e.g., Linux/Windows/macOS + target DAW) and VST3 parity.
3. **Accuracy bar for "auto-translated":** Define acceptable manual cleanup budgets per instrument—especially banjo and 7-string parts.

> Answers to these are recorded in [decisions.md](decisions.md).
