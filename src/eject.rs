//! The Drives menu's eject helper (macOS only; no 1.x original). rekordbox keeps tracks it once read open on a USB
//! stick, loaded on a deck or not, so neither rekordbox nor Finder ejects the stick while rekordbox runs (user,
//! 2026-12-10). A forced unmount still writes out everything already written; only programs with files open lose
//! them. So the helper forces an eject only when nothing is being written to the volume right now.
//! Checked 2026-12-10 on a FAT32 stick with rekordbox 7 running: it let go of the files and kept running.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// How long a file open for writing must have been left alone to count as idle. rekordbox keeps the stick's own
/// library (`exportLibrary.db`, `exportSyncCore.db`: SQLite, WAL) open for writing while the stick is in, but writes
/// it only when plugged in or exporting; an export changes files every moment, so it is caught.
pub const IDLE: Duration = Duration::from_secs(10);

/// A file some program has open on a volume.
#[derive(Debug, PartialEq)]
pub struct OpenFile {
    pub program: String,
    pub path: String,
    pub for_writing: bool,
}

/// The files open for writing that changed within `IDLE`. A file whose time can't be read counts as written.
pub fn being_written(open: &[OpenFile]) -> Vec<&OpenFile> {
    let recent = |path: &str| {
        let changed = std::fs::metadata(path).and_then(|m| m.modified());
        changed.map_or(true, |t| t.elapsed().map_or(true, |age| age < IDLE))
    };
    open.iter().filter(|f| f.for_writing && recent(&f.path)).collect()
}

/// The mounted volumes; the startup disk's entry in /Volumes is a symlink and is left out.
pub fn volumes() -> Vec<PathBuf> {
    let Ok(dir) = std::fs::read_dir("/Volumes") else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = dir
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .collect();
    found.sort();
    found
}

/// Every file open on the volume. shortcut: lsof sees only this user's programs, so a system process writing there
/// (Spotlight) goes unnoticed; the forced unmount still writes out what that process already wrote.
pub fn open_files(volume: &Path) -> Vec<OpenFile> {
    // given a mount point, lsof lists every open file on that file system
    let out = Command::new("lsof").args(["-F", "can"]).arg(volume).output();
    out.map(|o| parse_lsof(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

/// Reads `lsof -F can`: a `c` line names the program, then each open file is an `f` line with its `a` (access: r, w
/// or u for both) and `n` (path) lines after it.
pub fn parse_lsof(out: &str) -> Vec<OpenFile> {
    let mut program = String::new();
    let mut files: Vec<OpenFile> = Vec::new();
    for line in out.lines() {
        let mut chars = line.chars();
        let tag = chars.next();
        let value = chars.as_str();
        match tag {
            Some('c') => program = value.to_string(),
            Some('f') => files.push(OpenFile {
                program: program.clone(),
                path: String::new(),
                for_writing: false,
            }),
            Some('a') => {
                if let Some(f) = files.last_mut() {
                    f.for_writing = value.contains(['w', 'u']);
                }
            }
            Some('n') => {
                if let Some(f) = files.last_mut() {
                    f.path = value.to_string();
                }
            }
            _ => {}
        }
    }
    files
}

/// The programs holding the files, once each: "rekordbox", "rekordbox and Finder", "a, b and c".
pub fn programs(open: &[OpenFile]) -> String {
    let mut names: Vec<&str> = open.iter().map(|f| f.program.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    match names.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("{} and {last}", rest.join(", ")),
        _ => names.concat(),
    }
}

/// "rekordbox: track.mp3" per open file for the dialogs, at most six lines.
pub fn describe(files: &[&OpenFile]) -> String {
    let mut lines: Vec<String> = files
        .iter()
        .map(|f| {
            let file = Path::new(&f.path)
                .file_name()
                .map_or(f.path.clone(), |n| n.to_string_lossy().into_owned());
            format!("{}: {file}", f.program)
        })
        .collect();
    lines.dedup();
    if lines.len() > 6 {
        let more = lines.len() - 5;
        lines.truncate(5);
        lines.push(format!("and {more} more"));
    }
    lines.join("\n")
}

/// Ejects the volume's disk as Finder does; the error is diskutil's reason.
pub fn eject(volume: &Path) -> Result<(), String> {
    diskutil(&["eject"], volume)
}

/// Unmounts the volume even while programs have files open on it, then ejects its disk.
pub fn force_eject(volume: &Path) -> Result<(), String> {
    let disk = Command::new("diskutil").arg("info").arg(volume).output().ok();
    let disk = disk.and_then(|o| part_of_whole(&String::from_utf8_lossy(&o.stdout)));
    diskutil(&["unmount", "force"], volume)?;
    match disk {
        Some(disk) => diskutil(&["eject"], Path::new(&disk)),
        None => Ok(()), // a network share has no disk to eject
    }
}

/// The whole disk a volume sits on ("disk4"), from `diskutil info`.
pub fn part_of_whole(info: &str) -> Option<String> {
    let disk = info
        .lines()
        .find_map(|l| l.trim().strip_prefix("Part of Whole:"))?
        .trim();
    (!disk.is_empty()).then(|| disk.to_string())
}

fn diskutil(args: &[&str], target: &Path) -> Result<(), String> {
    let out = Command::new("diskutil")
        .args(args)
        .arg(target)
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        return Ok(());
    }
    let err = String::from_utf8_lossy(if out.stderr.is_empty() {
        &out.stdout
    } else {
        &out.stderr
    });
    Err(err.trim().to_string())
}
