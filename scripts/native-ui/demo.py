"""Launch a private pair of native clients on a fresh local fixture."""

from pathlib import Path
import argparse, json, os, select, shutil, subprocess as sp, sys, tempfile, time

parser = argparse.ArgumentParser(description=__doc__)
mode = parser.add_mutually_exclusive_group()
mode.add_argument("--verify", action="store_true")
mode.add_argument("--verify-native", action="store_true", help="Test host data, offline restart, and WebKit against the fictional fixture")
mode.add_argument("--serve", action="store_true", help="Keep a disposable local fixture running for native clients")
mode.add_argument("--mobile", choices=["ios", "android"])
mode.add_argument("--test", action="store_true")
mode.add_argument("--gpu", action="store_true")
mode.add_argument("--verify-gpu", action="store_true")
parser.add_argument("--release", action="store_true")
parser.add_argument("--no-open", action="store_true")
parser.add_argument("--snapshot", type=Path, help="Local Topics board snapshot")
parser.add_argument(
    "--count", type=int, help="Newest numbered topics (1–512, native default 300)"
)
options = parser.parse_args()
if options.count is not None and not 1 <= options.count <= 512:
    parser.error("--count must be between 1 and 512")
if options.count is not None and not options.snapshot:
    parser.error("--count requires --snapshot")
gpu = options.gpu or options.verify_gpu
seed = []
if options.snapshot:
    source = options.snapshot.expanduser().resolve(strict=True)
    seed = ["--snapshot", str(source)]
    if not gpu or options.count is not None:
        if options.count is None:
            options.count = 300
        seed.extend(["--count", str(options.count)])


base = Path(__file__).resolve().parent
root = base.parents[1]
bin = base / "target" / ("release" if options.release else "debug")
swift = base / "target/fabric-swift"
term = bin / "fabric-tui"
if not all(p.is_file() for p in [bin / "cf", bin / "commonfabric-row-server"]) or (
    not gpu and not (swift.is_file() and term.is_file())
):
    sys.exit("Run bash scripts/native-ui/prepare.sh first.")


def stop(child):
    if child and child.poll() is None:
        child.terminate()
        try:
            child.wait(timeout=10)
        except sp.TimeoutExpired:
            child.kill()
            child.wait()


def constellation():
    ui = None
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
            if options.verify_gpu:
                native = (
                    ["--swift"]
                    if not seed and sys.platform == "darwin" and swift.is_file()
                    else []
                )
                sp.run([sys.executable, "gpu_test.py", url, *native], check=True)
                return
            print(url, flush=True)
            if not options.no_open:
                if sys.platform == "darwin" and swift.is_file():
                    ui = sp.Popen([swift, "topics"], start_new_session=True)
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
            stop(ui)
            browser.wait(timeout=15)


