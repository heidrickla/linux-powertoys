use proptest::{prelude::*, test_runner::RngSeed};

use crate::{
    CalcError, MAX_CALC_INPUT_BYTES, MAX_TEXT_INPUT_BYTES, TextError, TextOperation::*, calculate,
    transform,
};

#[test]
fn arithmetic_precedence_and_notation() {
    let examples = [
        ("2^10", 1_024.0),
        ("(24+8)*3", 96.0),
        ("2^3^2", 512.0),
        ("-2^2", -4.0),
        ("(-2)^2", 4.0),
        ("2^-3^2", 1.0 / 512.0),
        ("2^-3*4", 0.5),
        ("1−2×3÷4", -0.5),
        ("8 % 3 + 1", 3.0),
        ("12. + .5 - 2.5e+0", 10.0),
        ("2e-3 * 1E3", 2.0),
        ("2\u{2003}+\u{2002}2", 4.0),
    ];
    for (input, expected) in examples {
        let result = calculate(input).unwrap();
        assert_eq!(result.unit, None);
        assert_eq!(result.value, expected, "{input}");
    }
    assert_eq!(calculate("-0").unwrap().to_string(), "0");
    assert_eq!(calculate("1e15").unwrap().to_string(), "1e15");
}

#[test]
fn requested_conversions_and_units() {
    let examples = [
        ("512 MiB to GB", 0.536870912, "GB"),
        ("72 F to C", 22.22222222222222, "°C"),
        ("10 km to mi", 6.2137119223733395, "mi"),
        ("2.5 Gbps to MB/s", 312.5, "MB/s"),
        ("90 min to h", 1.5, "h"),
        ("(20+12) °F to K", 273.15, "K"),
        ("-459.67 F to K", 0.0, "K"),
        ("-273.15 C to K", 0.0, "K"),
        ("0 K to C", -273.15, "°C"),
        ("10 MB to Mb", 80.0, "Mbit"),
        ("3MiB\u{00a0}TO\tKiB", 3_072.0, "KiB"),
        ("1e308 GB to TB", 1e305, "TB"),
    ];
    for (input, expected, unit) in examples {
        let result = calculate(input).unwrap();
        assert_eq!(result.unit, Some(unit), "{input}");
        assert!(
            (result.value - expected).abs() <= expected.abs() * 1e-14,
            "{input} returned {result}, expected {expected}"
        );
    }
    assert_eq!(calculate("90 min to h").unwrap().to_string(), "1.5 h");
    assert_eq!(
        calculate("2.5 Gbps to MB/s").unwrap().to_string(),
        "312.5 MB/s"
    );
}

#[test]
fn calculator_errors_and_limits() {
    for input in [
        "", "1+", "()", "1e-", "2**3", "2+pi", "1.2.3", "٣", "2 (3)", "1 km to", "2; 3", "4 5",
        "4🙂", ".",
    ] {
        assert!(
            matches!(calculate(input), Err(CalcError::InvalidExpression { .. })),
            "{input}"
        );
    }
    assert_eq!(
        calculate("2×🙂"),
        Err(CalcError::InvalidExpression { offset: 3 })
    );
    assert_eq!(calculate("10 km to wat"), Err(CalcError::UnknownUnit));
    assert_eq!(
        calculate("1 MiB to Mbps"),
        Err(CalcError::IncompatibleUnits)
    );
    assert_eq!(calculate("-1 K to C"), Err(CalcError::BelowAbsoluteZero));
    assert_eq!(calculate("4/(-0)"), Err(CalcError::DivisionByZero));
    assert_eq!(calculate("7 % 0"), Err(CalcError::DivisionByZero));
    for input in ["1e999", "1e300^2", "(-1)^0.5"] {
        assert_eq!(calculate(input), Err(CalcError::NonFiniteResult), "{input}");
    }
    let accepted = format!("{}1{}", "(".repeat(63), ")".repeat(63));
    let rejected = format!("({accepted})");
    assert_eq!(calculate(&accepted).unwrap().value, 1.0);
    assert_eq!(calculate(&rejected), Err(CalcError::TooDeep));
    let input = format!("{}1", " ".repeat(MAX_CALC_INPUT_BYTES - 1));
    assert_eq!(calculate(&input).unwrap().value, 1.0);
    assert_eq!(calculate(&(input + " ")), Err(CalcError::InputTooLong));
}

#[test]
fn text_catalog_and_unicode_styles() {
    let catalog = crate::TextOperation::ALL;
    assert_eq!(catalog.len(), 14);
    assert_eq!(
        catalog
            .iter()
            .map(|operation| operation.label())
            .collect::<std::collections::HashSet<_>>()
            .len(),
        catalog.len()
    );
    for (operation, expected) in [
        (TitleCase, "Http Server Cafe\u{301} 世界"),
        (SnakeCase, "http_server_cafe\u{301}_世界"),
        (KebabCase, "http-server-cafe\u{301}-世界"),
        (CamelCase, "httpServerCafe\u{301}世界"),
        (PascalCase, "HttpServerCafe\u{301}世界"),
        (ConstantCase, "HTTP_SERVER_CAFE\u{301}_世界"),
    ] {
        assert_eq!(
            transform(operation, "HTTPServer/cafe\u{301} 🏕 世界").unwrap(),
            expected
        );
    }
    assert_eq!(transform(Uppercase, "Straße").unwrap(), "STRASSE");
    assert_eq!(transform(Lowercase, "ΟΣ").unwrap(), "ος");
    assert_eq!(transform(SnakeCase, " ___ 🏕 ").unwrap(), "");
}

