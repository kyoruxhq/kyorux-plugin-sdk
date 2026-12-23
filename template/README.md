# {{name}}

This example rejects a missing or empty header with HTTP 401.
It checks presence only. It does not authenticate a key.

```sh
cargo test
kyorux-plugin build
kyorux-plugin check {{name}}.wasm
```

{{instructions}}
Mount a folder with the file in the gateway, set KONG_KYORUX_PLUGIN_DIR to it, and start or
reload the gateway with kong.yml. Point the service at a running upstream.

```sh
curl -i http://localhost:8000/demo
curl -i -H 'x-api-key: example' http://localhost:8000/demo
```

Edit access in src/lib.rs. Instances are reused between phases.
Keep request data in the context, never in globals.

## Compare with Lua

Put your original handler.lua and schema.lua in
`lua/kong/plugins/{{name}}/`. Edit `compare/example.yaml` to provide your plugin
configuration and the requests to replay. The first request omits the header
and the second supplies it. Run `kyorux-plugin build` and then
`kyorux-plugin compare` with Docker running on Linux. Use
`--gateway-bin PATH` for a local gateway build.

Use test credentials only. Differences include header values and bodies.
A pass covers only these requests. It does not establish speed, concurrency
behavior or security.
