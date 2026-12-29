//! Regression coverage for parser and runtime hardening limits.

use std::time::{Duration, Instant};

use tsp_runtime::core::date::{self, Components, Zone};
use tsp_runtime::core::regexp::{escape_units, Regex, RegexError};

#[test]
fn date_components_propagates_localtime_failure() {
    let components = Components {
        year: 1970,
        month_index: 0,
        day: 1,
        weekday: 0,
        hour: 0,
        minute: 0,
        second: 0,
        millisecond: 0,
    };

    assert_eq!(
        date::from_parts(&components, Zone::Local, |_, _, _, _, _, _| None),
        None
    );
}

#[test]
fn regexp_catastrophic_backtracking_exhausts_budget_without_hanging() {
    let pattern = Regex::compile("(a+)+b", "u").expect("compile pathological pattern");
    let text = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaac";
    let started = Instant::now();

    assert!(pattern.exec(text, 0).is_none());
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "pathological RegExp took {:?}; the engine must enforce a step budget",
        started.elapsed()
    );
}

#[test]
fn regexp_excessive_group_nesting_reports_a_parse_error() {
    let pattern = format!("{}a{}", "(".repeat(200), ")".repeat(200));

    assert!(matches!(
        Regex::compile(&pattern, "u"),
        Err(RegexError::Pattern(_))
    ));
}

#[test]
fn regexp_positions_are_utf16_code_units() {
    // The UTF-16 units are [0xD83D, 0xDE00, 0x0061]; `a` starts at unit 2.
    let regex = Regex::compile("a", "").expect("compile regexp");
    let matched = regex.exec("😀a", 0).expect("match after surrogate pair");
    assert_eq!((matched.start, matched.end), (2, 3));
    assert_eq!(matched.groups, vec![Some((2, 3))]);
    assert_eq!(matched.next_index, 3);

    let sticky = Regex::compile("a", "y").expect("compile sticky regexp");
    let matched = sticky
        .exec("😀a", 2)
        .expect("sticky match at UTF-16 offset");
    assert_eq!((matched.start, matched.end), (2, 3));
    assert_eq!(matched.groups, vec![Some((2, 3))]);
    assert_eq!(matched.next_index, 3);

    assert!(sticky.exec("😀a", 0).is_none());
}

#[test]
fn regexp_unicode_units_and_empty_advance_are_lossless() {
    let emoji = [0xD83D_u16, 0xDE00];
    let regex = Regex::compile("", "gu").expect("compile empty unicode regexp");
    let matched = regex
        .exec_utf16(&emoji, 1)
        .expect("empty match at low surrogate");
    assert_eq!((matched.start, matched.end), (0, 0));
    assert_eq!(matched.next_index, 2);

    let lone = [0xD83D_u16];
    let literal = Regex::compile("\\uD83D", "").expect("compile lone surrogate");
    let matched = literal.exec_utf16(&lone, 0).expect("match lone surrogate");
    assert_eq!((matched.start, matched.end), (0, 1));
}

#[test]
fn regexp_surface_features_and_rejection_are_deterministic() {
    let regex =
        Regex::compile("(?<word>[a-z]+)-\\k<word>", "di").expect("named groups and backreferences");
    let matched = regex.exec("AbC-AbC", 0).expect("backreference match");
    assert_eq!((matched.start, matched.end), (0, 7));
    assert_eq!(matched.groups[1], Some((0, 3)));

    assert!(Regex::compile("(?=a)a", "").unwrap().exec("a", 0).is_some());
    assert!(Regex::compile("(?<=a)b", "")
        .unwrap()
        .exec("ab", 0)
        .is_some());
    assert!(Regex::compile("\\x41\\u0042", "")
        .unwrap()
        .exec("AB", 0)
        .is_some());
    assert!(Regex::compile("\\u{1F600}", "u")
        .unwrap()
        .exec("😀", 0)
        .is_some());

    for (pattern, flags) in [
        ("a", "uu"),
        ("a", "uv"),
        ("\\x4", ""),
        ("\\u12", ""),
        ("(?q:a)", ""),
        ("\\q", ""),
        (r"\q{ab}", "v"),
    ] {
        assert!(
            Regex::compile(pattern, flags).is_err(),
            "expected deterministic rejection for /{pattern}/{flags}"
        );
    }
}

#[test]
fn regexp_case_folding_duplicate_names_and_v_sets() {
    assert!(Regex::compile("k", "i").unwrap().exec("K", 0).is_none());
    assert!(Regex::compile("k", "iu").unwrap().exec("K", 0).is_some());
    assert!(Regex::compile("\\w", "iu").unwrap().exec("ſ", 0).is_some());
    assert!(Regex::compile("[k]", "i").unwrap().exec("K", 0).is_none());
    assert!(Regex::compile("[k]", "iu").unwrap().exec("K", 0).is_some());

    let a = Regex::compile("(?<x>a)|(?<x>b)", "u").unwrap();
    assert!(a.exec("a", 0).is_some());
    assert!(a.exec("b", 0).is_some());
    assert!(Regex::compile("(?<x>a)(?<x>b)", "u").is_err());

    let intersection = Regex::compile("[[a-z]&&[^aeiou]]", "v").unwrap();
    assert!(intersection.exec("b", 0).is_some());
    assert!(intersection.exec("a", 0).is_none());
    let subtraction = Regex::compile("[[a-z]--[aeiou]]", "v").unwrap();
    assert!(subtraction.exec("b", 0).is_some());
    assert!(subtraction.exec("a", 0).is_none());
}

