//! Local demo authority (ADR-028): the pieces of a playable showcase that run client-side as
//! presentation-level prediction. Pure CPU and deterministic at a fixed tick, so a backend can
//! run or verify the same code; real games keep authority in the backend.
pub mod collision;
pub mod controller;
pub mod input;
pub mod orbit;
pub mod sim;
