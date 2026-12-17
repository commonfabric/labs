"""Launch a private pair of native clients on a fresh local fixture."""

from pathlib import Path
import os, shutil, subprocess as sp, sys, tempfile, time

base = Path(__file__).resolve().parent
root = base.parents[1]
bin = base / "target/debug"
swift = base / "target/fabric-swift"
term = bin / "fabric-tui"
if not all(
    p.is_file() for p in [swift, term, bin / "cf", bin / "commonfabric-row-server"]
):
    sys.exit("Run bash scripts/native-ui/prepare.sh first.")


def launch(name):
    print("Opening both clients. Press q in Ratatui to close this pair.", flush=True)
    browser = None
    if name == "studio":
        browser = sp.Popen([sys.executable, "web.py", name], stdout=sp.PIPE, text=True)
        url = browser.stdout.readline().strip()
        if url.startswith("http://127.0.0.1:"):
            sp.run(["open", url], check=True)
    ui = sp.Popen([swift, name], start_new_session=True)
    try:
        sp.run([term, name], check=True)
    finally:
        if browser:
            browser.terminate()
            browser.wait(timeout=10)
        if ui.poll() is None:
            ui.terminate()
            ui.wait(timeout=10)


def choose():
    while True:
        ans = input("\n1  Topics      2  Studio light      q  Exit\nOpen [1]  ").strip()
        if ans == "q":
            return
        if ans in ("1", "2", ""):
            launch("studio" if ans == "2" else "topics")


with tempfile.TemporaryDirectory(prefix="fabric-native-") as tmp:
    fresh = Path(tmp)
    (fresh / "build").symlink_to(base / "target")
    (fresh / "snapshot").symlink_to(root)
    work = fresh / "experiment"
    work.mkdir()
    shutil.copy(base / "web.html", work)
    for script in base.glob("*.py"):
        shutil.copy(script, work / script.name)
    for folder in ["lamp", "presentation", "control", "trusted"]:
        shutil.copytree(base / folder, work / folder)
    os.chdir(work)
    print("Installing a disposable board and light on loopback…", flush=True)
    with sp.Popen(
        [sys.executable, "server.py"], start_new_session=True, stdout=sp.DEVNULL
    ) as proc:
        try:
            end = time.monotonic() + 45
            while not (fresh / "session.json").exists():
                if proc.poll() is not None or time.monotonic() > end:
                    raise RuntimeError("Server did not start")
                time.sleep(0.1)
            for script in ["lab.py", "install.py"]:
                sp.run(
                    [sys.executable, script, *sys.argv[1:]],
                    check=True,
                    stdout=sp.DEVNULL,
                )
            if "--verify" in sys.argv:
                sp.run([sys.executable, "exercise.py"], check=True)
            elif "--test" in sys.argv:
                for name in ["topics", "studio"]:
                    result = sp.check_output([term, name, "--snapshot"], text=True)
                    assert len(result) > 80
                    sp.run(
                        [swift, name, "--snapshot", fresh / (name + ".png")], check=True
                    )
                    assert (fresh / (name + ".png")).stat().st_size > 1000
                print("Captured both providers in both clients")
            else:
                print(
                    "Fictional data only. Use an 86 × 22 or larger terminal.\nSelect 1–3, c to reply. For the light use h or l. Press k to lock the displayed level."
                )
                choose()
        finally:
            (fresh / "stop").touch()
            proc.wait(timeout=15)
