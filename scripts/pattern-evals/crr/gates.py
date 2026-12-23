"""Local, model-free compiled-row toolchain and report parsers."""
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import sys
import tempfile
import time

import runner_process
from staging import DEFAULT_LABS, HERE, files, load, read, write


def execute(argv, cwd, *, env=None, prompt=None, dry=False):
    argv = list(map(str, argv))
    result = dict(command=argv, exit_code=None, seconds=0, infra=False, passed=False)
    if dry:
        print(f"  (cd {shlex.quote(str(cwd))} && {shlex.join(argv)})")
        return dict(result, planned=True)
    start = time.monotonic()
    try:
        proc = runner_process.run(argv, cwd=cwd, env=env, input=prompt)
        result.update(exit_code=proc.returncode, passed=proc.returncode == 0,
                      stdout=proc.stdout, stderr=proc.stderr,
                      infra=proc.returncode not in (0, 1, 2))
    except OSError as exc:
        result.update(infra=True, error=str(exc))
    result["seconds"] = round(time.monotonic() - start, 4)
    return result


def binaries(labs, target, dry=False):
    """Never run the checkout's cargo-building bin/cf shell shim."""
    core = labs / "runtime/core"
    tools = {}
    for var, package, name in (("CF_BIN", "cf", "cf"),
                               ("COMPILER_BIN", "compiler", "commonfabric-compiler")):
        binary = core / "target/debug" / name
        fallback = labs / "bin/cf"
        if os.getenv(var):
            binary = Path(os.environ[var]).expanduser().resolve()
        elif name == "cf" and not binary.is_file() and fallback.is_file():
            binary = fallback
        if binary.resolve() == fallback.resolve() and binary.is_file():
            with binary.open("rb") as stream:
                if b"cargo build" in stream.read(8192):
                    binary = core / "target/debug/cf"
        if not binary.is_file() and not os.getenv(var):
            binary = target / "debug" / name
            if not binary.exists():
                build = execute(["cargo", "build", "--locked", "-p", f"commonfabric-core-{package}",
                                 "--bin", name, "--target-dir", target], core, dry=dry)
                if not dry and not build["passed"]:
                    raise RuntimeError(build.get("error") or build["stderr"][-2000:])
        if not dry and not os.access(binary, os.X_OK):
            raise RuntimeError(f"Missing executable {binary}")
        tools[var] = str(binary)
    return tools


def jsonc(path):
    # Preserve quoted slashes in URLs and strings in the workspace manifests.
    tokens = r'"(?:[^"\\]|\\.)*"|//[^\n]*|/\*.*?\*/|,(?=\s*[}\]])'
    def strip(text):
        return re.sub(tokens, lambda m: m[0] if m[0].startswith('"') else "", text, flags=re.S)
    return json.loads(strip(strip(read(path / "deno.jsonc"))))


def mirror_workspace(labs, directory):
    # The keys in deno.lock are workspace-relative. Keep those names exactly,
    # routing their top-level directories to absolute checkout paths.
    config = jsonc(labs)
    paths = [*config["workspace"], *config["imports"].values(), *config["compilerOptions"]["types"]]
    for name in {Path(p).parts[0] for p in paths if p.startswith("./")}:
        (directory / name).symlink_to(labs / name)
    write(directory / "deno.jsonc", config)
    shutil.copyfile(labs / "deno.lock", directory / "deno.lock")


def sources(root):
    return [rel for rel in files(root) if rel.parts[0] != "docs" and rel.suffix in (".ts", ".tsx")]


