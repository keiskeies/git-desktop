//! Git engine adapters.
//!
//! - `gix`: read lane (status/log/diff/blame)
//! - `git2`: write lane (index/commit/checkout/merge)
//! - `cli`: shell git fallback reads + network sync lane
//! - `fsread`: working-tree file reads shared by all three lanes
//! - `pause`: sequencer pause markers, shared so no two engines disagree about a stop
//! - `subprocess`: deadline-bounded children whose kill reaches the whole process tree
//! - `modules`: Maven/Gradle module root detection
//! - `volume`: free-space reads behind the write-side disk advisory

pub mod cli;
pub mod fsread;
pub mod git2;
pub mod gix;
pub mod modules;
pub mod pause;
pub mod subprocess;
pub mod volume;
