"""Pretends to be a model on this machine that writes summaries. It says OK to
everybody who has the key, and says on its output who asked."""
import json
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer

port, key = int(sys.argv[1]), sys.argv[2]


class Model(BaseHTTPRequestHandler):
    def do_POST(self):
        size = int(self.headers.get("content-length", 0))
        asked = json.loads(self.rfile.read(size))
        known = self.headers.get("authorization") == f"Bearer {key}"
        right = self.path == "/v1/chat/completions" and asked["messages"]
        body = json.dumps({"choices": [{"message": {"content": "OK"}}]}).encode()
        self.send_response(200 if known and right else 400)
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
        print("asked" if known and right else "wrong", flush=True)

    def log_message(self, *_):
        pass


print("listening", flush=True)
HTTPServer(("0.0.0.0", port), Model).serve_forever()
