"""Checks authored HTTP link admission under two independent event vocabularies."""

import json
from pathlib import Path
import sys
import tempfile
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader

CATALOG_FIXTURE = """
import { handler, pattern, type PerSpace, type Verb } from "@commonfabric/pattern-language";
import { type LocalRelation, compareRowKeys, webLinkInput } from "@commonfabric/pattern-language/prototype";

type Link = { address: string; caption: string; category: string };
type State = { entries: PerSpace<LocalRelation<Link, "writer">> };
type View = { entries: readonly Link[]; pin: Verb<Link> };

export const validEntry = webLinkInput("pin", "address", "caption", "category", ["manual", "bulletin"]);
const pin = handler<Link, State>((event, { entries }) => {
  entries.putKey("local", {
    address: event.address.trim(), caption: event.caption.trim(), category: event.category,
  });
});
export default pattern<State, View>(({ entries }) => ({
  entries: entries.toSorted(compareRowKeys).map((entry) => ({
    address: entry.address, caption: entry.caption, category: entry.category,
  })),
  pin: pin({ entries }),
}));
"""


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-web-link-input-", dir="/tmp") as folder:
        scratch = Path(folder)
        db, operator = scratch / "test.sqlite", scratch / "operator"
        source = scratch / "document-index.tsx"
        source.write_text(CATALOG_FIXTURE)
        import subprocess
        lock = source.with_suffix(".lock.json")
        lock.write_bytes(subprocess.check_output([
            "deno", "run", "--frozen", "--allow-read", "--allow-env",
            "base/pattern-compiler/src/cli.ts", source, "--create-lock", "sample:document-index",
        ], cwd=ROOT))
        artifact = loader.compile_source(source, lock, "Document index")
        with host(binary, db, operator, 0) as (_, port):
            assert loader.install(operator, "default", "document-index", artifact)["installed"]
            invalid = json.loads(artifact)
            invalid["display"]["webLinkInput"]["label"] = "missing"
            try:
                loader.install(operator, "default", "invalid-index", json.dumps(invalid))
            except ValueError as error:
                assert "Invalid checked web link input" in str(error)
            else:
                raise AssertionError("An unbound link input was accepted")

            owner, other = Actor(port), Actor(port)
            values = {"address": " https://example.test/manual#notes ", "caption": " Guide ",
                      "category": "manual"}
            refused_id = str(uuid4())
            refused_args = {**values, "category": "pr"}
            denied = owner.event("document-index", "pin", refused_args, event_id=refused_id, status=422)
            for address in ("//example.test/", "https://user@example.test/", "https://example.test/a b",
                            "https://example.test/\\b", "javascript:alert(0)"):
                owner.event("document-index", "pin", {**values, "address": address}, status=422)
            owner.event("document-index", "pin", {**values, "caption": "é" * 81}, status=422)
            assert other.view("document-index")["entries"] == []
            accepted_id = str(uuid4())
            accepted = owner.event("document-index", "pin", values, event_id=accepted_id)
            assert other.view("document-index")["entries"] == [
                {"address": values["address"].strip(), "caption": "Guide", "category": "manual"},
            ]

            owner.event("topics", "file", {"title": "Current native board", "body": ""})
            topic, = owner.view("topics")["topics"]
            link = {"topicId": topic["$key"], "kind": "pr", "url": "https://example.test/change#review",
                    "label": "Review"}
            owner.event("topics", "addLink", {**link, "kind": "manual"}, status=422)
            owner.event("topics", "addLink", {**link, "url": "https://user@example.test/"}, status=422)
            owner.event("topics", "addLink", link)
            route = "/api/item?workload=topics&key=%5B1%5D"
            item = call(port, route, other.cookie)[0]["item"]
            visible, = item["webLinks"]["links"]
            assert visible["url"] == link["url"] and visible["label"] == link["label"]
            retract = {"topicId": topic["$key"], "linkId": visible["id"]}
            other.event("topics", "retractLink", retract, status=422)
            owner.event("topics", "retractLink", retract)
            assert call(port, route, other.cookie)[0]["item"]["webLinks"]["links"] == []
        with host(binary, db, operator, port):
            assert owner.event("document-index", "pin", values, event_id=accepted_id) == accepted
            assert owner.event("document-index", "pin", refused_args, event_id=refused_id, status=422) == denied
            assert other.view("document-index")["entries"][0]["caption"] == "Guide"
    print("Verified authored link validation for Topics and independent Document index")


if __name__ == "__main__":
    check(Path(sys.argv[1]).resolve())
