//! Runs a coding agent on a folder without a window: asks it for something,
//! says what it does in one language whichever agent it is, has the result
//! checked, sends back what fails, and can take all of it back.
//!
//! It knows neither Proton nor Studio: who uses it brings the checks
//! ([`turn::Checks`]) and the tools the agent gets ([`launch::Tools`]).

pub mod agents;
pub mod event;
pub mod launch;
pub mod process;
pub mod question;
pub mod snapshot;
pub mod store;
pub mod turn;
