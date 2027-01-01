use std::fmt;

use crate::units;

/// Maximum UTF-8 length of an expression.
pub const MAX_CALC_INPUT_BYTES: usize = 4_096;
const MAX_EXPRESSION_DEPTH: usize = 64;

/// A finite numerical result with an optional conversion unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Calculation {
    pub value: f64,
    pub unit: Option<&'static str>,
}

impl fmt::Display for Calculation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let magnitude = self.value.abs();
        if magnitude != 0.0 && !(1e-6..1e15).contains(&magnitude) {
            write!(f, "{:e}", self.value)?;
        } else {
            write!(f, "{}", self.value)?;
        }
        if let Some(unit) = self.unit {
            write!(f, " {unit}")?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum CalcError {
    InputTooLong,
    TooDeep,
    InvalidExpression { offset: usize },
    DivisionByZero,
    NonFiniteResult,
    UnknownUnit,
    IncompatibleUnits,
    BelowAbsoluteZero,
}

impl fmt::Display for CalcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLong => write!(
                f,
                "Expressions can contain up to {MAX_CALC_INPUT_BYTES} bytes"
            ),
            Self::TooDeep => f.write_str("Expression nesting is too deep"),
            Self::InvalidExpression { offset } => write!(f, "Invalid expression at byte {offset}"),
            Self::DivisionByZero => f.write_str("Division or remainder by zero"),
            Self::NonFiniteResult => {
                f.write_str("The result is outside the finite real-number range")
            }
            Self::UnknownUnit => f.write_str("Unknown conversion unit"),
            Self::IncompatibleUnits => {
                f.write_str("The conversion units measure different quantities")
            }
            Self::BelowAbsoluteZero => f.write_str("Temperature is below absolute zero"),
        }
    }
}

impl std::error::Error for CalcError {}

/// Evaluates a real-number expression or a conversion such as `512 MiB to GB`.
///
/// Decimal and scientific notation, parentheses, unary signs, and `+ - * / % ^`
/// are supported. Exponentiation is right-associative and binds before a unary
/// sign. Division and remainder share a precedence level with multiplication.
/// Results use finite 64-bit floating-point numbers.
pub fn calculate(input: &str) -> Result<Calculation, CalcError> {
    if input.len() > MAX_CALC_INPUT_BYTES {
        return Err(CalcError::InputTooLong);
    }

    let (before_target, target) = split_last_word(input);
    let (source, separator) = split_last_word(before_target);
    let (expression, target_unit) = if separator.eq_ignore_ascii_case("to") {
        (source, Some(target))
    } else {
        (input, None)
    };

    let mut parser = Parser {
        input: expression,
        offset: 0,
    };
    let value = parser.expression(0, 0)?;
    let remaining = parser.remaining().trim();
    let (value, unit) = if let Some(target) = target_unit {
        let (value, unit) = units::convert(value, remaining, target)?;
        (value, Some(unit))
    } else {
        if !remaining.is_empty() {
            return Err(parser.invalid());
        }
        (value, None)
    };
    Ok(Calculation {
        value: if value == 0.0 { 0.0 } else { value },
        unit,
    })
}

fn split_last_word(input: &str) -> (&str, &str) {
    let trimmed = input.trim_end();
    trimmed
        .rsplit_once(char::is_whitespace)
        .unwrap_or(("", trimmed))
}

struct Parser<'a> {
    input: &'a str,
    offset: usize,
}

impl Parser<'_> {
    fn remaining(&self) -> &str {
        &self.input[self.offset..]
    }

    fn peek(&mut self) -> Option<char> {
        let remaining = self.input[self.offset..].trim_start();
        self.offset = self.input.len() - remaining.len();
        remaining.chars().next()
    }

    fn invalid(&self) -> CalcError {
        CalcError::InvalidExpression {
            offset: self.offset,
        }
    }

    fn expression(&mut self, minimum_binding: u8, depth: usize) -> Result<f64, CalcError> {
        if depth == MAX_EXPRESSION_DEPTH {
            return Err(CalcError::TooDeep);
        }
        let mut left = match self.peek() {
            Some(sign @ ('+' | '-' | '−')) => {
                self.offset += sign.len_utf8();
                let operand = self.expression(5, depth + 1)?;
                if sign == '+' { operand } else { -operand }
            }
            Some('(') => {
                self.offset += 1;
                let value = self.expression(0, depth + 1)?;
                if self.peek() != Some(')') {
                    return Err(self.invalid());
                }
                self.offset += 1;
                value
            }
            Some('0'..='9' | '.') => self.number()?,
            _ => return Err(self.invalid()),
        };

        while let Some(operator) = self.peek() {
            let (left_binding, right_binding) = match operator {
                '+' | '-' | '−' => (1, 2),
                '*' | '×' | '/' | '÷' | '%' => (3, 4),
                '^' => (6, 5),
                _ => break,
            };
            if left_binding < minimum_binding {
                break;
            }

            self.offset += operator.len_utf8();
            let right = self.expression(right_binding, depth + 1)?;
            left = match operator {
                '+' => left + right,
                '-' | '−' => left - right,
                '*' | '×' => left * right,
                '/' | '÷' | '%' if right == 0.0 => return Err(CalcError::DivisionByZero),
                '/' | '÷' => left / right,
                '%' => left % right,
                '^' => left.powf(right),
                _ => unreachable!(),
            };
            left = finite(left)?;
        }
        Ok(left)
    }

    fn number(&mut self) -> Result<f64, CalcError> {
        let start = self.offset;
        self.digits();
        if self.take_byte(b'.') {
            self.digits();
        }
        if self.offset == start || &self.input[start..self.offset] == "." {
            return Err(CalcError::InvalidExpression { offset: start });
        }

        if matches!(self.input.as_bytes().get(self.offset), Some(b'e' | b'E')) {
            self.offset += 1;
            if matches!(self.input.as_bytes().get(self.offset), Some(b'+' | b'-')) {
                self.offset += 1;
            }
            let exponent_start = self.offset;
            self.digits();
            if self.offset == exponent_start {
                return Err(self.invalid());
            }
        }

        finite(
            self.input[start..self.offset]
                .parse()
                .map_err(|_| self.invalid())?,
        )
    }

    fn digits(&mut self) {
        while self
            .input
            .as_bytes()
            .get(self.offset)
            .is_some_and(u8::is_ascii_digit)
        {
            self.offset += 1;
        }
    }

    fn take_byte(&mut self, byte: u8) -> bool {
        if self.input.as_bytes().get(self.offset) == Some(&byte) {
            self.offset += 1;
            true
        } else {
            false
        }
    }
}

pub(crate) fn finite(value: f64) -> Result<f64, CalcError> {
    if value.is_finite() {
        Ok(value)
    } else {
        Err(CalcError::NonFiniteResult)
    }
}
