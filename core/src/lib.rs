//! git-desktop core: git domain model, ports and adapters.
//!
//! Layer direction is adapter -> ports -> domain; `app` only depends on ports;
//! UI only consumes `api` types (DESIGN.md 4.12.2).

pub mod adapters;
pub mod api;
pub mod app;
pub mod domain;
pub mod ports;
pub mod settings;

pub use api::SCHEMA_VERSION;
