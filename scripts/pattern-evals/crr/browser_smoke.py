"""Headless-Chrome browser smoke, screenshot capture, gallery, and visual judge for the pattern builder."""
import argparse
from concurrent.futures import ThreadPoolExecutor
import html
import json
import os
from pathlib import Path
import re
import socket
import sys
import tempfile
import urllib.parse

import first_open
import principal_inputs
import runner_process
import visual_judge
from staging import DEFAULT_LABS, public_spec

HERE = Path(__file__).resolve().parent
# The local server admits 30 compilations per minute per principal. Each
# pattern needs a save. Start the next batch on its own temporary server.
BATCH_SIZE = 30
DEFAULT_CF = DEFAULT_LABS / "runtime/core/target/debug/cf"


def free_port():
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
        s.bind(("127.0.0.1", 0))
        return s.getsockname()[1]


def run_cli(argv, *, cwd=None):
    proc = runner_process.run(list(map(str, argv)), cwd=cwd)
    if proc.returncode != 0:
        raise RuntimeError(f"Command failed ({proc.returncode}): {' '.join(map(str, argv))}\n{proc.stderr[-1500:]}\n{proc.stdout[-500:]}")
    return proc.stdout.strip()


def fresh_principal(cf_bin):
    """Only the returned identifier survives. No membership is granted."""
    with tempfile.TemporaryDirectory(prefix="crr-role-") as tmp:
        return json.loads(run_cli([cf_bin, "keygen", Path(tmp) / "role.key"]))["did"]


def state_fields(source, start):
    """Read top-level properties after the opening brace of a state type."""
    token = re.compile(
        r"""(?P<quoted>"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`)"""
        r"""|(?P<comment>//[^\n]*|/\*.*?\*/)"""
        r"""|[{};]|,(?=\s*\w+\??\s*:)""",
        re.S,
    )
    fields = []
    depth = 0
    for match in token.finditer(source, start):
        if depth == 0:
            fields.append(source[start:match.start()])
        start = match.end()
        if match[0] == "{":
            # Nested records can contain fields that look like required
            # principals. Only the surrounding state supplies bindings.
            if depth == 0:
                fields.append("{}")
            depth += 1
        elif match[0] == "}":
            if depth == 0:
                return "".join(fields)
            depth -= 1
        elif depth == 0:
            fields.append(match["quoted"] or (" " if match["comment"] else "\n"))
    return ""


def infer_input_bindings(pattern_dir, owner_did, title, *, cf_bin=DEFAULT_CF, principal_shapes=None):
    """Inspect pattern state/input interface across pattern sources to supply defaults for required inputs."""
    main_tsx = pattern_dir / "main.tsx"
    if not main_tsx.is_file():
        return {}
    main_text = main_tsx.read_text("utf-8", errors="replace")
    type_name = None
    for pat in (
        # A file may define a helper pattern before the entry point.
        r"\bexport\s+default\s+pattern\s*\(\s*\(\s*\w+\s*:\s*PatternState\s*<\s*(\w+)",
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
            rf"type\s+{re.escape(name)}\s*=\s*(?:(\w+)\s*&\s*)?\{{)",
            flags=re.S,
        )
        for src in all_ts:
            m = pat.search(src)
            if m:
                bases = [b.strip() for b in (m.group(1) or m.group(2) or "").split(",") if b.strip()]
                inherited = "\n".join(find_body(b) for b in bases)
                return inherited + "\n" + state_fields(src, m.end())
        return ""

    body = find_body(type_name) if type_name else ""
    if not body.strip():
        m = re.search(
            r"(?:interface\s+\w*(?:Input|State)\w*\s*\{|type\s+\w*(?:Input|State)\w*\s*=\s*\{|pattern\s*<\s*\{)",
            main_text, flags=re.S,
        )
        if m:
            body = state_fields(main_text, m.end())
    if not body:
        return {}
    # An empty roster cannot satisfy a UserRole clause. Supply the owner
    # only for those rosters, leaving unrelated empty defaults untouched.
    role_inputs = {
        match[1] for src in all_ts
        for match in re.finditer(r"""//[^\n]*|/\*.*?\*/|\bUserRole\s*<\s*["'](\w+)["']\s*>""", src, re.S)
        if match[1]
    }
    bindings = {}
    principals = set()
    for line in body.splitlines():
        line = line.strip().rstrip(";,")
        if not line:
            continue
        m = re.match(r"^(\w+)(\??)\s*:\s*(.+)$", line)
        if not m:
            continue
        field, opt, typ = m.groups()
        if not opt and field in role_inputs and re.sub(r"\s+", "", typ) in (
                "Default<Principal[],[]>", "Default<Array<Principal>,[]>"):
            if principal_shapes is not None:
                principal_shapes[field] = "default roster"
            bindings[field] = [owner_did]
            continue
        if opt == "?" or "Default<" in typ or "PerSession<" in typ or "PerUser<" in typ or "Presence<" in typ or "| undefined" in typ:
            continue
        t = typ.strip()
        inner = re.match(r"^(?:Confidential|Private|Secret|WriteOnly)<\s*([^,>]+)", t)
        if inner:
            t = inner.group(1).strip()
        if t in ("Principal[]", "Array<Principal>"):
            if principal_shapes is not None:
                principal_shapes[field] = "Principal[]"
            bindings[field] = [owner_did]
        elif t.endswith("[]") or t.startswith("Array<"):
            bindings[field] = []
        elif t == "Principal":
            if principal_shapes is not None:
                principal_shapes[field] = "Principal"
            if field in bindings:
                continue
            did = owner_did
            if principals:
                # Keep the roles distinct. Only the owner joins the space.
                did = fresh_principal(cf_bin)
                if did in principals:
                    raise RuntimeError("Repeated identity for distinct principal inputs")
            principals.add(did)
            bindings[field] = did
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


