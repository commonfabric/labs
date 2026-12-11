"""Exercise generation-scoped operator attribution without changing public refusals."""

import argparse
from contextlib import closing
from copy import deepcopy
import http.client
import json
from pathlib import Path
import tempfile
import uuid

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader


def operator_get(operator, route, status):
    with closing(loader.OperatorConnection(operator)) as connection:
        connection.request("GET", route)
        with connection.getresponse() as response:
            value = json.loads(response.read())
            assert response.status == status, value
            return value


def check(binary):
    source = ROOT / "row-patterns/samples/checklist.tsx"
    lock = source.with_suffix(".lock.json")
    ordinary = json.loads(loader.compile_source(source, lock, "Shared checklist"))
    artifact = json.loads(loader.compile_source(source, lock, "Shared checklist", debug=True))
    plan_hash = loader.digest(ordinary["plan"])
    debug = artifact["display"]["debug"]
    assert debug["planDigest"] == loader.digest(artifact["plan"]) == plan_hash
    assert debug["digest"] == loader.digest({key: value for key, value in debug.items() if key != "digest"})

    sibling_source = ROOT / "base/pattern-compiler/test/fixtures/dispatch-with-policy.ts"
    sibling_lock = sibling_source.with_suffix(".lock.json")
    sibling = json.loads(loader.compile_source(sibling_source, sibling_lock, "Parcel dispatch", debug=True))
    helper_name = "dispatch-policy.ts"
    assert sibling["display"]["sourceModules"] == {helper_name: sibling_source.with_name(helper_name).read_text()}
    sibling_debug = sibling["display"]["debug"]
    assert sibling_debug["sourceDigest"] == loader.digest({
        "source": sibling["source"], "sourceModules": sibling["display"]["sourceModules"]
    })

    with tempfile.TemporaryDirectory(prefix="row-source-debug-") as folder, \
         tempfile.TemporaryDirectory(prefix="row-op-", dir="/tmp") as operator:
        database = Path(folder, "debug.sqlite")
        guarded_source = Path(folder, source.name)
        guarded_source.write_text(source.read_text().replace(
            "require(item !== undefined);",
            "require(item !== undefined);\n  require(event.done === true);",
        ))
        guarded = json.loads(loader.compile_source(guarded_source, lock, "Guarded", debug=True))
        operator = Path(operator)
        with host(binary, database, operator, 0) as (_, port):
            for index, (section, key, value) in enumerate([
                ("display", "debug", {**debug, "digest": "0" * 64}),
                (None, "source", artifact["source"] + " "),
                ("plan", "initial", {"items": {"other": {"title": "Other", "done": False}}}),
            ]):
                invalid = deepcopy(artifact)
                (invalid if section is None else invalid[section])[key] = value
                try:
                    loader.install(operator, "default", f"broken-{index}", json.dumps(invalid))
                except ValueError as error:
                    assert "Invalid source debug map" in str(error), error
                else:
                    raise AssertionError("An unbound debug map installed")
            for name, payload in [("ordinary", ordinary), ("traced", artifact)]:
                assert loader.install(operator, "default", name, json.dumps(payload))["digest"] == plan_hash
            assert loader.install(operator, "default", "guarded", json.dumps(guarded))["installed"]
            tampered = deepcopy(sibling)
            tampered["display"]["sourceModules"][helper_name] += "\n"
            try:
                loader.install(operator, "default", "tampered-helper", json.dumps(tampered))
            except ValueError as error:
                assert "Invalid source debug map" in str(error), error
            else:
                raise AssertionError("Tampered helper source installed with stale debug metadata")
            malformed = deepcopy(sibling)
            malformed["display"].pop("debug")
            malformed["display"]["sourceModules"] = {"../dispatch-policy.ts": ""}
            try:
                loader.install(operator, "default", "malformed-helper", json.dumps(malformed))
            except ValueError:
                pass
            else:
                raise AssertionError("An out-of-bundle module name installed")
            assert loader.install(operator, "default", "parcel-dispatch", json.dumps(sibling))["installed"]
            with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as client:
                client.request("GET", "/source/parcel-dispatch")
                with client.getresponse() as response:
                    assert response.status == 200
                    page = response.read().decode()
                    assert 'id="dispatch-policy.ts"' in page and "units &gt;= minimum" in page
            actor = Actor(port)
            blocked = {"id": "blocked", "enabled": False, "units": 5}
            event_id = str(uuid.uuid4())
            actor.event("parcel-dispatch", "dispatch", blocked, event_id=event_id, status=422)
            actor.event("parcel-dispatch", "dispatch", {"id": "allowed", "enabled": True, "units": 5})
            assert actor.view("parcel-dispatch")["parcels"] == [{"id": "allowed", "remaining": 3}]
            args = {"title": "  "}
            event = str(uuid.uuid4())
            standard = actor.event("ordinary", "add", args, event_id=event, status=422)
            refusal = actor.event("traced", "add", args, event_id=event, status=422)
            assert refusal == standard == {
                "ok": False, "revision": 0,
                "error": {"code": "refused", "message": "Event precondition failed"},
            }
            assert "debug" not in call(port, "/api/descriptor?workload=traced")[0]
            generation = operator_get(operator, "/spaces/default/metrics", 200)["store"]["generation"]
            root = "/spaces/default/source-debug"
            route = f"{root}/traced/{generation}/{actor.id}/add/{event}"
            note = operator_get(operator, route, 200)
            assert note["kind"] == "request_guard"
            assert note["planDigest"] == plan_hash and note["mapDigest"] == debug["digest"]
            assert note["sourceDigest"] == debug["sourceDigest"]
            assert note["generation"] == generation
            site = note["site"]
            line = artifact["source"].splitlines()[site["line"] - 1]
            assert line[site["column"] - 1:].startswith("require(title")
            assert site["event"] == "add" and site["instruction"] == 0
            with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as public:
                public.request("GET", route, headers={"Cookie": actor.cookie})
                with public.getresponse() as response:
                    assert response.status == 404
            operator_get(operator, f"{root}/ordinary/{generation}/{actor.id}/add/{event}", 404)
            operator_get(operator, f"{root}/traced/{generation + 1}/{actor.id}/add/{event}", 404)
            another = Actor(port)
            operator_get(operator, route.replace(actor.id, another.id), 404)
            missing = str(uuid.uuid4())
            assert any(site["event"] == "check" for site in debug["sites"])
            assert actor.event("traced", "check", {"id": "absent", "done": True},
                               event_id=missing, status=422) == refusal
            operator_get(operator, f"{root}/traced/{generation}/{actor.id}/check/{missing}", 404)
            actor.event("traced", "add", {"title": "Public success"})
            actor.event("guarded", "add", {"title": "Existing row"})
            key = actor.view("guarded")["items"][0]["$key"]
            preceded = str(uuid.uuid4())
            assert any(site["event"] == "check" and site["instruction"] == 1
                       for site in guarded["display"]["debug"]["sites"])
            actor.event("guarded", "check", {"id": key, "done": False},
                        event_id=preceded, status=422)
            operator_get(operator, f"{root}/guarded/{generation}/{actor.id}/check/{preceded}", 404)
        with host(binary, database, operator, port):
            assert actor.event("traced", "add", args, event_id=event, status=422) == refusal
            assert operator_get(operator, route, 200) == note
            assert actor.view("parcel-dispatch")["parcels"] == [{"id": "allowed", "remaining": 3}]
    print("Source debug map exactness, operator attribution, public refusal shape and restart passed")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    check(parser.parse_args().server.resolve())
