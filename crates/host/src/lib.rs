//! The friend's side of Deskside: everything except the window itself.

pub mod act;
#[cfg(windows)]
pub mod admin;
mod awake;
pub mod desktop;
pub mod effect;
pub mod engine;
pub mod fail;
pub mod feed;
mod inspect;
mod job;
pub mod journal;
pub mod look;
pub mod paths;
pub mod report;
pub mod risk;
pub mod shell;
pub mod textfile;
mod trouble;
