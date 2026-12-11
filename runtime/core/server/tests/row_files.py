"""Run shared file controls on an independently authored room collection."""

import argparse
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader
from named_room_admission import bind, grant, room

WORKLOAD = "photo-notebook"


def check(binary):
    with TemporaryDirectory(dir="/tmp", prefix="row-photos-") as scratch:
        directory = Path(scratch)
        database, operator = directory / "photos.sqlite", directory / "op"
        source = ROOT / "row-patterns/samples/photo-notebook.tsx"
        artifact = json.loads(loader.compile_source(source, source.with_suffix(".lock.json"), "Field notebook"))
        artifact["roomAdmission"] = "ownerSelectedRoster"
        artifact["attachmentView"] = {
            "relation": "specimens", "source": "entries", "output": "photographs",
            "compose": {"record": {"verb": "recordPhotographed"}},
        }
        with host(binary, database, operator, 0) as (_, port):
            loader.install(operator, "default", WORKLOAD, json.dumps(artifact).encode())
            owner, peer, stranger = [Actor(port) for _ in range(3)]
            key, instance = room(owner, "Sample cabinet")
            grant(owner, key, peer.id)
            bind(owner, key, workload=WORKLOAD)
            owner.event(WORKLOAD, "record", {"label": "Sandstone"}, instance=instance)
            descriptor, _ = call(port, f"/api/descriptor?workload={WORKLOAD}", owner.cookie)
            assert descriptor["fileControls"] == {"source": "entries", "output": "photographs", "upload": True}
            assert peer.view(WORKLOAD, instance=instance)["photographs"] == []
            assert stranger.view(WORKLOAD, instance=instance, status=404) is None
            subprocess.run(
                ["node", "runtime/row-client/test/row-files.cjs", f"http://127.0.0.1:{port}/"],
                input=json.dumps({"owner": owner.cookie, "peer": peer.cookie, "peerId": peer.id, "room": key}),
                text=True, check=True, timeout=60, cwd=ROOT,
            )
        with host(binary, database, operator, port):
            assert peer.view(WORKLOAD, instance=instance, status=404) is None
            assert [f["name"] for f in owner.view(WORKLOAD, instance=instance)["photographs"]] == ["field.txt", "sample.png"]
    print("Independent Notebook browser file controls preserve owner, bytes, previews and revocation")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
