// SPDX-License-Identifier: GPL-3.0-or-later
//! Finding and driving MuseScore Studio.
//!
//! MuseScore is used as a separate program: files are opened in it, or
//! converted with its command line (`mscore -o out.musicxml in.mid`). The
//! executable is looked up in this order:
//!
//! 1. the `MMB_MUSESCORE` environment variable, if it names a file;
//! 2. the usual command names on `PATH` (`mscore`, `musescore`, ...);
//! 3. where the official installers, Flatpak and Snap put it on each OS.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Environment variable that points at a MuseScore executable, for installs
/// in places this module doesn't know.
pub const ENV_VAR: &str = "MMB_MUSESCORE";

/// How long [`MuseScore::export`] waits. A 10-second take converts in a few
/// seconds, most of which is MuseScore starting up.
pub const EXPORT_TIMEOUT: Duration = Duration::from_secs(90);

/// A MuseScore Studio executable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MuseScore {
    pub path: PathBuf,
}

/// Command names MuseScore is installed under, per OS.
fn command_names() -> &'static [&'static str] {
    if cfg!(windows) {
        &["MuseScore4.exe", "MuseScore Studio.exe", "MuseScore3.exe"]
    } else {
        &[
            "mscore",
            "musescore",
            "mscore4portable",
            "musescore4",
            "mscore4",
        ]
    }
}

/// Fixed install locations, per OS.
fn known_locations() -> Vec<PathBuf> {
    let mut v = Vec::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_os = "macos") {
        for app in [
            "MuseScore 4.app",
            "MuseScore Studio 4.app",
            "MuseScore Studio.app",
        ] {
            v.push(
                Path::new("/Applications")
                    .join(app)
                    .join("Contents/MacOS/mscore"),
            );
            if let Some(h) = &home {
                v.push(
                    h.join("Applications")
                        .join(app)
                        .join("Contents/MacOS/mscore"),
                );
            }
        }
    } else if cfg!(windows) {
        for var in ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"] {
            if let Some(pf) = std::env::var_os(var).map(PathBuf::from) {
                for dir in ["MuseScore 4", "MuseScore Studio 4", "MuseScore Studio"] {
                    for exe in ["MuseScore4.exe", "MuseScore Studio.exe"] {
                        v.push(pf.join(dir).join("bin").join(exe));
                    }
                }
            }
        }
    } else {
        v.push("/var/lib/flatpak/exports/bin/org.musescore.MuseScore".into());
        if let Some(h) = &home {
            v.push(h.join(".local/share/flatpak/exports/bin/org.musescore.MuseScore"));
        }
        v.push("/snap/bin/musescore".into());
    }
    v
}

/// The lookup itself, with the environment passed in so it can be tested.
fn find_in(env_override: Option<OsString>, path_var: Option<OsString>) -> Option<MuseScore> {
    if let Some(p) = env_override.filter(|p| !p.is_empty()) {
        let p = PathBuf::from(p);
        // A set but wrong override is a mistake worth not papering over.
        return p.is_file().then_some(MuseScore { path: p });
    }
    if let Some(paths) = path_var {
        for dir in std::env::split_paths(&paths) {
            for name in command_names() {
                let p = dir.join(name);
                if p.is_file() {
                    return Some(MuseScore { path: p });
                }
            }
        }
    }
    known_locations()
        .into_iter()
        .find(|p| p.is_file())
        .map(|path| MuseScore { path })
}

impl MuseScore {
    /// Looks for MuseScore Studio on this computer.
    pub fn find() -> Option<Self> {
        find_in(std::env::var_os(ENV_VAR), std::env::var_os("PATH"))
    }

    /// Opens a file (a score, or a MIDI file to import) in MuseScore's window,
    /// without waiting for MuseScore to close.
    pub fn open(&self, file: &Path) -> std::io::Result<()> {
        let mut child = Command::new(&self.path)
            .arg(file)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        // Reap it when it exits, so it doesn't linger as a zombie on Unix.
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        Ok(())
    }

