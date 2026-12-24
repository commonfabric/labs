"""Check two compiled revisions against an empty local deployment."""
import json
from pathlib import Path
import shutil
import tempfile
import time

import browser_smoke
import runner_process


def upgrade_error(diagnostic):
    """The server reports an upgrade refusal as one error at the source entry."""
    return (isinstance(diagnostic, dict)
            and diagnostic.get("severity") == "Error"
            and diagnostic.get("rule") in ("upgrade", "migration-required")
            and diagnostic.get("code") == diagnostic["rule"]
            and all(isinstance(diagnostic.get(k), str) and diagnostic[k].strip() for k in ("file", "message"))
            and all(type(diagnostic.get(k)) is int and 1 <= diagnostic[k] <= 0xFFFFFFFF
                    for k in ("line", "column")))


def notice(diagnostic):
    """A candidate that the server accepts can still carry notices."""
    return isinstance(diagnostic, dict) and diagnostic.get("severity") == "Notice"


def verdict(code, reply, plan):
    if not isinstance(reply, dict) or reply.get("plan_hash") != plan or reply.get("check") is not True:
        raise RuntimeError("The server did not check the candidate plan")
    diagnostics = reply.get("diagnostics")
    if (code == 0 and reply.get("status") == "checked" and reply.get("class") is None
            and isinstance(diagnostics, list) and all(map(notice, diagnostics))):
        return dict(passed=True, infra=False)
    if (code == 4 and reply.get("status") == "rejected" and reply.get("class") == "incompatible"
            and isinstance(diagnostics, list) and len(diagnostics) == 1 and upgrade_error(diagnostics[0])):
        return dict(passed=False, infra=False, diagnostics=diagnostics)
    raise RuntimeError(f"Unexpected cf check response (exit {code})")


def check(cf, previous, current, old_plan, new_plan, *, dry=False):
    """Save only the previous source. No instance or user data enters this check."""
    if dry:
        print("  Check the source upgrade on a temporary loopback server")
        return dict(planned=True, passed=False, seconds=0)
    start = time.monotonic()
    try:
        with tempfile.TemporaryDirectory(prefix="crr-upgrade-") as tmp:
            result = preview(Path(tmp).resolve(), cf, previous, current, old_plan, new_plan)
    except (OSError, RuntimeError, ValueError, KeyError, TypeError) as exc:
        result = dict(passed=False, infra=True, error=str(exc))
    return dict(result, seconds=round(time.monotonic() - start, 4))


def preview(root, cf, previous, current, old_plan, new_plan):
    key = root / "owner.key"
    deployment = root / "deployment"
    address = f"127.0.0.1:{browser_smoke.free_port()}"
    browser_smoke.run_cli([cf, "keygen", key])
    init = json.loads(browser_smoke.run_cli([cf, "init", deployment, "--creator-key", key,
                                             "--listen", address]))
    session = ["--server", "ws://" + address, "--deployment", init["deployment"],
               "--key", key, "--journal-dir", root / "journal"]
    serve = [str(cf), "serve", str(deployment), "--compile-mode", "in-process"]
    with runner_process.service(serve, f"Common Fabric server listening on {address}"):
        space = json.loads(browser_smoke.run_cli([cf, "create", *session]))["address"]
        # A committed save replaces its lock. Keep the evaluated revision immutable.
        lock = root / "previous.lock"
        shutil.copyfile(previous / "root.lock", lock)
        saved = json.loads(browser_smoke.run_cli([cf, "save", *session, "--first", space,
                                                  previous / "main.tsx", "--lock", lock]))
        if saved["status"] != "committed" or saved["plan_hash"] != old_plan:
            raise RuntimeError("The server did not install the previous plan")
        candidate = root / "candidate.lock"
        shutil.copyfile(current / "root.lock", candidate)
        command = [cf, "check", *session, space, current / "main.tsx", "--lock", candidate,
                   "--revision", str(saved["revision"])]
        proc = runner_process.run(list(map(str, command)), cwd=root)
        return verdict(proc.returncode, json.loads(proc.stdout), new_plan)
