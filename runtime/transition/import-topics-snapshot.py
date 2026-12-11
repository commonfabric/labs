"""Create a new local compiled board from an explicitly public Topics snapshot."""
import argparse
from collections import defaultdict
from contextlib import contextmanager
import hashlib
import json
import os
from pathlib import Path
import shutil
import sqlite3
import subprocess
from urllib.request import urlopen


PREDECESSOR = "257d3cb7a93939416db55bb3af628a28009bf08cf9c6776050e963206ea45725"
AUTHORED = "92dc53cb486fa600859c36f455812e3bd61b1ed7f8b73c8f8c7b141c474aad98"


def encode(value):
    return json.dumps(value, ensure_ascii=False, separators=(",", ":"), allow_nan=False)


@contextmanager
def server(binary, database):
    with subprocess.Popen([binary, database, "0"], stdout=subprocess.PIPE, text=True) as child:
        try:
            line = child.stdout.readline().strip()
            prefix = "Compiled row server listening on "
            if not line.startswith(prefix):
                raise RuntimeError("Compiled board failed to start")
            yield line.removeprefix(prefix).rstrip("/")
        finally:
            child.terminate()


def get(origin, route):
    with urlopen(origin + route, timeout=60) as response:
        return json.load(response)


def public(entry, topic, inherit):
    classification = entry.get("confidentiality", topic["confidentiality"] if inherit else None)
    if classification != "public":
        raise ValueError("The snapshot contains a nonpublic nested entry")
    return not entry.get("removedAt")


def author_name(person):
    return person.get("name", "") if isinstance(person, dict) else ""


def cards(snapshot):
    result = {}
    for topic in snapshot["topics"]:
        if topic.get("confidentiality") != "public":
            raise ValueError("The importer requires an explicit public classification for every topic")
        number = topic["numericId"]
        if type(number) is not int or number < 1 or number > 2**53 - 2:
            raise ValueError("Invalid source topic number")
        if number in result or topic["id"] != f"top/{number}":
            raise ValueError("Inconsistent source topic identity")
        result[number] = topic
    if not result or len(result) != snapshot["topicCount"] or max(result) != snapshot["maxNumericId"]:
        raise ValueError("Snapshot manifest does not match its topics")
    return result


def import_data(path, source_bytes, inherit_topic_classification=False):
    snapshot = json.loads(source_bytes)
    topics = cards(snapshot)
    ids = {t["id"]: n for n, t in topics.items()}
    mentions = {n: sorted({ids[m] for m in t["mentions"] if m in ids}) for n,t in topics.items()}
    reverse = defaultdict(list)
    for n, targets in mentions.items():
        for target in targets:
            reverse[target].append(n)

    def link(n):
        return {"number": n, "key": f"[{n}]", "title": topics[n]["title"]}

    totals = {"topics": len(topics), "comments": 0, "links": 0, "mentions": 0, "unresolvedMentions": 0}
    with sqlite3.connect(path) as db:
        if db.execute("SELECT count(*) FROM rows WHERE workload='topics' AND relation='topics'").fetchone()[0]:
            raise ValueError("Snapshot import requires a new board")
        (digest,) = db.execute("SELECT plan_hash FROM spaces WHERE workload='topics' AND scope=''").fetchone()
        baseline = "7be529e239ba4a5e804b6204873068131003b32e4d339580df60cfb4680128db"
        activity_plans = {
            "5ba1d7210a106ec01e7e579b77407743a4d76649e1910d788f4467b73a7bf645",
            "b5a69960341bd6a030ca68b8fac2b6473b4d15fdb5c86e3b7d3fed89a348200b",
            "548ef7909e8fdb210764aef7bb62d229cd9f119e07d21853173cee1ae08e5136",
            PREDECESSOR,
        }
        if digest != baseline and digest not in activity_plans:
            raise ValueError("The startup catalog does not contain a supported public Topics layout")
        canonical = db.execute(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='row_item_archive')"
        ).fetchone()[0]
        # A caller can still prepare a fresh board against an older package.
        if canonical:
            archive_insert = """INSERT INTO row_item_archive(workload,row_key,summary,detail)
                                VALUES('topics',?,?,?)"""
        else:
            archive_insert = "INSERT INTO public_topic_archive VALUES(?,?,?)"
        for n, topic in topics.items():
            key = f"[{n}]"
            comments = [
                {"id": c["id"], "body": c["body"], "createdAt": c["createdAt"], "authorName": author_name(c["author"]),
                 **({"editedAt": c["editedAt"]} if c.get("editedAt") else {})}
                for c in topic["comments"] if public(c, topic, inherit_topic_classification)
            ]
            links = [
                {"id": l["id"], "kind": l["kind"], "url": l["url"], "label": l["label"],
                 "addedAt": l["addedAt"], "addedByName": author_name(l["addedBy"])}
                for l in topic["links"] if public(l, topic, inherit_topic_classification)
            ]
            summary = {"authorName": author_name(topic["author"]), "createdAt": topic["createdAt"],
                       "lastActivityAt": topic["lastActivityAt"], "commentCount": len(comments)}
            detail = {**summary, "comments": comments, "links": links,
                      "mentions": [link(m) for m in mentions[n]], "backlinks": [link(m) for m in sorted(reverse[n])]}
            # Historical authors cannot log in as local demo actors. New topics retain normal ownership.
            row = {"number": n, "title": topic["title"], "body": topic["body"], "issuer": "snapshot:" + topic["id"]}
            db.execute("INSERT INTO rows VALUES('topics','','topics',?,?)",(key, encode(row)))
            db.execute(archive_insert, (key, encode(summary), encode(detail)))
            totals["comments"] += len(comments)
            totals["links"] += len(links)
            totals["mentions"] += len(mentions[n])
            totals["unresolvedMentions"] += sum(m not in ids for m in topic["mentions"])
        db.execute("UPDATE rows SET body=? WHERE workload='topics' AND scope='' AND relation='numbers' AND row_key='last'",
                   (encode({"number": max(topics)}),))
        # The rows form the imported baseline. Native startup derives the search index.
        search_tables = {name for name, in db.execute(
            "SELECT name FROM sqlite_schema WHERE name IN ('row_topic_fts_version','row_public_search_bindings')"
        )}
        if "row_topic_fts_version" in search_tables:
            db.execute("DELETE FROM row_topic_fts_version")
        if "row_public_search_bindings" in search_tables:
            binding = db.execute(
                "SELECT class FROM row_public_search_bindings WHERE workload='topics'"
            ).fetchone()
            if binding is not None:
                indexed = db.execute(
                    "SELECT EXISTS(SELECT 1 FROM row_topic_fts_rows WHERE class=?)", binding
                ).fetchone()[0]
                if indexed:
                    raise ValueError("Snapshot import requires an empty Topics search index")
                db.execute("DELETE FROM row_public_search_bindings WHERE workload='topics'")
        if digest in activity_plans:
            db.execute("DELETE FROM row_topic_activity_init")
        if canonical and db.execute("PRAGMA user_version").fetchone()[0] < 6:
            db.execute("PRAGMA user_version=6")
    return {**totals, "nestedClassification": "topic" if inherit_topic_classification else "explicit", "maxNumericId": max(topics), "capturedAt": snapshot["capturedAt"],
            "sha256": hashlib.sha256(source_bytes).hexdigest()}