    /// Converts `input` to `output` with MuseScore's command line; the format
    /// comes from `output`'s extension (.musicxml, .mscz, .pdf, .png, ...).
    /// Runs without opening a window, for at most [`EXPORT_TIMEOUT`].
    pub fn export(&self, input: &Path, output: &Path) -> Result<(), String> {
        self.export_within(input, output, EXPORT_TIMEOUT)
    }

    /// [`export`](Self::export) with a time limit of your choosing.
    ///
    /// The limit matters: when MuseScore 4 can't read a file, its command line
    /// tries to show a warning dialog and then waits forever for someone to
    /// close it, even with no window to show it in.
    pub fn export_within(
        &self,
        input: &Path,
        output: &Path,
        limit: Duration,
    ) -> Result<(), String> {
        let mut cmd = Command::new(&self.path);
        cmd.arg("-o")
            .arg(output)
            .arg(input)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        if cfg!(target_os = "linux") {
            // Lets the conversion run without a display (CI, SSH).
            cmd.env("QT_QPA_PLATFORM", "offscreen");
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("couldn't run {}: {e}", self.path.display()))?;
        // Drain stderr as it comes, so a chatty MuseScore can't fill the pipe
        // and stall.
        let mut stderr = child.stderr.take();
        let log = std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(e) = stderr.as_mut() {
                let _ = e.read_to_string(&mut s);
            }
            s
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Some(status),
                Ok(None) if start.elapsed() >= limit => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break None;
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(50)),
                Err(e) => return Err(format!("lost track of MuseScore: {e}")),
            }
        };
        let log = log.join().unwrap_or_default();
        let Some(status) = status else {
            return Err(format!(
                "MuseScore didn't finish converting {} within {} s. It usually \
                 means it couldn't read the file and is waiting on an error \
                 message; its log folder has the details.",
                input.display(),
                limit.as_secs()
            ));
        };
        // MuseScore writes multi-page PNG/SVG as name-1.png, name-2.png...
        let written = output.is_file() || numbered_first_page(output).is_file();
        if status.success() && written {
            return Ok(());
        }
        let tail: Vec<&str> = log.lines().rev().take(5).collect();
        Err(format!(
            "MuseScore couldn't convert {} ({status}){}",
            input.display(),
            if tail.is_empty() {
                String::new()
            } else {
                format!(
                    ": {}",
                    tail.into_iter().rev().collect::<Vec<_>>().join(" / ")
                )
            }
        ))
    }

    /// The version MuseScore reports, e.g. "MuseScore Studio 4.7.8".
    pub fn version(&self) -> Option<String> {
        let mut cmd = Command::new(&self.path);
        cmd.arg("--version").stdin(Stdio::null());
        if cfg!(target_os = "linux") {
            cmd.env("QT_QPA_PLATFORM", "offscreen");
        }
        let out = cmd.output().ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let line = text.lines().map(str::trim).find(|l| !l.is_empty())?;
        Some(line.to_string())
    }
}

fn numbered_first_page(output: &Path) -> PathBuf {
    let stem = output
        .file_stem()
        .unwrap_or(OsStr::new(""))
        .to_string_lossy();
    let ext = output
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    output.with_file_name(format!("{stem}-1{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("mmb-ms-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn override_wins_and_a_wrong_one_is_not_ignored() {
        let d = scratch("override");
        let fake = d.join("my-musescore");
        std::fs::write(&fake, "").unwrap();
        let found = find_in(Some(fake.clone().into()), None).unwrap();
        assert_eq!(found.path, fake);
        assert_eq!(find_in(Some(d.join("missing").into()), None), None);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn found_on_path() {
        let d = scratch("path");
        let exe = d.join(command_names()[0]);
        std::fs::write(&exe, "").unwrap();
        let path = std::env::join_paths([d.join("nothing-here"), d.clone()]).unwrap();
        assert_eq!(find_in(None, Some(path)).unwrap().path, exe);
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn first_page_name() {
        assert_eq!(
            numbered_first_page(Path::new("/x/score.png")),
            Path::new("/x/score-1.png")
        );
    }
}
