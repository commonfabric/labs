"""Prints how the time of a press divides. For the measuring branch only."""

import collections
import json
import statistics
import sys

presses = collections.defaultdict(list)
demo = None
for line in open(sys.argv[1]):
    item = json.loads(line)
    if "at" in item:
        # The first round only warms up.
        demo = item["demo"] if item["at"] == "start" and item["i"] else None
    elif demo and item["request"] in ("event", "subscribe"):
        presses[demo, item["request"]].append(item)

# US_VIEWS has the views of the review as well as those of the pages.
names = ["US_PAGE", "US_LOAD", "US_PROJECT", "US_VIEWS", "US_RELEASE"]
names += ["US_HANDLER_LOAD", "US_REVIEW", "US_REVIEW_LOAD", "US_REVIEW_VIEWS"]
names += ["US_WAIT", "US_INVOKE", "US_EXECUTE", "US_ISSUES", "US_COMMIT", "US_FLUSH"]
names += ["US_INSTALL", "US_REOPEN", "US_PUBLISH", "US_SEND", "US_PARTS", "US_MEMBER", "US_FREE", "US_HANDLER_FREE"]
names += [n + p for p in ("_OWN", "_SPACE", "_FAR", "_PRESS") for n in ("WORLDS", "ROWS", "US")]
names += ["LISTS", "LISTS_SCOPED"]
names += ["PAGES", "REVIEWS", "VIEWS", "SCANNED"]
print("demo", "request", "n", "micros", "p99", "rows", *names, sep="\t")
for (demo, request), items in sorted(presses.items()):
    micros = sorted(i["micros"] for i in items)
    print(
        demo,
        request,
        len(items),
        statistics.median(micros),
        micros[min(len(micros) - 1, int(len(micros) * 0.99))],
        statistics.median(i["rows_read"] for i in items),
        *(statistics.median(i["counts"][n] for i in items) for n in names),
        sep="\t",
    )
