//! The Drives dropdown's eject helper (no 1.x original). rekordbox keeps tracks it once read open on a USB stick,
//! loaded on a deck or not, so neither rekordbox nor Finder ejects the stick while rekordbox runs (user, 2026-12-10).
//! A forced unmount still writes out everything already written; only programs with files open lose them. So the
//! helper forces an eject only when nothing is being written to the volume right now. Checked 2026-12-10 on macOS
//! with a FAT32 stick and rekordbox 7 running: it let go of the files and kept running. The Windows and Linux paths
//! (user, 2026-12-10: "the exact problem I want solved" there too) are written from the systems' documentation and
//! untested by hand.

use crate::readers::base::OS;
use serde::Serialize;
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

/// A drive the dropdown offers to eject: where it is mounted ("/Volumes/STICK", `E:\`) and the name to show.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Drive {
    pub path: PathBuf,
    pub name: String,
}

/// The drives that can be ejected: on macOS everything in /Volumes but the startup disk, on Windows the removable
/// drives, on Linux what the desktop mounted under /media or /run/media.
pub fn drives() -> Vec<Drive> {
    let mut found = match OS {
        "mac" => mac_volumes(),
        "win" => {
            let script = "Get-CimInstance Win32_LogicalDisk -Filter 'DriveType=2' | \
                          ForEach-Object { $_.DeviceID + '|' + $_.VolumeName }";
            let out = command("powershell").args(["-NoProfile", "-Command", script]).output();
            out.map(|o| parse_removable(&String::from_utf8_lossy(&o.stdout)))
                .unwrap_or_default()
        }
        _ => {
            let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
            parse_mounts(&mounts)
                .into_iter()
                .map(|(_, path)| Drive {
                    name: name(&path),
                    path,
                })
                .collect()
        }
    };
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// The startup disk's entry in /Volumes is a symlink and is left out.
fn mac_volumes() -> Vec<Drive> {
    let Ok(dir) = std::fs::read_dir("/Volumes") else {
        return Vec::new();
    };
    dir.flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| Drive {
            name: name(&e.path()),
            path: e.path(),
        })
        .collect()
}

