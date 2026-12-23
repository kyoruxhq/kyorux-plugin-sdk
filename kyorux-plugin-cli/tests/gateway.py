#!/usr/bin/env python3
"""Stand in for the Docker CLI and the two DB-less gateway processes."""
import http.client
import http.server
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import threading

args = sys.argv[1:]
if Path(sys.argv[0]).name == "docker":
    if args[0] == "image":
        assert args[1] == "inspect"
        if args[2].endswith(":2.0.0-beta.3"):
            sys.exit(1)
        assert args[2] == "ghcr.io/kyoruxhq/kyorux-gateway:1.0.2"
    elif args[0] == "pull":
        with Path("pulled").open("a") as out:
            out.write(args[1])
    elif args[0] == "create":
        assert "--pull=never" in args and "--privileged" not in args
        assert args[args.index("--mount")+1].endswith(",readonly")
        assert args[args.index("--label")+1].startswith("kyorux.compare=")
        env = dict(args[i+1].split("=", 1) for i, a in enumerate(args) if a in ("-e", "--env"))
        assert all(v.startswith("127.0.0.1:") or v == "off" for k,v in env.items() if k.endswith("_LISTEN"))
        Path("env").write_text(json.dumps(env))
        print("a"*64)
    elif args[0] == "start":
        process = subprocess.Popen(["./gateway"], env={**os.environ, **json.loads(Path("env").read_text())},
                                   stdout=subprocess.DEVNULL, stderr=Path("log").open("w"))
        Path("pid").write_text(str(process.pid))
    elif args[0] == "rm":
        assert args[-1] == "a"*64
        try:
            os.kill(int(Path("pid").read_text()), signal.SIGTERM)
        except ProcessLookupError:
            pass
        with Path("removed").open("a") as out:
            out.write("a")
    elif args[0] == "logs":
        print(Path("log").read_text())
    elif args[0] not in ("info","inspect"):
        sys.exit(1)
    sys.exit()

nonce = os.getenv("KYORUX_COMPARE_RUN")
class Gateway(http.server.BaseHTTPRequestHandler):
    def reply(self, status, body):
        self.send_response(status)
        self.send_header("X-Many", "first")
        if not (nonce and getattr(self.server, "mode", "") == "repeat"):
            self.send_header("x-many", "second")
        self.end_headers()
        self.wfile.write(json.dumps(body, indent=2 if nonce else None).encode())

    def do_POST(self):
        doc = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        mode = doc["plugins"][0]["config"]["mode"]
        if mode in ("invalid","different"):
            field = "config.other" if nonce and mode == "different" else "config.mode"
            self.reply(400, {"flattened_errors":[{"entity_type":"plugin","entity_name":"test",
                "errors":[{"field":field}]}]})
            return
        if mode == "outbound":
            proxy.origin = doc["plugins"][0]["config"]["url"]
            if nonce:
                assert os.getenv("KONG_KYORUX_PLUGIN_HTTP_ALLOW") == proxy.origin
        proxy.mode = mode
        proxy.port = doc["services"][0]["port"]
        self.reply(201, {})

    def do_GET(self):
        if self.server is not proxy:
            self.reply(200, {"configuration":{"loaded_plugins":{"test":True}}})
            return
        mode = proxy.mode
        if nonce and mode != "skipped":
            print(f"wasm-executed {nonce} test", file=sys.stderr, flush=True)
        if mode == "outbound":
            auth = http.client.HTTPConnection(proxy.origin.removeprefix("http://"))
            auth.request("POST", "/wrong" if nonce else "/verify")
            auth.getresponse().read()
        if not (nonce and mode == "missing"):
            upstream = http.client.HTTPConnection("127.0.0.1", proxy.port)
            upstream.request("GET", self.path)
            upstream.getresponse().read()
        self.reply(403 if nonce and mode == "status" else 401, {"message":"Unauthorized"})

def server(key):
    host, port = os.environ["KONG_"+key+"_LISTEN"].split(":")
    return http.server.HTTPServer((host, int(port)), Gateway)

proxy = server("PROXY")
threading.Thread(target=proxy.serve_forever, daemon=True).start()
threading.Thread(target=server("STATUS").serve_forever, daemon=True).start()
server("ADMIN").serve_forever()
