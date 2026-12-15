//! Platform independent logic of TextShot.
//!
//! Nothing in this crate talks to the operating system, so everything is unit-testable.

pub mod annotation;
pub mod color;
pub mod config;
pub mod geometry;
pub mod hotkey;
pub mod layers;
pub mod lens;
pub mod naming;
pub mod pick;
pub mod reshape;
pub mod search;
pub mod tesseract;
pub mod update;
