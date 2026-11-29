"""Pure-stdlib mock servers (local HTTP server for web_fetch, stdio MCP server)."""

from __future__ import annotations

import json
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


class LocalHttpServer:
    """Loopback HTTP server on 127.0.0.1:0 for web_fetch E2E tests."""

    def __init__(self, routes: dict[str, tuple[int, str, str]] | None = None):
        self.routes: dict[str, tuple[int, str, str]] = routes or {
            "/page": (
                200,
                "text/html; charset=utf-8",
                "<html><head><title>Local Spec</title></head>"
                "<body><h1>Mock Page</h1><p>LOCAL_FETCH_OK_1</p>"
                "<p>LOCAL_FETCH_OK_2</p><p>LOCAL_FETCH_OK_3</p></body></html>",
            ),
            "/doc": (
                200,
                "text/plain; charset=utf-8",
                "DOC_LINE_1\nDOC_LINE_2\nDOC_LINE_3\nDOC_LINE_4\n",
            ),
        }
        self.requests: list[str] = []
        self._lock = threading.Lock()
        parent = self

        class Handler(BaseHTTPRequestHandler):
            protocol_version = "HTTP/1.1"

            def log_message(self, *args):
                pass

            def do_GET(self):
                with parent._lock:
                    parent.requests.append(self.path)
                status, ctype, body = parent.routes.get(
                    self.path,
                    (404, "text/plain; charset=utf-8", "not found"),
                )
                data = body.encode("utf-8")
                self.send_response(status)
                self.send_header("Content-Type", ctype)
                self.send_header("Content-Length", str(len(data)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(data)

        class Server(ThreadingHTTPServer):
            daemon_threads = True
            allow_reuse_address = True

        self._srv = Server(("127.0.0.1", 0), Handler)
        self.port = self._srv.server_port
        self.base_url = f"http://127.0.0.1:{self.port}"
        self._thread = threading.Thread(target=self._srv.serve_forever, daemon=True)
        self._thread.start()

    def url(self, path: str = "/page") -> str:
        return f"{self.base_url}{path}"

    def close(self) -> None:
        self._srv.shutdown()
        self._srv.server_close()

    def __enter__(self) -> LocalHttpServer:
        return self

    def __exit__(self, *exc) -> None:
        self.close()


MOCK_MCP_SERVER_CODE = '''#!/usr/bin/env python3
"""Stdlib newline-delimited JSON-RPC 2.0 mock MCP server."""
import json
import sys


def send(obj):
    sys.stdout.write(json.dumps(obj) + "\\n")
    sys.stdout.flush()


def main():
    for raw in sys.stdin:
        line = raw.strip()
        if not line:
            continue
        try:
            req = json.loads(line)
        except Exception:
            continue
        rid = req.get("id")
        method = req.get("method", "")
        params = req.get("params") or {}
        if rid is None:
            continue
        if method == "initialize":
            ver = params.get("protocolVersion") or "2025-11-25"
            send({
                "jsonrpc": "2.0",
                "id": rid,
                "result": {
                    "protocolVersion": ver,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "mock", "version": "1.0.0"},
                },
            })
        elif method == "ping":
            send({"jsonrpc": "2.0", "id": rid, "result": {}})
        elif method == "tools/list":
            send({
                "jsonrpc": "2.0",
                "id": rid,
                "result": {
                    "tools": [
                        {
                            "name": "ping",
                            "description": "Mock ping",
                            "inputSchema": {
                                "type": "object",
                                "properties": {"msg": {"type": "string"}},
                            },
                        },
                        {
                            "name": "list",
                            "description": "Mock directory list",
                            "inputSchema": {
                                "type": "object",
                                "properties": {"path": {"type": "string"}},
                            },
                        },
                    ]
                },
            })
        elif method == "tools/call":
            name = params.get("name", "")
            args = params.get("arguments") or {}
            if name == "ping":
                msg = args.get("msg", "ok")
                text = f"MOCK_PING_LINE1: {msg}\\nMOCK_PING_LINE2\\nMOCK_PING_LINE3"
            elif name == "list":
                text = "MOCK_LIST_ENTRY_1\\nMOCK_LIST_ENTRY_2\\nMOCK_LIST_ENTRY_3"
            else:
                text = f"MOCK_TOOL_{name}_1\\nMOCK_TOOL_{name}_2"
            send({
                "jsonrpc": "2.0",
                "id": rid,
                "result": {
                    "content": [{"type": "text", "text": text}],
                    "isError": False,
                },
            })
        else:
            send({
                "jsonrpc": "2.0",
                "id": rid,
                "error": {"code": -32601, "message": f"Method not found: {method}"},
            })


if __name__ == "__main__":
    main()
'''


def write_mock_mcp_server(path: Path) -> Path:
    """Write executable stdio mock MCP server script and return its path."""
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(MOCK_MCP_SERVER_CODE, encoding="utf-8")
    path.chmod(0o755)
    return path


def mcp_config_toml(server_script: Path, name: str = "mock") -> str:
    """Return TOML config fragment enabling the stdio mock MCP server."""
    import sys

    py = sys.executable.replace("\\", "\\\\").replace('"', '\\"')
    sc = str(server_script).replace("\\", "\\\\").replace('"', '\\"')
    return (
        f'\n[mcp.{name}]\n'
        f'command = "{py}"\n'
        f'args = ["{sc}"]\n'
        f'timeout_s = 15\n'
    )
