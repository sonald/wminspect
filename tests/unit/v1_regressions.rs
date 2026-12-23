//! Defects of the v1 DSL that have been fixed, and the v1 formats that must not move.

use std::fs;
use std::path::{Path, PathBuf};

use wminspect::core::types::{Attributes, Geometry, MapState, Window};
use wminspect::dsl::filter::{
    Filter, FilterItem, Op, Token, parse_rule_text_with_diagnostics, scan_tokens,
};
use wminspect::dsl::sheets::{SheetFormat, decode_sheet};

fn window(name: &str) -> Window {
    Window {
        id: 0x8a00012,
        name: name.to_string(),
        attrs: Attributes {
            override_redirect: false,
            map_state: MapState::Viewable,
        },
        geom: Geometry {
            x: -5,
            y: 0,
            width: 800,
            height: 600,
        },
        valid: true,
    }
}

fn keeps(rule: &str, window: &Window) -> bool {
    let mut filter = Filter::new();
    filter
        .extend_with(rule, SheetFormat::Plain)
        .unwrap_or_else(|err| panic!("{rule}: {:?}", err.errors));
    filter.apply_to(window)
}

fn errors(rule: &str) -> String {
    match Filter::new().extend_with(rule, SheetFormat::Plain) {
        Ok(_) => panic!("{rule} was accepted"),
        Err(err) => err.errors.join("; "),
    }
}

fn fixtures() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/v1");
    let mut rules: Vec<_> = fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "rule"))
        .collect();
    rules.sort();
    assert_eq!(rules.len(), 6);
    rules
}

/// The fixtures were compiled by the last release that only knew v1.
#[test]
fn compiled_v1_sheets_keep_their_bytes_and_meaning() {
    for rule in fixtures() {
        let items = decode_sheet(&rule).unwrap();
        for extension in ["json", "bin"] {
            let compiled = rule.with_extension(extension);
            assert_eq!(decode_sheet(&compiled).unwrap(), items, "{compiled:?}");
        }
        assert_eq!(
            serde_json::to_vec(&items).unwrap(),
            fs::read(rule.with_extension("json")).unwrap()
        );
        assert_eq!(
            bincode::serialize(&items).unwrap(),
            fs::read(rule.with_extension("bin")).unwrap()
        );
    }
}

#[test]
fn patterns_keep_their_case() {
    let chrome = window("Release notes - Google Chrome");
    assert!(keeps("name=*Chrome*", &chrome));
    assert!(!keeps("name=*chrome*", &chrome));
    // Keywords, field names and enumerated values still ignore case.
    assert!(keeps(
        "ALL(Name=*Chrome*, Attrs.Map_State=VIEWABLE): FILTER",
        &chrome
    ));
}

#[test]
fn quoted_strings_end_at_their_own_quote() {
    assert!(keeps(r#"name="it's here""#, &window("it's here")));
    assert!(keeps(r#"name='say \'hi\''"#, &window("say 'hi'")));
    assert!(keeps(r#"name="a \"b\" c""#, &window(r#"a "b" c"#)));
    assert!(errors("name='never closed").contains("unterminated"));
}

#[test]
fn a_comment_may_follow_an_unquoted_value() {
    assert!(keeps("name=*here* # why\n", &window("it is here")));
    assert!(keeps(
        "geom.width>=400 # wide\n; name=*x*  # and named x",
        &window("x")
    ));
    // '#' inside a word is part of the value.
    assert!(keeps("name=issue#42", &window("issue#42")));
}

#[test]
fn an_operator_at_the_end_of_input_is_not_dropped() {
    let tokens: Vec<Token> = scan_tokens("geom.x>").into_iter().collect();
    assert_eq!(tokens[3], Token::OP(Op::GT));
    let tokens: Vec<Token> = scan_tokens("geom.x<").into_iter().collect();
    assert_eq!(tokens[3], Token::OP(Op::LT));
}

#[test]
fn an_action_keyword_is_a_value_again_after_the_action() {
    let items = parse_rule_text_with_diagnostics("name=a: pin, name=filter: filter").unwrap();
    assert_eq!(items.len(), 2);
}

#[test]
fn unsupported_comparisons_are_diagnosed_instead_of_panicking() {
    for rule in [
        "name>foo",
        "attrs.map_state>=viewable",
        "attrs.override_redirect<true",
        "id>0x8a0*",
        "id=nonsense",
        "geom.width>=40000",
    ] {
        assert!(!errors(rule).is_empty(), "{rule}");
    }
}

#[test]
fn a_damaged_compiled_sheet_is_rejected_instead_of_panicking() {
    for (pred, matcher) in [
        (r#"{"Geom":"depth"}"#, r#"{"IntegralValue":1}"#),
        (r#"{"Attr":"colour"}"#, r#"{"BoolValue":true}"#),
        (r#"{"Attr":"map_state"}"#, r#"{"BoolValue":true}"#),
    ] {
        let sheet = format!(
            r#"[{{"action":"FilterOut","rule":{{"Not":{{"Single":{{"pred":{pred},"op":"Eq","matcher":{matcher}}}}}}}}}]"#
        );
        // Well-formed for serde, meaningless for the filter.
        serde_json::from_str::<Vec<FilterItem>>(&sheet).unwrap();
        assert!(
            Filter::new()
                .extend_with(&sheet, SheetFormat::Json)
                .is_err(),
            "{sheet}"
        );
    }
}

#[test]
fn every_operator_works_on_window_ids() {
    let w = window("w");
    assert!(keeps("id=0x8a000??", &w));
    assert!(keeps("id=0x8A000??", &w));
    assert!(!keeps("id<>0x8a000??", &w));
    assert!(keeps("id<>0x8b000??", &w));
    assert!(keeps("id=0x8a00012", &w));
    assert!(!keeps("id<>0x8a00012", &w));
    assert!(keeps("all(id>0x100, id<=0x8a00012)", &w));
}

#[test]
fn negative_bounds_do_not_wrap_around() {
    let w = window("w");
    assert!(keeps("geom.width>-1", &w));
    assert!(!keeps("geom.height<-1", &w));
    assert!(keeps("geom.x>-100", &w));
}
