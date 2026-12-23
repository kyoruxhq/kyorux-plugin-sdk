use super::*;

#[test]
fn rejects_unknown_fields_and_ambiguous_bodies() {
    for (extra, expected) in [
        ("typo: 2", "typo"),
        ("body: a, body_base64: YQ==", "body_base64"),
        ("body_base64: $", "body_base64"),
    ] {
        let source =
            format!("name: a\nconfig: {{}}\nrequests: [{{method: POST, path: /, {extra}}}]");
        let err = case::parse(&source).err().unwrap().to_string();
        assert!(err.contains(expected), "{err}");
    }
}

#[test]
fn request_ids_must_repeat_and_other_values_stay_literal() {
    let lua = "0123456789abcdef0123456789abcdef";
    let rust = "fedcba9876543210fedcba9876543210";
    let snapshot = |id: &str, copy: &str| wire::Message {
        headers: vec![
            ("x-kong-request-id".into(), id.as_bytes().to_vec()),
            ("x-copy".into(), copy.as_bytes().to_vec()),
        ],
        body: format!(r#"{{"request_id":"{id}"}}"#).into_bytes(),
        ..Default::default()
    };
    let a = snapshot(lua, lua);
    let b = snapshot(rust, rust);
    assert_eq!(
        matching::normalized(&a, &[], (0, 0)),
        matching::normalized(&b, &[], (0, 0))
    );
    assert_ne!(
        matching::normalized(&a, &[], (0, 0)),
        matching::normalized(&snapshot(rust, lua), &[], (0, 0))
    );
}

#[test]
fn values_are_cut_on_character_boundaries() {
    assert_eq!(matching::cut(&"é".repeat(220)).chars().count(), 200);
}

#[test]
fn undeclared_stub_cannot_pass_as_a_service_outage() {
    let source = r#"
name: typo
config: {url: "${stubs.misspelled}/verify"}
requests: [{method: GET, path: /}]
"#;
    let err = case::parse(source).err().expect("undeclared stub");
    assert!(err.to_string().contains("misspelled"));
}

#[test]
fn messages_preserve_targets_binary_data_and_duplicate_noise_headers() {
    fn snapshot(target: &str, body: &[u8], dates: usize) -> Fields {
        let call = wire::Message {
            target: target.into(),
            method: "POST".into(),
            headers: vec![("Date".into(), b"different".to_vec()); dates],
            body: body.to_vec(),
            ..Default::default()
        };
        matching::normalized(
            &wire::Message::default(),
            &[("stubs.auth".into(), vec![call])],
            (1, 2),
        )
    }
    assert_eq!(
        snapshot("/", br#"{"b":1,"a":2}"#, 1),
        snapshot("/", br#"{ "a":2, "b":1 }"#, 1)
    );
    assert_ne!(snapshot("/", b"1", 1), snapshot("/", br#""1""#, 1));
    assert_ne!(snapshot("/", b"\xff", 1), snapshot("/", b"\xfe", 1));
    assert_ne!(snapshot("/%2F", b"", 1), snapshot("//", b"", 1));
    assert_ne!(snapshot("/", b"", 2), snapshot("/", b"", 1));
}
