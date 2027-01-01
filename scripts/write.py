#!/usr/bin/env python3
"""Writes new logs all the time, to see the live view at work. Needs the indices of seed.py."""
import argparse, http.client, json, random, time, urllib.parse

args = argparse.ArgumentParser(description=__doc__)
args.add_argument("url")
args.add_argument("per_second", type=int, nargs="?", default=1000)
args.add_argument("seconds", type=int, nargs="?", default=30)
args = args.parse_args()
url, rate, seconds = urllib.parse.urlsplit(args.url), args.per_second, args.seconds
c, run, written = http.client.HTTPConnection(url.netloc), random.randrange(10**9), 0
start = time.time()
while written < rate * seconds:
    due = min(rate * seconds, int((time.time() - start) * rate) + 1)
    lines = []
    for i in range(written, due):
        # up to 3 seconds late, as logs are
        t = int((time.time() - random.random() * 3) * 1000)
        lines += [json.dumps({"create": {"_index": random.choice(["logs-web", "logs-pay"]), "_id": f"live-{run}-{i}"}}),
                  json.dumps({"@timestamp": t, "level": "info", "service": "live", "message": f"live document {i}"})]
    if lines:
        c.request("POST", "/_bulk?filter_path=errors", "\n".join(lines) + "\n", {"content-type": "application/x-ndjson"})
        if json.load(c.getresponse())["errors"]:
            raise SystemExit("the database did not take a document")
        written = due
    time.sleep(0.1)
print("written", written, "in", round(time.time() - start, 1), "s")
