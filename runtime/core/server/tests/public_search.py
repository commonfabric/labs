"""Verify workload-isolated public FTS and preserved archival Topics results."""

import argparse
from contextlib import closing
import json
import os
from pathlib import Path
import re
import sqlite3
import statistics
import subprocess
import tempfile
import time
from unittest.mock import patch
from urllib.parse import urlencode
from uuid import uuid4

from http_acceptance import Actor, call, running_server
from http.client import HTTPConnection
from presentation_cutover import artifact_file, catalog, entry
from installed_pattern import host, loader
from topics_edit import archive_state, copied

NAMES = ("workshop-handbook", "equipment-bulletins")
SOURCE = Path(__file__).parent / "fixtures/workshop-search.ts"


def search(port, cookie, term, *, workload=None, prefix=False, status=200):
    query = {"query": term, "prefix": str(prefix).lower()}
    if workload:
        query["workload"] = workload
    return call(port, "/api/search?" + urlencode(query), cookie, status=status)[0]


def read_frame(response):
    line = response.readline()
    assert line.startswith(b"data: "), line
    assert response.readline() == b"\n"
    return json.loads(line[6:])


def artifact(directory, page_size=2):
    source = SOURCE.read_text().replace("  type Verb,", "  UI,\n  type Verb,")
    source = source.replace("  seedRows,", "  seedRows,\n  publicSearchHits,\n  publicSearchState,\n  publicWindowRows,\n  publicWindowState,\n  selectedItemRows,\n  selectedItemPreviewRows,\n  selectedItemState,\n  selectedItemValue,\n  template,")
    source = source.replace('["edition", "notes"],', '["edition", "notes", "annotations", "edits"],', 1)
    source = source.replace("pattern<Ledger, Visible>", "pattern<Ledger, Visible & { [UI]: unknown }>")
    display = """
    [UI]: template(
      (
        _view: Pick<Visible, "entries">,
        _verbs: Pick<Visible, "put" | "erase">,
      ) => (
        <div>
        {selectedItemState("active") ? (
          <section data-item-detail="" aria-label="Handbook entry">
            <a href="#" data-item-board="">Back to records</a>
            {selectedItemState("error") && <p role="status">{selectedItemState("error")}</p>}
            {selectedItemState("loading") && !selectedItemValue("title", "text") && <p role="status">Opening entry…</p>}
            {selectedItemValue("title", "text") && <h2>{selectedItemValue("title", "text")}</h2>}
            {selectedItemValue("content", "text") && <p>{selectedItemValue("content", "text")}</p>}
            {selectedItemValue("edition", "text", "provenance") && <p>{"Catalog: " + selectedItemValue("edition", "text", "provenance")}</p>}
            {selectedItemPreviewRows([{
              projection: "provenance",
              collection: "edits",
              key: "identifier",
              fields: { title: ["title", "text"], edition: ["edition", "integer"], url: ["url", "httpUrl"] },
            }], 2).map((record) => (
              <p key={record.$key}>
                {record.title + ": " + record.edition}
                {record.url && <a href={record.url} data-external-link="" target="_blank" rel="noopener noreferrer">{record.title + " source"}</a>}
              </p>
            ))}
            {selectedItemRows([{
              projection: "provenance",
              collection: "annotations",
              key: "identifier",
              fields: { annotation: ["content", "text"] },
            }], 2, "No annotations.").map((annotation) => (
              <p key={annotation.$key}>{annotation.annotation}</p>
            ))}
          </section>
        ) : (
        <section aria-label="Workshop handbook" data-item-list="">
          <h2>Workshop handbook</h2>
          {!publicSearchState("active") && publicWindowState("hasRows") && <section aria-label="Handbook catalog">
            {publicWindowRows({edition: ["provenance", "edition", "text"]}).map((entry) => (
              <article key={entry.$key}>
                <h3>{entry.title}</h3>
                <p>{entry.edition}</p>
                <a href="#" data-item-key={entry.itemKey}>Open catalog entry</a>
              </article>
            ))}
          </section>}
          <form data-public-search="form">
            <label>
              Search the handbook<input name="query" value={publicSearchState("query")} maxLength={500} required />
            </label>
            <button type="submit">Find entries</button>
          </form>
          {publicSearchState("active") && <button type="button" data-public-search="clear">
            Clear matches
          </button>}
          <div data-public-search="status" />
          <section aria-label="Handbook matches">
            {publicSearchHits({
              edition: ["provenance", "edition", "text"],
            }).map((hit) => (
              <article key={hit.$key}>
                <h3>{hit.title}</h3>
                <p>{hit.excerpt}</p>
                <span>{"Entry " + hit.position}</span>
                {hit.edition && <p>{hit.edition}</p>}
                <a href="#" data-item-key={hit.itemKey}>Read entry</a>
              </article>
            ))}
          </section>
        </section>
        )}
        </div>
      ),
    ),
"""
    display = display.replace('], 2, "No annotations.")', f'], {page_size}, "No annotations.")')
    source = source.replace("    erase: erase({ entries }),", "    erase: erase({ entries }),\n" + display)
    path = directory / "workshop-public-search.tsx"
    path.write_text(source)
    return loader.compile_source(path, SOURCE.with_suffix(".lock.json"), "Workshop handbook")


