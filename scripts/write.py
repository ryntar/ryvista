#!/usr/bin/env python3
"""Writes new logs all the time, to see the live view at work: write.py URL [PER_SECOND] [SECONDS]. Needs the indices of seed.py."""
import http.client, json, random, sys, time, urllib.parse

url, rate, seconds = urllib.parse.urlsplit(sys.argv[1]), int((sys.argv + ["1000"])[2]), int((sys.argv + ["", "30"])[3])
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
