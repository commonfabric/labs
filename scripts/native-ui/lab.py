"""Only talk to the ephemeral server launched alongside this experiment."""

import json, subprocess as sp, os, struct, sys
from pathlib import Path

E = Path(__file__).resolve().parent
D = E.parent
env = json.loads((D / "session.json").read_text())
assert env["CF_SERVER"].startswith("ws://127.0.0.1:")
cf = D / "build/debug/cf"


def call(*args):
    p = sp.run([cf, *args], env=env, text=True, capture_output=True, timeout=60)
    if p.returncode:
        raise RuntimeError((p.stdout + p.stderr)[:1200])
    return json.loads(p.stdout)


def install(space, entry, name):
    x = call("check", space, str(entry), "--first")
    assert x["status"] == "checked", x
    r = call("save", space, str(entry), "--lock", str(D / (name + ".lock")))
    assert r["status"] == "committed", r
    return r["lineage"]


if __name__ == "__main__":
    assert call("identity")["status"] == "identity"
    space = call("create")["address"]
    lineage = install(space, D / "snapshot/patterns/apps/topics/ui.tsx", "provider")
    board = call("instantiate", space, lineage)["instance"]
    (D / "target.json").write_text(json.dumps(dict(space=space, board=board)))
    description = call("describe", board)
    (D / "interface.json").write_text(json.dumps(description))
    print("Exports:", [e["name"] for e in description["exports"]])
    if "--snapshot" in sys.argv:
        sp.run(
            [sys.executable, "populate.py", sys.argv[sys.argv.index("--snapshot") + 1]],
            check=True,
        )
        sys.exit()
    sample = [
        (
            "Mira",
            "Notes from the field",
            "Let’s keep a short changelog for people joining the project.",
        ),
        (
            "Leon",
            "Reading on a train",
            "What should the app show if the network goes away halfway through a discussion?",
        ),
        (
            "Ada",
            "Where should drafts live?",
            "I want to check another discussion and come back to the paragraph I was writing. Should Back keep my draft?",
        ),
    ]
    seed = []
    if "--gpu" in sys.argv or "--verify-gpu" in sys.argv:
        seed = json.loads((E / "sample.json").read_text())
        sample = [item[:3] for item in seed]
    directory = [[i, t] for i, (_, t, _) in enumerate(sample, 1)]
    (D / "directory.json").write_text(json.dumps(directory[::-1]))
    r = call(
        "call",
        board + "/file",
        json.dumps({"rows": [{"0": a, "1": b, "2": [], "3": t} for a, t, b in sample]}),
    )
    print("seed:", r["status"])
    print(str(call("read", board + "/activity")["edits"])[:360])
    if seed:
        from wire import one, read, dispatch

        rows = []
        for i, entry in enumerate(seed, 1):
            article = one(read(board + "/detail", {"number": i, "start": 0}))["4"][0][
                "0"
            ]
            rows.extend(
                {"0": a, "1": [], "2": False, "3": t, "4": article} for a, t in entry[3]
            )
        result = dispatch(board + "/comment", {"rows": rows})
