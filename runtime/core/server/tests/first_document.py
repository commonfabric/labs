"""Verify first-document authorization, safe serialization and live hand-off."""

import argparse
from contextlib import closing
import http.client
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
from uuid import uuid4

from http_acceptance import call
from installed_pattern import ROOT, host, loader

ROUTES = {"home": "home", "fabrichat": "fabrichat", "topics": "topics",
          "row-id-6c756e63685f706f6c6c": "lunch_poll"}
MARKUP = '</script><img id="untrusted-document" src="invalid">&\u2028'


def document(port, path, cookie=None):
    headers = {"Cookie": cookie} if cookie else {}
    with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as conn:
        conn.request("GET", path, headers=headers)
        with conn.getresponse() as response:
            assert response.status == 200, path
            assert "no-store" in response.getheader("Cache-Control", "")
            assert response.getheader("Set-Cookie") is None
            text = response.read().decode()
    assert "<img id=\"untrusted-document" not in text
    data = re.search(r'<script type="application/json" id="row-first-document">([^<]*)</script>', text)
    return json.loads(data[1]) if data else None


def principal(port, prefix, role):
    value, cookie = call(port, prefix + "/api/session?role=" + role)
    return value["actor"], cookie.split(";")[0]


def send(port, prefix, writer, text):
    call(port, prefix + "/api/event", writer, {
        "id": str(uuid4()), "workload": "fabrichat", "action": "send",
        "args": {"text": text},
    })


def check(port, prefix, canonical, browser, operator, checklist):
    name = "row-id-checklist"
    space = prefix.rsplit("/", 1)[-1] or "default"
    loader.install(operator, space, name, checklist)
    routes = {**ROUTES, "row-id-" + name.encode().hex(): name}
    actor, writer = principal(port, prefix, "writer")
    observer, reader = principal(port, prefix, "reader")
    send(port, prefix, writer, MARKUP)
    call(port, prefix + "/api/event", writer, {
        "id": str(uuid4()), "workload": "home", "action": "editProfile",
        "args": {"name": "First document profile", "bio": "Private profile"},
    })
    call(port, prefix + "/api/event", writer, {
        "id": str(uuid4()), "workload": "topics", "action": "file",
        "args": {"title": "First document topic", "body": "Fixture"},
    })
    for slug, workload in routes.items():
        for identity, cookie in ((actor, writer), (observer, reader)):
            result = document(port, canonical + "/" + slug, cookie)
            assert result["workload"] == workload
            assert result["frame"]["actor"] == identity
            assert result["frame"]["descriptor"]["id"] == workload
            if identity["role"] == "reader":
                assert "prediction" not in result["frame"]
            if workload == "home":
                profile = result["frame"]["view"]["profile"]
                assert profile == ({"name": "First document profile", "bio": "Private profile"}
                                   if identity == actor else None)
            if workload == "fabrichat":
                assert result["frame"]["view"]["messages"][0]["text"] == MARKUP
        assert document(port, canonical + "/" + slug) is None
        assert document(port, canonical + "/" + slug, writer.split("=")[0] + "=expired") is None
    assert document(port, canonical + "/fabrichat?role=reader", writer) is None
    for key, exists in [(1, True), (2884, False)]:
        path = f"{canonical}/top/{key}"
        for identity, token in [(actor, writer), (observer, reader)]:
            item = document(port, path, token)["frame"]["itemDetail"]
            assert item["actor"] == identity
            assert (item["item"]["key"] if exists else item["key"]) == f"[{key}]"
            assert bool(item.get("missing")) == (not exists)
        assert document(port, path) is None
    for invalid in ["00", "1/comments", "9007199254740992"]:
        if not prefix:
            assert document(port, canonical + "/top/" + invalid, reader) is None
    if prefix:
        assert document(port, "/trial/fabrichat", writer) is None
        neighbor = "/spaces/neighbor"
        neighbor_actor, neighbor_cookie = principal(port, neighbor, "reader")
        assert document(port, neighbor + "/fabrichat", neighbor_cookie)["frame"]["actor"] == neighbor_actor
        assert document(port, neighbor + "/fabrichat", writer) is None
        borrowed = neighbor_cookie.split("=")[0] + "=" + writer.split("=")[1]
        assert document(port, neighbor + "/fabrichat", borrowed) is None
        assert document(port, neighbor + "/row-id-" + name.encode().hex(), neighbor_cookie) is None
    if browser:
        subprocess.run(
            ["node", "runtime/row-client/test/first-document.cjs"],
            cwd=ROOT, text=True, check=True, timeout=70,
            input=json.dumps(dict(origin=f"http://127.0.0.1:{port}", scope=prefix,
                                  canonical=canonical, writer=writer, reader=reader,
                                  routes=routes, markup=MARKUP)),
        )


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("host", type=Path, help="A server binary or packaged release directory")
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    binary = args.host.resolve()
    if binary.is_dir():
        os.environ["CF_ROW_RELEASE"] = str(binary)
        binary = binary / "commonfabric-row-server"
    source = ROOT / "row-patterns/samples/checklist.tsx"
    checklist = loader.compile_source(source, source.with_suffix(".lock.json"), "Shared checklist")
    with tempfile.TemporaryDirectory(prefix="row-first-document-", dir="/tmp") as folder:
        root = Path(folder)
        with host(binary, root / "default.sqlite", root / "single-op", 0) as (_, port):
            check(port, "", "/default", args.browser, root / "single-op", checklist)
        many = root / "many"
        many.mkdir()
        (many / "spaces.json").write_text(json.dumps({"spaces": ["trial", "neighbor"]}))
        with host(binary, many, root / "many-op", 0) as (_, port):
            check(port, "/spaces/trial", "/spaces/trial", args.browser, root / "many-op", checklist)
    print("Verified first documents for authenticated writers and readers")
