//! k7s's Kubernetes backend, shared by both front ends: the Tauri app
//! (`src-tauri`) and the native GPUI app (`crates/k7s-gpui`).
//!
//! It holds the client manager, the per-kind watchers that turn API objects
//! into table rows, logs, shells, port-forwards, metrics and the typed error
//! envelope. It has no UI dependency: live data leaves through an
//! [`sink::Events`] handle that each front end supplies.

pub mod error;
// Public so the live verification harnesses can exercise the real mappers
// rather than a copy of them.
pub mod kube;
pub mod prefs;
pub mod sink;

pub use error::{AppError, AppResult, ErrorCode, ErrorEnvelope};
pub use sink::{EventSink, Events};
