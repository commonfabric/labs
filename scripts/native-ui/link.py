"""Check the compiler graph against installed exports once, at install time."""

from wire import *
import hashlib


def require(condition, reason):
    if not condition:
        raise ValueError(reason)


def fields(shape):
    return sorted(shape["fields"].items())


def signature(shape, wire):
    if shape == "unknown":
        return
    if isinstance(shape, dict):
        if "array" in shape:
            return signature(shape["array"], wire["array"])
        remote = sorted(wire["record"], key=lambda f: f["id"])
        require(len(remote) == len(shape["fields"]), "Slot count changed")
        for i, ((name, sub), f) in enumerate(zip(fields(shape), remote)):
            require(
                f["id"] == i and f["name"] in (str(i), name),
                "Incompatible record field",
            )
            signature(sub, f["type"])
    elif shape == "RowRef":
        require("reference" in wire, "Expected row reference")
    else:
        require(wire == {"boolean": "bool"}.get(shape, shape), "Incompatible scalar")


def exports(description):
    return {e["name"]: e for e in description["exports"]}


def register(grant, alias, catalog):
    local = exports(call("describe", grant["address"]))
    original = exports(call("describe", grant["source"]))
    require(one(read(local["owner"]["address"])) == grant["source"], "Invalid owner")
    require(one(read(local["[UI]"]["address"])) == grant["source"], "Changed web mount")
    composed = {name: item["address"] for name, item in original.items()}
    routes = [
        ("android", "[UIandroid]"),
        ("widget", "[UIwidget]"),
        ("terminal", "[UIterminal]"),
        ("swiftUI", "[UIswift]"),
        ("gpu", "[UIgpu]"),
        ("web", "webPanel"),
    ]
    routes = [(target, key) for target, key in routes if key in local]
    for _, key in routes:
        require(key not in composed, "Would shadow provider export")
        composed[key] = local[key]["address"]
    (D / f"{alias}-routes.json").write_text(json.dumps(composed))
    print(alias, "provider exports", len(original), "effective routes", len(composed))
    graph = json.loads(one(read(local["composition"]["address"])))
    require(graph["version"] == 1 and graph["forward"], "Invalid graph")
    for _, op in graph["lets"]:
        fn, key, *args = op
        if fn in ("rows", "query", "scalar"):
            port = original[key]
            require(port["kind"] == "output", "Invalid query")
            columns = port["rows"]["record"]
            if fn == "rows":
                by_name = {c["name"]: c for c in columns}
                for name, s in fields(args[0]):
                    signature(s, by_name[name]["type"])
                require(0 < args[1] <= 512, "Invalid limit")
            else:
                (column,) = columns
                signature(args[0], column["type"])
                if fn == "query":
                    (param,) = port["parameters"]
                    signature(args[2], param["type"])
    for binding in graph["actions"].values():
        name = binding["verb"]
        require(name in grant["verbs"], "Unapproved verb")
        signature(binding["event"], original[name]["event"])
    advertised = (
        one(read(original["presentations"]["address"]))
        if "presentations" in original
        else None
    )
    # The Light provider exports a positional record. Keep its contract
    # independent of the routes implemented by any particular presenter.
    slots = {"android": "0", "terminal": "1", "swiftUI": "2", "web": "3"}
    for target, slot in routes:
        if not advertised:
            require(
                call("describe", grant["address"])["lineage"]
                in catalog["external"][grant["source"]][target],
                "No registered presentation",
            )
        if advertised:
            require(
                isinstance(advertised, dict) and target in slots and slots[target] in advertised,
                f"Missing provider announcement for {target}",
            )
            require(
                advertised[slots[target]] == call("describe", grant["address"])["lineage"],
                "Untrusted announcement",
            )
    folder = D / "native"
    folder.mkdir(exist_ok=True, mode=0o700)
    if "lock" in grant["verbs"]:
        pins = json.loads((E / "trusted/endorsements.json").read_text())
        for _, slot in routes:
            raw = graph["mounts"][slot]
            require(
                hashlib.sha256(raw.encode()).hexdigest() == pins[slot],
                "Template requires endorsement",
            )
            spec = json.loads(raw)
            require(
                spec["slot"] == slot
                and spec["verb"] == "lock"
                and spec["version"] == 1,
                "Invalid trusted mount",
            )
            require(
                all(b["verb"] != spec["verb"] for b in graph["actions"].values()),
                "Reviewed verb in ordinary control",
            )
        approval = dict(
            templates=pins, source=grant["source"], providerPlan=grant["providerPlan"]
        )
        (folder / ("approved-" + grant["source"].split("cfrow1:")[-1])).write_text(
            json.dumps(approval)
        )
    (folder / grant["address"].split("cfrow1:")[-1]).write_text(
        json.dumps(dict(grant, graph=graph))
    )
    for target, slot in routes:
        (D / f"{alias}-{target}.json").write_text(
            json.dumps(
                dict(
                    slot=slot,
                    grant=grant,
                    template=pins[slot] if "lock" in grant["verbs"] else None,
                    follow=local[slot]["address"],
                    web=original["[UI]"]["address"],
                    verbs={v: original[v]["address"] for v in grant["verbs"]},
                    viewer=catalog["names"][target],
                )
            )
        )
