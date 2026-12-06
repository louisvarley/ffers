//! `enhancement-15`, Elite Dangerous hyperspace.
//!
//! - [`streaks`]: the jump's timing, the star field, and the Classic engine's picture.
//! - `modern.rs`: the Modern engine's picture, from the same moments.
//! - [`sound`]: the three clips and when each plays.
//! - [`heading`]: turning the ship onto its destination while the drive charges.
//! - `view.rs`: the [`crate::screen::Screen`] drawing (a child module of `screen`).

pub mod heading;
pub mod sound;
pub mod streaks;
