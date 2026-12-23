pub use tracing::{Level, debug, error, event, info, instrument, span, trace, warn};
use tracing_subscriber::{EnvFilter, fmt, layer::SubscriberExt, util::SubscriberInitExt};

/// Initialize tracing for the application. Warnings and errors go to stderr;
/// `RUST_LOG` (for example `RUST_LOG=wminspect=debug`) overrides that.
pub fn init_tracing() {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("warn"));
    tracing_subscriber::registry()
        .with(fmt::layer().with_writer(std::io::stderr))
        .with(filter)
        .init();
}

/// Convenience macro for debug tracing that includes file and line info
#[macro_export]
macro_rules! wm_trace {
    ($($arg:tt)*) => {
        #[cfg(debug_assertions)]
        {
            tracing::debug!(target: "wminspect", file = file!(), line = line!(), $($arg)*);
        }
    };
}

/// Macro for error tracing
#[macro_export]
macro_rules! wm_error {
    ($($arg:tt)*) => {
        tracing::error!(target: "wminspect", $($arg)*);
    };
}

/// Macro for info tracing
#[macro_export]
macro_rules! wm_info {
    ($($arg:tt)*) => {
        tracing::info!(target: "wminspect", $($arg)*);
    };
}

/// Macro for warning tracing
#[macro_export]
macro_rules! wm_warn {
    ($($arg:tt)*) => {
        tracing::warn!(target: "wminspect", $($arg)*);
    };
}

/// Create a span for structured tracing
#[macro_export]
macro_rules! wm_span {
    ($level:expr, $name:expr) => {
        use $crate::core::tracing::{span, Level};
        span!($level, $name)
    };
    ($level:expr, $name:expr, $($field:tt)*) => {
        use $crate::core::tracing::{span, Level};
        span!($level, $name, $($field)*)
    };
}

/// Enter a span for the current scope
#[macro_export]
macro_rules! wm_span_enter {
    ($span:expr) => {
        let _enter = $span.enter();
    };
}
