#!/usr/bin/env python3
"""The same work through Kibana and through Ryvista. Ryvista's database is named es.
A round is what opening a search shows: the fields, the chart, the newest 500 documents, the top values of a field."""
import argparse, http.client, json, random, sys, threading, time, urllib.parse

args = argparse.ArgumentParser(description=__doc__)
args.add_argument("kind", choices=["kibana", "ryvista"])
args.add_argument("url")
args.add_argument("people", type=int, nargs="?", default=20)
args.add_argument("seconds", type=int, nargs="?", default=20)
args = args.parse_args()
kind, url, people, seconds = args.kind, urllib.parse.urlsplit(args.url), args.people, args.seconds
words = ["*", "timeout", "payment", "level:error", "status:>=500", "user OR cache", '"card expired"']
took, failed, docs, lock, end = [], [], [0], threading.Lock(), time.time() + seconds
HEAD = {"content-type": "application/json", "x-ryvista": "1", "kbn-xsrf": "1", "x-elastic-internal-origin": "Kibana", "elastic-api-version": "1"}


def person(n):
    rnd, c = random.Random(n), http.client.HTTPConnection(url.netloc, timeout=60)

    def ask(method, path, body=None):
        c.request(method, path, None if body is None else json.dumps(body), HEAD)
        r = c.getresponse()
        text = r.read()
        if r.status != 200:
            with lock:
                failed.append(f"{path}: {r.status} {text[:200]}")
            return {}
        return json.loads(text)

    def kibana(body):
        a = ask("POST", "/internal/search/es", {"params": {"index": "logs-*", "body": body}})
        return a.get("rawResponse", a)

    while time.time() < end:
        now, start = int(time.time() * 1000), time.time()
        word, field = rnd.choice(words), rnd.choice(["level", "service", "host.name"])
        if kind == "ryvista":
            s = {"index": "logs-*", "query": word, "filters": [], "time": {"field": "@timestamp", "nanos": True, "from": now - 86_400_000, "to": now}}
            ask("POST", "/api/db/es/fields", {"index": "logs-*"})
            total = ask("POST", "/api/db/es/histogram", {"scope": s, "interval_ms": 1_800_000, "time_zone": "UTC"})["hits"]["total"]["value"]
            found = ask("POST", "/api/db/es/search", {"scope": s, "size": 500})
            ask("POST", "/api/db/es/values", {"scope": s, "field": field})
            ask("POST", "/api/db/es/close", {"pit": found["pit_id"]})
        else:
            q = {"bool": {"filter": [{"query_string": {"query": word}}, {"range": {"@timestamp": {"gte": now - 86_400_000, "lte": now, "format": "epoch_millis"}}}]}}
            ask("GET", "/internal/data_views/fields?pattern=logs-*&meta_fields=_source&meta_fields=_id")
            total = kibana({"size": 0, "track_total_hits": True, "query": q, "aggs": {"t": {"date_histogram": {"field": "@timestamp", "fixed_interval": "30m"}}}})["hits"]["total"]
            total = total if isinstance(total, int) else total["value"]
            found = kibana({"size": 500, "query": q, "sort": [{"@timestamp": {"order": "desc", "numeric_type": "date_nanos"}}]})
            kibana({"size": 0, "query": q, "aggs": {"v": {"terms": {"field": field, "size": 10}}}})
        with lock:
            took.append(time.time() - start)
            docs[0] += len(found["hits"]["hits"])
            if len(found["hits"]["hits"]) != min(500, total):
                failed.append(f"{word}: {len(found['hits']['hits'])} of {total}")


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
if not took:
    sys.exit("\n".join(["not one round was finished", *failed[:4]]))
took.sort()
print(f"{kind}: {len(took)} rounds, median {took[len(took) // 2] * 1000:.0f} ms, 95% under {took[int(len(took) * 0.95)] * 1000:.0f} ms, {docs[0]} documents, {len(failed)} failed", *failed[:4], sep="\n")
sys.exit(bool(failed))
