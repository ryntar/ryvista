#!/usr/bin/env python3
"""People at work. Each searches, opens a field, reads on, looks for new documents and opens a dashboard."""
import argparse, http.client, json, random, sys, threading, time, urllib.parse

args = argparse.ArgumentParser(description=__doc__)
args.add_argument("url")
args.add_argument("database")
args.add_argument("people", type=int, nargs="?", default=20)
args.add_argument("seconds", type=int, nargs="?", default=40)
args = args.parse_args()
url, db, people, seconds = urllib.parse.urlsplit(args.url), args.database, args.people, args.seconds
words = ["", "timeout", "payment", "level:error", "status:>=500", "user OR cache", '"card expired"']
took, failed, size, lock, end = {}, [], [0], threading.Lock(), time.time() + seconds


def person(n):
    rnd, c = random.Random(n), http.client.HTTPConnection(url.netloc, timeout=60)

    def ask(what, body):
        start = time.time()
        c.request("POST", f"/api/db/{db}/{what}", json.dumps(body), {"content-type": "application/json", "x-ryvista": "1"})
        r = c.getresponse()
        text = r.read()
        with lock:
            took.setdefault(what, []).append(time.time() - start)
            size[0] += len(text)
            if r.status != 200:
                failed.append(f"{what}: {r.status} {text[:200]}")
        return json.loads(text) if r.status == 200 else {}

    while time.time() < end:
        now = int(time.time() * 1000)
        scope = {"index": "logs-*", "query": rnd.choice(words), "filters": [], "time": {"field": "@timestamp", "nanos": True, "from": now - 86_400_000, "to": now}}
        ask("fields", {"index": "logs-*"})
        ask("histogram", {"scope": scope, "interval_ms": 1_800_000, "time_zone": "Asia/Bishkek"})
        page = ask("search", {"scope": scope, "size": 100})
        ask("values", {"scope": scope, "field": rnd.choice(["level", "service", "host.name"])})
        for _ in range(4):
            hits = page.get("hits", {}).get("hits", [])
            if len(hits) < 100:
                break
            page = ask("search", {"scope": scope, "size": 500, "cursor": {"pit": page["pit_id"], "after": hits[-1]["sort"]}})
        if page.get("pit_id"):
            ask("close", {"pit": page["pit_id"]})
        for _ in range(3):
            ask("ids", {**scope, "time": {**scope["time"], "from": now - 3_600_000}})
        over = {"interval_ms": 1_800_000, "time_zone": "Asia/Bishkek"}
        ms = {"op": "percentile", "field": "took_ms", "percent": 95}
        for panel in ({"metric": {"op": "count"}}, {"metric": ms}, {"metric": {"op": "count"}, "over": over, "split": {"field": "level", "size": 5}},
                      {"metric": {"op": "count"}, "more": [ms], "split": {"field": "service", "size": 10}, "and": {"field": "level", "size": 5}},
                      {"metric": ms, "over": over, "split": {"field": "service", "size": 5}}, {"metric": {"op": "count"}, "split": {"field": "host.name", "size": 10}}):
            ask("chart", {"scope": scope, **panel})
        ask("values", {"scope": scope, "field": "took_ms", "about": "numbers"})
        ask("esql", {"query": "FROM logs-* | STATS n = COUNT(*) BY level | SORT n DESC"})


def work(n):
    """Whoever gets no answer at all stops, and is counted."""
    try:
        person(n)
    except Exception as e:
        with lock:
            failed.append(f"person {n} stopped: {type(e).__name__}: {e}")


threads = [threading.Thread(target=work, args=(n,)) for n in range(people)]
[t.start() for t in threads]
[t.join() for t in threads]
for what, t in took.items():
    t.sort()
    print(f"{what:10} {len(t):6} requests, median {t[len(t) // 2] * 1000:6.0f} ms, 95% under {t[int(len(t) * 0.95)] * 1000:6.0f} ms")
print(f"{people} people, {seconds} s, {size[0] / 2**20:.0f} MB of answers, {len(failed)} failed", *failed[:5], sep="\n")
sys.exit(bool(failed))
