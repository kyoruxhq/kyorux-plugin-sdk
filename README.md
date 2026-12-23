# Kyorux plugin SDK

Write plugins for the [Kyorux](https://kyorux.com) API gateway in Rust. A plugin
is one `.wasm` file that you put in a folder of the gateway. It runs isolated,
with limits on memory and CPU time.

This is a beta. A 0.x contract can change in a gateway update. Rebuild plugins with the SDK for the new gateway when its contract changes.
`kyorux-plugin check` says which gateway versions a file works with.

## Quick start

You need Rust 1.100.1 or later, on Linux or macOS.

```sh
rustup target add wasm32-unknown-unknown
cargo install --locked --git https://github.com/kyoruxhq/kyorux-plugin-sdk --tag v0.1.0 kyorux-plugin-cli
kyorux-plugin new my-guard
cd my-guard
cargo test
kyorux-plugin build
```

This writes `my-guard.wasm`. Mount its folder in the gateway and set
`KONG_KYORUX_PLUGIN_DIR` to it. The README of the new project shows the rest.
To start from a Lua plugin, export its schema with
`GET /schemas/plugins/<name>` and add `--from-schema <file>` to `new`.

| Command | What it does |
|---|---|
| `new <name>` | Creates a project with a working plugin and its tests |
| `build [--locked]` | Compiles the plugin, checks it and writes `<name>.wasm` |
| `check <file>` | Shows the contract, schema, phases and imports of a file |
| `compare` | Sends the same requests to a Lua plugin and its Rust port |

| Example | What it shows |
|---|---|
| [header-auth](examples/header-auth) | Check an API key and remove it from the request |
| [http-auth](examples/http-auth) | Ask an HTTP service and set the consumer |
| [rewrite-body](examples/rewrite-body) | Buffer a complete response with a size limit |
| [check-key](examples/check-key) | Check one configured header |
| [route-headers](examples/route-headers) | Set upstream route and service names |
| [block-requests](examples/block-requests) | Check methods and normalized paths |
| [hide-errors](examples/hide-errors) | Replace server error bodies |
| [limit-clients](examples/limit-clients) | Count requests by client address |
| [block-failures](examples/block-failures) | Count authentication failures in log |

**A plugin sees the credentials and bodies that pass through it.** Only install
files that you trust. `check` does not prove that a plugin is honest.

## Work on the SDK

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
```

The tests need Python 3. Report security problems as described in
[SECURITY.md](SECURITY.md). The licence is [Apache-2.0](LICENSE).

Use a numeric `x.y.z` version. Run `build --locked` to require an up-to-date
Cargo.lock. Check warnings from `new --from-schema`, `build` and `check`.
Implement every unsupported validation rule in `Plugin::new`.

## Host capabilities

- Use `ctx.request().path()` for checks. It normalizes percent escapes, repeated slashes and dot segments like Kong. `raw_path()` preserves the original spelling. The corresponding declared reads are `Read::Path` and `Read::RawPath`.
- Both request and response offer `header_bytes`, `headers_bytes` and `all_headers_bytes` for opaque values. The text methods return an error on invalid UTF-8. Header mutations, local responses and outbound requests also support byte values. Request `query_args()?` returns decoded pairs in order, preserving repeated names, bare keys and empty values. Use `port()`, `http_version()` and `uri_captures()` for listener and route details.
- `ctx.state()` reads private bytes for this request. Use `ctx.set_state(bytes)?` to replace them up to 1 MiB, except in log. Use `ctx.consumer()` to read an authenticated identity without credentials. `ctx.now()` gives Unix milliseconds.
- `log::debug`, `log::info`, `log::warn` and `log::error` share a limit of 16 visible messages per phase, with space for one more error. Messages are capped at 1 KiB. Panic messages include the source file and line. Never log secrets.
- `TestCtx` simulates access by default. Call `set_phase(Phase::HeaderFilter)`, `set_phase(Phase::BodyFilter)` or `set_phase(Phase::Log)` before other phases. This resets the pending changes. Invalid mutations fail the test.

The `kyorux:plugin@0.1.0` contract provides optional consumer, counter and HTTP interfaces. The Rust SDK links an interface when the plugin uses its functions.

- `ctx.consumer_by(ConsumerKey::Id(...))`, `Username` or `CustomId` returns a consumer's ID, username, custom ID and tags. `ctx.authenticate(&consumer)` stages authentication until access returns `Flow::Continue`. The gateway sets the consumer identity headers and strips their aliases. `ctx.clear_identity_headers()` stages removal of client identity headers. Credentials are unavailable through the consumer API.
- `ctx.counter("requests").incr("key", 1, Duration::from_secs(60))` increments a counter and returns its new value. `get` returns an optional value. Counter names and keys together can occupy up to 256 bytes. Existing entries keep their expiry, and a zero TTL means no expiry. Counters are scoped to a configured plugin ID, shared per node and lost on restart. The operator sets `kyorux_plugin_counter_size` (default 12 MiB) and `kyorux_plugin_counter_entries` (default 1024 entries per configured plugin). Each new entry is subject to both quotas. Expired entries are reclaimed from the calling plugin first. Removing a configured plugin at reload retires its counters.

### Outbound HTTP

`ctx.http().send(HttpRequest { ... })` is available only in access. CONNECT and TRACE are refused. Outbound request and response bodies are each limited to 1 MiB. Header values in `HttpResponse` are raw bytes, so plugins can read non-ASCII values.

The operator sets `kyorux_plugin_http_allow` to exact comma-separated `host:port` or `scheme://host:port` entries. HTTPS is the default and verifies against the gateway's trust store. Plain HTTP requires an explicit `http://` entry. Redirects are returned to the plugin, and any subsequent call is checked again.

When DNS returns several addresses, the resolver chooses one. The gateway checks that address and connects to exactly that address. If the choice is forbidden, the call fails without trying another answer. A checked connection stays open for up to one idle second and serves later calls to the same destination. If the server closed it meanwhile, the gateway retries once on a new connection, after resolving and checking the address again. It does so only when the request was not sent or its method is idempotent, so a POST that may have arrived is never repeated.

- IP literal entries allow only the specified address. `localhost` allows only loopback.
- Other hostnames exclude loopback, link-local, multicast, broadcast, unspecified addresses, `0.0.0.0/8` and known cloud metadata addresses. The IPv4 rules also apply to mapped, compatible, NAT64 and 6to4 addresses.
- In the local NAT64 block `64:ff9b:1::/48`, DNS does not identify the translator prefix length. Every possible RFC 6052 embedding must pass. An operator can allow a specific translation address with an IP literal.

### Limits and cancellation

An instance remains in use during HTTP waits. Outbound concurrency follows the configured instance limit. The operator can set `kyorux_plugin_http_connect_timeout_ms` (default 5000), `kyorux_plugin_http_timeout_ms` (default 10000) and `kyorux_plugin_http_calls` (default 4 per access).

The gateway rounds the guest CPU budget up to 10 ms epoch ticks and adds one tick of scheduling slack per phase. It counts ticks during guest execution and resumes after each HTTP call with the remaining budget. Precision is one tick per execution interval. This approximates CPU time. The clock thread can run late under throttling, and it can tick while the guest thread alone is descheduled.

HTTP/1 uploads stream unless a plugin requests the body. While the body is unread, HTTP timeouts bound access. The disconnect watcher runs for empty or fully read HTTP/1 bodies and for HTTP/2 streams. Reloads keep in-flight requests on their original configuration revision. Shutdown cancels suspended access calls and closes outbound connections within the gateway shutdown grace period.

See `examples/http-auth` for authentication against an external service. It sends the Authorization header to the configured endpoint and expects a 200 response with a JSON object such as `{"consumer":"alice"}`. It resolves that consumer by username, removes the token from the upstream request and authenticates the consumer. A 401 or 403 is passed through. Any other status, missing consumer, invalid response or transport error gives 503.

## Compare a port with Lua

Run these commands from a plugin directory with `schema.json` and
`lua/kong/plugins/<name>/{handler,schema}.lua`. Use **test credentials only**.
Reports show header values and bodies, including tokens sent to stub services.

```sh
kyorux-plugin build
kyorux-plugin compare --gateway-bin /path/to/kyorux
kyorux-plugin compare --json
```

The comparator requires a local Docker daemon with Linux host networking.
Run only trusted Lua code and images. Each case starts fresh DB-less gateways
in sequence. They share the host network, listen on loopback and use separate
upstreams. The Lua folder and the staged component are mounted read-only.
Missing images are pulled on demand. The default Lua image is
`ghcr.io/kyoruxhq/kyorux-gateway:1.0.2`. The default Rust image is
`ghcr.io/kyoruxhq/kyorux-gateway:2.0.0-beta.3`. Use `--gateway-bin` until
that image is available. Override the defaults with `--lua-image`,
`--gateway-image`, `--cases`, `--lua` or `--plugin`.

Each YAML file in `compare/` describes one case. See the
[editor schema](template/case.schema.json), [header checks](examples/header-auth/compare)
and [HTTP checks](examples/http-auth/compare). The CLI applies `config` to
the plugin globally. Optional `consumers` and `plugins` are declarative
entities. The service is named `echo` and the route is named `all`.
Use explicit IDs for entities whose IDs appear on the wire.

Requests run in order. `wait_ms` pauses before a request. Supply header
pairs in wire order and either a string `body` or `body_base64`. The client
manages framing. The optional `upstream` response defaults to 200 with an
empty body. Fixtures supply Date and Server unless set explicitly.

For outbound calls, declare `stubs` with a unique name, a loopback port
(0 assigns a free port) and ordered `responses`. In plugin configuration,
`${stubs.identity}` expands to the same HTTP origin on both sides for
a stub named `identity`. Rust gets exactly the declared origins in
`kyorux_plugin_http_allow`. The response list restarts for each gateway.
Use `disconnect: true` to simulate transport failure. Exhaustion fails the case.

The comparator checks status, headers including multiplicity, bodies, and
all upstream and stub calls including raw targets. It compares JSON by value
and other bodies byte for byte. It lists normalized noise and reports any
used exception with its reason. To allow a known difference, use its exact
field path from the report. Call indexes start at 1.

```yaml
ignore:
  - field: upstream[1].headers.x-build
    reason: Each build adds its own release label
```

The Rust gateway starts without a Lua sidecar. The CLI checks the Admin
API's loaded plugin list. For each fresh process it supplies a random
`KYORUX_COMPARE_RUN` challenge. The host writes the challenge and plugin
name to stderr on the first successful request phase for a configured
instance pool. The guest has no environment or stderr access. A matching
response, loading the file and configuring it cannot produce this proof.

For an invalid configuration, supply a valid `probe_config`. Both sides
must reject `config` with the same field paths. Both then load the probe
in the same processes and replay the requests to prove execution. Missing
proof, a skipped case or a difference gives exit code 1. Usage errors give 2.
A pass covers only the tested requests and says nothing about speed,
concurrency or security.
