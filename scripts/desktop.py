#!/usr/bin/env python3
"""The desktop program at work, without a person: desktop.py PROGRAM [DATABASE]. The program is built with the feature `check`.
Without the address of a database it gets a stand-in with one document. Nothing of the user's own Ryvista is touched."""
import http.server, json, os, pathlib, re, subprocess, sys, tempfile, threading, time


class Database(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        path, now = self.path.split("?")[0], int(time.time() * 1000)
        body = json.loads(self.rfile.read(int(self.headers.get("content-length") or 0)) or "{}")
        hit = {"_index": "logs", "_id": "1", "sort": [now, 1], "_source": {"@timestamp": now, "level": "error", "message": "привет, \"мир\""}}
        answer = {"hits": {"total": {"value": 1, "relation": "eq"}, "hits": [hit]}, "_shards": {"failed": 0}, "timed_out": False, "pit_id": "p"}
        if "aggs" in body or "aggregations" in body:
            answer["aggregations"] = {"time": {"buckets": []}, "values": {"buckets": []}, "split": {"buckets": []}, "m": {"value": 1}}
        if path == "/":
            answer = {"version": {"number": "9.9.9"}}
        elif path.startswith("/_resolve"):
            answer = {"indices": [{"name": "logs", "attributes": ["open"]}], "aliases": [], "data_streams": []}
        elif path.endswith("_field_caps"):
            kinds = {"@timestamp": "date", "level": "keyword", "message": "text"}
            answer = {"indices": ["logs"], "fields": {n: {t: {"type": t, "searchable": True, "aggregatable": t != "text"}} for n, t in kinds.items()}}
        elif path.endswith("_pit"):
            answer = {"id": "p"}
        data = json.dumps(answer).encode()
        self.send_response(200)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    do_POST = do_DELETE = do_GET

    def log_message(self, *_):
        pass


database = sys.argv[2] if len(sys.argv) > 2 else None
if not database:
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Database)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    database = f"http://127.0.0.1:{server.server_port}"
with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
    folder = pathlib.Path(folder)
    (folder / "downloads").mkdir()
    env = {**os.environ, "RYVISTA_CHECK": str(folder), "RYVISTA_CHECK_DATABASE": database}
    program = subprocess.Popen([sys.argv[1]], env=env, stdout=subprocess.PIPE, text=True, encoding="utf-8", errors="replace")
    stop = threading.Timer(90, program.kill)
    stop.start()
    told = False
    end = "the program stopped or took longer than 90 seconds"
    for line in program.stdout:
        print(line, end="", flush=True)
        told |= line.startswith("told: check alert")
        if "check failed" in line or "check end" in line:
            end = line.split("check ", 1)[1].strip()
            break
    stop.cancel()
    program.kill()
    program.wait()
    files = sorted((folder / "downloads").iterdir())
    for f in files:
        text = f.read_text(encoding="utf-8-sig")
        print(f"{f.name}: {len(text.splitlines())} lines, {text.splitlines()[:2]}")
    kept = json.loads((folder / "settings/desktop.json").read_text())
    print(re.sub(r"\s+", " ", json.dumps(kept)))
    if not told:
        sys.exit(f"failed: nobody was told of the alert; {end}")
    if end != "end" or [f.suffix for f in files] != [".csv", ".ndjson"] or [d["name"] for d in kept["databases"]] != ["mine"]:
        sys.exit(f"failed: {end}")
print("the window works")