def inspect_source(root, *, evaluate=False):
    # Use the same cached TypeScript package as Labs. No Deno invocation or
    # package installation is needed to parse untrusted input.
    cache = Path.home() / ("Library/Caches/deno" if sys.platform == "darwin" else ".cache/deno")
    cache = Path(os.environ.get("DENO_DIR", cache))
    parser = cache / "npm/registry.npmjs.org/typescript/6.0.3/lib/typescript.js"
    payload = dict(files=[str(p) for p in files(root) if p.parts[0] != "docs"], evaluate=evaluate)
    result = execute(["node", HERE / "inspect_source.cjs", parser.resolve()], root,
                     prompt=json.dumps(payload))
    if not result["passed"]:
        raise RuntimeError(result.get("error") or result["stderr"] or "Source inspection failed")
    return json.loads(result["stdout"])


def offline(argv):
    # Deno 2.9.8 accepts --cached-only on check but can still attempt downloads.
    if sys.platform == "darwin":
        return ["/usr/bin/sandbox-exec", "-p", "(version 1)(allow default)(deny network*)", *argv]
    return ["unshare", "--net", "--", *argv]


def run_typecheck(root, labs=DEFAULT_LABS, *, dry=False):
    start = time.monotonic()
    if dry:
        print("  Inspect imports and run deno check only for browser and auxiliary modules.")
        paths = [root / "guest.ts", root / "contract.ts"]
    else:
        inspection = inspect_source(root)
        if inspection["errors"]:
            return dict(passed=False, infra=False, command=[], exit_code=None,
                        seconds=time.monotonic() - start, error="\n".join(inspection["errors"]),
                        guest=inspection["guest"])
        paths = [root.resolve() / file for file in inspection["browser"]]
        if not paths:
            return dict(passed=True, infra=False, command=[], exit_code=None,
                        seconds=round(time.monotonic() - start, 4), guest=inspection["guest"])
    with tempfile.TemporaryDirectory(prefix="crr-deno-") as tmp:
        workspace = Path(tmp).resolve()
        if not dry:
            mirror_workspace(labs.resolve(), workspace)
        result = execute(offline(["deno", "check", "--config", workspace / "deno.jsonc",
                                  "--lock", workspace / "deno.lock", "--cached-only",
                                  "--node-modules-dir=none", "--frozen=true", *paths]),
                         workspace, env=dict(os.environ, NO_COLOR="1", DENO_NO_UPDATE_CHECK="1",
                                             DENO_NO_REMOTE="1"), dry=dry)
        if not dry:
            result.update(guest=inspection["guest"], seconds=round(time.monotonic() - start, 4))
        # A type diagnostic can quote arbitrary program text, including words
        # that look like network errors. Only inspect the preceding loader log.
        loader = re.split(r"(?m)^(?:error: )?TS\d+(?:\s|:)", result.get("stderr", ""), maxsplit=1)[0]
        if not result["passed"] and (result["exit_code"] == 2 or re.search(
                r"not cached|not found in cache|could not find npm package|panicked at|cache-only|"
                r"\bdns\b|failed to lookup|network (?:is |error|unreachable)|error sending request|"
                r"client error \(connect\)|connection (?:refused|reset|timed out)|failed to fetch|"
                r"download (?:failed|https?://)|lockfile is out of date|frozen lockfile|"
                r"sandbox-exec:|unshare:|operation not permitted|remote modules are disabled",
                loader, re.I)):
            result.update(infra=True, passed=False)
        return result


DIAGNOSTIC = re.compile(r"^(.+?):(\d+):(\d+)\s+\[([^\]]+)\]\s*(.*)")


def parse_diagnostics(text, *, unexpected=None):
    """Read the errors. A successful build can also print notices."""
    diagnostics = []
    notice = False
    for line in text.splitlines():
        line = line.removeprefix("commonfabric-compiler: ")
        continues = line[:1].isspace()
        notice = line.startswith("notice: ") or notice and continues
        match = DIAGNOSTIC.match(line)
        if notice:
            continue
        if match:
            file, row, col, rule, msg = match.groups()
            diagnostics.append(dict(file=file, line=int(row), column=int(col), rule=rule, message=msg))
        elif diagnostics and continues:
            diagnostics[-1]["message"] += "\n" + line
        elif line.strip() and unexpected is not None:
            unexpected.append(line)
    return diagnostics


