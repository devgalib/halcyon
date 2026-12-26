"""Serves the given files on localhost with resume support: mirror.py <port> <file>..."""
import http.server, os, re, sys

FILES = {os.path.basename(p): p for p in sys.argv[2:]}


class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        path = FILES.get(self.path.lstrip("/"))
        if not path:
            return self.send_error(404)
        size = os.path.getsize(path)
        m = re.match(r"bytes=(\d+)-", self.headers.get("Range", ""))
        start = int(m[1]) if m else 0
        self.send_response(206 if m else 200)
        if m:
            self.send_header("Content-Range", f"bytes {start}-{size - 1}/{size}")
        self.send_header("Content-Length", str(size - start))
        self.end_headers()
        with open(path, "rb") as f:
            f.seek(start)
            try:
                while block := f.read(1 << 20):
                    self.wfile.write(block)
            except (BrokenPipeError, ConnectionResetError):
                pass

    def log_message(self, fmt, *args):
        print(self.headers.get("Range"), fmt % args, flush=True)


http.server.ThreadingHTTPServer(("127.0.0.1", int(sys.argv[1])), Handler).serve_forever()
