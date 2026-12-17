"""Exercise the real signing session, provider contract and mounted review path."""

from guards import *
from render import shell
import contextlib
import urllib.request


def config(name, target):
    return D / f"{name}-{target}.json"


def receive(proc):
    assert select.select([proc.stdout], [], [], 25)[0], "No session response"
    msg = json.loads(proc.stdout.readline())
    return msg["id"], msg["reply"]


@contextlib.contextmanager
def receipt(name="studio", target="terminal", scope=None):
    file = config(name, target)
    cfg = json.loads(file.read_text())
    options = ["--scope", json.dumps(scope)] if scope else []
    with sp.Popen(
        [cf, "session", *options],
        env=dict(
            env, CF_NATIVE_SHELL=str(file), CF_JOURNAL=str(D / secrets.token_hex(12))
        ),
        stdin=sp.PIPE,
        stdout=sp.PIPE,
        text=True,
    ) as proc:
        try:

            def send(**packet):
                print(json.dumps(packet), file=proc.stdin, flush=True)

            send(
                id=1, op="follow", address=cfg["follow"], count=1, parameters=params(0)
            )
            _, r = receive(proc)
            assert r["status"] == "first", r["status"]
            edit = next(e for e in r["edits"] if e["op"] == "update")
            root = decode(next(iter(edit["fields"].values())))
            _, review, addr = shell(root, cfg, r)

            def activate(current):
                send(
                    id=2,
                    op="gesture",
                    address=addr,
                    event=secrets.token_hex(32),
                    review=current,
                )
                while True:
                    ident, outcome = receive(proc)
                    if ident == 2:
                        return outcome

            yield review, activate, proc
        finally:
            proc.terminate()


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
    for case in [
        "template",
        "provider",
        "disclosure",
        "history",
        "reader",
        "session",
        "private",
    ]:
        scope = {"role": "reader"} if case == "reader" else None
        try:
            with receipt(scope=scope) as (review, activate, proc):
                meta = json.loads(original)
                if case == "template":
                    meta["graph"]["mounts"][cfg["slot"]] = review["manifest"].replace(
                        "Keep", "Release"
                    )
                if case == "provider":
                    meta["source"] = json.loads(config("desk", "terminal").read_text())[
                        "grant"
                    ]["source"]
                if case == "private":
                    meta["test_reader"] = call("identity")["did"]
                if case in ["template", "provider", "private"]:
                    file.write_text(json.dumps(meta))
                if case == "disclosure":
                    review["shown"]["level"] = "90"
                if case == "history":
                    dispatch(dst + "/setLevel", {"0": 90})
                    ident, delta = receive(proc)
                    assert ident == 1 and delta["status"] == "delta"
                if case == "session":
                    other = dict(
                        env,
                        CF_JOURNAL=str(D / secrets.token_hex(12)),
                        CF_NATIVE_SHELL=str(config("studio", "terminal")),
                    )
                    reply = response(
                        cfg["verbs"]["lock"],
                        other,
                        op="gesture",
                        review=review,
                        event=secrets.token_hex(32),
                    )
                else:
                    reply = activate(review)
                print(
                    case,
                    reply["status"],
                    reply.get("class", reply.get("message", "")),
                    flush=True,
                )
                assert reply["status"] in ("refused", "rejected") or (
                    case in ["history", "session"]
                    and reply.get("message") == "Protocol error: StaleRender"
                ), reply
        finally:
            file.write_text(original)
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
                event = json.dumps(dict(action=panel["action"], value=0)).encode()
                req = urllib.request.Request(
                    url + "press",
                    data=event,
                    headers={
                        "Content-Type": "application/json",
                        "Origin": url.split("/", 3)[0] + "//" + url.split("/")[2],
                    },
                )
                with urllib.request.urlopen(req, timeout=10) as answer:
                    assert answer.status == 204
                end = next_root()[-1]
                assert not end["action"] and "Locked" in end["style"]
                print("Web bridge received lock and removed control", flush=True)
        finally:
            browser.terminate()


if __name__ == "__main__":
    guards()
