#!/usr/bin/env python3
"""The desktop program at work, without a person: desktop.py PROGRAM [DATABASE]. The program is built with the feature `check`.
Without the address of a database it gets a stand-in with one document. Nothing of the user's own Ryvista is touched."""
import http.server, json, os, pathlib, re, subprocess, sys, tempfile, threading, time


class Database(http.server.BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def do_GET(self):
        path, now = self.path.split("?")[0], int(time.time() * 1000)
        text = self.rfile.read(int(self.headers.get("content-length") or 0)).decode()
        body = json.loads(text or "{}") if not path.endswith("_bulk") else {}
        hit = {"_index": "logs", "_id": "1", "sort": [now, 1], "_source": {"@timestamp": now, "level": "error", "message": "привет, \"мир\""}}
        answer = {"hits": {"total": {"value": 1, "relation": "eq"}, "hits": [hit]}, "_shards": {"failed": 0}, "timed_out": False, "pit_id": "p"}
        if "aggs" in body or "aggregations" in body:
            answer["aggregations"] = {"time": {"buckets": []}, "values": {"buckets": []}, "split": {"buckets": []}, "m": {"value": 1}}
        if path == "/":
            answer = {"version": {"number": "9.9.9"}}
        elif path.endswith("_bulk"):
            written.extend(json.loads(line) for line in text.splitlines()[1::2])
            answer = {"errors": False, "items": []}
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

    do_POST = do_DELETE = do_PUT = do_GET

    def log_message(self, *_):
        pass


written = []
database = sys.argv[2] if len(sys.argv) > 2 else None
if not database:
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Database)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    database = f"http://127.0.0.1:{server.server_port}"
with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
    folder = pathlib.Path(folder)
    (folder / "downloads").mkdir()
    log = folder / "shop.log"
    log.write_text("2027-01-01T10:00:00Z ERROR it broke\n\tat a.b\n2027-01-01T10:00:01Z INFO done\n")
    env = {**os.environ, "RYVISTA_CHECK": str(folder), "RYVISTA_CHECK_DATABASE": database, "RYVISTA_CHECK_LOG": str(log)}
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
if len(sys.argv) < 3 and [d["level"] for d in written] != ["error", "info"]:
    sys.exit(f"failed: of the log file came {written}")
# there is no place for the settings: a window has to say so, and the program must not end without a word
with tempfile.TemporaryDirectory(ignore_cleanup_errors=True) as folder:
    (pathlib.Path(folder) / "settings").write_text("a file, where the folder should be")
    program = subprocess.Popen([sys.argv[1]], env={**os.environ, "RYVISTA_CHECK": folder}, stdout=subprocess.PIPE, text=True, encoding="utf-8", errors="replace")
    stop = threading.Timer(60, program.kill)
    stop.start()
    said = next((line for line in program.stdout if line.startswith("explained")), None)
    stop.cancel()
    program.kill()
    program.wait()
    if not said:
        sys.exit("failed: there was no place for the settings, and no window said so")
print("the window works")
