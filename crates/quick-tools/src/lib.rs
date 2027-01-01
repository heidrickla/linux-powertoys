//! Local calculator, unit conversion, and text transformations.

mod calculator;
mod text;
mod units;

#[cfg(test)]
mod tests;

pub use calculator::{CalcError, Calculation, MAX_CALC_INPUT_BYTES, calculate};
pub use text::{MAX_TEXT_INPUT_BYTES, TextError, TextOperation, transform};
