"""The UI in a normal browser, on the invented demo library: `uv run python -m set_o_meter.preview [port]`.

For screenshots and quick UI work only; the app itself runs in a pywebview window. The page talks to the same `Api`
over HTTP instead of pywebview's bridge. Add `?force=<state>` to the URL to show a state the design draws that the
demo can't reach by itself (see FORCE in ui/app.js). It binds to 127.0.0.1, reads only the demo library and never
writes the clipboard.
"""

import json
import sys
from http.server import SimpleHTTPRequestHandler, ThreadingHTTPServer

from .app import UI, Api

# Stands in for pywebview's bridge: window.pywebview.api.<method>(...args) becomes POST /api/<method>.
SHIM = """<script>
window.pywebview = {api: new Proxy({}, {get: (_, name) => async (...args) => {
  const r = await fetch('/api/' + name, {method: 'POST', body: JSON.stringify(args)});
  if (!r.ok) throw new Error(await r.text());
  return r.json();
}})};
</script>"""


def serve(port: int = 8765) -> None:
    api = Api(demo=True)
    api._copies = False
    root = UI.parent

    class Handler(SimpleHTTPRequestHandler):
        def __init__(self, *args, **kwargs):
            super().__init__(*args, directory=str(root), **kwargs)

        def do_GET(self):
            if self.path.split("?")[0] in ("/", "/index.html"):
                html = UI.read_text(encoding="utf-8").replace('<script src="app.js">', SHIM + '<script src="app.js">')
                return self._send(200, "text/html; charset=utf-8", html.encode())
            return super().do_GET()

        def do_POST(self):
            name = self.path.removeprefix("/api/")
            method = getattr(api, name, None)
            if name.startswith("_") or not callable(method) or name in ("choose_file", "open_releases"):
                return self._send(404, "text/plain", b"not in the preview")
            args = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"[]")
            self._send(200, "application/json", json.dumps(method(*args)).encode())

        def _send(self, code: int, kind: str, body: bytes):
            self.send_response(code)
            self.send_header("Content-Type", kind)
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *args):
            pass

    print(f"Set-o-meter preview on http://127.0.0.1:{port}/ (demo library)")
    ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()


if __name__ == "__main__":
    serve(int(sys.argv[1]) if len(sys.argv) > 1 else 8765)
