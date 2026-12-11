"""Exercise authored related selections over scoped indexed collection roots."""

import argparse
from contextlib import contextmanager
import http.client
import json
from pathlib import Path
import subprocess
import tempfile
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader
from presentation_cutover import artifact_file, catalog, entry
from shared_chat import rooms
from view_subscription import read_frame


def notebook(directory):
    fixture = Path(__file__).parent / "fixtures/specimen-notebook.ts"
    source = fixture.read_text()
    source = source.replace("  type Verb,", "  UI,\n  type Verb,")
    source = source.replace("  rowKey,", "  attachmentDirectoryAvailable,\n  groupedChoices,\n  hasProjectedKey,\n  principalBadge,\n  projectedKeyCount,\n  relatedIsSelected,\n  rowKey,\n  scopeLabel,\n  scopedRows,\n  selectedRelatedHasKey,\n  selectedRelatedRootKey,\n  selectedRelatedRootText,\n  template,\n  textExcerpt,\n  viewerCanWrite,\n  viewerIs,")
    source = source.replace("entries: { $key: string; label: string }[];", "entries: { $key: string; label: string; parent: string; issuer: Specimen[\"issuer\"] }[];")
    source = source.replace("    label: row.label,", "    label: row.label,\n    parent: row.parent,\n    issuer: row.issuer,")
    source = source.replace("  recordPhotographed: Verb<RecordSpecimen>;", "  recordPhotographed: Verb<Followup>;\n  [UI]: unknown;")
    source = source.replace("const recordPhotographed = handler<RecordSpecimen, Notebook>(", """interface Followup extends RecordSpecimen {
  parent: string;
}
const recordPhotographed = handler<Followup, Notebook>(""")
    begin = source.index("const recordPhotographed")
    source = source[:begin] + source[begin:].replace('parent: "",', "parent: event.parent,", 1)
    source = source.replace("  record: record({ specimens }),", '''
  [UI]: template((view: Pick<View, "entries">, _verbs: Pick<View, "record">) => (
    <section data-related-collection="specimens">
      <h2>{scopeLabel("Field specimens", "Unnamed specimen room")}</h2>
      {attachmentDirectoryAvailable() && <p>Photograph directory available</p>}
      <p>{viewerCanWrite() ? "Writer mode" : "Reader mode"}</p>
      {selectedRelatedRootKey() && <p>{"Selected specimen " + selectedRelatedRootText("entries", "label")}</p>}
      {selectedRelatedHasKey("entries", "label", "Granite seam") && <p>Seam present in selection</p>}
      <p>{hasProjectedKey(view.entries, "label", "Quartz") ? "Quartz is visible" : "Quartz is outside the window"}</p>
      <p>{`Specimen ${"A💙Z".slice(1, -1)} · ${2}`}</p>
      <p>{textExcerpt("  💙  Δ  ", 3)}</p>
      <p>{textExcerpt("  💙  Δ  ζ  ", 3)}</p>
      <p>{"Quartz count " + projectedKeyCount(view.entries, "$key", "missing")}</p>
      {scopedRows(view.entries, "related", (row) => row.parent === selectedRelatedRootKey()).map((row) => (
        <p key={row.$key}>{"Filtered record " + row.label}</p>
      ))}
      {scopedRows(view.entries, "view", (row) => row.parent === "").map((entry) => (
        <article key={entry.$key}>
          <button type="button" aria-expanded={relatedIsSelected(entry.$key)} data-related-select={entry.$key}>{entry.label}</button>
          <span>{viewerIs(entry.issuer) ? "Recorded by you" : "Recorded by another visitor"}</span>
          <span data-test-badge="">{principalBadge(entry.issuer)}</span>
          {groupedChoices("entries", "parent", entry.$key, "label", ["Granite seam", "Unrelated inclusion"], "present", "related").map((choice) => (
            <p key={choice.$key}>{choice.value + " tally " + choice.count + (choice.mine ? " by me" : "")}</p>
          ))}
        </article>
      ))}
    </section>
  )),
  record: record({ specimens }),''')
    source = source.replace("compareRowKeys(a, b)\n  ).map", "compareRowKeys(a, b)\n  ).slice(0, 2).map")
    assert ").slice(0, 2).map" in source
    authored = directory / "related-notebook.tsx"
    authored.write_text(source)
    artifact = json.loads(loader.compile_source(authored, fixture.with_suffix(".lock.json"), "Field Specimens"))
    artifact["roomAdmission"] = "ownerSelectedRoster"
    artifact["attachmentView"] = {"relation":"specimens","source":"entries","output":"photographs"}
    return json.dumps(artifact)


