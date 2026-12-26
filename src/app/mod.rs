pub mod router;
pub mod state;

pub use router::build_router;
pub use state::AppState;

#[cfg(all(test, feature = "discord-admin"))]
mod admin_test;
