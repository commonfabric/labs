"""Fixture setup. The local catalog pins trusted plans to a particular provider."""

from wire import *

target = json.loads((D / "target.json").read_text())
space = target["space"]


def save(app):
    return install(space, E / app / "main.tsx", app)


def create(lineage, bindings):
    return call("instantiate", space, lineage, "--bindings", json.dumps(bindings))[
        "instance"
    ]


adapters = {app: save(app) for app in ["presentation", "control", "card"]}
lamp = save("lamp")
providers = {
    "topics": target["board"],
    "card": target["board"],
    "reading": create(save("headless"), {}),
    "bulletin": create(install(space, D / "snapshot/scripts/native-ui/render-host/passive/main.tsx", "bulletin"), {}),
    "studio": create(lamp, {"level": 20, "presenter": adapters["control"]}),
}
if "--vote" in sys.argv:
    poll = create(install(space, D / "snapshot/patterns/apps/lunch-poll/main.tsx", "poll"), {})
    dispatch(poll + "/join", {"name": "Ada"})
    dispatch(poll + "/addOption", {"detail": {"0": "Soup"}})
    providers["poll"] = poll
catalog = {
    "sources": providers,
    "readingAdd": next(
        export["address"] for export in call("describe", providers["reading"])["exports"]
        if export["name"] == "add"
    ),
    "external": {
        target["board"]: {
            "android": [adapters["presentation"]],
            "widget": [adapters["card"]],
            "terminal": [adapters["presentation"]],
            "swiftUI": [adapters["presentation"]],
            "gpu": [adapters["presentation"]],
            "web": [adapters["presentation"], adapters["card"]],
        }
    },
    "names": {
        "android": "You (local)",
        "widget": "",
        "terminal": "Noor",
        "swiftUI": "Eli",
        "web": "You (local)",
        "gpu": "You (local)",
    },
}
apps = [("topics", "presentation"), ("card", "card"), ("studio", "control")]
if "--verify" in sys.argv:
    # Compile a fresh declaration after all hosts are built. A wording
    # change must work without updating a digest in any host or server.
    authored = D / "snapshot/scripts/native-ui"
    variant = E / "office"
    variant.mkdir()
    source = (authored / "authored/Light.tsx").read_text()
    source = source.replace("Lock this light", "Keep office brightness")
    # The imported UI may have a local name. Pins still identify the same targets.
    source = source.replace("  UI,", "  UI as Display,").replace("[UI.", "[Display.")
    (E / "Office.tsx").write_text(source)
    sp.run(
        ["deno", "run", "--frozen", "--allow-env", "--allow-read", "--allow-write",
         "lower.ts", E / "Office.tsx", variant / "main.tsx"],
        cwd=authored,
        check=True,
    )
    adapters["office"] = save("office")
    assert adapters["office"] != adapters["control"]
    for alias in ("desk", "office", "mobile"):
        app = "office" if alias == "office" else "control"
        providers[alias] = create(lamp, {"level": 20, "presenter": adapters[app]})
        apps.append((alias, app))
for alias, app in apps:
    source = providers[alias]
    lineage = adapters[app]
    address = create(lineage, {"page": {"instance": source}})
    desc = call("describe", address)
    print(alias, [x["name"] for x in desc["exports"]], flush=True)
    assert desc["lineage"] == lineage, (desc["lineage"], lineage)
    grant = {
        "address": address,
        "source": source,
        "plan": desc["plan_hash"],
        "providerPlan": call("describe", source)["plan_hash"],
        "verbs": (
            ["comment", "update"]
            if alias == "topics"
            else [] if alias == "card" else ["setLevel", "lock"]
        ),
    }
    if alias in ("topics", "card"):
        directory = json.loads((D / "directory.json").read_text())
        window = {
            "view": "activity",
            "field": "number",
            "order": [row[0] for row in directory],
            "size": 7,
        }
        grant["windows"] = {"webPanel": window}
        if alias == "topics":
            grant["windows"]["[UI.gpu]"] = window
    from link import register

    register(grant, alias, catalog)

(D / "catalog.json").write_text(json.dumps(catalog))
