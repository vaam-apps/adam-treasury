"""Two webhook stand-ins for routing-check.sh: each records one JSON line per alert it is sent, with the path and the
authorization header. Usage: routing_sink.py FILE PORT [FILE PORT]. Test code: it answers 200 to everything."""
import json
import sys
import threading
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def serve(path, port):
    class Handler(BaseHTTPRequestHandler):
        def do_POST(self):
            body = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0))) or b"{}")
            with open(path, "a", encoding="utf-8") as out:
                for alert in body.get("alerts", []):
                    out.write(json.dumps({"path": self.path, "authorization": self.headers.get("Authorization", ""),
                                          "alertname": alert["labels"].get("alertname"),
                                          "status": alert["status"]}) + "\n")
            self.send_response(200)
            self.send_header("Content-Length", "0")
            self.end_headers()

        def log_message(self, *_):
            pass

    ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()


args = sys.argv[1:]
for i in range(0, len(args), 2):
    threading.Thread(target=serve, args=(args[i], int(args[i + 1])), daemon=True).start()
threading.Event().wait()
