"""Replay a bounded public sample through the installed board's own verbs."""

import json
from collections import Counter
from pathlib import Path
from wire import FuelLimit, dispatch, one, read


def sample(path, count):
    if not 1 <= count <= 512:
        raise ValueError("Choose 1 to 512 topics")
    source = json.loads(Path(path).read_text())
    rows = sorted(source["topics"], key=lambda t: t["numericId"])[-count:]
    if len(rows) != count or any(t.get("confidentiality") != "public" for t in rows):
        raise ValueError("Expected a full sample of public topics")
    first = rows[0]["numericId"]
    if first < 1 or any(t["numericId"] != first + i for i, t in enumerate(rows)):
        raise ValueError("The sample must have consecutive topic numbers")
    return rows


def chunks(text):
    # Even supplementary characters take at most two UTF-16 units each.
    parts = [text[i : i + 16000] for i in range(0, len(text), 16000)] or [""]
    return parts[0], parts[1:]


def commit_batch(address, rows):
    try:
        dispatch(address, {"rows": rows})
    except FuelLimit:
        if len(rows) == 1:
            raise
        mid = len(rows) // 2
        commit_batch(address, rows[:mid])
        commit_batch(address, rows[mid:])


def replay(board, rows):
    def send(verb, items):
        batch = []
        size = 0
        for item in items:
            row = dict(enumerate(item))
            cost = len(json.dumps(row, ensure_ascii=False).encode("utf-16le", errors="surrogatepass"))
            if batch and (len(batch) == 40 or size + cost > 360000):
                commit_batch(board + "/" + verb, batch)
                batch = []
                size = 0
            batch.append(row)
            size += cost
        if batch:
            commit_batch(board + "/" + verb, batch)
        print(f"Committed {len(items)} rows via {verb}", flush=True)

    send("file", [(t["author"]["name"], *chunks(t["body"]), t["title"]) for t in rows])
    refs = {int(r["1"]): r["0"] for r in one(read(board + "/lookup", 0))["0"]}
    if set(refs) != {t["numericId"] for t in rows}:
        raise ValueError("Imported topic numbers differ")
    targets = {f"top/{n}": ref for n, ref in refs.items()}
    links, comments, mentions = [], [], []
    outside = 0
    for t in rows:
        ref = refs[t["numericId"]]
        for x in t["links"]:
            links.append(
                (
                    x["addedBy"]["name"],
                    x["label"],
                    x["kind"],
                    bool(x.get("removedAt")),
                    ref,
                    x["url"],
                )
            )
        for x in t["comments"]:
            text, rest = chunks(x["body"])
            comments.append(
                (x["author"]["name"], rest, bool(x.get("removedAt")), text, ref)
            )
        for name in t["mentions"]:
            if name in targets:
                mentions.append((ref, targets[name]))
            else:
                outside += 1
    send("link", links)
    send("comment", comments)
    send("mention", mentions)
    print(f"Skipped {outside} references outside the sample", flush=True)

    # The verbs assign new issuer and time fields. Compare the portable content
    # and its associations independently of those new audit records.
    def values(port, count):
        for row in read(board + "/" + port, count=count):
            (value,) = row.values()
            yield value

    topics = Counter(
        (int(v["4"]), v["0"], v["5"], v["1"] + "".join(v["2"]))
        for v in values("topics", len(rows))
    )
    expected = Counter(
        (t["numericId"], t["author"]["name"].strip(), t["title"].strip(), t["body"])
        for t in rows
    )
    if topics != expected:
        raise ValueError("Topic readback differs")
    replies = Counter(
        (v["4"], v["0"], v["3"] + "".join(v["1"]))
        for v in values("comments", max(1, len(comments)))
    )
    expected = Counter(
        (ref, author.strip(), text.strip() if not rest else text + "".join(rest))
        for author, rest, removed, text, ref in comments
        if not removed
    )
    if replies != expected:
        raise ValueError("Comment readback differs")
    activity = read(board + "/activity", count=len(rows))
    counts = Counter(ref for ref, _, _ in replies.elements())
    if len(activity) != len(rows) or any(
        r["1"] != refs[r["5"]] or r["3"] != counts[r["1"]] for r in activity
    ):
        raise ValueError("Activity readback differs")
    print(
        f"Verified {len(rows)} topics and {sum(replies.values())} live comments",
        flush=True,
    )
