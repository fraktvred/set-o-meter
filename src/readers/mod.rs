//! One reader per kind of library, behind the interface in `base`. Readers never write to a library.

pub mod base;
pub mod engine_dj;
pub mod mixxx;
pub mod rekordbox;
pub mod rekordbox_xml;
pub mod serato;
pub mod traktor;
