#!/usr/bin/env python3
"""Fills a test database with the same logs every time: seed.py URL [DOCS]. It replaces the indices it makes."""
import json, random, sys, time, urllib.request

url, docs = sys.argv[1].rstrip("/"), int(sys.argv[2]) if len(sys.argv) > 2 else 100_000
rnd = random.Random(7)


def call(method, path, body=None, kind="application/json", missing_ok=False):
    data = body.encode() if isinstance(body, str) else None if body is None else json.dumps(body).encode()
    r = urllib.request.Request(url + path, data, {"content-type": kind}, method=method)
    try:
        return json.load(urllib.request.urlopen(r, timeout=60))
    except urllib.error.HTTPError as e:
        if missing_ok and e.code == 404:
            return None
        raise SystemExit(f"{method} {path}: {e.code} {e.read().decode()[:500]}")


HOUR = 3_600_000
# whole hours, so that the same hour gives the same documents
end = int(time.time() * 1000) // HOUR * HOUR
start = end - 24 * HOUR
mapping = {"properties": {
    "@timestamp": {"type": "date"}, "level": {"type": "keyword"}, "host": {"properties": {"name": {"type": "keyword"}, "ip": {"type": "ip"}}},
    "service": {"type": "keyword"}, "message": {"type": "text", "fields": {"keyword": {"type": "keyword", "ignore_above": 256}}},
    "status": {"type": "integer"}, "took_ms": {"type": "float"}, "cached": {"type": "boolean"}, "tags": {"type": "keyword"}}}
nanos = json.loads(json.dumps(mapping))
nanos["properties"]["@timestamp"]["type"] = "date_nanos"

for name, m in (("logs-web", mapping), ("logs-pay", nanos)):
    call("DELETE", "/" + name, missing_ok=True)
    call("PUT", "/" + name, {"settings": {"number_of_shards": 2, "number_of_replicas": 0}, "mappings": m})
call("DELETE", "/_data_stream/logs-stream-test", missing_ok=True)
call("PUT", "/_index_template/ryvista-test", {"index_patterns": ["logs-stream-*"], "data_stream": {}, "priority": 900,
     "template": {"settings": {"number_of_replicas": 0}, "mappings": mapping}})
call("DELETE", "/no-time", missing_ok=True)
call("PUT", "/no-time", {"settings": {"number_of_replicas": 0}, "mappings": {"properties": {"title": {"type": "text"}, "n": {"type": "long"}}}})

texts = ["payment accepted", "payment refused: card expired", "user signed in", "timeout while reading from upstream",
         "cache miss for <b>key</b> \"a&b\"", "запрос выполнен", "disk is 91% full", "GET /cart?id=1&x=2 finished"]
lines = []
for i in range(docs):
    # many documents share a millisecond: paging has to cope with that
    t = start + int(rnd.random() * 24 * HOUR) // 250 * 250
    level = rnd.choices(["info", "warn", "error"], [90, 8, 2])[0]
    index = rnd.choice(["logs-web", "logs-pay", "logs-stream-test"])
    doc = {"@timestamp": t, "level": level, "service": rnd.choice(["web", "pay", "auth"]), "message": f"{rnd.choice(texts)} #{i}",
           "host": {"name": f"node-{rnd.randrange(12)}", "ip": f"10.0.0.{rnd.randrange(250)}"}, "status": rnd.choices([200, 404, 500], [95, 3, 2])[0],
           "took_ms": round(rnd.expovariate(0.05), 2), "tags": rnd.sample(["a", "b", "c"], rnd.randrange(3))}
    if i % 3 == 0:
        doc["cached"] = i % 2 == 0
    lines += [json.dumps({"create": {"_index": index, "_id": str(i)}}), json.dumps(doc, ensure_ascii=False)]
for i in range(300):
    lines += [json.dumps({"create": {"_index": "no-time", "_id": str(i)}}), json.dumps({"title": f"book {i}", "n": i})]
for i in range(0, len(lines), 20_000):
    answer = call("POST", "/_bulk", "\n".join(lines[i:i + 20_000]) + "\n", "application/x-ndjson")
    if answer["errors"]:
        raise SystemExit(json.dumps([x for x in answer["items"] if x["create"].get("error")][:2]))
call("POST", "/_refresh")
print(url, "has", call("GET", "/logs-*/_count")["count"], "log documents")