#[test]
fn line_operations_preserve_order_and_normalize_newlines() {
    let input = "β\r\nb\rB\nb\n\nβ\n";
    assert_eq!(transform(UniqueLines, input).unwrap(), "β\nb\nB\n\n");
    assert_eq!(transform(SortLines, input).unwrap(), "\nB\nb\nb\nβ\nβ\n");
    assert_eq!(transform(UniqueLines, "\n\n").unwrap(), "\n");
    assert_eq!(transform(SortLines, "").unwrap(), "");
    assert_eq!(transform(UniqueLines, "b\nb\na").unwrap(), "b\na");
}

#[test]
fn tracking_cleanup_preserves_raw_url_parts_and_signed_links() {
    let input =
        "HTTPS://Example.TEST/%2fa?%75tm_source=y&keep=x%20z&gClId=1&keep=%2f+#utm_medium=frag";
    let expected = "HTTPS://Example.TEST/%2fa?keep=x%20z&keep=%2f+#utm_medium=frag";
    assert_eq!(transform(RemoveTracking, input).unwrap(), expected);
    assert_eq!(
        transform(RemoveTracking, "https://example.test?utm_campaign=foo#view").unwrap(),
        "https://example.test#view"
    );
    for signed in [
        "https://example.test/a?X-Amz-Signature=sample&utm_source=x&X-Amz-Credential=fake%2F2026",
        "https://example.test/a?utm_source=x&%73ig=sample",
        "https://example.test/a?utm_source=x&Key-Pair-Id=sample&Policy=sample",
        "https://example.test/a?utm_source=x;sig=sample",
        "https://user@example.test/a?utm_source=x",
        "https://example.test/a?token=sample&utm_source=x",
    ] {
        assert_eq!(transform(RemoveTracking, signed).unwrap(), signed);
    }
    for invalid in [
        "ftp://example.test",
        "https:///example.test",
        "https://exa mple.test",
        "https://",
        "http://exa\\mple.test",
    ] {
        assert_eq!(
            transform(RemoveTracking, invalid),
            Err(TextError::InvalidUrl)
        );
    }
}

#[test]
fn unwrap_recognized_links_without_fetching_or_reencoding() {
    let destination = "HTTPS://Example.TEST/a%2fb?sig=sample&keep=%2f+#view";
    let wrap = |base: &str, key: &str, target: &str| {
        let query: String = url::form_urlencoded::Serializer::new(String::new())
            .append_pair(key, target)
            .finish();
        format!("{base}?{query}")
    };
    let wrapped = wrap("https://www.google.com/url", "q", destination);
    assert_eq!(transform(UnwrapUrl, &wrapped).unwrap(), destination);
    assert_eq!(
        transform(
            UnwrapUrl,
            &wrap("https://duckduckgo.com/l/", "uddg", &wrapped)
        )
        .unwrap(),
        destination
    );
    assert_eq!(
        transform(
            UnwrapUrl,
            &wrap(
                "https://nam12.safelinks.protection.outlook.com/",
                "url",
                destination
            )
        )
        .unwrap(),
        destination
    );
    assert_eq!(
        transform(
            UnwrapUrl,
            &wrap("https://l.facebook.com/l.php", "u", destination)
        )
        .unwrap(),
        destination
    );
    assert_eq!(
        transform(
            UnwrapUrl,
            &wrap("https://www.youtube.com/redirect", "q", destination)
        )
        .unwrap(),
        destination
    );

    let plain = "https://www.google.com.example.test/url?q=https://another.test/";
    assert_eq!(transform(UnwrapUrl, plain).unwrap(), plain);
    for invalid in [
        "https://www.google.com/url?q=javascript:abc",
        "https://www.google.com/url?q=https%3A%2F%2Fx.test&url=https%3A%2F%2Fy.test",
        "https://www.google.com/url?x=1",
        "https://www.google.com/url?q=%2Finternal",
    ] {
        assert_eq!(
            transform(UnwrapUrl, invalid),
            Err(TextError::InvalidRedirect)
        );
    }

    let mut nested = destination.to_owned();
    for _ in 0..8 {
        nested = wrap("https://www.google.com/url", "q", &nested);
    }
    assert_eq!(transform(UnwrapUrl, &nested).unwrap(), destination);
    nested = wrap("https://www.google.com/url", "q", &nested);
    assert_eq!(
        transform(UnwrapUrl, &nested),
        Err(TextError::TooManyRedirects)
    );
}

