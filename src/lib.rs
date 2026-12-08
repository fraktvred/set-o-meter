//! Set-o-meter: how long a DJ playlist plays as a mixed set. Each module ports the Python module of the same name in
//! `src/set_o_meter/` until the cutover; `settings` and `line` hold rules that app.py keeps inside its `Api`.

pub mod api;
pub mod demo;
pub mod engine;
pub mod libraries;
pub mod line;
pub mod preview;
pub mod readers;
pub mod settings;
pub mod store;
pub mod watch;
