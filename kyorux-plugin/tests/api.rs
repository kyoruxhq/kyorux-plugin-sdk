use kyorux_plugin::{TestCtx, prelude::*};

#[test]
fn header_is_case_insensitive() {
    let ctx = TestCtx::new([("ApiKey", "secret")]);
    assert_eq!(
        ctx.request().header("apikey").unwrap().as_deref(),
        Some("secret")
    );
    assert!(ctx.request().header("other").unwrap().is_none());
}

#[test]
fn exit_sets_json_message() {
    let Flow::Exit(response) = Flow::exit(401, "Unauthorized") else {
        panic!("expected a local response");
    };
    assert_eq!(response.status, 401);
    assert_eq!(response.body, br#"{"message":"Unauthorized"}"#);
    assert_eq!(
        response.headers,
        [(
            "content-type".into(),
            "application/json; charset=utf-8".into()
        )]
    );
}

#[test]
fn changes_are_recorded_in_order() {
    let mut ctx = TestCtx::new([]);
    ctx.upstream().set_header("x-user", "alice");
    ctx.response().add_header("vary", "accept");
    ctx.upstream().clear_header("x-user");
    ctx.upstream().set_method("PATCH");
    ctx.upstream().set_path("/resource");
    ctx.upstream().set_query("id=2%203");
    ctx.upstream().set_body(&[255, 0]);
    ctx.response().set_status(202);
    assert_eq!(
        ctx.changes(),
        [
            Change::header(Target::Upstream, "x-user", Action::Set("alice".into())),
            Change::header(Target::Response, "vary", Action::Add("accept".into())),
            Change::header(Target::Upstream, "x-user", Action::Clear),
            Change::UpstreamMethod("PATCH".into()),
            Change::UpstreamPath("/resource".into()),
            Change::UpstreamQuery("id=2%203".into()),
            Change::UpstreamBody(vec![255, 0]),
            Change::ResponseStatus(202),
        ]
    );
}

#[test]
fn repeated_headers_are_kept() {
    let ctx = TestCtx::new([("X-Tag", "first"), ("x-tag", "second")]);
    assert_eq!(
        ctx.request().header("x-tag").unwrap().as_deref(),
        Some("first")
    );
    assert_eq!(ctx.request().headers("x-tag").unwrap(), ["first", "second"]);
    ctx.response().add_header("set-cookie", "a=1");
    ctx.response().add_header("set-cookie", "b=2");
    assert_eq!(
        ctx.changes(),
        [
            Change::header(Target::Response, "set-cookie", Action::Add("a=1".into())),
            Change::header(Target::Response, "set-cookie", Action::Add("b=2".into())),
        ]
    );
}

#[test]
fn response_reads_work_in_log_with_a_shared_context() {
    let mut test = TestCtx::new([("x-tag", "request")]);
    test.set_phase(Phase::Log);
    test.set_response_status(404);
    test.set_response_header("X-Tag", "first");
    test.add_response_header("x-tag", "second");
    let ctx: &Ctx = &test;
    assert_eq!(ctx.response().status(), 404);
    assert_eq!(
        ctx.response().header("X-TAG").unwrap().as_deref(),
        Some("first")
    );
    assert_eq!(
        ctx.response().headers("X-tag").unwrap(),
        ["first", "second"]
    );
    assert_eq!(
        ctx.response().all_headers().unwrap(),
        [
            ("x-tag".into(), "first".into()),
            ("x-tag".into(), "second".into())
        ]
    );
    assert_eq!(ctx.response().header("missing").unwrap(), None);
    assert!(ctx.response().headers("missing").unwrap().is_empty());
}

#[test]
fn invalid_headers_are_errors_even_in_a_list() {
    let mut ctx = TestCtx::new([]);
    ctx.set_phase(Phase::HeaderFilter);
    ctx.set_header("key", [0xff]);
    ctx.set_response_header("key", [0xfe]);
    assert!(ctx.request().header("key").is_err());
    assert!(ctx.response().header("key").is_err());
    ctx.set_header("key", "good");
    ctx.add_header("key", [0xff]);
    ctx.set_response_header("key", "good");
    ctx.add_response_header("key", [0xfe]);
    assert_eq!(
        ctx.request().header("key").unwrap().as_deref(),
        Some("good")
    );
    assert!(ctx.request().headers("key").is_err());
    assert!(ctx.response().headers("key").is_err());
}

#[test]
fn request_fields_can_be_set_independently() {
    let mut ctx = TestCtx::new([]);
    assert_eq!(ctx.request().query(), None);
    ctx.set_method("PUT");
    ctx.set_path("/a");
    ctx.set_query("a=1&a=2");
    ctx.set_scheme("https");
    ctx.set_host("example.org");
    ctx.set_client_ip("::1");
    ctx.set_body(Some(&[0, 0xff]));
    ctx.set_route_id(Some("r"));
    ctx.set_route_name(None);
    ctx.set_service_id(Some("s"));
    ctx.set_service_name(Some("accounts"));
    ctx.set_request_id("req");
    let request = ctx.request();
    assert_eq!(request.method(), "PUT");
    assert_eq!(request.path(), "/a");
    assert_eq!(request.query().as_deref(), Some("a=1&a=2"));
    assert_eq!(request.scheme(), "https");
    assert_eq!(request.host(), "example.org");
    assert_eq!(request.client_ip(), "::1");
    assert_eq!(request.body().as_deref(), Some([0, 255].as_slice()));
    assert_eq!(request.route_id().as_deref(), Some("r"));
    assert_eq!(request.route_name(), None);
    assert_eq!(request.service_id().as_deref(), Some("s"));
    assert_eq!(request.service_name().as_deref(), Some("accounts"));
    assert_eq!(request.request_id(), "req");
    ctx.set_body(None);
    assert_eq!(ctx.request().body(), None);
}

macro_rules! unset {
    ($field:ident, $setter:literal) => {
        #[test]
        #[should_panic(expected = $setter)]
        fn $field() {
            TestCtx::new([]).request().$field();
        }
    };
}

unset!(method, "set_method");
unset!(path, "set_path");
unset!(client_ip, "set_client_ip");
unset!(scheme, "set_scheme");
unset!(host, "set_host");
unset!(body, "set_body");
unset!(route_id, "set_route_id");
unset!(route_name, "set_route_name");
unset!(service_id, "set_service_id");
unset!(service_name, "set_service_name");
unset!(request_id, "set_request_id");

#[test]
#[should_panic(expected = "set_response_status")]
fn unset_response_status() {
    TestCtx::new([]).response().status();
}
#[test]
fn constant_time_key_comparison() {
    use kyorux_plugin::prelude::constant_time_eq;

    assert!(constant_time_eq(b"", b""));
    assert!(constant_time_eq(b"secret", b"secret"));
    assert!(!constant_time_eq(b"secret", b"short"));
    assert!(!constant_time_eq(b"secret", b"secreT"));
    assert!(!constant_time_eq(b"secret", b"Secret"));
    for len in [7, 8, 9, 17] {
        let secret = vec![7; len];
        assert!(constant_time_eq(&secret, &secret));
        for position in 0..len {
            let mut other = secret.clone();
            other[position] ^= 0x80;
            assert!(!constant_time_eq(&secret, &other), "{len} {position}");
        }
    }
}

#[test]
fn test_counters_are_namespaced_and_incremented() {
    use std::time::Duration;
    let ctx = kyorux_plugin::TestCtx::new([]);
    assert_eq!(ctx.counter("a").get("key").unwrap(), None);
    assert_eq!(ctx.counter("a").incr("key", 2, Duration::ZERO).unwrap(), 2);
    assert_eq!(ctx.counter("b").incr("key", 4, Duration::ZERO).unwrap(), 4);
    assert_eq!(ctx.counter("a").incr("key", -2, Duration::ZERO).unwrap(), 0);
    assert_eq!(ctx.counter("a").get("key").unwrap(), Some(0));
    assert_eq!(ctx.counter("b").get("key").unwrap(), Some(4));
}

#[test]
fn normalized_and_raw_paths() {
    let mut ctx = TestCtx::new([]);
    for (raw, expected) in [
        ("/%61dmin", "/admin"),
        ("/a/../admin", "/admin"),
        ("//admin", "/admin"),
        ("/%c3%a9%2f", "/é%2F"),
    ] {
        ctx.set_path(raw);
        assert_eq!(ctx.request().path(), expected);
        assert_eq!(ctx.request().raw_path(), raw);
    }
}

#[test]
fn reads_and_state() -> Result<()> {
    let mut ctx = TestCtx::new([("a", "1"), ("a", "2")]);
    ctx.set_query("a+b=%2B&a+b=2&flag&empty=");
    ctx.set_port(8080);
    ctx.set_http_version("1.1");
    ctx.set_uri_capture("id", "42");
    ctx.set_now(1234);
    assert_eq!(ctx.now(), 1234);
    assert_eq!(ctx.request().port(), 8080);
    assert_eq!(ctx.request().http_version(), "1.1");
    assert_eq!(ctx.request().uri_captures()["id"], "42");
    assert_eq!(
        ctx.request().all_headers()?,
        [("a".into(), "1".into()), ("a".into(), "2".into())]
    );
    assert_eq!(
        ctx.request().query_args()?,
        [
            ("a b".into(), Some("+".into())),
            ("a b".into(), Some("2".into())),
            ("flag".into(), None),
            ("empty".into(), Some("".into()))
        ]
    );
    ctx.set_query("x=%ff");
    assert!(ctx.request().query_args().is_err());
    let alice = Consumer {
        id: "id".into(),
        username: Some("alice".into()),
        custom_id: None,
        tags: vec![],
    };
    ctx.set_consumer(Some(alice.clone()));
    ctx.set_state(&vec![1; 1 << 20])?;
    assert!(ctx.set_state(&vec![0; (1 << 20) + 1]).is_err());
    for phase in [
        Phase::Access,
        Phase::HeaderFilter,
        Phase::BodyFilter,
        Phase::Log,
    ] {
        ctx.set_phase(phase);
        assert_eq!(ctx.consumer(), Some(alice.clone()));
        assert_eq!(ctx.state().len(), 1 << 20);
    }
    assert!(TestCtx::new([]).state().is_empty());
    assert_eq!(Error::from(HttpError::Timeout).to_string(), "timeout");
    assert_eq!(Error::from(String::from("error")), Error::from("error"));
    Ok(())
}

#[test]
#[should_panic(expected = "gateway-managed header")]
fn rejects_framing() {
    TestCtx::new([]).response().clear_header("Content_Length");
}

#[test]
#[should_panic(expected = "header-filter")]
fn rejects_wrong_phase() {
    let mut ctx = TestCtx::new([]);
    ctx.set_phase(Phase::HeaderFilter);
    ctx.upstream().set_path("/test");
}

#[test]
#[should_panic(expected = "64 changes")]
fn rejects_oversized_batch() {
    let ctx = TestCtx::new([]);
    for _ in 0..65 {
        ctx.response().add_header("x", "a");
    }
}

#[test]
fn phase_restricts_authentication_and_http() {
    let mut ctx = TestCtx::new([]);
    assert_eq!(ctx.phase(), Phase::Access);
    ctx.set_phase(Phase::BodyFilter);
    assert!(ctx.clear_identity_headers().is_err());
    let request = HttpRequest {
        url: "https://example.com".into(),
        method: "GET".into(),
        headers: vec![],
        body: vec![],
    };
    ctx.queue_http_response(Err(HttpError::Timeout));
    assert_eq!(ctx.http().send(request), Err(HttpError::Unavailable));
    assert!(ctx.http_requests().is_empty());
}

#[test]
fn test_context_checks_headers_and_non_header_changes() {
    for change in [
        Change::header(Target::Response, "x-test", Action::Set("a\rb".into())),
        Change::header(Target::Response, "bad name", Action::Clear),
        Change::ResponseStatus(101),
        Change::UpstreamMethod("CONNECT".into()),
        Change::UpstreamPath("relative".into()),
        Change::UpstreamQuery("bad#fragment".into()),
        Change::UpstreamBody(vec![0; 1048577]),
    ] {
        let result = std::panic::catch_unwind(|| {
            let mut ctx = TestCtx::new([]);
            match change {
                Change::Header(h) => match h.action {
                    Action::Set(value) => ctx.response().set_header(&h.name, value),
                    _ => ctx.response().clear_header(&h.name),
                },
                Change::ResponseStatus(s) => ctx.response().set_status(s),
                Change::UpstreamMethod(s) => ctx.upstream().set_method(&s),
                Change::UpstreamPath(s) => ctx.upstream().set_path(&s),
                Change::UpstreamQuery(s) => ctx.upstream().set_query(&s),
                Change::UpstreamBody(b) => ctx.upstream().set_body(&b),
            }
        });
        assert!(result.is_err());
    }
}

#[test]
fn byte_reads_preserve_opaque_headers_on_both_sides() {
    let mut ctx = TestCtx::new([("X-Tag", "ok")]);
    ctx.set_phase(Phase::HeaderFilter);
    ctx.set_header("X-Opaque", [0xff]);
    ctx.add_header("x-opaque", "second");
    ctx.set_response_header("X-Tag", "ok");
    ctx.set_response_header("X-Opaque", [0xff]);
    ctx.add_response_header("x-opaque", "second");
    let expected = vec![
        ("x-tag".into(), b"ok".to_vec()),
        ("x-opaque".into(), vec![0xff]),
        ("x-opaque".into(), b"second".to_vec()),
    ];
    assert!(ctx.request().all_headers().is_err());
    assert!(ctx.response().all_headers().is_err());
    assert_eq!(ctx.request().all_headers_bytes(), expected);
    assert_eq!(ctx.response().all_headers_bytes(), expected);
    assert_eq!(
        ctx.request().header_bytes("X-OPAQUE").as_deref(),
        Some(&[0xff][..])
    );
    assert_eq!(
        ctx.response().header_bytes("X-OPAQUE").as_deref(),
        Some(&[0xff][..])
    );
    let values = [vec![0xff], b"second".to_vec()];
    assert_eq!(ctx.request().headers_bytes("X-OPAQUE"), values);
    assert_eq!(ctx.response().headers_bytes("X-OPAQUE"), values);
    assert!(ctx.request().header_bytes("missing").is_none());
    assert!(ctx.response().headers_bytes("missing").is_empty());
}

#[test]
fn byte_header_writes_keep_opaque_values() {
    let mut ctx = TestCtx::new([]);
    ctx.upstream().set_header("x-opaque", [0xff]);
    ctx.response().add_header("x-opaque", [0xfe]);
    assert_eq!(
        ctx.changes(),
        [
            Change::header(Target::Upstream, "x-opaque", Action::Set(vec![0xff])),
            Change::header(Target::Response, "x-opaque", Action::Add(vec![0xfe])),
        ]
    );
}
