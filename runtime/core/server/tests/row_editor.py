"""Verify local row-editor behavior on an independently authored ledger."""

import argparse
import json
from pathlib import Path
import subprocess
import tempfile

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader


def compile_ledger(directory):
    original = Path(__file__).parent / "fixtures/workshop-search.ts"
    source = original.read_text().replace("  type Verb,", "  UI,\n  type Verb,")
    source = source.replace("  rowKey,", "  rowEditing,\n  rowKey,\n  submit,\n  template,")
    source = source.replace("  put: Verb<Edit>;", "  put: Verb<Edit>;\n  [UI]: unknown;")
    entry = """{view.entries.map((row) => (
      <article key={row.$key}>
        {rowEditing(row.$key) ? (
          <form data-editor-save={row.$key} onSubmit={submit(verbs.put, {
            key: row.$key, position: row.sequence, notes: row.content,
          })}>
            <label>Instrument name<input
              name="headline" value={row.title} data-draft-key={"instrument-" + row.$key}
            /></label>
            <button type="submit">Confirm instrument</button>
            <button type="button" data-editor-toggle={row.$key}>Discard changes</button>
          </form>
        ) : (
          <div>
            <p>{row.title}</p>
            <button type="button" data-editor-toggle={row.$key}>Rename instrument</button>
          </div>
        )}
      </article>
    ))}"""
    display = f"""
    [UI]: template((view: Pick<Visible, "entries">, verbs: Pick<Visible, "put">) => (
      <section aria-label="Instrument ledger">
        <section aria-label="Bench one">{entry}</section>
        <section aria-label="Bench two">{entry}</section>
      </section>
    )),
"""
    source = source.replace("    put: put({ entries }),", display + "    put: put({ entries }),")
    path = directory / "instrument-ledger.tsx"
    path.write_text(source)
    return loader.compile_source(path, original.with_suffix(".lock.json"), "Instrument Ledger")


def find_toggle(value):
    if isinstance(value, dict):
        if "data-editor-toggle" in value.get("attrs", {}):
            return value["attrs"]
        parts = value.values()
    elif isinstance(value, list):
        parts = value
    else:
        return None
    return next((found for part in parts if (found := find_toggle(part)) is not None), None)


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-editor-") as folder:
        directory = Path(folder)
        compiled = compile_ledger(directory)
        operator = directory / "op"
        with host(binary, directory / "rows.sqlite", operator, 0) as (_, port):
            assert loader.install(operator, "default", "instrument-ledger", compiled)["installed"]
            candidate = json.loads(compiled)
            find_toggle(candidate["display"]["template"])["data-editor-toggle"] = {"slot": "title"}
            try:
                loader.install(operator, "default", "invalid-editor", json.dumps(candidate))
            except ValueError as error:
                assert "template" in str(error).lower()
            else:
                raise AssertionError("A non-keyed editor marker was accepted")
            writer = Actor(port)
            _, reader = call(port, "/api/session?role=reader")
            subprocess.run(["node", "runtime/row-client/test/row-editor.cjs"], cwd=ROOT,
                           input=json.dumps({"url": f"http://127.0.0.1:{port}/default/instrument-ledger",
                                             "writer": writer.cookie, "reader": reader.split(";")[0]}),
                           text=True, check=True, timeout=40)
            assert writer.view("instrument-ledger")["entries"][0]["title"] == "Verified micrometer"
    print("Verified independently authored keyed row editor, draft discard, receipt, and reader refusal")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
