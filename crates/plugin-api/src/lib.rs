//! Host-side extension points and capability model for the noter plugin
//! system (M2 foundation).
//!
//! This crate is deliberately pure types + pure logic: no WASM runtime, no
//! I/O. The actual plugin instantiation (wasmtime) lands in a later
//! iteration and will consume these types from the host.
//!
//! Modules:
//! - [`manifest`]: declarative plugin manifest + validation
//! - [`capability`]: permission model and capability checking
//! - [`extension`]: UI/command/event extension point definitions
//! - [`envelope`]: versioned JSON message protocol (plugin <-> host)
//! - [`error`]: shared error type
//! - [`testhost`]: in-memory mock executor for host-side integration tests

pub mod capability;
pub mod envelope;
pub mod error;
pub mod extension;
pub mod manifest;
pub mod testhost;

pub use capability::{CapabilitySet, Permission};
pub use envelope::{Envelope, EnvelopeBody, PROTOCOL_VERSION};
pub use error::PluginError;
pub use extension::{CommandDef, EventSubscription, PanelDef, PanelSlot};
pub use manifest::{PluginManifest, API_VERSION};
pub use testhost::TestPluginHost;