def checklist(directory):
    source = ROOT / "row-patterns/samples/checklist.tsx"
    fixture = directory / "scope-checklist.tsx"
    text = source.read_text().replace("  compositeKey,", "  compositeKey,\n  firstProjectedBoolean,")
    fixture.write_text(text.replace(
        "<h2>Shared checklist</h2>",
        '<h2>{firstProjectedBoolean(view.items, "done") ? "First checked" : "First open"}</h2>',
    ))
    return loader.compile_source(fixture, source.with_suffix(".lock.json"), "Scope checklist")


def thread(port, actor, workload, relation, root, status=200, instance=None):
    args = {"workload": workload, "relation": relation, "root": root, "bound": "true"}
    if instance:
        args["instance"] = instance
    return call(port, "/api/collection-thread?" + urlencode(args), actor, status=status)[0]


@contextmanager
def watch(actor, workload, relation, root, *, instance=None, status=200, bound=True):
    args = {"workload": workload, "relation": relation, "root": root, "bound": str(bound).lower()}
    if instance:
        args["instance"] = instance
    path = "/api/collection-thread/subscribe?" + urlencode(args)
    connection = http.client.HTTPConnection("127.0.0.1", actor.port, timeout=5)
    try:
        connection.request("GET", path, headers={"Cookie": actor.cookie})
        with connection.getresponse() as response:
            assert response.status == status, (response.status, status)
            yield response
    finally:
        connection.close()