#[test]
fn json_formatting_preserves_lexical_data_and_bounds_output() {
    let input =
        r#" { "z" : 1E+2000, "z" : "  [ \" , \u03bb \\ ] ", "a": [ true , null, {}, [] ] } "#;
    let minified = r#"{"z":1E+2000,"z":"  [ \" , \u03bb \\ ] ","a":[true,null,{},[]]}"#;
    assert_eq!(transform(MinifyJson, input).unwrap(), minified);
    assert_eq!(
        transform(MinifyJson, &transform(PrettyJson, input).unwrap()).unwrap(),
        minified
    );
    assert_eq!(
        transform(PrettyJson, r#"{"z":[1,2],"a":{}}"#).unwrap(),
        "{\n  \"z\": [\n    1,\n    2\n  ],\n  \"a\": {}\n}"
    );
    assert_eq!(transform(PrettyJson, " [   ] ").unwrap(), "[]");
    assert_eq!(transform(PrettyJson, " \"x y\" ").unwrap(), "\"x y\"");
    for invalid in [
        "[1,]",
        "[01]",
        "true false",
        "{\"x\":}",
        "\"\\v\"",
        "{}x",
        "\u{a0}[]",
    ] {
        assert!(
            matches!(
                transform(PrettyJson, invalid),
                Err(TextError::InvalidJson { .. })
            ),
            "{invalid}"
        );
    }

    let max_depth = format!("{}0{}", "[".repeat(64), "]".repeat(64));
    assert_eq!(transform(MinifyJson, &max_depth).unwrap(), max_depth);
    let too_deep = format!("[{max_depth}]");
    assert_eq!(
        transform(PrettyJson, &too_deep),
        Err(TextError::JsonTooDeep)
    );
    assert_eq!(
        transform(MinifyJson, &too_deep),
        Err(TextError::JsonTooDeep)
    );

    let long = format!(
        "{}{}0{}",
        "[".repeat(64),
        "0,".repeat(70_000),
        "]".repeat(64)
    );
    assert_eq!(transform(PrettyJson, &long), Err(TextError::OutputTooLong));
    assert_eq!(transform(MinifyJson, &long).unwrap(), long);
}

#[test]
fn text_limit_is_counted_in_utf8_bytes() {
    let input = "é".repeat(MAX_TEXT_INPUT_BYTES / 2);
    assert_eq!(transform(Lowercase, &input).unwrap(), input);
    assert_eq!(
        transform(Lowercase, &(input + "a")),
        Err(TextError::InputTooLong)
    );
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 128,
        failure_persistence: None,
        rng_seed: RngSeed::Fixed(905_041),
        ..ProptestConfig::default()
    })]

    #[test]
    fn arithmetic_matches_integer_reference(a in -1000i64..1000, b in -1000i64..1000, c in -1000i64..1000) {
        let input = format!("({a}+{b})*{c} - ({a})^2");
        let expected = ((a + b) * c - a * a) as f64;
        prop_assert_eq!(calculate(&input).unwrap().value, expected);
    }

    #[test]
    fn distance_conversion_round_trips(value in -1e9_f64..1e9_f64) {
        let miles = calculate(&format!("{value} km to mi")).unwrap().value;
        let result = calculate(&format!("{miles} mi to km")).unwrap().value;
        prop_assert!((result - value).abs() <= value.abs() * 1e-14);
    }

    #[test]
    fn json_formatters_are_idempotent_and_preserve_values(pairs in proptest::collection::vec((any::<String>(), any::<i64>()), 0..16)) {
        let original = serde_json::to_string(&pairs).unwrap();
        let pretty = transform(PrettyJson, &original).unwrap();
        let compact = transform(MinifyJson, &pretty).unwrap();
        let recovered: Vec<(String, i64)> = serde_json::from_str(&pretty).unwrap();
        prop_assert_eq!(recovered, pairs);
        prop_assert_eq!(&compact, &original);
        prop_assert_eq!(transform(PrettyJson, &pretty).unwrap(), pretty);
        prop_assert_eq!(transform(MinifyJson, &compact).unwrap(), compact);
    }

    #[test]
    fn line_transforms_are_idempotent(lines in proptest::collection::vec(any::<String>(), 0..24)) {
        let input = lines.join("\r\n");
        for operation in [UniqueLines, SortLines] {
            let output = transform(operation, &input).unwrap();
            prop_assert_eq!(transform(operation, &output).unwrap(), output);
        }
    }

    #[test]
    fn cleanup_preserves_arbitrary_encoded_query_values(value in any::<String>()) {
        let encoded: String = url::form_urlencoded::byte_serialize(value.as_bytes()).collect();
        let clean = format!("https://example.test/p?keep={encoded}&valid=2#preview");
        let with_tracking = format!("https://example.test/p?keep={encoded}&utm_source=site&valid=2#preview");
        let output = transform(RemoveTracking, &with_tracking).unwrap();
        prop_assert_eq!(&output, &clean);
        prop_assert_eq!(transform(RemoveTracking, &output).unwrap(), clean);
    }

    #[test]
    fn arbitrary_expression_is_finite_or_an_error(
        input in prop_oneof![any::<String>(), (280u16..370).prop_map(|exponent| format!("1e{exponent}"))],
    ) {
        if let Ok(result) = calculate(&input) {
            prop_assert!(result.value.is_finite());
        }
    }
}
