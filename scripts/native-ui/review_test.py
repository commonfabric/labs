"""Exercise the real signing session, provider contract and mounted review path."""

from guards import *
import urllib.error, urllib.request


def config(name, target):
    return D / f"{name}-{target}.json"


def guards():
    cfg = json.loads(config("studio", "terminal").read_text())
    grant = cfg["grant"]
    dst = grant["source"]
    direct = response(
        cfg["verbs"]["lock"], env, op="call", args={}, event=secrets.token_hex(32)
    )
    assert direct["class"] == "evidence", direct
    print("Unreviewed provider lock rejected", flush=True)
    file = D / "native" / grant["address"].split("cfrow1:")[-1]
    original = file.read_text()
    reply = response(cfg["verbs"]["lock"], env, op="gesture", event=secrets.token_hex(32), review={})
    assert "Unknown session operation" in reply["message"], reply
    try:
        registration = json.loads(original)
        targets = registration["graph"]["presentations"]
        assert targets["[UI.terminal]"] == "native_terminal"
        targets["[UI.terminal]"] = targets["[UI.swiftUI]"]
        file.write_text(json.dumps(registration))
        check(response(cfg["follow"], env))
        print("Terminal refused a mismatched SwiftUI query binding", flush=True)
        for key in ("surface", "action", "integrity"):
            registration = json.loads(original)
            mounts = registration["graph"]["mounts"]
            for slot, raw in mounts.items():
                template = json.loads(raw)
                template[key] = "Wrong"
                mounts[slot] = json.dumps(template)
            file.write_text(json.dumps(registration))
            for target in ("terminal", "swiftUI", "android", "web"):
                check(response(json.loads(config("studio", target).read_text())["follow"], env))
        print("All targets refused mismatched surface, action and integrity", flush=True)
    finally:
        file.write_text(original)
    try:
        sp.run(
            ["cargo", "+1.93.0", "test", "--locked", "--offline", "-p", "fabric-ui-host",
             "--lib", "refusals::", "--", "--ignored", "--nocapture"],
            cwd=D / "snapshot/scripts/native-ui",
            env=dict(os.environ, CF_NATIVE_FIXTURE=str(D), CARGO_PROFILE_DEV_DEBUG="0",
                     CARGO_INCREMENTAL="0", CARGO_TARGET_DIR=str((D / "build/debug").resolve().parent)),
            check=True,
            timeout=240,
        )
    finally:
        file.write_text(original)
    # Repeat the CFC checks while everyone can read the space. A private
    # membership alone would mask a missing field or existence check.
    widget = json.loads(config("card", "widget").read_text())["follow"]
    registry = D / "native" / widget.split("cfrow1:")[1].split("/")[0]
    original = registry.read_text()
    owner = call("identity")["did"]
    try:
        assert response(widget, env)["status"] == "first"
        for shape in (False, True):
            registry.write_text(json.dumps(dict(json.loads(original), test_reader=owner, test_shape=shape)))
            check(response(widget, env))
        print("Public space refused widget with restricted fields or row existence", flush=True)
    finally:
        registry.write_text(original)
    assert one(read(dst + "/locked")) is False
    dispatch(dst + "/setLevel", {"0": 20})


def web_test(name):
    with sp.Popen(
        [sys.executable, "web.py", name], stdout=sp.PIPE, text=True
    ) as browser:
        try:
            url = browser.stdout.readline().strip()
            with urllib.request.urlopen(url + "frames", timeout=20) as stream:

                def next_root():
                    raw = stream.readline()
                    assert raw.startswith(b"data: ")
                    stream.readline()
                    return json.loads(raw[6:])["root"]["children"]

                nodes = next_root()
                panel = nodes[-1]
                assert panel["kind"] == "trusted-web-button" and panel["action"]
                assert panel["reviewBadge"] == "Fabric · binding verified"
                assert all("reviewBadge" not in node for node in nodes[:-1])
                assert panel["text"] == "Keep office brightness"
                print("Newly authored web label reached the unchanged host", flush=True)
                assert (panel["reviewSurface"], panel["reviewAction"]) == ("LockLight", "Lock")
                event = json.dumps(dict(action=panel["action"], value=0,
                                        implementedUI="LockLight")).encode()
                req = urllib.request.Request(
                    url + "press",
                    data=event,
                    headers={
                        "Content-Type": "application/json",
                        "Origin": url.split("/", 3)[0] + "//" + url.split("/")[2],
                    },
                )
                missing = json.dumps(dict(action=panel["action"], value=0)).encode()
                for data, status in [(missing, 409), (event.replace(b"LockLight", b"Other"), 409),
                                     (b"[", 400), (b"[]", 400), (b'{"action":"expired"}', 409)]:
                    invalid = urllib.request.Request(req.full_url, data=data, headers=req.headers)
                    try:
                        urllib.request.urlopen(invalid, timeout=10)
                    except urllib.error.HTTPError as error:
                        assert error.code == status, error.code
                    else:
                        raise AssertionError("Invalid press accepted")
                with urllib.request.urlopen(req, timeout=10) as answer:
                    assert answer.status == 204
                end = next_root()[-1]
                assert not end["action"] and "Locked" in end["style"]
                print("Web bridge received lock and removed control", flush=True)
        finally:
            browser.terminate()


if __name__ == "__main__":
    guards()
