"""Launch a private pair of native clients on a fresh local fixture."""

from pathlib import Path
import os, shutil, subprocess as sp, sys, tempfile, time

base = Path(__file__).resolve().parent
root = base.parents[1]
gpu = "--gpu" in sys.argv or "--verify-gpu" in sys.argv
if "--snapshot" in sys.argv:
    if not gpu:
        sys.exit("Use --gpu with --snapshot")
    i = sys.argv.index("--snapshot") + 1
    sys.argv[i] = str(Path(sys.argv[i]).resolve(strict=True))
bin = base / "target" / ("release" if "--release" in sys.argv else "debug")
swift = base / "target/fabric-swift"
term = bin / "fabric-tui"
if not all(p.is_file() for p in [bin / "cf", bin / "commonfabric-row-server"]) or (
    not gpu and not (swift.is_file() and term.is_file())
):
    sys.exit("Run bash scripts/native-ui/prepare.sh first.")


def constellation():
    with sp.Popen(
        [sys.executable, "gpu.py", "topics", "presentation/main.tsx.assets"],
        stdout=sp.PIPE,
        text=True,
        start_new_session=True,
    ) as browser:
        try:
            url = browser.stdout.readline().strip()
            if not url.startswith("http://127.0.0.1:"):
                raise RuntimeError("GPU host did not start")
            if "--verify-gpu" in sys.argv:
                sp.run([sys.executable, "gpu_test.py", url], check=True)
                return
            print(url, flush=True)
            if "--no-open" not in sys.argv:
                sp.run(
                    ["open" if sys.platform == "darwin" else "xdg-open", url],
                    check=True,
                )
            print("Press Control-C to close the board.", flush=True)
            browser.wait()
        except KeyboardInterrupt:
            pass
        finally:
            (Path.cwd().parent / "close").touch()
            browser.wait(timeout=15)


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
    (fresh / "build").mkdir()
    (fresh / "build/debug").symlink_to(bin)
    (fresh / "build/fabric-swift").symlink_to(swift)
    (fresh / "snapshot").symlink_to(root)
    work = fresh / "experiment"
    work.mkdir()
    shutil.copy(base / "web.html", work)
    shutil.copy(base / "sample.json", work)
    for script in base.glob("*.py"):
        shutil.copy(script, work / script.name)
    for folder in ["lamp", "presentation", "control", "trusted", "client"]:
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
                    stdout=None if "--snapshot" in sys.argv else sp.DEVNULL,
                )
            if gpu:
                constellation()
            elif "--verify" in sys.argv:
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
