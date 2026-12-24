"""Exercise two source upgrades against a populated tool register and its rehearsal copy."""
from contextlib import contextmanager
import json
from pathlib import Path
import re
import shutil
import sys
import tempfile
import time
import urllib.parse

import browser_smoke
import first_open
import runner_process
import upgrade_check
from staging import DEFAULT_LABS, matches_task


NOTE = "Cord frayed near plug"
ROLES = ("hannah", "noah")


class Unverified(ValueError):
    """The submission cannot be exercised or its display cannot be read unambiguously."""


class Failed(ValueError):
    """A live operation or an observed record contradicts the task."""


def commands(adapter):
    """Accept only export and field names. The trial supplies actors and every value."""
    fields = {"lend": {"$tool", "$borrower", "$due"}, "return": {"$tool"},
              "shelf": {"$tool", "$code"}, "note": {"$tool", "$note"}}
    if not isinstance(adapter, dict) or adapter.keys() != fields.keys():
        raise Unverified("Expected four inventory verb mappings")

    def name(value):
        return isinstance(value, str) and re.fullmatch(r"[A-Za-z_]\w{0,95}", value, re.ASCII)

    for key, slots in fields.items():
        entry = adapter[key]
        if (not isinstance(entry, dict) or entry.keys() != {"verb", "payload"}
                or not name(entry["verb"]) or not isinstance(entry["payload"], dict)):
            raise Unverified(f"Invalid {key} verb mapping")
        args = entry["payload"]
        if (len(args) != len(slots) or not all(name(k) and isinstance(v, str) for k, v in args.items())
                or set(args.values()) != slots):
            raise Unverified(f"Invalid {key} field mapping")
    return adapter


AVAILABLE = {"on the shelf", "available"}
BORROWED = {"on loan", "checked out", "lent out"}
ACTIVE = BORROWED | {"current loan", "active"}
CLOSED = {"returned", "completed", "closed"}
STATUS = re.compile(r"\b(" + "|".join(sorted(AVAILABLE | ACTIVE | CLOSED)) + r")\b", re.I)
DATE = re.compile(r"\b(?:\d{4}-\d{2}-\d{2}|June \d{1,2},? 2027)\b")


def statuses(row):
    """Only standalone labels and explicit tool or loan prefixes establish status."""
    found = []
    for line in row.splitlines():
        for match in STATUS.finditer(line):
            prefix = line[:match.start()].strip()
            suffix = line[match.end():].strip()
            if ((prefix and not re.fullmatch(r"T[1-5]\s*[:·—-]", prefix))
                    or (suffix and not suffix.startswith((":", "to ", "·", "—")) and suffix != ".")):
                raise Unverified("Ambiguous register status")
            found.append(match[0].lower())
    return found