#[test]
fn regexp_simple_case_folding_is_distinct_from_legacy_canonicalization() {
    for (pattern, input, legacy, unicode) in [
        ("i", "İ", false, false),
        ("i", "ı", false, false),
        ("ß", "ẞ", false, true),
        ("ß", "SS", false, false),
        ("k", "K", false, true),
        ("s", "ſ", false, true),
        ("Σ", "σ", true, true),
        ("Σ", "ς", true, true),
        ("σ", "ς", true, true),
        ("Б", "б", true, true),
        ("Ꭰ", "ꭰ", true, true),
        ("𐐀", "𐐨", false, true),
        ("𑢠", "𑣀", false, true),
        ("𞤀", "𞤢", false, true),
    ] {
        for (flags, expected) in [("i", legacy), ("iu", unicode), ("iv", unicode)] {
            for (pattern, input) in [(pattern, input), (input, pattern)] {
                let regex = Regex::compile(&format!("^{pattern}$"), flags).unwrap();
                assert_eq!(
                    regex.exec(input, 0).is_some(),
                    expected,
                    "/^{pattern}$/{flags} against {input:?}"
                );
            }
        }
    }
}

#[test]
fn regexp_round7_long_scans_properties_and_v_syntax() {
    let mut long = "a".repeat(1_000_000);
    long.push('z');
    assert_eq!(
        Regex::compile("z", "")
            .unwrap()
            .exec(&long, 0)
            .unwrap()
            .start,
        1_000_000
    );
    let mut digits = "a".repeat(1_000_000);
    digits.push('7');
    assert_eq!(
        Regex::compile(r"\d", "")
            .unwrap()
            .exec(&digits, 0)
            .unwrap()
            .start,
        1_000_000
    );
    assert!(Regex::compile(r"\p{Letter}", "u")
        .unwrap()
        .exec("é", 0)
        .is_some());
    assert!(Regex::compile(r"\p{L}", "u")
        .unwrap()
        .exec("é", 0)
        .is_some());
    assert!(Regex::compile(r"\p{Basic_Emoji}", "v")
        .unwrap()
        .exec("😀", 0)
        .is_some());
    assert!(Regex::compile(r"\P{ASCII}", "u")
        .unwrap()
        .exec("é", 0)
        .is_some());
    assert!(Regex::compile(r"\p{Definitely_Not_A_Property}", "u").is_err());
    assert!(Regex::compile(r"[\p{ASCII}&&\p{Letter}]", "v")
        .unwrap()
        .exec("A", 0)
        .is_some());
    assert!(Regex::compile(r"[-a]", "v").is_err());
    assert!(Regex::compile(r"[a-]", "v").is_err());
    assert!(Regex::compile(r"[|a]", "v").is_err());
    for pattern in [
        r"[!!]", r"[##]", r"[$$]", r"[%%]", r"[**]", r"[++]", r"[,,]", r"[..]", r"[::]", r"[;;]",
        r"[<<]", r"[==]", r"[>>]", r"[??]", r"[@@]", r"[a^^]", r"[``]", r"[~~]",
    ] {
        assert!(
            Regex::compile(pattern, "v").is_err(),
            "expected /{pattern}/v to reject"
        );
    }
    assert!(Regex::compile(r"[\-a]", "v")
        .unwrap()
        .exec("-", 0)
        .is_some());
    assert!(Regex::compile(r"[a-z]", "v")
        .unwrap()
        .exec("m", 0)
        .is_some());
    assert_eq!(
        Regex::compile(r"[\q{ab|cd}]", "v")
            .unwrap()
            .exec("ab", 0)
            .unwrap()
            .end,
        2
    );
    assert!(Regex::compile(r"[\q{ab|cd}&&\q{ab|ef}]", "v")
        .unwrap()
        .exec("ab", 0)
        .is_some());
    assert!(Regex::compile(r"[\q{ab|cd}&&\q{ab|ef}]", "v")
        .unwrap()
        .exec("cd", 0)
        .is_none());
    let subtraction = Regex::compile(r"[\q{ab|cd}--\q{cd}]", "v").unwrap();
    assert!(subtraction.exec("ab", 0).is_some());
    assert!(subtraction.exec("cd", 0).is_none());
    assert!(Regex::compile(r"[^\q{ab}]", "v").is_err());
}

#[test]
fn regexp_escape_matches_tc39_edges() {
    assert_eq!(
        String::from_utf16(&escape_units(&[b'a' as u16])).unwrap(),
        r"\x61"
    );
    assert_eq!(
        String::from_utf16(&escape_units(&[b'-' as u16])).unwrap(),
        r"\x2d"
    );
    assert_eq!(
        String::from_utf16(&escape_units(&[b'\n' as u16])).unwrap(),
        r"\n"
    );
    assert_eq!(
        String::from_utf16(&escape_units(&[0x2028])).unwrap(),
        r"\u2028"
    );
    assert_eq!(
        String::from_utf16(&escape_units(&[0xD800])).unwrap(),
        r"\ud800"
    );
    assert_eq!(
        String::from_utf16(&escape_units(&[0xD83D, 0xDE00])).unwrap(),
        "😀"
    );
    assert_eq!(String::from_utf16(&escape_units(&[])).unwrap(), "");
}

#[test]
fn date_rejects_large_day_before_integer_truncation() {
    let components = Components {
        year: 2024,
        month_index: 0,
        day: i32::MAX,
        weekday: 0,
        hour: 0,
        minute: 0,
        second: 0,
        millisecond: 0,
    };

    assert!(!date::valid_components(&components));
    assert_eq!(
        date::from_parts(&components, Zone::Utc, |_, _, _, _, _, _| None),
        None
    );
}
