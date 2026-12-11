"""Exercise verified item routes, reload, history and principal changes."""

import argparse
from contextlib import closing
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
from urllib.parse import urlencode

from http_acceptance import Actor, call
from presentation_cutover import artifact_file, catalog, entry
from unittest.mock import patch
import os
from installed_pattern import ROOT, host, loader
from topics_edit import archive_state, copied


def fixture(directory):
    source = ROOT / "row-patterns/samples/checklist.tsx"
    text = source.read_text().replace("  requestId,", "  publicItemRoute,\n  publicRecordLookup,\n  requestId,")
    text = text.replace("items.putKey(compositeKey(issuer, requestId()),", "items.putKey(title === \"Calibration retained\" ? \"W-0041 / gauge\" : title,")
    text = text.replace(".toSorted((a, b) => compareRowKeys(a, b)).map", ".toSorted((a, b) => compareRowKeys(a, b)).slice(0, 3).map")
    text = text.replace("export default pattern", 'export const records = publicRecordLookup("items", ["title"]);\nexport const route = publicItemRoute("key");\n\nexport default pattern')
    text = text.replace('<section aria-label="Shared checklist">', '<section aria-label="Workshop records" data-item-list="">').replace("<h2>Shared checklist</h2>", "<h2>Workshop records</h2>")
    text = text.replace("<span>{item.title}</span>", '<a href="#workshop-ledger" data-item-key={item.$key}>Choose the gauge</a>')
    authored = directory / "workshop-ledger.tsx"
    authored.write_text(text)
    return loader.compile_source(authored, source.with_suffix(".lock.json"), "Workshop records")


def run(binary, snapshot):
    with tempfile.TemporaryDirectory(prefix="row-item-route-") as folder:
        directory = Path(folder)
        database = directory / "trial.sqlite"
        if snapshot:
            copied(snapshot, database)
            archive = archive_state(database)
        if snapshot:
            # Persist an earlier display with the same checked projection,
            # then reopen against the new release and use its route metadata.
            canonical = catalog(binary)
            topic = entry(canonical, "topics")
            prior = json.loads(json.dumps(topic["artifact"]))
            del prior["display"]["publicItemRoute"]
            prior["fieldLock"]["revision"] = 13
            old = json.loads(json.dumps(prior))
            old["fieldLock"]["revision"] = 12
            topic["artifact"] = old
            override = artifact_file(directory, "old-catalog", canonical)
            selected = artifact_file(directory, "retained-display", prior)
            with patch.dict(os.environ, {"CF_ROW_CATALOG": str(override)}):
                upgrade = json.loads(subprocess.check_output(
                    [binary, "--upgrade-workload", database, "topics", selected], text=True,
                ))
                assert upgrade["lockRevision"] == 13 and upgrade["rewrittenRows"] == 0
        operator = directory / "op"
        artifact = fixture(directory)
        with host(binary, database, operator, 0) as (_, port):
            assert loader.install(operator, "default", "workshop-ledger", artifact)["installed"]
            forbidden = json.loads(artifact)
            del forbidden["display"]["publicRecordLookup"]
            try:
                loader.install(operator, "default", "unbound-item", json.dumps(forbidden))
            except ValueError as error:
                assert "requires a checked public record" in str(error)
            else:
                raise AssertionError("An unbound item route was accepted")
            forbidden = json.loads(artifact)
            forbidden["display"]["publicItemRoute"] = "number"
            try:
                loader.install(operator, "default", "wrong-item-key", json.dumps(forbidden))
            except ValueError as error:
                assert "requires a verified key format" in str(error)
            else:
                raise AssertionError("A numeric route without a number projection was accepted")
            writer = Actor(port)
            _, cookie = call(port, "/api/session?role=reader")
            reader = cookie.split(";")[0]
            writer.event("workshop-ledger", "add", {"title": "Calibration retained"})
            href = "/api/item?" + urlencode({"workload": "workshop-ledger", "key": "W-0041 / gauge"})
            assert call(port, href, reader)[0]["item"]["title"] == "Calibration retained"
            call(port, href, status=401)
            call(port, "/api/item?workload=home&key=W-0041", reader, status=404)

            if not snapshot:
                writer.event("topics", "file", {"title": "Captured archive topic", "body": "Archived source"})
                with sqlite3.connect(database) as db:
                    metadata = json.dumps({"authorName": "Archived member", "commentCount": 0})
                    db.execute("INSERT INTO public_topic_archive VALUES(?,?,?)", ("[1]", metadata, metadata))
                number = 1
            else:
                with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
                    number, = db.execute(
                        """SELECT t.number FROM public_topic_archive a
                           JOIN row_topic_activity t USING(row_key)
                           ORDER BY t.number LIMIT 1"""
                    ).fetchone()
            key = json.dumps([number], separators=(",", ":"))
            old, _ = call(port, "/api/topic?" + urlencode({"key": key}), reader)
            current, _ = call(port, "/api/item?" + urlencode({"workload": "topics", "key": key}), reader)
            assert current.pop("actor")["role"] == "reader"
            assert current == {"ok": True, "item": old["topic"], "stamp": old["stamp"]}
            assert "archive" in current["item"]
            subprocess.run(
                ["node", ROOT / "runtime/row-client/test/item-route.cjs"],
                cwd=ROOT, check=True, text=True, timeout=65,
                input=json.dumps({"origin": f"http://127.0.0.1:{port}",
                                  "writer": writer.cookie, "reader": reader,
                                  "archived": {"number": number, "title": current["item"]["title"]}}),
            )
        if snapshot:
            assert archive_state(database) == archive
    print("Verified canonical item reload, Back, offline clearing, reader reauthorization and unchanged archived detail")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--copy-archive", type=Path)
    args = parser.parse_args()
    run(args.binary.resolve(), args.copy_archive and args.copy_archive.resolve())
