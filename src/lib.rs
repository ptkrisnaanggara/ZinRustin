//! ZinRustin: an archive manager in the spirit of WinRAR.
//!
//! The library holds everything the window (`zinrustin`) and the command line
//! (`zin`) share: reading and writing archives, and the operations on them.

pub mod bench;
pub mod cli;
pub mod create;
pub mod ctx;
pub mod error;
pub mod extract;
pub mod find;
pub mod formats;
pub mod gui;
pub mod hash;
pub mod i18n;
pub mod integrate;
pub mod mask;
pub mod model;
pub mod modify;
pub mod notify;
pub mod recovery;
pub mod repair;
pub mod report;
pub mod settings;
pub mod sfx;
pub mod update;
pub mod util;
pub mod virus;
pub mod volumes;

pub use error::{Error, Result};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const HOMEPAGE: &str = env!("CARGO_PKG_REPOSITORY");