def expression(value, operation):
    if isinstance(value, dict):
        if value.get("op") == operation:
            return value
        children = value.values()
    elif isinstance(value, list):
        children = value
    else:
        return None
    return next((found for child in children if (found := expression(child, operation))), None)


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-related-") as folder:
        directory = Path(folder)
        operator = directory / "operator"
        source = notebook(directory)
        with host(binary, directory / "db.sqlite", operator, 0) as (_, port):
            assert loader.install(operator, "default", "field-specimens", source)["installed"]
            broken = json.loads(source)
            broken["display"]["template"][0]["attrs"]["data-related-collection"] = "unverified"
            try:
                loader.install(operator, "default", "bad-related", json.dumps(broken))
            except ValueError as error:
                assert "compiled template" in str(error)
            else:
                raise AssertionError("Accepted an unverified collection marker")
            for suffix, operation, replacement in (
                ("excerpt", "textExcerpt", {"limit": 257}),
                ("membership", "hasProjectedKey", {"rows": {"match": "entries"}}),
                ("related-issuer", "relatedRootText", {"field": "issuer"}),
                ("duplicated-choice", "groupedChoices", {"choices": ["same", "same"]}),
            ):
                malformed = json.loads(source)
                expression(malformed["display"]["template"], operation).update(replacement)
                try:
                    loader.install(operator, "default", "invalid-" + suffix, json.dumps(malformed))
                except ValueError as error:
                    assert "template" in str(error).lower()
                else:
                    raise AssertionError("An unverified display derivation was accepted")
            owner, member, outside = (Actor(port) for _ in range(3))
            assert loader.install(operator, "default", "scope-checklist", checklist(directory))["installed"]
            owner.event("scope-checklist", "add", {"title": "Test first projection"})
            owner.event("field-specimens", "record", {"label": "Granite"})
            owner.event("field-specimens", "record", {"label": "Quartz"})
            granite, quartz = [row["$key"] for row in owner.view("field-specimens")["entries"]]
            owner.event("field-specimens", "recordPhotographed", {"label": "Granite seam", "parent": granite})
            assert [row["label"] for row in thread(port, owner.cookie, "field-specimens", "specimens", granite)["view"]["entries"]] == ["Granite", "Granite seam"]
            assert [row["label"] for row in thread(port, owner.cookie, "field-specimens", "specimens", quartz)["view"]["entries"]] == ["Quartz"]
            thread(port, owner.cookie, "field-specimens", "messages", granite, 404)
            with watch(owner, "field-specimens", "messages", granite, status=404):
                pass
            with watch(owner, "field-specimens", "specimens", granite, status=404, bound=False):
                pass
            with watch(owner, "field-specimens", "specimens", "unknown-root", status=404):
                pass
            unchanged = owner.view("field-specimens")
            with watch(owner, "field-specimens", "specimens", granite) as selected:
                initial = read_frame(selected)
                assert initial["binding"]["actor"]["id"] == owner.id
                owner.event("field-specimens", "recordPhotographed", {"label": "Unrelated inclusion", "parent": quartz})
                owner.event("field-specimens", "recordPhotographed", {"label": "Off-board seam", "parent": granite})
                updated = read_frame(selected)
                assert updated["revision"] > initial["revision"]
                assert [row["label"] for row in updated["view"]["entries"]] == [
                    "Granite", "Granite seam", "Off-board seam",
                ]
                assert owner.view("field-specimens") == unchanged
            room = str(uuid4())
            instance = "shared:" + room
            rooms(owner, {"action": "create", "room": room, "title": "Showcase"})
            rooms(owner, {"action": "bindWorkload", "room": room, "workload": "field-specimens"})
            grant = {"action": "grant", "room": room, "member": member.id}
            rooms(owner, grant)
            owner.event("fabrichat", "send", {"text": "Shared root"}, instance=instance)
            shared = owner.view("fabrichat", instance=instance)["messages"][0]["$key"]
            thread(port, outside.cookie, "fabrichat", "messages", shared, 404, instance)
            _, reader = call(port, "/api/session?role=reader")
            payload = {"origin": f"http://127.0.0.1:{port}", "owner": owner.cookie,
                       "member": member.cookie, "reader": reader.split(";")[0],
                       "room": room, "root": shared, "grant": grant}
            with watch(outside, "fabrichat", "messages", shared, instance=instance, status=404):
                pass
            with watch(member, "fabrichat", "messages", shared, instance=instance) as selected:
                assert read_frame(selected)["binding"]["actor"]["id"] == member.id
            # Revoke a second stream independently of the browser's board stream.
            with watch(member, "fabrichat", "messages", shared, instance=instance) as selected:
                assert read_frame(selected)["binding"]["root"] == shared
                rooms(owner, {**grant, "action": "revoke"})
                assert read_frame(selected) == {"unavailable": True}
                assert selected.readline() == b""
            rooms(owner, grant)
            subprocess.run(["node", "runtime/row-client/test/related-collection.cjs"],
                           cwd=ROOT, input=json.dumps(payload), text=True, check=True, timeout=85)
            thread(port, member.cookie, "fabrichat", "messages", shared, 404, instance)
            rows = owner.view("fabrichat", instance=instance)["messages"]
            assert [row["text"] for row in rows] == ["Shared root", "Revised reply"]
            for i in range(52):
                owner.event("field-specimens", "recordPhotographed", {
                    "label": f"Bounded child {i}", "parent": granite,
                })
            with watch(owner, "field-specimens", "specimens", granite) as selected:
                frame = read_frame(selected)
                entries = frame["view"]["entries"]
                assert len(entries) == 51 and entries[0]["label"] == "Granite"
                assert entries[-1]["label"] == "Bounded child 46"
                assert owner.view("field-specimens") == unchanged
            assert loader.install(operator, "default", "oversized-specimens", source)["installed"]
            owner.event("oversized-specimens", "record", {"label": "Oversized root"})
            large = owner.view("oversized-specimens")["entries"][0]["$key"]
            for i in range(22):
                owner.event("oversized-specimens", "recordPhotographed", {
                    "label": str(i) + "Z" * (24 * 1024), "parent": large,
                })
            thread(port, owner.cookie, "oversized-specimens", "specimens", large, 413)
            with watch(owner, "oversized-specimens", "specimens", large, status=413):
                pass

        retained = catalog(binary)
        chat = entry(retained, "fabrichat")
        previous = next(
            version for version in chat["predecessors"]
            if version["path"].endswith("fabrichat-v7.json")
        )
        version_digest = previous["digest"]
        chat["artifact"] = previous["artifact"]
        chat["predecessors"] = []
        chat.pop("displayFloor", None)
        override = artifact_file(directory, "retained-chat-catalog", retained)
        with host(binary, directory / "retained.sqlite", operator, 0, catalog=override) as (_, port):
            writer = Actor(port)
            descriptor, _ = call(port, "/api/descriptor?workload=fabrichat", writer.cookie)
            assert descriptor["digest"] == version_digest
            assert "toggleMessageEditor" in json.dumps(previous["artifact"]["display"]["template"])
            assert "toggleMessageEditor" not in json.dumps(descriptor["template"])
            assert "toggleReply" in json.dumps(descriptor["template"])
            assert "relatedCollection" not in descriptor
            writer.event("fabrichat", "send", {"text":"Archived display root"})
            subprocess.run(["node", "runtime/row-client/test/related-collection.cjs"],
                           cwd=ROOT, input=json.dumps({
                               "origin": f"http://127.0.0.1:{port}",
                               "owner": writer.cookie, "historical": True,
                           }), text=True, check=True, timeout=30)
    print("Verified authored related selection in independent and FabriChat views")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
