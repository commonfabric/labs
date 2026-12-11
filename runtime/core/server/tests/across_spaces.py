"""Bind a verified Topics projection by typed field names and verify source revocation."""

import argparse
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import uuid

from http_acceptance import call, running_server
from many_spaces import session


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-bindings-") as temp:
        directory = Path(temp)
        config = directory / "spaces.json"
        binding = {
            "name": "recent", "consumer": "reader", "source": "board",
            "workload": "topics", "export": "topics",
            "lock": {"number": {"id": 18}, "title": {"id": 29, "former": ["caption"]}},
            "fields": [{"id": 4, "name": "caption", "kind": "string"}, {"id": 1, "name": "number", "kind": "integer"}]
        }
        manifest = {"spaces": ["reader", "board"], "bindings": [binding]}
        config.write_text(json.dumps(manifest))
        grant_file = directory / "board.exports.json"
        with running_server(binary, directory) as port:
            source, author, _ = session(port, "board")
            target, approved, viewer = session(port, "reader")
            _, denied, _ = session(port, "reader")
            endpoint = target + "/bindings/recent"
            call(port, endpoint, approved, status=403)
            call(port, target + "/bindings/missing", approved, status=404)
            call(port, source + "/view?workload=topics", author)
            with sqlite3.connect(directory / "board.sqlite") as db:
                digest = db.execute("SELECT plan_hash FROM spaces WHERE workload='topics' AND scope=''").fetchone()[0]
            grant = {"consumer":"reader","binding":"recent","export":"topics","workload":"topics","viewer":viewer,
                     "plan_digest":digest, "fields":{"18":"number","29":"title"}}
            grant_file.write_text(json.dumps([grant]))
            empty, _ = call(port, endpoint, approved)
            assert empty == {"kind":"rows","source":"board","generation":1,"position":0,"rows":[],"label":{"confidentiality":[],"integrity":[]}}
            event = {"workload":"topics","action":"file","args":{"title":"Visible title","body":"Excluded field"},"id":str(uuid.uuid4())}
            call(port, source+"/event", author, event)
            latest, _ = call(port,endpoint,approved)
            assert latest["position"] == 1 and latest["rows"] == [{"4":"Visible title","1":1}]
            call(port,endpoint,denied,status=403)
            grant_file.write_text("[]")
            call(port,endpoint,approved,status=403)
            grant_file.write_text(json.dumps([{**grant,"fields":{"18":"number","29":"body"}}]))
            call(port,endpoint,approved,status=403)
            grant_file.write_text(json.dumps([grant]))
        binding["fields"].reverse()
        config.write_text(json.dumps(manifest))
        with running_server(binary,directory,port):
            assert call(port,endpoint,approved)[0] == latest
        binding["fields"][0]["kind"]="boolean"
        config.write_text(json.dumps(manifest))
        refused = subprocess.run([binary, directory, "0"], capture_output=True, timeout=5)
        assert refused.returncode and b"Incompatible consumer field" in refused.stderr
    print("Passed typed public export, renamed field, distinct empty/refused/unavailable, revocation and reopen")


if __name__ == "__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary",type=Path)
    check(parser.parse_args().binary.resolve())
