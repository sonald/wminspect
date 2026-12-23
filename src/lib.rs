#[cfg(feature = "models")]
pub mod cases;
pub mod context;
pub mod core;
pub mod desktop;
#[cfg(feature = "x11")]
pub mod driver;
pub mod dsl;
pub mod providers;
pub mod runtime;
pub mod teach;
pub mod terminal;

#[cfg(feature = "gui")]
pub mod ui;

#[cfg(any(
    feature = "x11",
    feature = "platform-linux",
    feature = "platform-windows",
    feature = "platform-macos"
))]
pub mod platform;

// Re-export important types for external use
pub use crate::core::*;
pub use crate::dsl::*;

#[cfg(feature = "x11")]
pub use crate::platform::*;
