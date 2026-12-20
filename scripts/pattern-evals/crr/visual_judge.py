"""Multimodal visual/UX judge for compiled-row desktop + mobile screenshots."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import time

HERE = Path(__file__).resolve().parent

PROMPT = """You are a strict, honest visual and UX design judge for Common Fabric compiled-row patterns.

You are given:
1. Two screenshots of the live rendered pattern in Chrome:
   - Image 1: Desktop viewport (1280x840)
   - Image 2: Mobile viewport (390x844)
2. The public pattern spec (`spec.json`) describing what people should see and do.
3. Measured DOM & iframe layout metrics (`browser_smoke.json`).

Grade ONLY what is actually visible in the screenshots and measured in the DOM metrics.
Do NOT reward intent from the spec if it is missing, broken, blank, cramped, or ugly on screen.
Do NOT penalize an empty initial state if the spec expects people to add items first — evaluate whether the empty state is welcoming, clear, legible, and ready to use.

Score each axis on an integer 1-5 scale:
- visual_craft (1-5): visual hierarchy, typography, spacing, contrast, theme coherence, custom visuals/illustration quality when requested by the spec.
- layout_fit (1-5): clean viewport fit on BOTH desktop and mobile, no awkward boxed scroll containers or tiny letterboxed iframes, no clipped controls or horizontal overflow, good use of space.
- spec_fidelity_ui (1-5): does the rendered surface clearly present the sections, controls, and domain feel the spec asked for?
- shareability (1-5): fixed bar — 1 = broken/blank/unusable, 2 = works but noticeably rough or cramped, 3 = clean enough you would share it, 4 = genuinely good and people would talk about it, 5 = standout craft.

Return ONLY valid JSON (no markdown fences, no commentary) with this exact schema:
{
  "scores": {
    "visual_craft": 1,
    "layout_fit": 1,
    "spec_fidelity_ui": 1,
    "shareability": 1
  },
  "pass": false,
  "summary": "One concise sentence summarizing the visual impression.",
  "strengths": ["Concrete strength 1", "Concrete strength 2"],
  "defects": ["Concrete visual/layout defect 1 (or empty array if none)"]
}
Set "pass": true ONLY when shareability >= 3 and layout_fit >= 3 and visual_craft >= 3 and there are no severe broken/blank/clipped rendering defects.
"""


def extract_json(text):
    text = text.strip()
    if text.startswith("```"):
        text = re.sub(r"^```(?:json)?\s*|\s*```$", "", text, flags=re.S).strip()
    try:
        return json.loads(text)
    except json.JSONDecodeError:
        match = re.search(r"\{.*\}", text, flags=re.S)
        if not match:
            raise
        return json.loads(match.group(0))


def judge_item(item_dir, *, spec=None, smoke=None, model="gpt-6.3-astra", reasoning="medium"):
    item_dir = Path(item_dir)
    desktop = item_dir / "desktop.png"
    mobile = item_dir / "mobile.png"
    if not desktop.is_file() or not mobile.is_file():
        return dict(passed=False, infra=True, error="Missing desktop.png or mobile.png")

    if smoke is None and (item_dir / "browser_smoke.json").is_file():
        smoke = json.loads((item_dir / "browser_smoke.json").read_text("utf-8"))

    # Keep prompt payload focused: spec + key viewport metrics without raw paths.
    smoke_view = {}
    if isinstance(smoke, dict):
        smoke_view = {
            k: smoke.get(k)
            for k in ("passed", "errors", "warnings", "consoleErrors", "pageErrors", "desktop", "mobile")
            if k in smoke
        }

    payload = (
        PROMPT
        + "\n\n## Public Spec\n"
        + json.dumps(spec or {}, indent=2, ensure_ascii=False)
        + "\n\n## Measured Browser Smoke Metrics\n"
        + json.dumps(smoke_view, indent=2, ensure_ascii=False)
        + "\n"
    )

    cmd = [
        "codex", "exec", "--ephemeral", "--skip-git-repo-check",
        "--sandbox", "read-only",
        "--model", model,
        "-c", f"model_reasoning_effort={json.dumps(reasoning)}",
        "-i", str(desktop),
        "-i", str(mobile),
        "-",
    ]
    start = time.monotonic()
    last_err = None
    for attempt in range(2):
        if attempt:
            time.sleep(2.0)
        proc = subprocess.run(cmd, cwd=item_dir, input=payload, text=True,
                              errors="replace", capture_output=True, timeout=300)
        if proc.returncode == 0 and proc.stdout.strip():
            try:
                parsed = extract_json(proc.stdout)
                scores = parsed["scores"]
                for axis in ("visual_craft", "layout_fit", "spec_fidelity_ui", "shareability"):
                    val = int(scores[axis])
                    if not 1 <= val <= 5:
                        raise ValueError(f"{axis} out of range: {val}")
                    scores[axis] = val
                result = dict(
                    model=model,
                    reasoning=reasoning,
                    seconds=round(time.monotonic() - start, 3),
                    passed=bool(parsed.get("pass")),
                    scores=scores,
                    summary=str(parsed.get("summary", "")).strip(),
                    strengths=[str(s) for s in parsed.get("strengths", [])],
                    defects=[str(s) for s in parsed.get("defects", [])],
                    infra=False,
                )
                (item_dir / "visual_judge.json").write_text(
                    json.dumps(result, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
                )
                return result
            except (ValueError, KeyError, TypeError, json.JSONDecodeError) as exc:
                last_err = f"Invalid judge JSON: {exc}; stdout={proc.stdout[-400:]}"
        else:
            last_err = f"rc={proc.returncode} stderr={proc.stderr[-400:]}"
    result = dict(passed=False, infra=True, error=last_err,
                  seconds=round(time.monotonic() - start, 3))
    (item_dir / "visual_judge.json").write_text(
        json.dumps(result, indent=2, ensure_ascii=False) + "\n", encoding="utf-8"
    )
    return result


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("item_dir", type=Path)
    p.add_argument("--spec", type=Path)
    p.add_argument("--model", default="gpt-6.3-astra")
    p.add_argument("--reasoning", default="medium")
    args = p.parse_args(argv)
    spec = json.loads(args.spec.read_text("utf-8")) if args.spec and args.spec.is_file() else None
    result = judge_item(args.item_dir, spec=spec, model=args.model, reasoning=args.reasoning)
    print(json.dumps(result, indent=2, ensure_ascii=False))
    return 0 if result.get("passed") else 1


if __name__ == "__main__":
    sys.exit(main())
