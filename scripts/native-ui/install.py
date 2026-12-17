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


adapters = {app: save(app) for app in ["presentation", "control"]}
lamp = save("lamp")
providers = {
    "topics": target["board"],
    "studio": create(lamp, {"level": 20, "presenter": adapters["control"]}),
}
catalog = {
    "sources": providers,
    "trusted": {},
    "external": {},
    "names": {"terminal": "Noor", "swiftUI": "Eli", "web": "Ada", "gpu": "You (local)"},
}
apps = [("topics", "presentation"), ("studio", "control")]
if "--verify" in sys.argv:
    for alias in ("desk", "office"):
        providers[alias] = create(lamp, {"level": 20, "presenter": adapters["control"]})
        apps.append((alias, "control"))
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
        "verbs": ["comment", "update"] if alias == "topics" else ["setLevel", "lock"],
    }
    catalog["trusted"].setdefault(lineage, grant)
    if alias == "topics":
        directory = json.loads((D / "directory.json").read_text())
        grant["windows"] = {
            "[UIgpu]": {
                "view": "activity",
                "field": "number",
                "order": [row[0] for row in directory],
                "size": 7,
            }
        }
        catalog["external"][source] = {
            key: lineage for key in ["terminal", "swiftUI", "gpu"]
        }
    (D / "catalog.json").write_text(json.dumps(catalog))
    from link import register

    register(grant, alias, catalog)