fn name(path: &Path) -> String {
    path.file_name()
        .map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// Reads PowerShell's "E:|LABEL" lines; a drive without a label is shown by its letter.
pub fn parse_removable(out: &str) -> Vec<Drive> {
    out.lines()
        .filter_map(|l| {
            let (letter, label) = l.trim().split_once('|')?;
            let letter = letter.trim();
            (letter.len() == 2 && letter.ends_with(':')).then(|| Drive {
                path: PathBuf::from(format!("{letter}\\")),
                name: if label.trim().is_empty() { letter } else { label.trim() }.to_string(),
            })
        })
        .collect()
}

/// The (device, mount point) pairs of /proc/self/mounts the desktop mounted for a removable drive. The kernel writes
/// a space in a path as `\040`.
pub fn parse_mounts(mounts: &str) -> Vec<(String, PathBuf)> {
    let unescape = |p: &str| {
        p.replace("\\040", " ")
            .replace("\\011", "\t")
            .replace("\\012", "\n")
            .replace("\\134", "\\")
    };
    mounts
        .lines()
        .filter_map(|l| {
            let mut fields = l.split(' ');
            let (device, point) = (fields.next()?, unescape(fields.next()?));
            let removable = point.starts_with("/media/") || point.starts_with("/run/media/");
            (device.starts_with("/dev/") && removable).then(|| (device.to_string(), PathBuf::from(point)))
        })
        .collect()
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

/// Ejects the drive as the system's file manager does; the error is the system's reason.
pub fn eject(volume: &Path) -> Result<(), String> {
    match OS {
        "mac" => diskutil(&["eject"], volume),
        "win" => windows_eject(volume),
        _ => linux_eject(volume, false),
    }
}

/// Explorer's own Eject. It reports nothing back, so the drive counts as ejected once its letter is gone (5 s).
fn windows_eject(volume: &Path) -> Result<(), String> {
    // the path is one `drives()` listed: a letter, a colon and a backslash, safe inside the quotes
    let drive = volume.display();
    let script = format!(
        "(New-Object -ComObject Shell.Application).Namespace(17).ParseName('{drive}').InvokeVerb('Eject'); \
         for ($i = 0; $i -lt 20; $i++) {{ if (-not (Test-Path '{drive}')) {{ exit 0 }}; Start-Sleep -Milliseconds 250 }}; \
         exit 1"
    );
    let out = command("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .map_err(|e| format!("powershell: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    Err("Windows didn't eject it. A program may still have files open on it: close it, then try again.".into())
}

/// udisks, as the desktop's file manager ejects: unmount, then power the stick off. Forced, it first writes out
/// what was written (`sync -f`), then detaches the file system although programs still have files open (a lazy
/// unmount, which udisks lets the desktop's user do); their files stop working.
fn linux_eject(volume: &Path, force: bool) -> Result<(), String> {
    let mounts = std::fs::read_to_string("/proc/self/mounts").unwrap_or_default();
    let device = parse_mounts(&mounts)
        .into_iter()
        .find(|(_, point)| point == volume)
        .map(|(device, _)| device)
        .ok_or("It isn't mounted any more.")?;
    if force {
        run("sync", &["-f", &volume.to_string_lossy()])?;
        run("udisksctl", &["unmount", "--force", "-b", &device])?;
    } else {
        run("udisksctl", &["unmount", "-b", &device])?;
    }
    // unmounted is already safe to pull out; a drive that can't be powered off stays ejected
    let _ = run("udisksctl", &["power-off", "-b", &device]);
    Ok(())
}

/// Windows: writes out what was written (FlushFileBuffers on the volume), then dismounts it although programs have
/// files open (FSCTL_DISMOUNT_VOLUME: their handles stop working), then ejects as Explorer does. Through PowerShell's
/// C# so the code builds and is checked on every system; opening the volume may need administrator rights.
fn windows_force_eject(volume: &Path) -> Result<(), String> {
    // a letter `drives()` listed ("E:\"), so "E:" is safe inside the quotes
    let letter = volume.to_string_lossy().trim_end_matches('\\').to_string();
    let script = format!(
        r#"Add-Type @'
using System; using System.Runtime.InteropServices;
public static class SetOMeterVolume {{
  [DllImport("kernel32.dll", SetLastError = true, CharSet = CharSet.Unicode)]
  static extern IntPtr CreateFile(string name, uint access, uint share, IntPtr sa, uint disposition, uint flags, IntPtr template);
  [DllImport("kernel32.dll", SetLastError = true)]
  static extern bool FlushFileBuffers(IntPtr h);
  [DllImport("kernel32.dll", SetLastError = true)]
  static extern bool DeviceIoControl(IntPtr h, uint code, IntPtr inBuf, uint inSize, IntPtr outBuf, uint outSize, out uint returned, IntPtr overlapped);
  [DllImport("kernel32.dll")]
  static extern bool CloseHandle(IntPtr h);
  public static int Dismount(string letter) {{
    // GENERIC_READ | GENERIC_WRITE, shared for reading and writing, OPEN_EXISTING
    IntPtr h = CreateFile(@"\\.\" + letter, 0xC0000000, 3, IntPtr.Zero, 3, 0, IntPtr.Zero);
    if (h == new IntPtr(-1)) return Marshal.GetLastWin32Error();
    uint returned;
    int err = 0;
    if (!FlushFileBuffers(h)) err = Marshal.GetLastWin32Error();
    // FSCTL_DISMOUNT_VOLUME
    else if (!DeviceIoControl(h, 0x00090020, IntPtr.Zero, 0, IntPtr.Zero, 0, out returned, IntPtr.Zero)) err = Marshal.GetLastWin32Error();
    CloseHandle(h);
    return err;
  }}
}}
'@
exit [SetOMeterVolume]::Dismount('{letter}')"#
    );
    let out = command("powershell")
        .args(["-NoProfile", "-Command", &script])
        .output()
        .map_err(|e| format!("powershell: {e}"))?;
    match out.status.code() {
        Some(0) => windows_eject(volume),
        Some(5) => Err(
            "Windows needs administrator rights to force it. Close the program that holds it, or run \
                        Set-o-meter as administrator, then try again."
                .into(),
        ),
        code => Err(format!(
            "Windows didn't let go of it (error {}). {}",
            code.map_or("unknown".into(), |c| c.to_string()),
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

/// Files on the drive changed within `IDLE`: on Windows, which has no lsof, the sign that a program is writing to it.
/// shortcut: a file open for writing may keep its old time until it is closed (NTFS); a stick's FAT and exFAT
/// update it on each write, as far as known. Untested by hand.
pub fn changed_lately(root: &Path) -> Vec<OpenFile> {
    let mut found = Vec::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                folders.push(entry.path());
            } else if meta
                .modified()
                .is_ok_and(|t| t.elapsed().map_or(true, |age| age < IDLE))
            {
                found.push(OpenFile {
                    program: "A program".into(),
                    path: entry.path().to_string_lossy().into_owned(),
                    for_writing: true,
                });
            }
        }
    }
    found
}

/// Ejects the volume even while programs have files open on it. Ask first, and only when nothing is being written.
pub fn force_eject(volume: &Path) -> Result<(), String> {
    match OS {
        "mac" => mac_force_eject(volume),
        "win" => windows_force_eject(volume),
        _ => linux_eject(volume, true),
    }
}

/// Unmounts the volume even while programs have files open on it, then ejects its disk.
fn mac_force_eject(volume: &Path) -> Result<(), String> {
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
    let target = target.to_string_lossy();
    run("diskutil", &[args, &[target.as_ref()]].concat())
}

/// Runs a tool; the error is its message, or that it is missing.
fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let out = command(program)
        .args(args)
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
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

/// A command that opens no console window on Windows (the app is a window app, so each run would flash one).
fn command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    command
}
