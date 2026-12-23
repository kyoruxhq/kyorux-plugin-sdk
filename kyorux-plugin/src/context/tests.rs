use super::*;

#[test]
fn packed_reads_distinguish_absent_empty_and_binary_fields() {
    let plan = Plan {
        reads: vec![
            Read::Header("absent".into()),
            Read::Header("empty".into()),
            Read::Body,
        ],
        rules: vec![],
    };
    let snapshot = Snapshot::Packed(vec![
        255, 255, 255, 255, // absent
        0, 0, 0, 0, // empty
        2, 0, 0, 0, 0, 255, // binary body
    ]);
    let ctx = Ctx::new(plan.into(), Some(snapshot));
    assert_eq!(ctx.request().header("absent").unwrap(), None);
    assert_eq!(ctx.request().header("Empty").unwrap().as_deref(), Some(""));
    assert_eq!(ctx.request().body().as_deref(), Some([0, 255].as_slice()));
}

#[test]
fn mask_preserves_reordered_and_repeated_changes() {
    let clear = |name: &str| Change::header(Target::Upstream, name, Action::Clear);
    let plan = Plan {
        reads: vec![],
        rules: vec![clear("a"), clear("b"), clear("c")],
    };
    let mut ctx = Ctx::new(plan.into(), None);
    for name in ["b", "a", "a", "dynamic", "c"] {
        ctx.upstream().clear_header(name);
    }
    let batch = ctx.finish();
    assert_eq!(batch.mask, 0b010);
    assert_eq!(
        batch.changes,
        [clear("a"), clear("a"), clear("dynamic"), clear("c")]
    );
}

#[test]
fn declared_query_host_and_invalid_header_are_read_from_the_snapshot() {
    let plan = Plan {
        reads: vec![Read::Query, Read::Host, Read::Header("key".into())],
        rules: vec![],
    };
    let snapshot = Snapshot::Packed(b"\x03\0\0\0a=b\x03\0\0\0api\x01\0\0\0\xff".to_vec());
    let ctx = Ctx::new(plan.into(), Some(snapshot));
    assert_eq!(ctx.request().query().as_deref(), Some("a=b"));
    assert_eq!(ctx.request().host(), "api");
    assert!(ctx.request().header("key").is_err());
    assert_eq!(
        ctx.request().header_bytes("KEY").as_deref(),
        Some(&[0xff][..])
    );
}

#[test]
fn mixed_rules_preserve_the_explicit_tail() {
    let plan = Plan {
        reads: vec![],
        rules: vec![
            Change::UpstreamPath("/a".into()),
            Change::ResponseStatus(201),
        ],
    };
    let mut ctx = Ctx::new(plan.into(), None);
    ctx.upstream().set_path("/a");
    ctx.upstream().set_body(&[255]);
    ctx.response().set_status(201);
    let batch = ctx.finish();
    assert_eq!(batch.mask, 1);
    assert_eq!(
        batch.changes,
        [Change::UpstreamBody(vec![255]), Change::ResponseStatus(201)]
    );
}

#[test]
#[should_panic(expected = "response-status is invalid in log")]
fn log_cannot_silently_discard_status_changes() {
    Ctx::for_log(Rc::default()).response().set_status(204);
}

#[test]
#[should_panic(expected = "header is invalid in log")]
fn log_cannot_silently_discard_header_changes() {
    Ctx::for_log(Rc::default()).response().clear_header("x-tag");
}
