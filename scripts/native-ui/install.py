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
providers = {
    "topics": target["board"],
    "studio": create(save("lamp"), {"level": 20, "presenter": adapters["control"]}),
}
catalog = {
    "sources": providers,
    "trusted": {},
    "external": {},
    "names": {"terminal": "Noor", "swiftUI": "Eli"},
}
for alias, app in [("topics", "presentation"), ("studio", "control")]:
    source = providers[alias]
    lineage = adapters[app]
    address = create(lineage, {"page": {"instance": source}})
    desc = call("describe", address)
    print(alias, [x["name"] for x in desc["exports"]], flush=True)
    assert desc["lineage"] == lineage, (desc["lineage"], lineage)
    catalog["trusted"][lineage] = {
        "address": address,
        "source": source,
        "plan": desc["plan_hash"],
        "providerPlan": call("describe", source)["plan_hash"],
        "verbs": ["comment"] if alias == "topics" else ["setLevel"],
    }
    if alias == "topics":
        catalog["external"][source] = {key: lineage for key in ["terminal", "swiftUI"]}
    (D / "catalog.json").write_text(json.dumps(catalog))
    from link import register

    register(catalog["trusted"][lineage], alias, catalog)
