//! Set-o-meter: how long a DJ playlist plays as a mixed set. Each module ports the 1.x Python module of the same name
//! (in git history; a module doc's "(watch.py)" names it); `settings` and `line` hold rules 1.x kept in its `Api`.

pub mod api;
pub mod demo;
pub mod eject;
pub mod engine;
pub mod libraries;
pub mod line;
pub mod preview;
pub mod readers;
pub mod settings;
pub mod store;
pub mod watch;