def item_links(value):
    if isinstance(value, dict):
        if "data-item-key" in value.get("attrs", {}):
            yield value["attrs"]
        for member in value.values():
            yield from item_links(member)
    elif isinstance(value, list):
        for member in value:
            yield from item_links(member)


def binding_nodes(value, condition):
    if isinstance(value, dict):
        if condition(value):
            yield value
        for member in value.values():
            yield from binding_nodes(member, condition)
    elif isinstance(value, list):
        for member in value:
            yield from binding_nodes(member, condition)


def install(operator, compiled):
    for name in NAMES:
        assert loader.install(operator, "default", name, compiled)["installed"]


def browser(binary, directory, compiled):
    operator = directory / "browser-op"
    with host(binary, directory / "browser.sqlite", operator, 0) as (_, port):
        install(operator, compiled)
        with closing(sqlite3.connect(directory / "browser.sqlite")) as db, db:
            db.execute("INSERT INTO row_item_archive VALUES(?,?,?,?)", (
                NAMES[0], "customer-tool", json.dumps({"edition": "Paper catalog"}),
                json.dumps({"edition": "Paper catalog", "notes": "Detail only", "edits": [{"identifier": "one", "title": "Edition", "edition": 7, "url": "https://example.test/catalog"}, {"identifier": "two", "title": "Unsafe edition", "edition": 8, "url": "javascript:alert(1)"}, {"identifier": "three", "title": "Discarded edition", "edition": 9}], "annotations": [
                    {"identifier": number, "content": f"Note {number}", "unused": "Raw archive only"}
                    for number in range(1, 4)
                ]}),
            ))
        subprocess.run(
            ["node", "runtime/row-client/test/public-search.cjs", f"http://127.0.0.1:{port}/"],
            check=True, timeout=60, cwd=SOURCE.parents[5],
        )
    print("Authored public search verified live match updates, deletion, and alias isolation")


