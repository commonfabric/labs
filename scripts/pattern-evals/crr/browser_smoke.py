"""Headless-Chrome browser smoke, screenshot capture, gallery, and visual judge for the pattern builder."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import html
import json
import os
from pathlib import Path
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request

import visual_judge
from staging import DEFAULT_LABS

HERE = Path(__file__).resolve().parent
DEFAULT_CF = DEFAULT_LABS / "runtime/core/target/debug/cf"
DEFAULT_ASSETS = DEFAULT_LABS / "runtime/core/target/row-assets"


def free_port():
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def run_cli(argv, *, cwd=None, timeout=90):
    proc = subprocess.run(list(map(str, argv)), cwd=cwd, text=True,
                          errors="replace", capture_output=True, timeout=timeout)
    if proc.returncode != 0:
        raise RuntimeError(f"Command failed ({proc.returncode}): {' '.join(map(str, argv))}\n{proc.stderr[-1500:]}\n{proc.stdout[-500:]}")
    return proc.stdout.strip()


def wait_for_server(origin, timeout=20.0):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        try:
            with urllib.request.urlopen(origin + "/build-manifest.json", timeout=1.5) as resp:
                if resp.status == 200:
                    return
        except Exception:
            pass
        time.sleep(0.15)
    raise RuntimeError(f"cf serve did not become ready at {origin}")


def infer_input_bindings(pattern_dir, owner_did, title):
    """Inspect pattern state/input interface across pattern sources to supply defaults for required inputs."""
    main_tsx = pattern_dir / "main.tsx"
    if not main_tsx.is_file():
        return {}
    main_text = main_tsx.read_text("utf-8", errors="replace")
    type_name = None
    for pat in (
        r"pattern\s*<\s*(\w+)",
        r"PatternState\s*<\s*(\w+)",
    ):
        m = re.search(pat, main_text)
        if m:
            type_name = m.group(1)
            break

    all_ts = [main_text] + [
        p.read_text("utf-8", errors="replace")
        for p in sorted(pattern_dir.glob("*.ts"))
        if not p.name.endswith(".test.ts")
    ]

    def find_body(name):
        if not name:
            return ""
        # Match `interface Name [extends Base] { ... }` or `type Name = [Base &] { ... }`
        pat = re.compile(
            rf"(?:export\s+)?(?:interface\s+{re.escape(name)}(?:\s+extends\s+([\w,\s]+))?\s*\{{|"
            rf"type\s+{re.escape(name)}\s*=\s*(?:(\w+)\s*&\s*)?\{{)([^}}]*)\}}",
            flags=re.S,
        )
        for src in all_ts:
            m = pat.search(src)
            if m:
                bases = [b.strip() for b in (m.group(1) or m.group(2) or "").split(",") if b.strip()]
                inherited = "\n".join(find_body(b) for b in bases)
                return inherited + "\n" + m.group(3)
        return ""

    body = find_body(type_name) if type_name else ""
    if not body.strip():
        m = re.search(
            r"(?:interface\s+\w*(?:Input|State)\w*\s*\{|type\s+\w*(?:Input|State)\w*\s*=\s*\{|pattern\s*<\s*\{)([^}]*)\}",
            main_text, flags=re.S,
        )
        if m:
            body = m.group(1)
    if not body:
        return {}
    bindings = {}
    for line in body.splitlines():
        line = re.sub(r"//.*", "", line).strip().rstrip(";,")
        if not line:
            continue
        m = re.match(r"^(\w+)(\??)\s*:\s*(.+)$", line)
        if not m:
            continue
        field, opt, typ = m.groups()
        if opt == "?" or "Default<" in typ or "PerSession<" in typ or "PerUser<" in typ or "Presence<" in typ or "| undefined" in typ:
            continue
        t = typ.strip()
        inner = re.match(r"^(?:Confidential|Private|Secret|WriteOnly)<\s*([^,>]+)", t)
        if inner:
            t = inner.group(1).strip()
        if t.endswith("[]") or t.startswith("Array<"):
            bindings[field] = []
        elif t == "Principal":
            bindings[field] = owner_did
        elif t == "number":
            bindings[field] = 1
        elif t == "boolean":
            bindings[field] = False
        elif t == "string":
            low = field.lower()
            if "date" in low:
                bindings[field] = "2026-12-18"
            elif "time" in low:
                bindings[field] = "09:00"
            elif "url" in low or "link" in low:
                bindings[field] = "https://example.org/"
            elif "email" in low:
                bindings[field] = "owner@example.org"
            else:
                bindings[field] = title or field
        elif t.startswith('"') or t.startswith("'"):
            lit = re.match(r"""^["']([^"']+)["']""", t)
            if lit:
                bindings[field] = lit.group(1)
    return bindings


def discover_items(run_dir, curriculum_dir=None):
    """Find every <id>/<repeat>/pattern/main.tsx inside a run directory."""
    run_dir = Path(run_dir).resolve()
    specs_by_id = {}
    if curriculum_dir and Path(curriculum_dir).is_dir():
        for p in sorted(Path(curriculum_dir).rglob("*.json")):
            try:
                data = json.loads(p.read_text("utf-8"))
                if isinstance(data, dict) and "id" in data and "spec" in data:
                    specs_by_id[data["id"]] = data
            except Exception:
                pass

    items = []
    # Support both <run_dir>/<id>/<repeat>/pattern and <run_dir>/<id>/pattern
    for main_file in sorted(run_dir.rglob("pattern/main.tsx")):
        pattern_dir = main_file.parent
        item_dir = pattern_dir.parent
        rel = item_dir.relative_to(run_dir)
        parts = rel.parts
        if len(parts) >= 2 and parts[-1].isdigit():
            spec_id, repeat = parts[-2], parts[-1]
            label = f"{spec_id} (run {repeat})"
        else:
            spec_id, repeat = parts[-1], "1"
            label = spec_id

        report_path = item_dir / "report.json"
        report = json.loads(report_path.read_text("utf-8")) if report_path.is_file() else {}
        spec = None
        for candidate in (item_dir / "work/builder/spec.json", item_dir / "spec.json"):
            if candidate.is_file():
                spec = json.loads(candidate.read_text("utf-8"))
                break
        if spec is None and spec_id in specs_by_id:
            raw = specs_by_id[spec_id]
            spec = dict(id=raw["id"], title=raw.get("title", spec_id), **raw["spec"])

        expect_guest = False
        guests = report.get("guests") or []
        if guests:
            expect_guest = guests[-1].get("actual") == "native-with-guest"
        elif (pattern_dir / "guest.js").is_file() or (pattern_dir / "index.html").is_file():
            expect_guest = True

        items.append(dict(
            id=spec_id,
            repeat=repeat,
            label=label,
            title=(spec or {}).get("title") or spec_id,
            pattern_dir=pattern_dir,
            item_dir=item_dir,
            report=report,
            spec=spec,
            expect_guest=expect_guest,
        ))
    return items


def render_gallery(run_dir, entries, out_path):
    run_dir = Path(run_dir).resolve()
    total = len(entries)
    smoke_pass = sum(1 for e in entries if e["smoke"].get("passed"))
    judged = [e for e in entries if e.get("visual_judge") and not e["visual_judge"].get("infra")]
    judge_pass = sum(1 for e in judged if e["visual_judge"].get("passed"))

    cards = []
    for e in entries:
        smoke = e["smoke"]
        vj = e.get("visual_judge")
        report = e.get("report") or {}
        rel_dir = os.path.relpath(e["item_dir"], out_path.parent)
        desktop_src = f"{rel_dir}/desktop.png"
        mobile_src = f"{rel_dir}/mobile.png"

        badges = []
        if report:
            eval_ok = report.get("passed")
            cls = "ok" if eval_ok else "fail"
            fails = ", ".join(report.get("failures", [])) or "all gates + eval passed"
            badges.append(f'<span class="badge {cls}">Eval: {html.escape(fails)}</span>')
        s_ok = smoke.get("passed")
        s_cls = "ok" if s_ok else "fail"
        s_txt = "Smoke: PASS" if s_ok else "Smoke: " + ", ".join(smoke.get("errors", ["fail"]))
        badges.append(f'<span class="badge {s_cls}">{html.escape(s_txt)}</span>')
        for w in smoke.get("warnings", []):
            badges.append(f'<span class="badge warn">{html.escape(w)}</span>')
        if vj and not vj.get("infra"):
            sc = vj["scores"]
            v_cls = "ok" if vj.get("passed") else "warn"
            badges.append(
                f'<span class="badge {v_cls}">Visual: share={sc["shareability"]}/5 '
                f'craft={sc["visual_craft"]} fit={sc["layout_fit"]} spec={sc["spec_fidelity_ui"]}</span>'
            )

        desk = smoke.get("desktop") or {}
        mob = smoke.get("mobile") or {}
        guests = desk.get("guestFrames") or []
        rects = desk.get("cfIframeRects") or []
        meta_parts = []
        if desk.get("mainRect"):
            r = desk["mainRect"]
            meta_parts.append(f"desktop main {r['width']}×{r['height']}px")
        if rects:
            meta_parts.append("guest iframe " + ", ".join(f"{r['width']}×{r['height']}px" for r in rects))
        if guests:
            svgs = sum(g["svgs"] for g in guests)
            canv = sum(g["canvases"] for g in guests)
            btns = sum(g["buttons"] for g in guests)
            meta_parts.append(f"guest DOM: {svgs} SVGs, {canv} canvases, {btns} btns")
        if desk.get("horizontalOverflowPx") or mob.get("horizontalOverflowPx"):
            meta_parts.append(
                f"overflow: desk={desk.get('horizontalOverflowPx', 0)}px mob={mob.get('horizontalOverflowPx', 0)}px"
            )

        err_block = ""
        all_errs = list(smoke.get("pageErrors", [])) + list(smoke.get("consoleErrors", []))
        if smoke.get("exception"):
            all_errs.append(smoke["exception"])
        if smoke.get("deployError"):
            all_errs.append("Deploy error: " + smoke["deployError"])
        if all_errs:
            err_block = '<pre class="err">' + html.escape("\n".join(all_errs[:8])) + "</pre>"

        vj_block = ""
        if vj and not vj.get("infra"):
            strengths = "".join(f"<li>+ {html.escape(s)}</li>" for s in vj.get("strengths", []))
            defects = "".join(f"<li class='def'>- {html.escape(d)}</li>" for d in vj.get("defects", []))
            vj_block = (
                f'<div class="judge"><p><strong>Visual Judge:</strong> {html.escape(vj.get("summary", ""))}</p>'
                f'<ul>{strengths}{defects}</ul></div>'
            )

        imgs = ""
        if (Path(e["item_dir"]) / "desktop.png").is_file():
            imgs = (
                f'<div class="shots">'
                f'<figure class="desk"><img src="{html.escape(desktop_src)}" alt="Desktop 1280x840" loading="lazy"><figcaption>Desktop 1280×840</figcaption></figure>'
                f'<figure class="mob"><img src="{html.escape(mobile_src)}" alt="Mobile 390x844" loading="lazy"><figcaption>Mobile 390×844</figcaption></figure>'
                f'</div>'
            )

        cards.append(
            f'<article class="card">'
            f'<header><h2>{html.escape(e["title"])} <small>{html.escape(e["label"])}</small></h2>'
            f'<div class="badges">{"".join(badges)}</div>'
            f'<p class="meta">{html.escape(" · ".join(meta_parts))}</p></header>'
            f'{err_block}{imgs}{vj_block}</article>'
        )

    judge_line = f" · Visual judge pass: {judge_pass}/{len(judged)}" if judged else ""
    doc = f"""<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>CRR Visual Gallery · {html.escape(run_dir.name)}</title>
