//! Pure, immutable transform passes on an IR [`Score`](crate::ir::Score).
//!
//! Each transform borrows `&Score` and returns a new owned `Score`.

pub mod invert;
pub mod language;
pub mod retrograde;
pub mod transpose;
