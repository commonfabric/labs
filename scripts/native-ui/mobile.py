"""Install only disposable loopback credentials into a local simulator sandbox."""

import json
import os
import shutil
from pathlib import Path
import subprocess as sp
from contextlib import contextmanager


def configuration(root, target):
    env = json.loads((root / "session.json").read_text())
    # Never forward the developer's environment, signer's path or existing key.
    key = Path(env["CF_KEY_FILE"]).resolve()
    if not key.is_relative_to(root.resolve()) or key.name != "actor":
        raise ValueError("Expected the fixture signer")
    result = {
        "actor": key.read_bytes(),
        "session.json": json.dumps(
            dict(
                CF_SERVER=env["CF_SERVER"],
                CF_DEPLOYMENT=env["CF_DEPLOYMENT"],
                CF_KEY_FILE="actor",
                CF_JOURNAL="journal",
            )
        ).encode(),
    }
    for name in [f"topics-{target}", f"studio-{target}", "card-widget", "topics-routes", "catalog"]:
        result[name + ".json"] = (root / (name + ".json")).read_bytes()
    return result


@contextmanager
def ios(root, build):
    identifier = "dev.commonfabric.lab"
    device = os.environ.get("SIMULATOR_UDID", "booted")

    def sim(*args):
        return sp.check_output(
            ["xcrun", "simctl", args[0], device, *args[1:]], text=True
        ).strip()

    sim("install", build / "FabricLab.app")
    container = Path(sim("get_app_container", identifier, "data")) / "Documents"
    payload = configuration(root, "swiftUI")
    try:
        for name, data in payload.items():
            path = container / name
            with open(path, "wb", opener=lambda p, flags: os.open(p, flags, 0o600)) as f:
                os.fchmod(f.fileno(), 0o600)
                f.write(data)
        sp.run(["xcrun", "simctl", "launch", "--terminate-running-process", device, identifier], check=True)
        yield
    finally:
        sp.run(["xcrun", "simctl", "terminate", device, identifier], check=False)
        for name in payload:
            (container / name).unlink(missing_ok=True)
        journal = container / "journal"
        if journal.is_dir() and not journal.is_symlink():
            shutil.rmtree(journal)
        else:
            journal.unlink(missing_ok=True)


@contextmanager
def android(root, build):
    sdk = Path(os.environ.get("ANDROID_HOME", Path.home() / "Library/Android/sdk"))
    adb = [sdk / "platform-tools/adb", "-e"]
    package = "dev.commonfabric.ui"

    def run(*args, **kwargs):
        sp.run([*adb, *args], check=True, **kwargs)

    run("install", "-r", build / "android/fabric.apk")
    run("shell", "am", "force-stop", package)
    payload = configuration(root, "android")
    port = "tcp:" + json.loads(payload["session.json"])["CF_SERVER"].rsplit(":", 1)[1]
    run("reverse", "--no-rebind", port, port)
    try:
        run("shell", "run-as", package, "mkdir", "-p", "files")
        for name, data in payload.items():
            run(
                "shell",
                "-T",
                f"run-as {package} sh -c 'umask 077; cat > files/{name}'",
                input=data,
            )
        run("shell", "am", "start", "-n", package + "/.Panel")
        yield
    finally:
        sp.run([*adb, "shell", "am", "force-stop", package])
        sp.run(
            [
                *adb,
                "shell",
                "run-as",
                package,
                "rm", "-f",
                *["files/" + name for name in payload],
            ]
        )
        sp.run([*adb, "shell", "run-as", package, "rm", "-rf", "files/journal"], check=True)
        sp.run([*adb, "reverse", "--remove", port])


def launch(platform, root, build):
    with {"ios": ios, "android": android}[platform](root, build):
        try:
            input("Press Return to stop the loopback demo. ")
        except KeyboardInterrupt:
            pass
