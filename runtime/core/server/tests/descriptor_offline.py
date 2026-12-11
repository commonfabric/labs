"""Exercise catalog-only rendering and scoped stale display in Chromium."""

import argparse
import json
from pathlib import Path
import subprocess
import tempfile
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader
from presentation_cutover import artifact_file, catalog, entry


def run(binary):
    source = ROOT / "row-patterns/samples/checklist.tsx"
    checklist = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Harbor Operations"))
    del checklist["display"]["template"]
    bundled = catalog(binary)
    with tempfile.TemporaryDirectory(prefix="row-descriptors-") as folder:
        directory = Path(folder)
        synthetic = artifact_file(directory, "alternate", [{
            "id": "harbor-operations", "description": "Operator-declared startup fixture",
            "private": False, "predict": False, "file": str(source), "artifact": checklist,
        }])
        lunch = entry(bundled, "lunch_poll")
        retained = next(row for row in lunch["predecessors"]
                        if row["digest"] == "8c5b57b720db87ea452c2f0d576be83f36fc65be3c27d30488f05637bd4cef58")
        retired = artifact_file(directory, "retired", [{
            **lunch, "artifact": retained["artifact"], "predecessors": [],
        }])
        with host(binary, directory / "writer.sqlite", directory / "ow", 0) as (_, port):
            writer = Actor(port)
            reader, reader_cookie = call(port, "/api/session?role=reader")
            assert reader["actor"]["role"] == "reader"
            reader = reader_cookie.split(";")[0]
            loader.install(directory / "ow", "default", "generated-checklist", json.dumps(checklist))
            writer.event("lunch_poll", "join", {"name": "Offline voter"})
            writer.event("home", "editProfile", {"name": "Private offline sentinel", "bio": "private"})
            writer.event("fabrichat", "send", {"text": "Offline chat sentinel"})
            room = str(uuid4())
            call(port, "/api/chat-rooms", writer.cookie, {
                "action": "create", "room": room, "title": "Independent room",
            })
            instance = "shared:" + room
            writer.event("fabrichat", "send", {"text": "Scoped offline sentinel"}, instance=instance)
            scoped, _ = call(port, "/api/first?workload=fabrichat&instance=" + instance, writer.cookie)
            assert scoped["descriptor"]["id"] == "fabrichat" and "retainStale" not in scoped
            writer.event("topics", "file", {"title": "Offline topic sentinel", "body": "test topic"})
            writer.event("generated-checklist", "add", {"title": "Offline installed sentinel"})
            for name in ["lunch_poll", "home", "fabrichat", "topics", "generated-checklist"]:
                for cookie, retain in [(writer.cookie, name == "lunch_poll"), (reader, False)]:
                    frame, _ = call(port, "/api/first?workload=" + name, cookie)
                    assert frame["descriptor"]["id"] == name
                    assert (frame.get("retainStale") is True) == retain
                    assert (frame["descriptor"]["template"] is None) == (name == "generated-checklist")
            with host(binary, directory / "other.sqlite", directory / "oa", 0, catalog=synthetic) as (_, alternate):
                with host(binary, directory / "archive.sqlite", directory / "or", 0, catalog=retired) as (_, archived):
                    subprocess.run(
                        ["node", ROOT / "runtime/row-client/test/descriptor-offline.cjs"],
                        input=json.dumps({
                            "origin": f"http://127.0.0.1:{port}", "writer": writer.cookie, "reader": reader,
                            "alternate": f"http://127.0.0.1:{alternate}", "archived": f"http://127.0.0.1:{archived}",
                            "instance": instance,
                        }),
                        text=True, cwd=ROOT, check=True, timeout=70,
                    )
    print("Catalog descriptors render four workloads and generated views, with active-writer-only stale Lunch")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    run(parser.parse_args().binary.resolve())
