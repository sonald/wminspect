pub mod colorized_output;
pub mod error;
pub mod facts;
pub mod macros;
pub mod output;
pub mod stack_diff;
pub mod state;
pub mod tracing;
pub mod types;
pub mod wildcard;

pub use error::{CoreResult, WmError, WmResult};
pub use macros::*;
pub use state::{GlobalState, StateRef, WindowsLayout, create_state_ref};
pub use tracing::init_tracing;
pub use types::*;
