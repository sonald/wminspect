//! Installed applications: an index of desktop entries and the rules that tie a window
//! to one of them.

pub mod index;
pub mod link;
pub mod resolve;
#[cfg(feature = "x11")]
pub mod watch;

pub use index::{DesktopEntry, DesktopIndex, IndexProblem, data_dirs, message_locales};
pub use link::AppLinker;
pub use resolve::{AppStatus, Candidate, Identity, Resolution, Role, resolve};
