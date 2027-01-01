use std::{collections::HashSet, fmt};

use unicode_segmentation::UnicodeSegmentation;

mod json;
mod links;

/// Maximum UTF-8 length of a text transformation input.
pub const MAX_TEXT_INPUT_BYTES: usize = 1_048_576;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[non_exhaustive]
pub enum TextOperation {
    RemoveTracking,
    UnwrapUrl,
    Uppercase,
    Lowercase,
    TitleCase,
    SnakeCase,
    KebabCase,
    CamelCase,
    PascalCase,
    ConstantCase,
    UniqueLines,
    SortLines,
    PrettyJson,
    MinifyJson,
}

impl TextOperation {
    pub const ALL: &'static [Self] = &[
        Self::RemoveTracking,
        Self::UnwrapUrl,
        Self::Uppercase,
        Self::Lowercase,
        Self::TitleCase,
        Self::SnakeCase,
        Self::KebabCase,
        Self::CamelCase,
        Self::PascalCase,
        Self::ConstantCase,
        Self::UniqueLines,
        Self::SortLines,
        Self::PrettyJson,
        Self::MinifyJson,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::RemoveTracking => "Remove URL tracking",
            Self::UnwrapUrl => "Unwrap URL",
            Self::Uppercase => "Uppercase",
            Self::Lowercase => "Lowercase",
            Self::TitleCase => "Title case",
            Self::SnakeCase => "Snake case",
            Self::KebabCase => "Kebab case",
            Self::CamelCase => "Camel case",
            Self::PascalCase => "Pascal case",
            Self::ConstantCase => "Constant case",
            Self::UniqueLines => "Remove duplicate lines",
            Self::SortLines => "Sort lines",
            Self::PrettyJson => "Pretty-print JSON",
            Self::MinifyJson => "Minify JSON",
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum TextError {
    InputTooLong,
    OutputTooLong,
    InvalidUrl,
    InvalidRedirect,
    TooManyRedirects,
    InvalidJson { line: usize, column: usize },
    JsonTooDeep,
}

impl fmt::Display for TextError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InputTooLong => write!(f, "Text can contain up to {MAX_TEXT_INPUT_BYTES} bytes"),
            Self::OutputTooLong => f.write_str("The formatted output is too large"),
            Self::InvalidUrl => f.write_str("Enter one absolute HTTP or HTTPS URL"),
            Self::InvalidRedirect => {
                f.write_str("The redirect needs one absolute HTTP or HTTPS destination")
            }
            Self::TooManyRedirects => f.write_str("There are too many nested redirects"),
            Self::InvalidJson { line, column } => {
                write!(f, "Invalid JSON at line {line}, column {column}")
            }
            Self::JsonTooDeep => f.write_str("JSON nesting is too deep"),
        }
    }
}

impl std::error::Error for TextError {}

/// Applies a text operation and returns its copyable UTF-8 output.
///
/// Line operations compare whole lines case-sensitively, normalize CR and CRLF to LF,
/// and retain a final newline when present. URL operations accept one absolute
/// HTTP(S) URL and perform no network requests. JSON formatting preserves
/// token spelling, member order, and duplicate keys.
pub fn transform(operation: TextOperation, input: &str) -> Result<String, TextError> {
    if input.len() > MAX_TEXT_INPUT_BYTES {
        return Err(TextError::InputTooLong);
    }

    match operation {
        TextOperation::RemoveTracking => links::remove_tracking(input),
        TextOperation::UnwrapUrl => links::unwrap(input),
        TextOperation::Uppercase => Ok(input.to_uppercase()),
        TextOperation::Lowercase => Ok(input.to_lowercase()),
        TextOperation::UniqueLines | TextOperation::SortLines => {
            Ok(transform_lines(input, operation))
        }
        TextOperation::PrettyJson => json::format(input, true),
        TextOperation::MinifyJson => json::format(input, false),
        style => Ok(restyle(input, style)),
    }
}

fn transform_lines(input: &str, operation: TextOperation) -> String {
    let normalized;
    let input = if input.contains('\r') {
        normalized = input.replace("\r\n", "\n").replace('\r', "\n");
        normalized.as_str()
    } else {
        input
    };
    let mut lines: Vec<_> = input.lines().collect();
    if operation == TextOperation::SortLines {
        lines.sort_unstable();
    } else {
        let mut seen = HashSet::new();
        lines.retain(|line| seen.insert(*line));
    }
    let mut result = lines.join("\n");
    if input.ends_with('\n') {
        result.push('\n');
    }
    result
}

fn restyle(input: &str, style: TextOperation) -> String {
    let separator = match style {
        TextOperation::SnakeCase | TextOperation::ConstantCase => "_",
        TextOperation::KebabCase => "-",
        TextOperation::TitleCase => " ",
        _ => "",
    };
    let mut result = String::with_capacity(input.len());
    for (index, word) in words(input).enumerate() {
        if index > 0 {
            result.push_str(separator);
        }
        match style {
            TextOperation::ConstantCase => result.push_str(&word.to_uppercase()),
            TextOperation::PascalCase | TextOperation::TitleCase => capitalize(&mut result, word),
            TextOperation::CamelCase if index > 0 => capitalize(&mut result, word),
            _ => result.push_str(&word.to_lowercase()),
        }
    }
    result
}

fn capitalize(result: &mut String, word: &str) {
    let lower = word.to_lowercase();
    let mut graphemes = lower.graphemes(true);
    if let Some(first) = graphemes.next() {
        result.push_str(&first.to_uppercase());
        result.push_str(graphemes.as_str());
    }
}

fn words(input: &str) -> impl Iterator<Item = &str> {
    let mut start = None;
    let mut previous = None::<char>;
    let mut graphemes = input.grapheme_indices(true);

    std::iter::from_fn(move || {
        for (offset, grapheme) in graphemes.by_ref() {
            let first = grapheme.chars().next().unwrap();
            if !first.is_alphanumeric() {
                previous = None;
                if let Some(begin) = start.take() {
                    return Some(&input[begin..offset]);
                }
                continue;
            }

            let after_lowercase = previous.is_some_and(|c| c.is_lowercase() || c.is_numeric());
            let after_uppercase = previous.is_some_and(char::is_uppercase);
            let next_lowercase = input[offset + grapheme.len()..]
                .chars()
                .next()
                .is_some_and(char::is_lowercase);
            previous = Some(first);
            if first.is_uppercase() && (after_lowercase || after_uppercase && next_lowercase) {
                if let Some(begin) = start.replace(offset) {
                    return Some(&input[begin..offset]);
                }
            } else {
                start.get_or_insert(offset);
            }
        }
        start.take().map(|begin| &input[begin..])
    })
}
