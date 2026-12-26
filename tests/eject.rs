//! The eject helper's readers of lsof and diskutil output (invented volumes and files).

use serde_json::json;
use set_o_meter::api::{dispatch, Api, NoShell};
use set_o_meter::eject::{
    being_written, changed_lately, describe, parse_lsof, parse_mounts, parse_removable, part_of_whole, programs,
    OpenFile, IDLE,
};

fn open(program: &str, path: &str, for_writing: bool) -> OpenFile {
    OpenFile {
        program: program.into(),
        path: path.into(),
        for_writing,
    }
}

#[test]
fn only_files_open_for_writing_and_changed_just_now_count_as_being_written() {
    let dir = std::env::temp_dir().join(format!("set-o-meter-eject-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let (fresh, idle) = (dir.join("fresh.db"), dir.join("idle.db"));
    std::fs::write(&fresh, b"x").unwrap();
    let file = std::fs::File::create(&idle).unwrap();
    file.set_modified(std::time::SystemTime::now() - IDLE * 2).unwrap();
    let path = |p: &std::path::Path| p.to_str().unwrap().to_string();
    let files = [
        open("DJApp", &path(&fresh), true),
        open("DJApp", &path(&idle), true),
        open("DJApp", &path(&fresh), false),
        open("DJApp", &path(&dir.join("gone.db")), true),
    ];
    let written: Vec<String> = being_written(&files).iter().map(|f| f.path.clone()).collect();
    // a file whose time can't be read counts as written, to be safe
    assert_eq!(written, [path(&fresh), path(&dir.join("gone.db"))]);
    // Windows' sign of writing: any file on the drive changed lately, in a subfolder too
    let moved = dir.join("sub").join("fresh.db"); // joined twice: "sub/fresh.db" keeps its slash on Windows
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    std::fs::rename(&fresh, &moved).unwrap();
    let lately: Vec<String> = changed_lately(&dir).into_iter().map(|f| f.path).collect();
    assert_eq!(lately, [path(&moved)]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn lsof_output_gives_each_open_file_with_its_program_and_access() {
    let out = "p100\ncDJApp\nf12\nar\nn/Volumes/STICK/Music/one.mp3\nf13\nau\nn/Volumes/STICK/two.db\n\
               p200\ncTerminal\nfcwd\nn/Volumes/STICK\np300\ncCopier\nf4\naw\nn/Volumes/STICK/new.wav\n";
    assert_eq!(
        parse_lsof(out),
        vec![
            open("DJApp", "/Volumes/STICK/Music/one.mp3", false),
            open("DJApp", "/Volumes/STICK/two.db", true),
            open("Terminal", "/Volumes/STICK", false),
            open("Copier", "/Volumes/STICK/new.wav", true),
        ]
    );
    assert_eq!(parse_lsof(""), vec![]);
}

#[test]
fn diskutil_info_names_the_whole_disk() {
    let info = "   Device Identifier:         disk4s1\n   Part of Whole:             disk4\n   Volume Name:  STICK\n";
    assert_eq!(part_of_whole(info), Some("disk4".into()));
    assert_eq!(part_of_whole("   Device Identifier: none\n"), None);
}

#[test]
fn programs_names_each_program_once() {
    let one = [open("DJApp", "/a", false), open("DJApp", "/b", true)];
    assert_eq!(programs(&one), "DJApp");
    let three = [
        open("Finder", "/a", false),
        open("DJApp", "/b", false),
        open("Copier", "/c", false),
    ];
    assert_eq!(programs(&three), "Copier, DJApp and Finder");
}

#[test]
fn describe_names_file_names_and_caps_the_list() {
    let a = open("DJApp", "/Volumes/STICK/a.mp3", false);
    assert_eq!(describe(&[&a, &a]), "DJApp: a.mp3");
    let many: Vec<OpenFile> = (0..8)
        .map(|i| open("DJApp", &format!("/Volumes/STICK/{i}.mp3"), false))
        .collect();
    let refs: Vec<&OpenFile> = many.iter().collect();
    let text = describe(&refs);
    assert_eq!(text.lines().count(), 6);
    assert!(text.ends_with("and 3 more"));
}

#[test]
fn windows_lists_removable_drives_by_label_or_letter() {
    let drives = parse_removable("E:|DJ STICK\r\nF:|\r\n\r\n");
    let shown: Vec<(&str, &str)> = drives
        .iter()
        .map(|d| (d.path.to_str().unwrap(), d.name.as_str()))
        .collect();
    assert_eq!(shown, [("E:\\", "DJ STICK"), ("F:\\", "F:")]);
}

#[test]
fn linux_lists_what_the_desktop_mounted_under_media() {
    let mounts = "/dev/nvme0n1p2 / ext4 rw 0 0\n\
                  /dev/sdb1 /media/dj/DJ\\040STICK vfat rw 0 0\n\
                  /dev/sdc1 /run/media/dj/Backup exfat rw 0 0\n\
                  tmpfs /media/dj/fake tmpfs rw 0 0\n";
    let found: Vec<(String, String)> = parse_mounts(mounts)
        .into_iter()
        .map(|(dev, p)| (dev, p.display().to_string()))
        .collect();
    assert_eq!(
        found,
        [
            ("/dev/sdb1".into(), "/media/dj/DJ STICK".into()),
            ("/dev/sdc1".into(), "/run/media/dj/Backup".into())
        ]
    );
}

#[test]
fn the_page_can_eject_only_a_listed_drive() {
    let api = Api::new(true, None, Box::new(NoShell));
    let refused = dispatch(&api, "eject_drive", &[json!("/not/a/drive")]);
    assert_eq!(refused, Err("no drive /not/a/drive".into()));
    assert!(dispatch(&api, "drives", &[]).unwrap().is_array());
}
