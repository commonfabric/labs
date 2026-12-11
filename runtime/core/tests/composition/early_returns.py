"""Verify successful early exits, late refusal and receipt replay on installed rows."""
import argparse
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary):
    name = "stock-receipts"
    fixture = ROOT / "base/pattern-compiler/test/fixtures/stock-receipts.ts"
    lock = fixture.with_suffix(".lock.json")
    artifact = loader.compile_source(fixture, lock, "Stock receipts")
    with TemporaryDirectory(prefix="row-stock-receipts-", dir="/tmp") as directory:
        root = Path(directory)
        db, operator = root / "rows.sqlite", root / "op"
        predecessor = root / "stock-receipts-v1.ts"
        posting = (
            '  require(filings.field(event.id, "status") === "received");\n'
            '  // deno-lint-ignore no-unused-labels -- The row compiler locks this write under the label.\n'
            '  posted: filings.putKey(event.id, { status: "posted" });\n'
        )
        source = fixture.read_text()
        assert source.count(posting) == 1
        predecessor.write_text(source.replace(posting, ""))
        active = json.loads(lock.read_text())
        old_lock = root / "stock-receipts-v1.lock.json"
        previous = {**active, "revision": active["revision"] - 1}
        previous["declarations"] = [site for site in active["declarations"]
                                    if site["path"][-1] != '["keyed",null,["label","posted"]]']
        assert len(previous["declarations"]) == len(active["declarations"]) - 1
        old_lock.write_text(json.dumps(previous))
        old = loader.compile_source(predecessor, old_lock, "Stock receipts")
        with host(binary, db, operator, 0) as (_, port):
            loader.install(operator, "default", name, artifact)
            legacy = "stock-receipts-v1"
            predecessor_info = loader.install(operator, "default", legacy, old)
            writer, reader = Actor(port), Actor(port)
            writer.event(name, "open", {"sku":"pump", "units":4})
            pending = {"id":"a", "sku":"pump", "units":-1, "tentative":True}
            request_id = str(uuid4())
            first = writer.event(name, "receive", pending, event_id=request_id)
            writer.event(name, "receive", {"id":"b", "sku":"missing", "units":5, "tentative":False})
            details = {"id":"c", "sku":"pump", "units":2, "tentative":False}
            posted_id = str(uuid4())
            posted = writer.event(name, "receive", details, event_id=posted_id)
            before = reader.view(name)
            assert before == {
                "stock":[{"key":"pump","units":6}],
                "filings":[{"key":"a","status":"received"},{"key":"b","status":"received"},{"key":"c","status":"posted"}],
            }
            writer.event(name, "receive", {**pending, "tentative":False, "id":"bad"}, status=422)
            assert reader.view(name) == before
            writer.event(legacy, "open", {"sku":"pump", "units":4})
            retained = writer.event(legacy, "receive", details, event_id=posted_id)
            assert reader.view(legacy)["filings"] == [{"key":"c","status":"received"}]
            try:
                loader.upgrade(operator, "default", legacy, artifact, predecessor_info["digest"], 1)
            except ValueError as error:
                assert "The upgrade changes an exported event or allocation site" in str(error)
            else:
                raise AssertionError("Changed handler unexpectedly accepted by the existing cutover policy")
        with host(binary, db, operator, port):
            assert writer.event(name, "receive", pending, event_id=request_id) == first
            assert writer.event(name, "receive", details, event_id=posted_id) == posted
            assert writer.event(legacy, "receive", details, event_id=posted_id) == retained
            assert reader.view(legacy)["filings"] == [{"key":"c","status":"received"}]
            assert reader.view(name) == before
    print("Repeated keyed writes, early exit, failed cutover and replay after reopen passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
