"""Import a locally authorized Topics export into a disposable loopback space."""

from wire import *
from time import monotonic
from hashlib import sha256

start = monotonic()
source = json.loads((D / "target.json").read_text())["board"]
assert env["CF_SERVER"].startswith("ws://127.0.0.1:")
snapshot = json.loads(Path(sys.argv[1]).read_bytes())
topics = sorted(snapshot["topics"], key=lambda t: t["numericId"])
if (
    not topics
    or len(topics) != snapshot["topicCount"]
    or len(topics) != snapshot["maxNumericId"]
):
    raise ValueError("Expected a complete board")
for i, t in enumerate(topics, 1):
    if t["id"] != f"top/{i}" or t["numericId"] != i or t["confidentiality"] != "public":
        raise ValueError("Only contiguous public Topics exports can be imported")
    if len(t["mentions"]) != len(set(t["mentions"])) or any(
        m == t["id"] or not m.startswith("top/") or not 1 <= int(m[4:]) <= len(topics)
        for m in t["mentions"]
    ):
        raise ValueError("Invalid reference")
order = sorted(
    topics,
    key=lambda t: (t["lastActivityAt"] or t["createdAt"], t["numericId"]),
    reverse=True,
)
(D / "directory.json").write_text(
    json.dumps([[t["numericId"], t["title"]] for t in order])
)


def author(person):
    return (person.get("name") or "").strip() or "Anonymous"


def split(body):
    chunks = []
    while len(body) > 30000 or len(body.encode("utf-16le", errors="surrogatepass")) > 65000:
        offset = 30000
        while len(body[:offset].encode("utf-16le", errors="surrogatepass")) > 65000:
            offset -= 1024
        chunks.append(body[:offset])
        body = body[offset:]
    chunks.append(body)
    return chunks[0], chunks[1:]


def emit(verb, rows):
    done = 0

    def commit(batch, *, placeholder=False):
        nonlocal done
        try:
            dispatch(source + "/" + verb, {"rows": batch})
        except FuelLimit:
            if len(batch) == 1:
                row = batch[0]
                if verb != "comment" or placeholder:
                    raise
                whole = row["3"] + "".join(row["1"])
                token = "[local attachment " + sha256(whole.encode()).hexdigest() + "]"
                folder = D / "attachments"
                folder.mkdir(exist_ok=True, mode=0o700)
                (folder / token).write_text(whole, encoding="utf-8")
                print("Oversize attachment", done, len(whole), flush=True)
                commit([{**row, "3": token, "1": []}], placeholder=True)
                return
            print("retry half", len(batch), flush=True)
            mid = len(batch) // 2
            commit(batch[:mid])
            commit(batch[mid:])
            return
        done += len(batch)
        print(verb, done, len(rows), round(monotonic() - start, 1), flush=True)

    batch = []
    size = 0
    for row in rows:
        cost = len(json.dumps(row, ensure_ascii=False).encode("utf-16le", errors="surrogatepass"))
        if batch and (
            len(batch) >= {"file": 80, "comment": 60, "link": 50, "mention": 4}[verb]
            or size + cost > 360000
        ):
            commit(batch)
            batch = []
            size = 0
        batch.append(row)
        size += cost
    if batch:
        commit(batch)


records = []
for t in topics:
    first, rest = split(t["body"])
    records.append({"0": author(t["author"]), "1": first, "2": rest, "3": t["title"]})
emit("file", records)
addresses = {}
for i in range(0, len(topics), 512):
    part = one(read(source + "/lookup", i))["0"]
    for item in part:
        addresses[int(item["1"])] = item["0"]
assert set(addresses) == set(range(1, len(topics) + 1))
print("Verified all Topic numbers", len(addresses), flush=True)
replies = []
for t in topics:
    for c in t["comments"]:
        first, rest = split(c["body"])
        replies.append(
            {
                "0": author(c["author"]),
                "1": rest,
                "2": bool(c.get("removedAt")),
                "3": first,
                "4": addresses[int(t["numericId"])],
            }
        )
emit("comment", replies)
links = []
mentions = []
for t in topics:
    ref = addresses[t["numericId"]]
    for link in t["links"]:
        links.append(
            {
                "0": author(link["addedBy"]),
                "1": link["label"],
                "2": link["kind"],
                "3": bool(link.get("removedAt")),
                "4": ref,
                "5": link["url"],
            }
        )
    for m in t["mentions"]:
        mentions.append({"0": ref, "1": addresses[int(m[4:])]})
emit("link", links)
emit("mention", mentions)
print("Loaded", len(topics), len(replies), len(links), len(mentions), flush=True)
