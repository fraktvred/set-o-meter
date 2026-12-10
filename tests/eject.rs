//! The eject helper's readers of lsof and diskutil output (invented volumes and files).

use set_o_meter::eject::{describe, parse_lsof, part_of_whole, OpenFile};

fn open(program: &str, path: &str, writing: bool) -> OpenFile {
    OpenFile {
        program: program.into(),
        path: path.into(),
        writing,
    }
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
