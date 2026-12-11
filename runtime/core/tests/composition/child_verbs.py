"""Exercise two imported verbs over one checked child occurrence."""

import argparse
import json
from pathlib import Path
import shutil
import sqlite3
import subprocess
import sys
import tempfile
from uuid import uuid4

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader

NAME = "poll-option-controls"
SITE = "OptionControls"


def rows(database):
    with sqlite3.connect(database) as connection:
        snapshot = {}
        for relation, key, body in connection.execute(
            "SELECT relation,row_key,body FROM row_values WHERE workload=?", (NAME,)
        ):
            snapshot.setdefault(relation, {})[key] = json.loads(body)
        return snapshot


def target(row):
    return {"site": SITE, "key": row["$key"], "token": row["$childBindings"][SITE]}


def verify_native(native, plan, snapshot, actor, verb, key, expected, declaration):
    request = {
        "op": "event", "plan": plan, "snapshot": snapshot,
        "actor": {"id": actor.id, "role": "writer"},
        "event": verb, "args": {"id": key}, "id": str(uuid4()),
    }
    wire = subprocess.check_output(
        [native], input=json.dumps(request) + "\n", text=True,
    ).strip()
    result = json.loads(wire)
    assert result["ok"], result
    assert result["patches"] == [{"table": "marks", "key": key, "row": expected}]
    return dict(request=request, declaration=declaration, expected=expected, native=wire)