def exercise(binary, directory, compiled):
    database = directory / "workshop.sqlite"
    operator = directory / "op"
    with host(binary, database, operator, 0) as (_, port):
        install(operator, compiled)
        missing_lookup = json.loads(compiled)
        del missing_lookup["display"]["publicSearchLookup"]
        try:
            loader.install(operator, "default", "unbound-search-controls", json.dumps(missing_lookup))
        except ValueError as error:
            assert "template" in str(error)
        else:
            raise AssertionError("Unbound template search controls were accepted")
        for row_mode in ["searchHits", "windowRows"]:
            unsafe_metadata = json.loads(compiled)
            [mapped] = binding_nodes(unsafe_metadata["display"]["template"], lambda node: node.get("rows") == {row_mode: True})
            mapped["searchFields"]["edition"] = ["provenance", "notes", "text"]
            try:
                loader.install(operator, "default", "undeclared-window-fields", json.dumps(unsafe_metadata))
            except ValueError as error:
                assert "template" in str(error)
            else:
                raise AssertionError(f"A detail-only archive field appeared in {row_mode}")
        invalid_children = json.loads(compiled)
        [children] = binding_nodes(invalid_children["display"]["template"], lambda node: node.get("op") == "itemChildren")
        children["sources"][0]["fields"]["annotation"] = ["identifier", "manage"]
        try:
            loader.install(operator, "default", "unchecked-child-permission", json.dumps(invalid_children))
        except ValueError as error:
            assert "template" in str(error)
        else:
            raise AssertionError("An archived item supplied live management evidence")
        private_field = json.loads(compiled)
        item_field = next(binding_nodes(private_field["display"]["template"], lambda node: node.get("op") == "itemValue"))
        item_field["field"] = "issuer"
        try:
            loader.install(operator, "default", "unchecked-item-field", json.dumps(private_field))
        except ValueError as error:
            assert "template" in str(error)
        else:
            raise AssertionError("An unprojected field appeared on an item screen")
        foreign_preview = json.loads(compiled)
        preview = next(binding_nodes(foreign_preview["display"]["template"], lambda node: node.get("op") == "itemPreview"))
        preview["sources"][0].update(projection="$item", collection="backlinks", key="key")
        try:
            loader.install(operator, "default", "foreign-item-preview", json.dumps(foreign_preview))
        except ValueError as error:
            assert "template" in str(error)
        else:
            raise AssertionError("An installed artifact acquired a retained Topics projection")
        wrong_link = json.loads(compiled)
        link = next(item_links(wrong_link["display"]["template"]))
        link["data-item-key"] = {"slot": "body"}
        try:
            loader.install(operator, "default", "unchecked-hit-link", json.dumps(wrong_link))
        except ValueError as error:
            assert "template" in str(error)
        else:
            raise AssertionError("An arbitrary field navigated as a ranked item")
        invalid = json.loads(compiled)
        invalid["display"]["publicSearchLookup"]["body"] = "title"
        try:
            loader.install(operator, "default", "ambiguous-public-index", json.dumps(invalid))
        except ValueError as error:
            assert "two text fields" in str(error)
        else:
            raise AssertionError("A duplicate text field enabled search")
        for index, summary in enumerate([
            {"window": "unbounded", "fields": ["edition"]},
            {"window": "entries", "fields": ["undeclared"]},
        ]):
            invalid = json.loads(compiled)
            invalid["display"]["publicItemArchive"]["summary"] = summary
            del invalid["display"]["template"]
            try:
                loader.install(operator, "default", f"invalid-summary-{index}", json.dumps(invalid))
            except ValueError as error:
                assert "Invalid public item archive projection" in str(error)
            else:
                raise AssertionError("An unverified archive summary was accepted")
        writer = Actor(port)
        observer, cookie = call(port, "/api/session?role=reader")
        assert observer["actor"]["role"] == "reader"
        reader = cookie.split(";")[0]
        for name in NAMES:
            assert [hit["key"] for hit in search(port, reader, "caliper", workload=name)["hits"]] == ["W-0013"]
        key = "W-4099"
        edition = {"key": key, "position": 7, "headline": "Caliper journal", "notes": "Check the brass fixture"}
        trial = {**edition, "position": 42, "headline": "Dial journal", "notes": "Check the steel fixture"}
        event_id = str(uuid4())
        receipt = writer.event(NAMES[0], "put", edition, event_id=event_id)
        writer.event(NAMES[1], "put", trial)
        with closing(sqlite3.connect(database)) as db, db:
            db.execute("INSERT INTO row_item_archive VALUES(?,?,?,?)", (
                NAMES[0], key, json.dumps({"edition": "Paper catalog", "notes": "Detail only"}),
                json.dumps({"edition": "Paper catalog", "notes": "Detail only"}),
            ))
        [card] = writer.view(NAMES[0])["entries"]
        assert card["provenance"] == {"edition": "Paper catalog"}
        assert "provenance" not in writer.view(NAMES[1])["entries"][0]
        point, _ = call(port, "/api/item?" + urlencode({"workload": NAMES[0], "key": key}), reader)
        assert point["item"]["provenance"] == {"edition": "Paper catalog", "notes": "Detail only"}
        read_back = search(port, reader, "brass fix", workload=NAMES[0], prefix=True)["hits"]
        hit, = read_back
        assert hit["provenance"] == {"edition": "Paper catalog"}
        assert hit["key"] == key and hit["number"] == 7 and hit["title"] == "Caliper journal"
        assert hit["spans"] == [{"field": 1, "start": 10, "end": 15}, {"field": 1, "start": 16, "end": 23}]
        assert search(port, reader, "brass", workload=NAMES[1])["hits"] == []
        assert search(port, reader, "steel", workload=NAMES[0])["hits"] == []
        search(port, None, "brass", workload=NAMES[0], status=401)
        search(port, reader, "brass", workload="home", status=404)
        writer.event(NAMES[0], "put", {**edition, "position": 0, "notes": "invalid change"}, status=422)
        assert search(port, reader, "brass fix", workload=NAMES[0], prefix=True)["hits"] == read_back
    with host(binary, database, operator, port):
        assert writer.event(NAMES[0], "put", edition, event_id=event_id) == receipt
        assert search(port, reader, "brass fix", workload=NAMES[0], prefix=True)["hits"] == read_back
        route = "/api/search/subscribe?" + urlencode({"workload": NAMES[0], "query": "ceramic"})
        with closing(HTTPConnection("127.0.0.1", port, timeout=8)) as connection:
            connection.request("GET", route, headers={"Cookie": reader})
            with connection.getresponse() as events:
                assert events.status == 200
                assert read_frame(events)["hits"] == []
                writer.event(NAMES[1], "put", {**trial, "notes": "Check a separate ceramic fixture"})
                writer.event(NAMES[0], "put", {**edition, "notes": "Check the ceramic fixture"})
                [observed] = read_frame(events)["hits"]
                assert observed["provenance"] == {"edition": "Paper catalog"}
                assert observed["key"] == key and observed["title"] == edition["headline"]
        assert search(port, reader, "brass", workload=NAMES[0])["hits"] == []
        assert len(search(port, reader, "ceramic", workload=NAMES[0])["hits"]) == 1
        writer.event(NAMES[1], "erase", {"key": key})
        assert search(port, reader, "steel", workload=NAMES[1])["hits"] == []
        assert len(search(port, reader, "ceramic", workload=NAMES[0])["hits"]) == 1
    checkpoints = directory / "checkpoints"
    checkpoints.mkdir(mode=0o700)
    point = subprocess.check_output(
        [binary, "--checkpoint-workload", database, NAMES[0], checkpoints], text=True,
    ).strip()
    branch = directory / "branch"
    copied_db = subprocess.check_output([binary, "--fork-workload", point, branch], text=True).strip()
    with patch.dict(os.environ, {"CF_ROW_CATALOG": str(branch / "catalog.json")}):
        with running_server(binary, Path(copied_db)) as fork_port:
            fork_reader = Actor(fork_port)
            assert len(search(fork_port, fork_reader.cookie, "ceramic", workload=NAMES[0])["hits"]) == 1
            search(fork_port, fork_reader.cookie, "ceramic", workload=NAMES[1], status=404)
    print("Two authored workload indexes isolate shared row keys, refusal, edits, deletes, committed receipts, workload-specific streaming and fork rebuild")


