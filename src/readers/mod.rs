//! One reader per kind of library, behind the interface in `base`. Readers never write to a library.

pub mod audio_length;
pub mod base;
pub mod engine_dj;
pub mod key;
pub mod mixxx;
pub mod rekordbox;
pub mod rekordbox_smart;
pub mod rekordbox_xml;
pub mod serato;
pub mod serato_db;
pub mod serato_tags;
pub mod traktor;