def validated_probe(report):
    phase = report.get("phases", {}).get("eval_test", {})
    notes = phase.get("notes")
    if not isinstance(notes, dict) or "browserProbe" not in notes:
        return {"probeError": "missing_probe"}
    probe = notes["browserProbe"]

    def label(value):
        return isinstance(value, str) and bool(value.strip()) and len(value) <= 256

    def fields(value, keys):
        return (isinstance(value, dict) and set(value) - {"guest"} == keys
                and isinstance(value.get("guest", False), bool))

    malformed = {"probeError": "invalid_probe"}
    if not isinstance(probe, dict) or set(probe) - {"guestAfterClick"} != {"goal", "steps", "expect"}:
        return malformed
    steps = probe["steps"]
    expect = probe["expect"]
    if not label(probe["goal"]) or not isinstance(steps, list) or not 1 <= len(steps) <= 6:
        return malformed
    for step in steps:
        if not isinstance(step, dict) or not label(step.get("name")):
            return malformed
        if step.get("action") == "click":
            if not fields(step, {"action", "name"}):
                return malformed
        elif step.get("action") in ("fill", "select"):
            if not fields(step, {"action", "name", "value"}) or not label(step["value"]):
                return malformed
        else:
            return malformed
    if not any(fields(expect, {key}) and label(expect[key]) for key in ("button", "text")):
        return malformed
    if "guestAfterClick" in probe:
        mode = probe["guestAfterClick"]
        if (mode not in ("visible", "transient") or steps[-1]["action"] != "click"
                or any(step.get("guest") for step in steps)
                or bool(expect.get("guest")) != (mode == "visible")):
            return malformed
    return {"probe": probe}


def discover_items(run_dir, curriculum_dir=None):
    """Include runs without usable builds, and omit private staging directories."""
    run_dir = Path(run_dir).resolve()
    specs_by_id = {}
    openings = {}
    actors = {}
    if curriculum_dir:
        path = Path(curriculum_dir)
        for p in sorted(path.rglob("*.json")) if path.is_dir() else [path]:
            data = json.loads(p.read_text("utf-8"))
            if isinstance(data, dict) and "id" in data and "spec" in data:
                specs_by_id[data["id"]] = public_spec(data)
                if "principalInputs" in data.get("evaluation", {}):
                    actors[data["id"]] = principal_inputs.validate(data["evaluation"]["principalInputs"])
                if "firstOpen" in data.get("evaluation", {}):
                    openings[data["id"]] = first_open.validate(data["evaluation"]["firstOpen"])

    dirs = {p.parent for p in run_dir.glob("*/*/report.json")}
    dirs.update(p.parent for p in run_dir.glob("*/report.json"))
    for pattern in ("*/*/pattern/main.tsx", "*/pattern/main.tsx"):
        dirs.update(p.parent.parent for p in run_dir.glob(pattern))
    items = []
    for item_dir in sorted(dirs):
        parts = item_dir.relative_to(run_dir).parts
        if len(parts) == 2 and not parts[1].isdigit():
            continue
        spec_id, repeat = parts if len(parts) == 2 else (parts[0], "1")
        label = f"{spec_id} (run {repeat})"
        pattern_dir = item_dir / "pattern"
        if item_dir.resolve() != item_dir or pattern_dir.is_symlink():
            raise ValueError(f"Unexpected symlink at {item_dir}")
        report_path = item_dir / "report.json"
        report = json.loads(report_path.read_text("utf-8")) if report_path.is_file() else {}
        spec = specs_by_id.get(spec_id)
        for candidate in (item_dir / "work/builder/spec.json", item_dir / "spec.json"):
            if spec is None and candidate.is_file() and not candidate.is_symlink():
                data = json.loads(candidate.read_text("utf-8"))
                spec = public_spec(dict(id=spec_id, title=data.get("title", spec_id), spec=data))
        expect_guest = False
        guests = report.get("guests") or []
        if guests:
            # The browser opens pattern/, even after source changes in evolved/.
            initial = next((g for g in guests if g.get("phase") == "compiler"), guests[0])
            expect_guest = initial.get("actual") == "native-with-guest"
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
            opening=openings.get(spec_id),
            principal_inputs=actors.get(spec_id),
            expect_guest=expect_guest,
        ))
    return items