def archive(binary, directory, snapshot, old_release, compiled):
    database = directory / "topics.sqlite"
    copied(snapshot, database)
    checksum = archive_state(database)
    assert checksum[0] >= 4000
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        body, = db.execute(
            "SELECT body FROM rows WHERE workload='topics' AND relation='topics' ORDER BY row_key LIMIT 1"
        ).fetchone()
    words = re.findall(r"[a-zA-Z]{5,}", json.loads(body)["title"])
    query = max(words, key=len)
    with patch.dict(os.environ, {"CF_ROW_RELEASE": str(old_release)}):
        with running_server(old_release / "commonfabric-row-server", database) as port:
            reader = Actor(port)
            before = search(port, reader.cookie, query)
            assert before["hits"]
            old_samples = []
            for _ in range(30):
                started = time.perf_counter()
                assert search(port, reader.cookie, query) == before
                old_samples.append(1000 * (time.perf_counter() - started))
            with_archive = next(hit["key"] for hit in before["hits"] if "archive" in hit)
            detail = call(port, "/api/topic?" + urlencode({"key": with_archive}), reader.cookie)[0]
    selected_catalog = catalog(binary)
    current = entry(selected_catalog, "topics")
    successor = current["artifact"]
    predecessor = entry(json.loads((old_release / "demo-catalog.json").read_bytes()), "topics")["artifact"]
    assert predecessor["plan"] == successor["plan"]
    current["artifact"] = predecessor
    prior_catalog = artifact_file(directory, "prior-search-catalog", selected_catalog)
    artifact_file_path = artifact_file(directory, "topics-search-successor", successor)
    with patch.dict(os.environ, {"CF_ROW_CATALOG": str(prior_catalog)}):
        with running_server(binary, database, port):
            if predecessor.get("display", {}).get("publicSearchLookup"):
                assert search(port, reader.cookie, query, workload="topics") == before
            else:
                search(port, reader.cookie, query, workload="topics", status=404)
            assert call(port, "/api/topic?" + urlencode({"key": with_archive}), reader.cookie)[0] == detail
        started = time.perf_counter()
        report = json.loads(subprocess.check_output(
            [binary, "--upgrade-workload", database, "topics", artifact_file_path], text=True,
        ))
        upgrade_ms = 1000 * (time.perf_counter() - started)
        assert report["from"] == report["to"] and report["rewrittenRows"] == 0
    with closing(sqlite3.connect(database.as_uri() + "?mode=ro", uri=True)) as db:
        namespace, = db.execute("SELECT class FROM row_public_search_bindings WHERE workload='topics'").fetchone()
        assert namespace > 0
        assert db.execute("SELECT count(*) FROM row_topic_fts_rows WHERE class=?", (namespace,)).fetchone()[0] >= 4000
        assert db.execute("SELECT count(*) FROM row_topic_fts_rows WHERE class=0").fetchone()[0] == 0
        assert db.execute("SELECT count(*) FROM row_topic_fts_version").fetchone()[0] == 0
    operator = directory / "archive-op"
    with host(binary, database, operator, port):
        assert search(port, reader.cookie, query, workload="topics") == before
        install(operator, compiled)
        reader.event(NAMES[0], "put", {
            "key": with_archive, "position": 3, "headline": query, "notes": query,
        })
        samples = []
        for _ in range(30):
            started = time.perf_counter()
            assert search(port, reader.cookie, query) == before
            samples.append(1000 * (time.perf_counter() - started))
        assert call(port, "/api/topic?" + urlencode({"key": with_archive}), reader.cookie)[0] == detail
    assert archive_state(database) == checksum
    print(f"{checksum[0]} archived topics unchanged after {upgrade_ms:.1f} ms stopped index adoption, exact scores/spans/archives and detail, median Topics search {statistics.median(old_samples):.2f}→{statistics.median(samples):.2f} ms (30 loopback reads each)")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--browser", action="store_true")
    parser.add_argument("--copy-archive", type=Path)
    parser.add_argument("--previous-release", type=Path)
    args = parser.parse_args()
    if bool(args.copy_archive) != bool(args.previous_release):
        parser.error("supply both --copy-archive and --previous-release")
    with tempfile.TemporaryDirectory(prefix="row-public-search-") as root:
        directory = Path(root)
        compiled = artifact(directory)
        exercise(args.binary.resolve(), directory, compiled)
        if args.browser:
            browser(args.binary.resolve(), directory, compiled)
        if args.copy_archive:
            archive(args.binary.resolve(), directory, args.copy_archive.resolve(), args.previous_release.resolve(), compiled)
