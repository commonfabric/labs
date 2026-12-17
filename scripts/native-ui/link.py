"""Check the compiler graph against installed exports once, at install time."""

from wire import *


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
    for key in ("[UIterminal]", "[UIswift]"):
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
                require(0 < args[1] <= 50, "Invalid limit")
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
    folder = D / "native"
    folder.mkdir(exist_ok=True, mode=0o700)
    (folder / grant["address"].split("cfrow1:")[-1]).write_text(
        json.dumps(dict(grant, graph=graph))
    )
    advertised = (
        one(read(original["presentations"]["address"]))
        if "presentations" in original
        else None
    )
    for i, (target, slot) in enumerate(
        [("terminal", "[UIterminal]"), ("swiftUI", "[UIswift]")]
    ):
        if not advertised:
            require(
                catalog["external"][grant["source"]][target]
                == call("describe", grant["address"])["lineage"],
                "No registered presentation",
            )
        if advertised:
            require(
                advertised[str(i)] == call("describe", grant["address"])["lineage"],
                "Untrusted announcement",
            )
        (D / f"{alias}-{target}.json").write_text(
            json.dumps(
                dict(
                    follow=local[slot]["address"],
                    web=original["[UI]"]["address"],
                    verbs={v: original[v]["address"] for v in grant["verbs"]},
                    viewer=catalog["names"][target],
                )
            )
        )