def render_gallery(run_dir, entries, out_path):
    run_dir = Path(run_dir).resolve()
    total = len(entries)
    smoke_pass = sum(1 for e in entries if e["smoke"].get("passed"))
    interactions = sum(e["smoke"].get("interaction", {}).get("status") == "verified" for e in entries)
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
            fails = ", ".join(report.get("failures", [])) or ("Passed" if eval_ok else "Unavailable")
            badges.append(f'<span class="badge {cls}">Eval: {html.escape(fails)}</span>')
        s_ok = smoke.get("passed")
        s_cls = "ok" if s_ok else "fail"
        s_txt = "Smoke: PASS" if s_ok else "Smoke: " + ", ".join(smoke.get("errors", ["fail"]))
        badges.append(f'<span class="badge {s_cls}">{html.escape(s_txt)}</span>')
        if opening := smoke.get("first_open_status"):
            cls = {"verified": "ok", "failed": "fail"}.get(opening, "warn")
            badges.append(f'<span class="badge {cls}">First open {html.escape(opening)}</span>')
        interaction = smoke.get("interaction")
        if interaction:
            state = interaction["status"]
            goal = interaction.get("probe", {}).get("goal", "")
            reason = interaction["reason"]
            cls = {"verified": "ok", "failed": "fail"}.get(state, "warn")
            text = html.escape(f"Interaction {state} · {goal} · {reason}")
            badges.append(f'<span class="badge {cls}">{text}</span>')
        if e.get("visual_status"):
            state = e["visual_status"]
            cls = {"verified": "ok", "failed": "fail"}.get(state, "warn")
            badges.append(f'<span class="badge {cls}">Visual {html.escape(state)}</span>')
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
        if all((Path(e["item_dir"]) / name).is_file() for name in ("desktop.png", "mobile.png")):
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
  <p class="sub">Render pass: {smoke_pass}/{total} · Interaction verified: {interactions}/{total}{html.escape(judge_line)}</p>
  {"".join(cards)}
