use serde_json::value::RawValue;

use super::TextError;

const MAX_JSON_DEPTH: usize = 64;
const MAX_PRETTY_BYTES: usize = 8 * 1_048_576;

pub(super) fn format(input: &str, pretty: bool) -> Result<String, TextError> {
    serde_json::from_str::<&RawValue>(input).map_err(|error| TextError::InvalidJson {
        line: error.line(),
        column: error.column(),
    })?;

    let mut chars = input.chars().peekable();
    let mut result = String::with_capacity(input.len());
    let mut quoted = false;
    let mut escaped = false;
    let mut depth = 0;
    let mut previous = None;

    while let Some(c) = chars.next() {
        if quoted {
            result.push(c);
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = false;
            }
            continue;
        }
        if is_json_whitespace(c) {
            continue;
        }

        match c {
            '[' | '{' => {
                depth += 1;
                if depth > MAX_JSON_DEPTH {
                    return Err(TextError::JsonTooDeep);
                }
            }
            ']' | '}' => {
                depth -= 1;
                if pretty && !matches!(previous, Some('[' | '{')) {
                    indent(&mut result, depth);
                }
            }
            '"' => quoted = true,
            _ => {}
        }
        result.push(c);

        if pretty {
            match c {
                '[' | '{' => {
                    while chars.peek().is_some_and(|c| is_json_whitespace(*c)) {
                        chars.next();
                    }
                    if !matches!(chars.peek(), Some(']' | '}')) {
                        indent(&mut result, depth);
                    }
                }
                ',' => indent(&mut result, depth),
                ':' => result.push(' '),
                _ => {}
            }
            if result.len() > MAX_PRETTY_BYTES {
                return Err(TextError::OutputTooLong);
            }
        }
        previous = Some(c);
    }
    Ok(result)
}

fn is_json_whitespace(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn indent(output: &mut String, depth: usize) {
    output.push('\n');
    output.extend(std::iter::repeat_n(' ', 2 * depth));
}
