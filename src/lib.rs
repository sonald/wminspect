pub mod core;
pub mod desktop;
pub mod dsl;
pub mod runtime;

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
