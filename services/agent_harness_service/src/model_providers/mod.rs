//! Concrete outbound adapters for fresh model discovery.

mod access;
mod cursor;
mod in_memory;
mod known;
mod macrod;
mod user_providers;

pub use access::VisibleHarnessAccess;
pub use cursor::CursorModels;
pub use in_memory::InMemoryModels;
pub use known::PgKnownModels;
pub use macrod::MacrodModels;
pub(crate) use macrod::ModelProbeEvent;
pub use user_providers::{ProviderConfigUserResolver, resolve_for_cognition};