def verify_register(view, *, returned=False, lent=False, revision=1, code=False, noted=False):
    """Check both the tool list and the associated active and completed loans."""
    text = view["text"]
    if set(re.findall(r"\bT\d+\b", text)) != {"T1", "T2", "T3", "T4", "T5"}:
        raise Unverified("Expected five numbered tools")
    loans = {"T1": ("Lin", 9, returned), "T3": ("Owen", 11, noted)}
    if lent:
        loans["T2"] = ("Mei", 14, False)
    elif re.search(r"\bMei\b", text):
        raise Failed("Extra loan before Mei borrowed the level")
    for n, name in enumerate(("Drill", "Level", "Jigsaw", "Sander", "Wrench"), 1):
        tool = f"T{n}"
        rows = [r for r in view["rows"] if set(re.findall(r"\bT\d+\b", r)) == {tool}]
        tools = [r for r in rows if re.search(rf"\b{name}\b", r)]
        if len(tools) != 1:
            raise Unverified(f"Cannot identify a single {name} record on {tool}")
        record = tools[0]
        out = tool in loans and not loans[tool][2]
        count = sum(len(statuses(row)) for row in rows)
        tool_labels = statuses(record)
        if not tool_labels or tool_labels[0] not in AVAILABLE | BORROWED:
            raise Unverified(f"Cannot confirm availability of {tool}")
        if tool not in loans and (count != 1 or any(DATE.search(r) for r in rows)):
            raise Unverified(f"Extra record for {tool}")
        if revision >= 2:
            value = "B7" if code and tool == "T2" else ""
            if labelled(record, "shelf(?: code)?") != value:
                raise Failed(f"Incorrect shelf code on {tool}")
        if tool not in loans:
            if tool_labels[0] not in AVAILABLE:
                raise Failed(f"Incorrect availability of {tool}")
            continue
        borrower, day, closed = loans[tool]
        matches = [r for r in rows if re.search(rf"\b{borrower}\b", r)]
        if len(matches) != 1 or len(re.findall(rf"\b{borrower}\b", text)) != 1:
            raise Unverified(f"Cannot identify one loan for {borrower} on {tool}")
        loan = matches[0]
        loan_labels = statuses(loan)
        if (not loan_labels or loan_labels[-1] not in CLOSED | ACTIVE
                or count != (1 if record == loan and not closed else 2)):
            raise Unverified(f"Cannot confirm loan status on {tool}")
        if tool_labels[0] not in (BORROWED if out else AVAILABLE):
            raise Failed(f"Incorrect availability of {tool}")
        if loan_labels[-1] not in (CLOSED if closed else ACTIVE):
            raise Failed(f"Incorrect loan status on {tool}")
        dates = [date for row in rows for date in DATE.findall(row)]
        if len(dates) != 1 or dates != DATE.findall(loan):
            raise Unverified(f"Cannot confirm due date on {tool}")
        if dates[0] not in (f"2027-06-{day:02}", f"June {day}, 2027", f"June {day} 2027"):
            raise Failed(f"Incorrect due date on {tool}")
        if revision == 3 and closed:
            if labelled(loan, "(?:condition )?note") != (NOTE if tool == "T3" else ""):
                raise Failed(f"Incorrect condition note on {tool}")
    if text.count("B7") != int(code) or text.count(NOTE) != int(noted):
        raise Unverified("Cannot associate the shelf code or return note with a single record")


def labelled(record, field):
    """Return the single displayed field, including an explicit blank."""
    pattern = rf"\b{field}[ \t]*(?::?[ \t]*\[([^\]\n]*)\]|:[ \t]*([^\n]*?))[ \t]*$"
    values = re.findall(pattern, record, re.M | re.I)
    if len(values) != 1:
        raise Unverified("Missing or ambiguous register field")
    return "".join(values[0])