</body>
</html>
"""
    out_path.write_text(doc, encoding="utf-8")


def deploy(cf_bin, ws_origin, owner_key, journal_dir, owner_did, item):
    def cli(action, *args):
        return json.loads(run_cli([cf_bin, action, "--server", ws_origin, "--key", owner_key,
                                   "--journal-dir", journal_dir, *args]))

    space = cli("create")["address"]
    saved = cli("save", "--first", space, item["pattern_dir"] / "main.tsx")
    shapes = {}
    bindings = infer_input_bindings(item["pattern_dir"], owner_did, item["title"], cf_bin=cf_bin,
                                    principal_shapes=shapes)
    config = item.get("principal_inputs")
    if config:
        roles = principal_inputs.resolve(config, saved, shapes, owner_did, lambda: fresh_principal(cf_bin))
        bindings.update(roles)
    if item.get("opening"):
        first_open.supply(item["opening"], bindings, saved)
    inst = cli("instantiate", "--bindings", json.dumps(bindings), space, saved["lineage"])
    if config:
        item["principal_inputs_status"] = "applied" if roles else "not_applicable"
    item["bindings"] = bindings
    return urllib.parse.quote(inst["instance"], safe="")


def run_chrome(tmp_path, origin, owner_key, manifest_items, results):
    manifest = tmp_path / "manifest.json"
    output = tmp_path / "smoke_out.json"
    manifest.write_text(json.dumps(dict(serverOrigin=origin, ownerKeyPath=str(owner_key),
                                        items=manifest_items)), encoding="utf-8")
    # Playwright is scoped to the driver's scripts workspace. A different
    # checkout under test cannot resolve imports for this copy of the driver.
    run_cli([
        "deno", "run", "--allow-net=127.0.0.1", "--allow-read", "--allow-write",
        "--allow-run", "--allow-env", "--allow-ffi", "--allow-sys",
        "--config", DEFAULT_LABS / "deno.jsonc", "--cached-only", "--node-modules-dir=none",
        "--frozen=true", HERE / "browser_smoke.ts", manifest, output,
    ], cwd=DEFAULT_LABS)
    for row in json.loads(output.read_text("utf-8")):
        results[row["id"]] = row


def browser_batch(items, cf_bin, assets_dir, results):
    port = free_port()
    origin = f"http://127.0.0.1:{port}"
    ws_origin = f"ws://127.0.0.1:{port}"
    with tempfile.TemporaryDirectory(prefix="crr-smoke-srv-") as tmp:
        tmp_path = Path(tmp).resolve()
        owner_key = tmp_path / "owner.key"
        deploy_dir = tmp_path / "deploy"
        journal_dir = tmp_path / "journal"
        journal_dir.mkdir()
        owner_did = json.loads(run_cli([cf_bin, "keygen", owner_key]))["did"]
        run_cli([
            cf_bin, "init", deploy_dir, "--creator-key", owner_key,
            "--creator-limit", str(max(64, len(items) * 2)), "--listen", f"127.0.0.1:{port}",
        ])
        serve = [str(cf_bin), "serve", str(deploy_dir), "--assets", str(assets_dir),
                 "--compile-mode", "in-process"]
        listening = f"Compiled-row server listening on 127.0.0.1:{port}"
        with runner_process.service(serve, listening):
            manifest_items = []
            for item in items:
                key = item["key"]
                try:
                    address = deploy(cf_bin, ws_origin, owner_key, journal_dir, owner_did, item)
                except TimeoutError:
                    # A stalled CLI or server affects the whole deployment.
                    raise
                except (OSError, RuntimeError, ValueError, KeyError) as exc:
                    # Failed binding inference cannot establish a pattern defect.
                    results[key] = dict(status="infra", errors=["deploy_failed"], deployError=str(exc))
                    continue
                manifest_items.append(dict(
                    id=key, label=item["label"], url=f"{origin}/{address}",
                    outDir=str(item["item_dir"]), expectGuest=item["expect_guest"],
                    visible=(item.get("opening") or {}).get("visible"),
                    **validated_probe(item["report"]),
                ))

            if manifest_items:
                run_chrome(tmp_path, origin, owner_key, manifest_items, results)


def summarize_item(entry, do_visual_judge):
    smoke = entry["smoke"]
    interaction = smoke["interaction"]
    judge = entry["visual_judge"]
    visual = None
    if do_visual_judge:
        if judge is None:
            visual = "unverified"
        elif judge["infra"]:
            visual = "infra"
        else:
            visual = "verified" if judge["passed"] else "failed"
    opening = smoke.get("first_open_status")
    roles = smoke.get("principal_inputs_status")
    states = (smoke["status"], opening, interaction["status"], visual, roles)
    status = next(s for s in ("failed", "infra", "unverified", "verified") if s in states)
    return dict(id=entry["id"], repeat=entry["repeat"], status=status,
                smoke_passed=smoke["passed"], smoke_errors=smoke.get("errors", []),
                smoke_warnings=smoke.get("warnings", []), render_status=smoke["status"],
                first_open_status=opening, first_open_config=entry.get("opening"),
                principal_inputs=entry.get("principal_inputs"),
                principal_inputs_status=roles,
                interaction=interaction, interaction_status=interaction["status"],
                visual_status=visual, visual_judge=judge)


def run_browser_smoke(
    run_dir,
    *,
    cf_bin=None,
    assets_dir=None,
    labs_dir=DEFAULT_LABS,
    curriculum_dir=None,
    do_visual_judge=False,
    judge_model="gpt-6.3-astra",
    judge_reasoning="medium",
    judge_jobs=3,
):
    run_dir = Path(run_dir).resolve()
    target = Path(labs_dir).resolve() / "runtime/core/target"
    cf_bin = Path(cf_bin).resolve() if cf_bin else target / "debug/cf"
    assets_dir = Path(assets_dir).resolve() if assets_dir else target / "row-assets"

    items = discover_items(run_dir, curriculum_dir)
    if not items:
        raise RuntimeError(f"No compiled patterns found under {run_dir}")

    ready = []
    results = {}
    for item in items:
        item["key"] = key = f"{item['id']}::{item['repeat']}"
        for name in ("desktop.png", "mobile.png", "browser_smoke.json", "visual_judge.json"):
            (item["item_dir"] / name).unlink(missing_ok=True)
        compiler = item["report"].get("phases", {}).get("compiler")
        if compiler is not None and not compiler.get("passed"):
            results[key] = dict(status="unverified", errors=["build_not_compiled"])
        elif not (item["pattern_dir"] / "main.tsx").is_file():
            results[key] = dict(status="infra", errors=["missing_pattern"])
        else:
            ready.append(item)

    failures = {}
    for start in range(0, len(ready), BATCH_SIZE):
        batch = ready[start:start + BATCH_SIZE]
        try:
            browser_batch(batch, cf_bin, assets_dir, results)
        except (RuntimeError, OSError, KeyError, ValueError) as exc:
            failures.update({item["key"]: str(exc) for item in batch})

    for item in items:
        path = item["item_dir"] / "browser_smoke.json"
        smoke = results.get(item["key"])
        # A batch interruption must preserve the completed runs.
        if smoke is None and path.is_file():
            try:
                smoke = json.loads(path.read_text("utf-8"))
            except ValueError:
                pass
        if smoke is None:
            failure = failures.get(item["key"], "No result from browser runner")
            smoke = dict(status="infra", errors=["browser_runner_failed"], exception=failure)
        smoke.update(id=item["key"], label=item["label"], passed=smoke["status"] == "verified",
                     bindings=item.get("bindings"))
        if item.get("principal_inputs"):
            smoke["principal_inputs"] = item["principal_inputs"]
            if "build_not_compiled" not in smoke.get("errors", []):
                smoke["principal_inputs_status"] = principal_inputs.recorded(item)
        if item.get("opening"):
            smoke["first_open_status"] = first_open.verdict(smoke)
        smoke.setdefault("interaction", dict(status="unverified", completed=0, reason="render_unavailable"))
        path.write_text(json.dumps(smoke, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
        item.update(smoke=smoke, visual_judge=None)

    if do_visual_judge:
        def judge(entry):
            smoke = entry["smoke"]
            if entry["spec"] and smoke.get("desktopPng") and smoke.get("mobilePng"):
                entry["visual_judge"] = visual_judge.judge_item(
                    entry["item_dir"], spec=entry["spec"], smoke=smoke,
                    model=judge_model, reasoning=judge_reasoning,
                )
        with ThreadPoolExecutor(max_workers=judge_jobs) as pool:
            list(pool.map(judge, items))

    rows = [summarize_item(entry, do_visual_judge) for entry in items]
    for item, row in zip(items, rows):
        item["visual_status"] = row["visual_status"]
    summary = dict(
        run_dir=str(run_dir), total=len(rows), items=rows,
        smoke_passed=sum(row["smoke_passed"] for row in rows),
        visual_judged=sum(row["visual_status"] in ("verified", "failed") for row in rows),
        visual_passed=sum(row["visual_status"] == "verified" for row in rows),
        **{state: sum(row["status"] == state for row in rows)
           for state in ("verified", "failed", "unverified", "infra")},
    )
    (run_dir / "browser_smoke_summary.json").write_text(
        json.dumps(summary, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    gallery_path = run_dir / "gallery.html"
    render_gallery(run_dir, items, gallery_path)
    return summary, gallery_path


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("run_dir", type=Path, help="CRR results directory containing <id>/<repeat>/pattern")
    p.add_argument("--cf-bin", type=Path)
    p.add_argument("--assets", type=Path)
    p.add_argument("--labs", type=Path, default=DEFAULT_LABS)
    p.add_argument("--curriculum", type=Path, help="Optional curriculum file or directory for specs when work/ was cleaned")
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
    return 0 if summary["verified"] == summary["total"] else 1


if __name__ == "__main__":
    sys.exit(main())
