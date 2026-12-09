//! Concurrency: one coordinator actor feeding a pool of worker actors.

pub mod coordinator;
pub mod worker;

pub use coordinator::{Coordinator, CoordinatorArgs, CoordinatorMsg};