<style>
  :root {{ color-scheme: light dark; font-family: system-ui, -apple-system, sans-serif; }}
  body {{ margin: 0; padding: 24px; background: Canvas; color: CanvasText; max-width: 1440px; margin-inline: auto; }}
  h1 {{ margin: 0 0 6px; font-size: 1.5rem; }}
  .sub {{ opacity: 0.75; margin: 0 0 24px; }}
  .card {{ border: 1px solid color-mix(in srgb, CanvasText 15%, transparent); border-radius: 12px; padding: 18px; margin-bottom: 24px; background: color-mix(in srgb, CanvasText 2%, Canvas); }}
  .card header h2 {{ margin: 0 0 8px; font-size: 1.15rem; }}
  .card header small {{ font-weight: 400; opacity: 0.65; margin-left: 8px; font-size: 0.85rem; }}
  .badges {{ display: flex; flex-wrap: wrap; gap: 6px; margin-bottom: 8px; }}
  .badge {{ font-size: 0.78rem; padding: 3px 9px; border-radius: 999px; font-weight: 600; }}
  .badge.ok {{ background: #14532d22; color: #15803d; border: 1px solid #16a34a55; }}
  .badge.fail {{ background: #7f1d1d22; color: #dc2626; border: 1px solid #dc262655; }}
  .badge.warn {{ background: #78350f22; color: #b45309; border: 1px solid #d9770655; }}
  @media (prefers-color-scheme: dark) {{
    .badge.ok {{ color: #4ade80; }}
    .badge.fail {{ color: #f87171; }}
    .badge.warn {{ color: #fbbf24; }}
  }}
  .meta {{ margin: 0 0 12px; font-size: 0.84rem; opacity: 0.75; }}
  .shots {{ display: grid; grid-template-columns: minmax(0, 3.2fr) minmax(0, 1fr); gap: 16px; align-items: start; }}
  @media (max-width: 820px) {{ .shots {{ grid-template-columns: 1fr; }} }}
  figure {{ margin: 0; }}
  figure img {{ width: 100%; height: auto; border-radius: 8px; border: 1px solid color-mix(in srgb, CanvasText 15%, transparent); display: block; }}
  figcaption {{ font-size: 0.78rem; opacity: 0.65; margin-top: 4px; text-align: center; }}
  .err {{ background: #7f1d1d18; border: 1px solid #dc262655; padding: 10px; border-radius: 8px; overflow-x: auto; font-size: 0.8rem; }}
  .judge {{ margin-top: 12px; padding-top: 10px; border-top: 1px solid color-mix(in srgb, CanvasText 12%, transparent); font-size: 0.9rem; }}
  .judge p {{ margin: 0 0 6px; }}
  .judge ul {{ margin: 0; padding-left: 18px; }}
  .judge li.def {{ color: #b45309; }}
  @media (prefers-color-scheme: dark) {{ .judge li.def {{ color: #fbbf24; }} }}
</style>
</head>
<body>
  <h1>Compiled-Row Visual Gallery · {html.escape(run_dir.name)}</h1>
  <p class="sub">Browser smoke pass: {smoke_pass}/{total}{html.escape(judge_line)}</p>
  {"".join(cards)}
</body>
</html>
"""
    out_path.write_text(doc, encoding="utf-8")


def run_browser_smoke(
    run_dir,
    *,
    cf_bin=DEFAULT_CF,
    assets_dir=DEFAULT_ASSETS,
    labs_dir=DEFAULT_LABS,
    curriculum_dir=None,
    do_visual_judge=False,
    judge_model="gpt-6.3-astra",
    judge_reasoning="medium",
    judge_jobs=3,
):
    run_dir = Path(run_dir).resolve()
    cf_bin = Path(cf_bin).resolve()
    assets_dir = Path(assets_dir).resolve()
    labs_dir = Path(labs_dir).resolve()

    items = discover_items(run_dir, curriculum_dir)
    if not items:
        raise RuntimeError(f"No compiled patterns found under {run_dir}")

    port = free_port()
    origin = f"http://127.0.0.1:{port}"
    ws_origin = f"ws://127.0.0.1:{port}"

    with tempfile.TemporaryDirectory(prefix="crr-smoke-srv-") as tmp:
        tmp_path = Path(tmp).resolve()
        owner_key = tmp_path / "owner.key"
        deploy_dir = tmp_path / "deploy"
        journal_dir = tmp_path / "journal"
        journal_dir.mkdir()

        keygen = json.loads(run_cli([cf_bin, "keygen", owner_key]))
        owner_did = keygen["did"]
        run_cli([
            cf_bin, "init", deploy_dir,
            "--creator-key", owner_key,
            "--creator-limit", str(max(64, len(items) * 2)),
            "--listen", f"127.0.0.1:{port}",
        ])

        srv_log = open(tmp_path / "cf-serve.log", "w", encoding="utf-8")
        server = subprocess.Popen(
            [
                str(cf_bin), "serve", str(deploy_dir),
                "--assets", str(assets_dir),
                "--compile-mode", "in-process",
            ],
            stdout=srv_log,
            stderr=subprocess.STDOUT,
        )
        try:
            wait_for_server(origin)
            manifest_items = []
            deploy_failures = {}

            for item in items:
                try:
                    space = json.loads(run_cli([
                        cf_bin, "create",
                        "--server", ws_origin,
                        "--key", owner_key,
                        "--journal-dir", journal_dir,
                    ]))
                    space_addr = space["address"]
                    saved = json.loads(run_cli([
                        cf_bin, "save",
                        "--server", ws_origin,
                        "--key", owner_key,
                        "--journal-dir", journal_dir,
                        "--first",
                        space_addr,
                        item["pattern_dir"] / "main.tsx",
                    ]))
                    lineage = saved["lineage"]
                    bindings = infer_input_bindings(item["pattern_dir"], owner_did, item["title"])
                    try:
                        inst = json.loads(run_cli([
                            cf_bin, "instantiate",
                            "--server", ws_origin,
                            "--key", owner_key,
                            "--journal-dir", journal_dir,
                            "--bindings", json.dumps(bindings),
                            space_addr,
                            lineage,
                        ]))
                    except RuntimeError:
                        # Fallback to empty bindings if inferred bindings had an extra key.
                        inst = json.loads(run_cli([
                            cf_bin, "instantiate",
                            "--server", ws_origin,
                            "--key", owner_key,
                            "--journal-dir", journal_dir,
                            "--bindings", "{}",
                            space_addr,
                            lineage,
                        ]))
                    inst_addr = inst["instance"]
                    url = f"{origin}/{urllib.parse.quote(inst_addr, safe='')}"
                    manifest_items.append(dict(
                        id=f"{item['id']}::{item['repeat']}",
                        label=item["label"],
                        url=url,
                        outDir=str(item["item_dir"]),
                        expectGuest=item["expect_guest"],
                    ))
                except Exception as exc:
                    deploy_failures[f"{item['id']}::{item['repeat']}"] = str(exc)

            smoke_by_key = {}
            if manifest_items:
                manifest_path = tmp_path / "manifest.json"
                output_path = tmp_path / "smoke_out.json"
                manifest_path.write_text(json.dumps({
                    "serverOrigin": origin,
                    "ownerKeyPath": str(owner_key),
                    "items": manifest_items,
                }, indent=2), encoding="utf-8")

                deno_cmd = [
                    "deno", "run",
                    "--allow-net=127.0.0.1",
                    "--allow-read",
                    "--allow-write",
                    "--allow-run",
                    "--allow-env",
                    "--allow-ffi",
                    "--allow-sys",
                    "--config", str(DEFAULT_LABS / "deno.jsonc"),
                    "--cached-only",
                    "--node-modules-dir=none",
                    "--frozen=true",
                    str(HERE / "browser_smoke.ts"),
                    str(manifest_path),
                    str(output_path),
                ]
                proc = subprocess.run(deno_cmd, cwd=labs_dir, text=True,
                                      errors="replace", capture_output=True, timeout=300)
                if proc.returncode != 0:
                    raise RuntimeError(
                        f"browser_smoke.ts failed ({proc.returncode}):\n{proc.stderr[-2000:]}\n{proc.stdout[-500:]}"
                    )
                for row in json.loads(output_path.read_text("utf-8")):
                    smoke_by_key[row["id"]] = row
        finally:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()
            srv_log.close()

    entries = []
    for item in items:
        key = f"{item['id']}::{item['repeat']}"
        if key in smoke_by_key:
            smoke = smoke_by_key[key]
        else:
            smoke = dict(
                id=key,
                label=item["label"],
                passed=False,
                errors=["deploy_failed"],
                warnings=[],
                consoleErrors=[],
                pageErrors=[],
                deployError=deploy_failures.get(key, "Unknown deploy failure"),
            )
            (item["item_dir"] / "browser_smoke.json").write_text(
                json.dumps(smoke, indent=2) + "\n", encoding="utf-8"
            )
        entries.append(dict(
            id=item["id"],
            repeat=item["repeat"],
            label=item["label"],
            title=item["title"],
            item_dir=item["item_dir"],
            report=item["report"],
            spec=item["spec"],
            smoke=smoke,
            visual_judge=None,
        ))

    if do_visual_judge:
        def _judge(entry):
            if (entry["item_dir"] / "desktop.png").is_file():
                entry["visual_judge"] = visual_judge.judge_item(
                    entry["item_dir"],
                    spec=entry["spec"],
                    smoke=entry["smoke"],
                    model=judge_model,
                    reasoning=judge_reasoning,
                )
        with ThreadPoolExecutor(max_workers=judge_jobs) as pool:
            list(pool.map(_judge, entries))

    summary = dict(
        run_dir=str(run_dir),
        total=len(entries),
        smoke_passed=sum(1 for e in entries if e["smoke"].get("passed")),
        visual_judged=sum(1 for e in entries if e["visual_judge"] and not e["visual_judge"].get("infra")),
        visual_passed=sum(1 for e in entries if e["visual_judge"] and e["visual_judge"].get("passed")),
        items=[
            dict(
                id=e["id"],
                repeat=e["repeat"],
                smoke_passed=e["smoke"].get("passed", False),
                smoke_errors=e["smoke"].get("errors", []),
                smoke_warnings=e["smoke"].get("warnings", []),
                visual_judge=(
                    dict(passed=e["visual_judge"].get("passed"),
                         scores=e["visual_judge"].get("scores"),
                         summary=e["visual_judge"].get("summary"))
                    if e["visual_judge"] and not e["visual_judge"].get("infra") else None
                ),
            )
            for e in entries
        ],
    )
    (run_dir / "browser_smoke_summary.json").write_text(
        json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    gallery_path = run_dir / "gallery.html"
    render_gallery(run_dir, entries, gallery_path)
    return summary, gallery_path


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("run_dir", type=Path, help="CRR results directory containing <id>/<repeat>/pattern")
    p.add_argument("--cf-bin", type=Path, default=DEFAULT_CF)
    p.add_argument("--assets", type=Path, default=DEFAULT_ASSETS)
    p.add_argument("--labs", type=Path, default=DEFAULT_LABS)
    p.add_argument("--curriculum", type=Path, help="Optional curriculum dir for specs when work/ was cleaned")
    p.add_argument("--visual-judge", action="store_true", help="Run multimodal visual judge on screenshots")
    p.add_argument("--judge-model", default="gpt-6.3-astra")
    p.add_argument("--judge-reasoning", default="medium")
    p.add_argument("--judge-jobs", type=int, default=3)
    args = p.parse_args(argv)

    summary, gallery = run_browser_smoke(
        args.run_dir,
        cf_bin=args.cf_bin,
        assets_dir=args.assets,
        labs_dir=args.labs,
        curriculum_dir=args.curriculum,
        do_visual_judge=args.visual_judge,
        judge_model=args.judge_model,
        judge_reasoning=args.judge_reasoning,
        judge_jobs=args.judge_jobs,
    )
    print(json.dumps(summary, indent=2, ensure_ascii=False))
    print(f"Gallery: {gallery}")
    return 0 if summary["smoke_passed"] == summary["total"] else 1


if __name__ == "__main__":
    sys.exit(main())
