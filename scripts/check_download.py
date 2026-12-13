"""Verify a WebKit download against a local server, then remove the fixture."""
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
from pathlib import Path
import tempfile
import threading
import uuid

from check_browser_flows import browser, wait_for


def check():
    name = f"velox-check-{uuid.uuid4()}.bin"
    payload = b"Velox download test" * 2048
    target = Path.home() / "Downloads" / name

    class Fixture(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path != "/sample":
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/octet-stream")
            self.send_header("Content-Disposition", f'attachment; filename="{name}"')
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)

    with ThreadingHTTPServer(("127.0.0.1", 0), Fixture) as server, tempfile.TemporaryDirectory(dir="/tmp") as tmp:
        root = Path(tmp)
        history = root / "downloads.json"
        threading.Thread(target=server.serve_forever, daemon=True).start()
        assert not target.exists()
        try:
            with browser(root) as call:
                call("open_tab", url=f"http://127.0.0.1:{server.server_port}/sample")
                wait_for(history.exists)
                assert target.read_bytes() == payload
                entry = json.loads(history.read_text())[0]
                assert entry["name"] == name and not entry["failed"]
                assert entry["source"] is None
            print("Downloaded file matches, history recorded.")
        finally:
            server.shutdown()
            target.unlink(missing_ok=True)


if __name__ == "__main__":
    check()