def launch(name):
    print("Opening both clients. Press q in Ratatui to close this pair.", flush=True)
    browser = ui = None
    try:
        if name == "studio":
            browser = sp.Popen([sys.executable, "web.py", name], stdout=sp.PIPE, text=True)
            if not select.select([browser.stdout], [], [], 15)[0]:
                raise TimeoutError("Browser bridge did not start")
            url = browser.stdout.readline().strip()
            if url.startswith("http://127.0.0.1:"):
                sp.run(["open", url], check=True)
        ui = sp.Popen([swift, name], start_new_session=True)
        sp.run([term, name], check=True)
    finally:
        stop(browser)
        stop(ui)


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
    shutil.copy(base / "authored/sky.css", work)
    shutil.copy(base / "presentation/main.tsx.assets", work / "scene.assets")
    for script in base.glob("*.py"):
        shutil.copy(script, work / script.name)
    for folder in ["lamp", "headless", "presentation", "card", "control", "client"]:
        shutil.copytree(base / folder, work / folder)
    os.chdir(work)
    if seed and gpu and options.count is None:
        print("Replaying the public board into a disposable local space.", flush=True)
    elif seed:
        print(
            f"Replaying {options.count} public topics into a disposable local board. Signer and timestamps are local.",
            flush=True,
        )
    else:
        print("Installing a disposable board and light on loopback…", flush=True)
    with sp.Popen(
        [sys.executable, "server.py", *(["--delay"] if options.verify_native else [])],
        start_new_session=True, stdin=sp.PIPE, stdout=sp.PIPE, text=True
    ) as proc:
        try:
            if not select.select([proc.stdout], [], [], 45)[0] or not proc.stdout.readline():
                raise RuntimeError("Server did not start")
            sp.run(
                [
                    sys.executable,
                    "lab.py",
                    *seed,
                    *(["--gpu"] if gpu or (options.mobile and not seed) else []),
                ],
                check=True,
                stdout=None if seed else sp.DEVNULL,
            )
            verify = ["--verify"] if options.verify and not seed else []
            if options.verify_native:
                verify.append("--vote")
            sp.run(
                [sys.executable, "install.py", *verify], check=True, stdout=sp.DEVNULL
            )
            if options.verify_native:
                if seed or options.release:
                    parser.error("--verify-native needs the debug build and fictional fixture")
                env = json.loads((fresh / "session.json").read_text())
                space = json.loads((fresh / "target.json").read_text())["space"]
                for test in ["headless", "offline"]:
                    sp.run([bin / "examples" / test], timeout=100, check=True)
                sp.run([swift, "topics", "--verify-data"], timeout=90, check=True)
                sp.run(["deno", "run", "-A", "--frozen", "render-host/live.ts",
                        "--disposable", fresh], cwd=base, timeout=140, check=True)
                # The delay control pipe belongs only to the test driver.
                sp.run(["deno", "run", "-A", "--frozen", "render-host/vote.ts",
                        "--disposable", fresh], cwd=base, timeout=90, check=True,
                       stdin=proc.stdout, stdout=proc.stdin)
                def fixture(*args):
                    return json.loads(sp.check_output([bin / "cf", *args], env=env, timeout=60))

                def install(name, entry):
                    fixture("check", space, entry, "--first")
                    saved = fixture("save", space, entry, "--lock", fresh / f"{name}.lock")
                    return fixture("instantiate", space, saved["lineage"], "--bindings", "{}")["instance"]

                bulletin = json.loads((fresh / "catalog.json").read_text())["sources"]["bulletin"]
                sp.run([bin / "examples/passive", fresh, bulletin], timeout=60, check=True)
                (fresh / "counter").mkdir()
                counter = fresh / "counter/main.tsx"
                shutil.copy(root / "patterns/examples/counter/main.tsx", counter)
                sp.run(["deno", "run", "-A", "--frozen", "render-host/update.ts",
                        "--disposable", fresh, space, install("counter", counter)],
                       cwd=base, timeout=100, check=True)
                guest = install("read-only", base / "render-host/read-only/main.tsx")
                sp.run(["deno", "run", "-A", "--frozen", "render-host/guest-live.ts",
                        "--disposable", fresh, guest], cwd=base, timeout=100, check=True)
            elif options.serve:
                print(f"Native fixture: {fresh}", flush=True)
                input("Press Return to close this fixture. ")
            elif options.mobile:
                from mobile import launch as launch_mobile

                if not seed:
                    env = json.loads((fresh / "session.json").read_text())
                    space = json.loads((fresh / "target.json").read_text())["space"]
                    print("Allow everyone to read this fictional board to enable widgets.", flush=True)
                    sp.run([bin / "cf", "grant", space, "everyone", "reader"], env=env, check=True)
                launch_mobile(options.mobile, fresh, base / "target")
            elif gpu:
                constellation()
            elif options.verify:
                if seed:
                    sp.run([sys.executable, "snapshot_test.py", *seed], check=True)
                else:
                    sp.run([sys.executable, "exercise.py"], check=True)
            elif options.test:
                for name in ["topics", "studio"]:
                    result = sp.check_output([term, name, "--snapshot"], text=True)
                    assert len(result) > 80
                    sp.run(
                        [swift, name, "--snapshot", fresh / (name + ".png")],
                        check=True,
                        stdout=sp.DEVNULL,
                    )
                    assert (fresh / (name + ".png")).stat().st_size > 1000
                print("Captured both providers in both clients")
            elif seed:
                print(
                    "Local copy only. Use arrows and Return, or type a number and Return. Press q to exit.",
                    flush=True,
                )
                launch("topics")
            else:
                print(
                    "Fictional data only. Use an 86 × 22 or larger terminal.\nSelect 1–3, c to reply. For the light use h or l. Press k to lock the displayed level."
                )
                choose()
        finally:
            (fresh / "stop").touch()
            proc.wait(timeout=15)