def detect_guest_usage(root):
    return inspect_source(root)["guest"]


def guest_info(root, surface, detected=None):
    fallback = root / "guest_fallback.json"
    try:
        record = load(fallback) if fallback.exists() else None
    except ValueError:
        record = {"error": "Invalid guest_fallback.json"}
    if detected is None:
        detected = detect_guest_usage(root)
    actual = "native-with-guest" if detected else "native"
    return dict(expected=surface, actual=actual, mismatch=bool(surface and actual != surface),
                guest_fallback=record)


def run_compile(root, compiler, mode="init-lock", *, dry=False):
    if mode not in ("init-lock", "check-lock", "lock"):
        raise ValueError(mode)
    with tempfile.TemporaryDirectory(prefix="crr-plan-") as out:
        result = execute([compiler, "--compile", "main.tsx", "--out-dir", out,
                          "--" + mode, "root.lock"], root, dry=dry)
        unexpected = []
        result["diagnostics"] = parse_diagnostics(result.get("stderr", ""), unexpected=unexpected)
        if result["passed"]:
            manifest = load(Path(out) / "manifest.json")
            result["planHash"] = manifest["root"]["planHash"]
            result["bundleHash"] = manifest["bundleHash"]
        if result["exit_code"] == 2 or (result["exit_code"] == 1 and
                (unexpected or not result["diagnostics"] or "panicked at" in result["stderr"])):
            result["infra"] = True
        return result


def parse_cf_report(stdout, exit_code):
    try:
        report = json.loads(stdout)
        kind, tests, diagnostics = report["kind"], report["tests"], report["diagnostics"]
        if {"Passed": 0, "TestFailed": 1, "CompileFailed": 2}[kind] != exit_code:
            raise ValueError("exit code and kind disagree")
        if not isinstance(tests, list) or not isinstance(diagnostics, list):
            raise ValueError("invalid arrays")
        if not all(isinstance(t["name"], str) and isinstance(t["passed"], bool) for t in tests):
            raise ValueError("invalid test result")
        if not all(isinstance(d, dict) for d in diagnostics):
            raise ValueError("invalid diagnostics")
        failed = [t for t in tests if not t["passed"]]
        if ((kind == "Passed" and (not tests or failed or diagnostics))
                or (kind == "TestFailed" and not failed)
                or (kind == "CompileFailed" and (tests or not diagnostics))):
            raise ValueError("inconsistent tests and diagnostics")
        for t in tests:
            failure = t.get("failure")
            if (t["passed"] and failure is not None) or (not t["passed"] and
                    (not isinstance(failure, dict) or not isinstance(failure.get("step"), str))):
                raise ValueError("inconsistent failure details")
        return dict(kind=kind, tests=tests, diagnostics=diagnostics, exit_code=exit_code,
                    infra=False, passed=kind == "Passed", seed=report.get("seed"))
    except (ValueError, KeyError, TypeError) as exc:
        return dict(infra=True, passed=False, exit_code=exit_code, error=f"Invalid cf report: {exc}")


def run_cf_test(root, cf, seed=42, target=None, *, dry=False, store_dir=None):
    targets = [target] if target else ["./" + str(p) for p in sources(root)
                                       if p.name.endswith((".test.ts", ".test.tsx"))]
    if not targets and not dry:
        return dict(passed=False, infra=False, kind="MissingTests", seconds=0,
                    tests=[], diagnostics=[], error="No pattern tests")
    command = [cf, "test", "--json", "--seed", str(seed), "--root", "."]
    if store_dir is not None:
        command.extend(["--store-dir", store_dir])
    result = execute([*command, *(targets or ["./main.test.tsx"])], root, dry=dry)
    if not result["infra"] and not dry:
        result.update(parse_cf_report(result["stdout"], result["exit_code"]))
        if not result["infra"]:
            del result["stdout"]
    return result