def check(binary, native, wasm, browser):
    source = ROOT / "row-patterns/samples/poll-option-controls.tsx"
    packed = loader.compile_source(source, source.with_suffix(".lock.json"), "Poll option controls")
    artifact = json.loads(packed)
    child = loader.child_node(artifact["display"]["template"], SITE)["child"]
    assert child["verb"] == "placeMark" and child["additionalVerbs"] == ["removeMark"]
    assert child["siteId"] == artifact["fieldLock"]["childSites"][0]["id"]

    with tempfile.TemporaryDirectory(prefix="row-child-verbs-") as scratch, \
         tempfile.TemporaryDirectory(prefix="row-child-op-", dir="/tmp") as operator:
        database = Path(scratch, "multi.sqlite")
        operator = Path(operator)
        consumer = Path(scratch, source.name)
        consumer.write_text(source.read_text().replace(
            'require(title !== "");', 'require(title !== ""); require(title !== "Reserved");',
        ))
        module = source.with_name("poll-option-controls.child.tsx")
        shutil.copy(module, consumer.with_name(module.name))
        other = loader.compile_source(consumer, source.with_suffix(".lock.json"), "Linked option controls")
        assert loader.digest(json.loads(other)["plan"]) != loader.digest(artifact["plan"])
        provider = "option-controls-library"
        linked = loader.link_child(other, packed, provider, SITE)
        frame = json.loads(linked)
        assert not {"placeMark", "removeMark"}.intersection(frame["plan"]["events"])
        consumer.write_text(consumer.read_text().replace(">Add option<", ">Add another option<"))
        successor_lock = Path(scratch, "successor.lock.json")
        successor_lock.write_text(json.dumps({**frame["fieldLock"], "revision": 2}))
        successor = loader.compile_source(consumer, successor_lock, "Linked option controls")
        successor = loader.link_child(successor, packed, provider, SITE)
        digest = loader.digest(json.loads(other)["plan"])

        def install_consumer():
            loader.install(operator, "default", provider, packed)
            result = loader.install(operator, "default", NAME, linked)
            assert result["digest"] == loader.digest(json.loads(other)["plan"])

        with host(binary, database, operator, 0) as (_, port):
            bad = json.loads(packed)
            bad["plan"]["events"]["removeMark"][0]["key"] = "unbound"
            try:
                loader.install(operator, "default", "unbound", json.dumps(bad))
            except ValueError as error:
                assert "unsupported or unbounded bindings" in str(error), error
            else:
                raise AssertionError("The alternate verb bypassed the child owner")
            install_consumer()
            for name in ("digest", "signature", "collision"):
                invalid = json.loads(linked)
                if name == "digest":
                    invalid["display"]["childImport"]["componentDigest"] = "0" * 64
                elif name == "signature":
                    invalid["display"]["verbs"]["removeMark"]["args"] = {}
                else:
                    invalid["plan"]["events"]["removeMark"] = []
                try:
                    loader.install(operator, "default", "mismatched-child", json.dumps(invalid))
                except ValueError as error:
                    assert "pinned binding" in str(error), error
                else:
                    raise AssertionError(f"Invalid {name} installed the secondary verb")
            owner, outsider = Actor(port), Actor(port)
            owner.event(NAME, "add", {"title": "Noodles"})
            owner.event(NAME, "add", {"title": "Salad"})
            outsider.event(NAME, "add", {"title": "Tacos"})
            by_title = {row["title"]: row for row in owner.view(NAME)["shown"]}
            first, second = by_title["Noodles"], by_title["Salad"]
            assert not first["liked"] and not second["liked"]
            assert "marks" not in rows(database)
            token = target(first)
            key = token["key"]
            for verb in ("placeMark", "removeMark"):
                owner.event(NAME, verb, {"id": key}, status=403)
                owner.event(NAME, verb, {"$child": token, "id": key}, status=403)
                owner.event(NAME, verb, {"$child": {**token, "key": second["$key"]}}, status=403)
                owner.event(NAME, verb, {"$child": {**token, "site": "Other"}}, status=403)
                outsider.event(NAME, verb, {"$child": token}, status=403)
            prior = rows(database)
            expected = {"issuer": owner.id, "liked": True}
            cast = verify_native(native, artifact["plan"], prior, owner, "placeMark", key, expected, "castVote")
            owner.event(NAME, "placeMark", {"$child": token})
            assert rows(database)["marks"] == {key: expected}
            invalid = json.loads(successor)
            invalid["display"]["childImport"]["componentDigest"] = "0" * 64
            try:
                loader.upgrade(operator, "default", NAME, json.dumps(invalid), digest, 1)
            except ValueError as error:
                assert "pinned binding" in str(error), error
            else:
                raise AssertionError("A stale component pin reached the online cutover")
            report = loader.upgrade(operator, "default", NAME, successor, digest, 1)
            assert (report["from"], report["to"], report["lockRevision"], report["rewrittenRows"]) == (
                digest, digest, 2, 0,
            ), report
            descriptor = call(port, "/api/descriptor?workload=" + NAME, cookie=owner.cookie)[0]
            assert "Add another option" in json.dumps(descriptor["template"])
            assert rows(database)["marks"] == {key: expected}
            by_title = {row["title"]: row for row in owner.view(NAME)["shown"]}
            assert by_title["Noodles"]["liked"] and not by_title["Salad"]["liked"]
            assert target(by_title["Noodles"]) == token
            outsider_row, = outsider.view(NAME)["shown"]
            assert outsider_row["title"] == "Tacos" and not outsider_row["liked"]

            owner.event(NAME, "setVisible", {"id": key, "visible": False})
            owner.event(NAME, "removeMark", {"$child": token}, status=403)
            assert rows(database)["marks"] == {key: expected}
            owner.event(NAME, "setVisible", {"id": key, "visible": True})
            clear_id = str(uuid4())
            prior = rows(database)
            expected = {"issuer": owner.id, "liked": False}
            clear = verify_native(native, artifact["plan"], prior, owner, "removeMark", key, expected, "clearMyVote")
            receipt = owner.event(NAME, "removeMark", {"$child": token}, event_id=clear_id)
            assert rows(database)["marks"] == {key: expected}
        with host(binary, database, operator, port):
            assert owner.event(NAME, "removeMark", {"$child": token}, event_id=clear_id) == receipt
            first, = [row for row in owner.view(NAME)["shown"] if row["$key"] == key]
            assert target(first) == token and not first["liked"]
            owner.event(NAME, "removeOption", {"id": key})
            assert "marks" not in rows(database)
            owner.event(NAME, "placeMark", {"$child": token}, status=403)

        if wasm:
            subprocess.run([
                "deno", "run", "--frozen", "--allow-read", "--allow-env",
                "base/pattern-compiler/test/child-verbs-oracle.ts", wasm,
            ], input=json.dumps([cast, clear]), text=True, check=True, cwd=ROOT)
        if browser:
            with host(binary, Path(scratch, "browser.sqlite"), operator, 0) as (_, port):
                install_consumer()
                subprocess.run(
                    ["node", ROOT / "runtime/row-client/test/child-verbs.cjs", f"http://127.0.0.1:{port}/"],
                    check=True, timeout=60, cwd=ROOT,
                )
    print("Two emitted verbs match native execution and one persisted owner occurrence")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("native", type=Path)
    parser.add_argument("--browser", action="store_true")
    parser.add_argument("--wasm", type=Path)
    args = parser.parse_args()
    check(args.server.resolve(), args.native.resolve(), args.wasm and args.wasm.resolve(), args.browser)
