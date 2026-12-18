"""Tighten an in-memory copy only. Test provider authorization and both rendered outputs."""

from wire import *
from render import decode, fill


def response(addr, actor, arg=0, op="follow", scope=None, **other):
    flags = ["--scope", json.dumps(scope)] if scope else []
    p = sp.Popen(
        [cf, "session", *flags], stdin=sp.PIPE, stdout=sp.PIPE, text=True, env=actor
    )
    try:
        req = dict(id=1, op=op, address=addr, **other)
        if op == "follow":
            req.update(count=1, parameters=params(arg))
        print(json.dumps(req), file=p.stdin, flush=True)
        assert select.select([p.stdout], [], [], 12)[0]
        return json.loads(p.stdout.readline())["reply"]
    finally:
        p.terminate()
        p.wait(timeout=10)


def check(r):
    assert (
        r["status"] in ("refused", "not-found")
        and not r.get("edits")
        and "draft" not in str(r)
    ), str(r)[:70]


def controls(n):
    return [n["action"]] + [x for child in n["children"] for x in controls(child)]


def restrict():
    check_presentation("topics", ["terminal", "swiftUI", "android", "gpu", "web"])
    check_presentation("card", ["web", "widget"])


def check_presentation(alias, targets):
    owner = call("identity")["did"]
    catalog = json.loads((D / "catalog.json").read_text())
    board = catalog["sources"]["topics"]
    lamp = catalog["sources"]["studio"]
    addrs = [
        json.loads((D / f"{alias}-{t}.json").read_text())["follow"] for t in targets
    ]
    file = D / "native" / addrs[0].split("cfrow1:")[1].split("/")[0]
    original = file.read_text()
    cfg = json.loads(original)
    key = Path(env["HOME"]) / ("unrelated-" + secrets.token_hex(8))
    other = call("keygen", str(key))["did"]
    outside = dict(env, CF_KEY_FILE=str(key), CF_JOURNAL=str(key) + ".journal")
    try:
        for addr in addrs:
            check(response(addr, outside))
            check(response(addr, env, arg={"forged": 3}))
        print(
            "Unrelated signer and forged cursor parameter rejected on all Topics targets"
        )
        check(
            response(
                lamp + "/setLevel",
                outside,
                op="call",
                event=secrets.token_hex(32),
                args={"0": 83},
            )
        )
        print("Unrelated signer cannot write through the provider")
        for target, addr in zip(targets, addrs):
            r = response(addr, env, scope={"role": "reader"})
            if target == "widget":
                check(r)
                check(response(addr, env))
                print("Private widget refused for reader and owner")
                continue
            assert r["status"] == "first"
            update = next(e for e in r["edits"] if e["op"] == "update")
            tree = decode(next(iter(update["fields"].values())))
            if target == "gpu" or alias == "card":
                assert set(controls(tree)) == {"", "select"}
                continue
            binding = json.loads(next(a for a in controls(tree) if a.startswith("{")))
            payload = fill(binding["args"], {"text": "Must not appear"}, "Test")
            for scope in [{"role": "reader"}, {"verbs": []}]:
                denied = response(
                    board + "/" + binding["verb"],
                    env,
                    op="call",
                    event=secrets.token_hex(32),
                    args=payload,
                    scope=scope,
                )
                assert denied["status"] == "rejected", denied["status"]
        print(
            "Reader saw interactive Topics views. Captured verb calls rejected for reader and empty verb scopes."
        )
        for shape in [False, True]:
            for who in [owner, other]:
                file.write_text(
                    json.dumps(dict(cfg, test_reader=who, test_shape=shape))
                )
                for target, addr in zip(targets, addrs):
                    r = response(addr, env)
                    if who == owner and target != "widget":
                        assert r["status"] == "first" and "draft" in str(r)
                        for e in r["edits"]:
                            if e["op"] == "update":
                                tree = decode(next(iter(e["fields"].values())))
                                assert not any(controls(tree))
                    else:
                        check(r)
            print(
                "Restricted",
                "row existence" if shape else "fields",
                "on all Topics targets. Authorized read-only. Other reader label refused.",
            )
        file.write_text(json.dumps(dict(cfg, providerPlan="0" * 64)))
        for addr in addrs:
            check(response(addr, env))
        print("Provider plan mismatch rejected")
    finally:
        file.write_text(original)
    assert int(one(read(lamp + "/level"))) == 20


if __name__ == "__main__":
    restrict()