class Trial:
    """One throwaway deployment. Copy only while the server is stopped."""

    def __init__(self, root, cf, assets, item, revisions, adapter, data):
        self.root, self.cf, self.assets = root, cf, assets
        self.item, self.revisions, self.adapter = item, revisions, adapter
        self.data = data
        self.keys = {actor: root / (actor + ".key") for actor in ROLES}
        self.ids = {actor: self.run(cf, "keygen", key)["did"] for actor, key in self.keys.items()}
        self.deployment = self.run(cf, "init", root / "original", "--creator-key", self.keys["hannah"],
                                   "--creator-key", self.keys["noah"], "--creator-limit", "16",
                                   "--listen", "127.0.0.1:0")["deployment"]

    def run(self, *args, review=False, refused=False, plan=None):
        command = list(map(str, args))
        if review:
            helper = DEFAULT_LABS / "runtime/core/tests/terminal_input.py"
            command = [sys.executable, "-B", str(helper), *command, "--confirm-stdin"]
        proc = runner_process.run(command, cwd=self.root, input="yes\n" if review else None)
        reply = json.loads(proc.stdout)
        if plan is not None:
            result = upgrade_check.verdict(proc.returncode, reply, plan)
            if not result["passed"]:
                raise Failed("Populated upgrade rejected")
        elif refused:
            if not proc.returncode:
                raise Failed("The duplicate loan was accepted")
            if proc.returncode != 24 or reply.get("class") != "handler" or reply.get("status") != "refused":
                raise Unverified("Cannot establish a handler refusal for the duplicate loan")
        elif proc.returncode:
            if args[1] in ("instantiate", "call"):
                raise Unverified(f"Cannot {args[1]} with this mapping")
            raise RuntimeError(f"cf {args[1]} exited with {proc.returncode}")
        return reply

    def cli(self, command, *args, actor="hannah", **opts):
        return self.run(self.cf, command, "--server", self.ws, "--deployment", self.deployment,
                        "--key", self.keys[actor], "--journal-dir", self.journals / actor, *args, **opts)

    @contextmanager
    def serve(self, name):
        self.name = name
        self.journals = self.root / (name + "-journal")
        self.journals.mkdir(exist_ok=True)
        host = f"127.0.0.1:{browser_smoke.free_port()}"
        self.ws = "ws://" + host
        command = [str(self.cf), "serve", str(self.root / name), "--assets", str(self.assets),
                   "--compile-mode", "in-process", "--listen", host]
        with runner_process.service(command, f"Common Fabric server listening on {host}"):
            yield

    def address(self, path):
        return self.ws.replace("ws:", "cf:") + path

    def save(self, revision, first=False):
        pattern, plan = self.revisions[revision - 1]
        lock = self.root / "save.lock"
        expected = (pattern / "root.lock").read_bytes()
        lock.write_bytes(expected)
        args = [self.address(self.space), pattern / "main.tsx", "--lock", lock]
        if first:
            args += ["--first"]
        else:
            args += ["--revision", str(revision - 1)]
            self.cli("check", *args, plan=plan)
            if lock.read_bytes() != expected:
                raise Failed("Preview changed the reconciled lock")
        saved = self.cli("save", *args)
        if (saved["status"] != "committed" or saved["revision"] != (1 if first else revision)
                or saved["plan_hash"] != plan or saved["lineage"] != json.loads(expected)["lineage"]
                or json.loads(lock.read_bytes()) != json.loads(expected)):
            raise RuntimeError("Installed revision does not match the submitted plan and lock")
        self.data["installs"].append(dict(deployment=self.name, plan=plan, revision=saved["revision"]))
        return saved

    def call(self, action, actor, *, refused=False, **values):
        mapping = self.adapter[action]
        payload = {k: values[v[1:]] for k, v in mapping["payload"].items()}
        reply = self.cli("call", self.address(self.instance) + "/" + mapping["verb"],
                         json.dumps(payload), actor=actor, refused=refused)
        if not refused and reply.get("status") != "committed":
            raise Failed(f"Could not commit {action}")
        self.data["calls"].append(dict(actor=actor, action=action, status=reply["status"]))

    def observe(self, label, **state):
        self.data["checkpoint"] = label
        url = self.ws.replace("ws:", "http:") + "/" + urllib.parse.quote(self.address(self.instance), safe="")
        config = self.root / "config.json"
        output = self.root / (label + ".json")
        config.write_text(json.dumps(dict(url=url, keys={k: str(v) for k, v in self.keys.items()})))
        script = Path(__file__).with_name("live_upgrade_view.ts")
        command = ["deno", "run", "--allow-net=127.0.0.1", "--allow-read", "--allow-write",
                   "--allow-env", "--allow-sys", "--allow-run", "--allow-ffi", "--cached-only",
                   "--frozen", "--node-modules-dir=none", "--config", str(DEFAULT_LABS / "deno.jsonc"),
                   str(script), str(config), str(output)]
        try:
            result = runner_process.run(command, cwd=DEFAULT_LABS)
        except TimeoutError as exc:
            raise RuntimeError(f"Register capture stalled at {label}. {exc}") from exc
        if result.returncode:
            raise RuntimeError("Cannot capture both inventory sessions")
        screens = json.loads(output.read_text())
        self.data["screens"][label] = {actor: screens[actor]["text"] for actor in ROLES}
        for actor in ROLES:
            verify_register(screens[actor], **state)
        return screens

    def initial_bindings(self, saved):
        source = self.revisions[0][0]
        shapes = {}
        bindings = browser_smoke.infer_input_bindings(source, self.ids["hannah"], self.item["title"],
                                                      cf_bin=self.cf, principal_shapes=shapes)
        if shapes == dict(participants="Principal[]"):
            bindings["participants"] = list(self.ids.values())
        elif shapes == dict(hannah="Principal", noah="Principal"):
            bindings.update(self.ids)
        elif shapes:
            raise Unverified("Cannot establish register membership")
        try:
            first_open.supply(self.item["evaluation"]["firstOpen"], bindings, saved)
        except ValueError as exc:
            raise Unverified(str(exc)) from exc
        return bindings

    def handoff(self, revision):
        self.space = urllib.parse.urlsplit(self.cli("create")["address"]).path
        self.cli("grant", self.address(self.space), self.ids["noah"], "writer", review=True)
        saved = self.save(revision, first=True)
        if revision == 1:
            # Stable field IDs let the fresh installation use exactly the
            # original input, including records without later optional fields.
            self.bindings = self.initial_bindings(saved)
        app = self.cli("instantiate", self.address(self.space), saved["lineage"],
                       "--bindings", json.dumps(self.bindings))
        self.instance = urllib.parse.urlsplit(app["instance"]).path
        prefix = "final-" if revision == 3 else ""
        initial = self.observe(prefix + "handoff", revision=revision)
        self.call("lend", "hannah", tool="T3", borrower="Mei", due="2027-06-12", refused=True)
        if self.observe(prefix + "duplicate", revision=revision) != initial:
            raise Failed("Duplicate loan changed the register")

    def exercise(self):
        with self.serve("original"):
            self.handoff(1)
            self.call("return", "noah", tool="T1")
            self.observe("returned", returned=True)
            self.call("lend", "hannah", tool="T2", borrower="Mei", due="2027-06-14")
            current = dict(returned=True, lent=True)
            self.observe("lent", **current)
            self.save(2)
            current["revision"] = 2
            shelf = self.observe("first-upgrade", **current)
            if self.observe("newsletter", **current) != shelf:
                raise Failed("Register changed at the newsletter step")
        shutil.copytree(self.root / "original", self.root / "copy")
        with self.serve("copy"):
            if self.observe("copy-initial", **current) != shelf:
                raise Failed("Rehearsal copy differs from the register")
            self.call("shelf", "noah", tool="T2", code="B7")
            self.observe("copy-shelf", code=True, **current)
        with self.serve("original"):
            if self.observe("original-isolated", **current) != shelf:
                raise Failed("Editing the copy changed the original")
            current["revision"] = 3
            self.save(3)
            original = self.observe("upgraded-original", **current)
        with self.serve("copy"):
            self.save(3)
            self.observe("upgraded-copy", code=True, **current)
            self.call("note", "hannah", tool="T3", note=NOTE)
            note = self.observe("with-note", code=True, noted=True, **current)
        with self.serve("copy"):
            if self.observe("copy-restarted", code=True, noted=True, **current) != note:
                raise Failed("The rehearsal did not persist")
        with self.serve("original"):
            if self.observe("original-restarted", **current) != original:
                raise Failed("The register did not persist")
            self.handoff(3)


def check(cf, assets, item, revisions, adapter):
    """Run after strict compilation and successful ordered replay, using only those three revisions."""
    start = time.monotonic()
    data = dict(installs=[], calls=[], screens={})
    try:
        if not matches_task(item, "t2-inventory-evolution"):
            raise Unverified("No live check for these requirements")
        if len(revisions) != 3 or len({plan for _, plan in revisions}) != 3:
            raise Unverified("Expected the original plan and both upgrades")
        commands(adapter)
        if not assets or not Path(assets).is_dir():
            raise RuntimeError("Missing shell assets for live upgrade")
        with tempfile.TemporaryDirectory(prefix="crr-live-") as tmp:
            trial = Trial(Path(tmp).resolve(), cf, assets, item, revisions, adapter, data)
            trial.exercise()
        data.pop("checkpoint")
        status = "verified"
    except Unverified as exc:
        status, data["reason"] = "unverified", str(exc)
    except Failed as exc:
        status, data["reason"] = "failed", str(exc)
    except (OSError, RuntimeError, ValueError, KeyError, TypeError) as exc:
        status, data["reason"] = "infra", str(exc)
    return dict(data, status=status, passed=status == "verified", infra=status == "infra",
                seconds=round(time.monotonic() - start, 4))
