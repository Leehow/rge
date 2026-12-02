//! Deterministic CPU river channel, grading, surface and stone placement.
#![forbid(unsafe_code)]

mod channel;
mod desc;

pub use channel::{RiverChannel, RiverStonePlacement, RiverSurfaceMesh, RiverSurfaceVertex};
pub use desc::{RiverBankVegetationDesc, RiverDesc, RiverStonesDesc};
