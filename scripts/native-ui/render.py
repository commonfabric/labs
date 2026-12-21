"""Decode native nodes and dispatch an action only if the current tree offers it."""

from lab import *
import secrets, threading, queue


def decode(raw):
    if set(raw) != set("01234567"):
        raise ValueError("Unknown node schema")
    action, slots, key, kind, size, style, text, value = [raw[str(i)] for i in range(8)]
    children = []
    if slots is not False:
        for i in range(len(slots)):
            group = slots[str(i)]
            children.extend(
                decode(x) for x in (group if isinstance(group, list) else [group])
            )
    if not all(isinstance(x, str) for x in [action, key, kind, style, text]):
        raise ValueError("Invalid label")
    if kind.startswith("trusted-"):
        raise ValueError("Unexpected trusted control")
    return dict(
        action=action,
        children=children,
        key=key,
        kind=kind,
        size=int(size),
        style=style,
        text=text,
        value=int(value),
    )


def matches(node, event):
    if node["action"] == event["action"] and node["value"] == event["value"]:
        return True
    return any(matches(child, event) for child in node["children"])


def fill(value, event, viewer):
    if isinstance(value, list):
        return [fill(x, event, viewer) for x in value]
    if isinstance(value, dict):
        if value == {"$viewer": True}:
            return viewer
        if value == {"$input": "string"}:
            text = event["text"]
            if not isinstance(text, str) or not 0 < len(text) <= 500:
                raise ValueError("Invalid text")
            return text
        if value == {"$input": "number"}:
            return event["value"]
        return {k: fill(v, event, viewer) for k, v in value.items()}
    return value


def stream(app, target, focus="0"):
    if focus != "0" and target not in ("gpu", "web"):
        raise ValueError("Unexpected focus")
    if not app.isalnum() or target not in ("terminal", "swiftUI", "web", "gpu"):
        raise ValueError("Unknown target")
    cfg = json.loads((D / f"{app}-{target}.json").read_text())
    if cfg.get("template"):
        raise ValueError("Reviewed controls require the Rust host")
    inbox = queue.Queue(maxsize=16)

    def pump(src, kind):
        try:
            for line in src:
                inbox.put((kind, json.loads(line)))
        except (ValueError, RecursionError):
            inbox.put(("invalid", None))
        finally:
            inbox.put((kind, None))

    with sp.Popen(
        [cf, "session"], env=env, stdin=sp.PIPE, stdout=sp.PIPE, text=True
    ) as proc:
        for f, k in [(proc.stdout, "wire"), (sys.stdin, "event")]:
            threading.Thread(target=pump, args=(f, k), daemon=True).start()

        def send(**packet):
            print(json.dumps(packet), file=proc.stdin, flush=True)
            if os.environ.get("LAB_TRACE"):
                print(
                    packet["op"],
                    packet["id"],
                    packet.get("address", "").split("/")[-1],
                    file=sys.stderr,
                    flush=True,
                )

        seq = sub = 1
        send(
            id=sub,
            op="follow",
            address=cfg["follow"],
            count=1,
            parameters=struct.pack("<IBd", 1, 3, int(focus)).hex(),
        )
        tree = None
        pending = set()
        deferred = False
        try:
            while True:
                kind, msg = inbox.get()
                if msg is None:
                    if kind == "event":
                        return
                    raise RuntimeError("Subscription ended")
                if kind == "event":
                    if not tree or not msg["action"] or not matches(tree, msg):
                        print(json.dumps(dict(actionError="Action expired")), flush=True)
                        continue
                    seq += 1
                    if msg["action"] == "select":
                        send(id=sub, op="cancel")
                        sub = seq
                        tree = None
                        pending.clear()
                        deferred = False
                        send(
                            id=sub,
                            op="follow",
                            address=cfg["follow"],
                            count=1,
                            parameters=struct.pack("<IBd", 1, 3, msg["value"]).hex(),
                        )
                    else:
                        b = json.loads(msg["action"])
                        try:
                            args = fill(b["args"], msg, cfg["viewer"])
                        except (KeyError, ValueError):
                            print(json.dumps(dict(actionError="Invalid action input")), flush=True)
                            continue
                        pending.add(seq)
                        send(
                            id=seq,
                            op="call",
                            address=cfg["verbs"][b["verb"]],
                            event=secrets.token_hex(32),
                            args=args,
                        )
                    continue
                ident = msg["id"]
                reply = msg["reply"]
                if os.environ.get("LAB_TRACE"):
                    print(reply["status"], ident, file=sys.stderr, flush=True)
                if ident in pending:
                    pending.remove(ident)
                    if reply["status"] != "committed":
                        print(json.dumps(dict(actionError="Action refused")), flush=True)
                    if deferred and not pending:
                        print(json.dumps(dict(root=tree, cursor=sub)), flush=True)
                        deferred = False
                    continue
                if ident != sub:
                    continue
                if reply["status"] not in ("first", "delta"):
                    raise RuntimeError("View unavailable")
                changed = False
                for edit in reply["edits"]:
                    if edit["op"] == "place":
                        continue
                    if edit["op"] != "update":
                        raise RuntimeError("View removed")
                    (node,) = edit["fields"].values()
                    tree = decode(node)
                    changed = True
                if not tree:
                    raise RuntimeError("View unavailable")
                if changed and pending:
                    deferred = True
                elif changed:
                    print(json.dumps(dict(root=tree, cursor=sub)), flush=True)
        finally:
            proc.terminate()


if __name__ == "__main__":
    stream(*sys.argv[1:])