def build(snapshot, directory, binary, *, inherit_topic_classification=False):
    directory.mkdir(mode=0o700, exist_ok=False)
    try:
        database = directory / "topics.sqlite"
        # Pin the catalog alongside this local board, including its source-authored template.
        selected = Path(subprocess.check_output([binary, "--catalog-path"], text=True).strip())
        catalog = directory / "catalog.json"
        entries = [entry for entry in json.loads(selected.read_bytes()) if entry["id"] == "topics"]
        if len(entries) != 1:
            raise ValueError("Provide a catalog containing one Topics entry")
        catalog.write_text(encode(entries), encoding="utf-8")
        artifact = entries[0]["artifact"]
        authored = artifact.get("display", {}).get("publicActivityWindow", {}).get("clockRelation") == "activityClocks"
        existing = os.environ.get("CF_ROW_CATALOG")
        pinned = bool(os.environ.get("CF_ROW_RELEASE"))
        if not pinned:
            os.environ["CF_ROW_CATALOG"] = str(catalog)
        try:
            if authored:
                boot = json.loads(subprocess.check_output(
                    [binary, "--bootstrap-retained-workload", database, "topics", PREDECESSOR],
                    text=True,
                ))
                if boot != {"workload": "topics", "digest": PREDECESSOR}:
                    raise ValueError("Unexpected retained Topics import layout")
            else:
                with server(binary, database) as origin:
                    get(origin, "/api/first?workload=topics&role=reader")
            report = import_data(database, snapshot.read_bytes(), inherit_topic_classification)
            if authored:
                upgrade = json.loads(subprocess.check_output(
                    [binary, "--upgrade-workload", database, "topics"], text=True,
                ))
                if (upgrade["from"], upgrade["to"], upgrade["lockRevision"]) != (PREDECESSOR, AUTHORED, artifact["fieldLock"]["revision"]):
                    raise ValueError("The snapshot did not adopt the authored Topics clock")
                report["activityClock"] = upgrade["to"]
            with server(binary, database) as origin:
                first = get(origin, "/api/first?workload=topics&role=reader")
                view = first["view"]["topics"]
                if len(view) != min(50, report["topics"]) or len({row["number"] for row in view}) != len(view):
                    raise ValueError("The imported first page has missing or duplicate topics")
                if not all("archive" in row for row in view):
                    raise ValueError("The imported first page has missing archive records")
            subprocess.run([binary, "--verify-database", database], check=True, stdout=subprocess.DEVNULL)
            (directory/"import-report.json").write_text(encode(report)+"\n", encoding="utf-8")
        finally:
            if not pinned:
                if existing is None:
                    del os.environ["CF_ROW_CATALOG"]
                else:
                    os.environ["CF_ROW_CATALOG"] = existing
    except BaseException:
        shutil.rmtree(directory)
        raise
    return report


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("snapshot", type=Path)
    parser.add_argument("new_directory", type=Path)
    parser.add_argument("--server", required=True, type=Path)
    parser.add_argument("--inherit-topic-classification", action="store_true",
                        help="For captures with topic-level labels, apply the topic label to unlabeled comments and links")
    args = parser.parse_args()
    os.umask(0o077)
    print(encode(build(args.snapshot, args.new_directory.resolve(), args.server.resolve(),
                       inherit_topic_classification=args.inherit_topic_classification)))
