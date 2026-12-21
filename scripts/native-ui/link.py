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
    catalog.setdefault("parameters", {})[alias] = {
        name: [p["name"] for p in port["parameters"]]
        for name, port in original.items() if port.get("parameters")
    }
    # The spread must preserve every provider route, including named JSX
    # views. Internal queries cannot silently shadow an existing export.
    require("[UI]" in original, "Missing original view")
    composed = {}
    for name, port in original.items():
        delegated = local.get(name, {})
        require(delegated.get("origin") and delegated.get("address") == port["address"],
                "Changed provider export " + name)
        composed[name] = delegated["address"]
    require(one(read(local["owner"]["address"])) == grant["source"], "Invalid owner")
    graph = json.loads(one(read(local["composition"]["address"])))
    require(graph["version"] == 1 and graph["forward"], "Invalid graph")
    routes = []
    views = {}
    for key, query in graph["presentations"].items():
        if key == "webPanel":
            target = "web"
            expected = key
        else:
            require(key.startswith("[UI.") and key.endswith("]"), "Invalid target")
            target = key[4:-1]
            require(target in catalog["names"] and target != "web", "Unknown target")
            expected = "native_" + target
        require(query == expected and query in local, "Invalid presentation query")
        require("origin" not in local[query], "Expected a local presentation query")
        views[key] = local[query]
        routes.append((target, key))
        composed[query] = views[key]["address"]
    print(alias, "provider exports", len(original), "effective routes", len(composed))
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
    # Resolve the fixture space from its canonical peer DID, excluding system spaces.
    folder = D / "native"
    if not folder.exists():
        key = sp.check_output(
            ["deno", "run", "--frozen", "scripts/native-ui/space-key.ts", grant["address"]],
            cwd=D / "snapshot", text=True,
        ).strip()
        store = Path(env["HOME"]) / "spaces/data" / key[:2] / key[2:4] / key / "space.sqlite"
        require(store.is_file(), "Missing fixture space")
        registrations = store.with_name("presentations")
        registrations.mkdir(mode=0o700, exist_ok=True)
        folder.symlink_to(registrations, target_is_directory=True)
    reviewed = None
    if "mounts" in graph:
        verb = graph["reviewVerb"]
        require(verb in grant["verbs"] and verb in original, "Unknown reviewed verb")
        reviewed = original[verb]
        require(reviewed["kind"] == "verb" and reviewed["needs_person"] is True,
                "Provider does not require a person for this verb")
        require(all(b["verb"] != verb for b in graph["actions"].values()),
                "Reviewed verb in ordinary control")
        declaration = None
        for _, slot in routes:
            spec = json.loads(graph["mounts"][slot])
            require(spec["slot"] == slot and spec["verb"] == verb and spec["version"] == 2,
                    "Invalid trusted mount")
            names = tuple(spec.get(k) for k in ("surface", "action", "integrity"))
            require(all(isinstance(s, str) and s and s.strip() == s for s in names)
                    and declaration in (None, names), "Inconsistent UI declaration")
            declaration = names
    # Stage the binding on the disposable server. A projected read resolves
    # the provider's protected write before we publish any client handles.
    registration = folder / grant["address"].split("cfrow1:")[-1]
    with registration.open("x") as output:
        json.dump(dict(grant, graph=graph), output)
    try:
        if reviewed:
            for _, slot in routes:
                one(read(views[slot]["address"], 0, count=1))
    except Exception:
        registration.unlink()
        raise
    (D / f"{alias}-routes.json").write_text(json.dumps(composed))
    for target, slot in routes:
        (D / f"{alias}-{target}.json").write_text(
            json.dumps(
                dict(
                    slot=slot,
                    grant=grant,
                    review=dict(view=str(views[slot]["id"]), verb=str(reviewed["id"]))
                    if reviewed else None,
                    template=graph.get("mounts", {}).get(slot),
                    follow=views[slot]["address"],
                    web=original["[UI]"]["address"],
                    verbs={v: original[v]["address"] for v in grant["verbs"]},
                    viewer=catalog["names"][target],
                )
            )
        )
