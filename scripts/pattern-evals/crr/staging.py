"""Public inputs, curated references and the boundary between agent workspaces."""
import json
import re
import shutil
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "judge"))
from common import load, private_output, read, write
from spec_check import check, strings
sys.path.pop(0)

DEFAULT_LABS = HERE.parents[2]
CURRICULUM = Path("docs/plans/pattern-creation-eval/curriculum")
CURRICULUM_ONLY = {"evaluation", "mustNotSee", "succeedsWhen", "liveUpgrade",
                   "inspectModelRequests", "recipeRequests", "mapInventoryVerbs"}
PRIVATE = CURRICULUM_ONLY | {"changes", "primitives", "goals", "expect", "keeps", "notes",
                             "tries", "what", "surface"}


def key_pattern(keys):
    return re.compile(r"""(?<!\w)["']?(""" + "|".join(sorted(keys)) + r""")["']?\s*:""")


KEY = key_pattern(PRIVATE)
TS_KEY = key_pattern(CURRICULUM_ONLY)
# Diagnostics in feedback.md may quote ordinary TypeScript state fields.
TS_FIELD = re.compile(
    r"""\b(?:notes|changes)\s*:\s*(?=[A-Z]\w*<)"""
    r"""|(?<=[{,])\s*notes\s*:\s*(?=\w+\s*[.,}]|\[\s*["'])""")
GUIDES = {
    "compiled.md": "docs/common/patterns/compiled.md",
    "pattern-language.md": "base/pattern-language/README.md",
    "pattern-tests.md": "docs/development/pattern-tests.md",
}
EXAMPLES = {
    "examples/counter": ("main.tsx", "counter.test.tsx"),
    "examples/llm": ("main.tsx", "llm.test.tsx"),
    "examples/cfc-staged-publish": ("main.tsx", "main.test.tsx"),
    "examples/presence-status": ("main.tsx", "main.test.tsx"),
    "examples/guest-counter": ("main.tsx", "contract.ts", "index.html", "guest.ts", "main.test.tsx"),
    "examples/guest-list": ("main.tsx", "contract.ts", "index.html", "guest.ts", "main.test.tsx"),
    "apps/budget-tracker": ("confidential.tsx", "forms.ts", "confidential.test.tsx"),
}
EXAMPLE_SETS = {
    "full": tuple(EXAMPLES.keys()),
    "minimal": ("examples/counter", "examples/guest-counter"),
    "none": (),
}


def matches_task(item, name):
    """Compare the selected task with the requirements this runner can observe."""
    if item["id"] != name:
        return False
    # An alternate curriculum can reuse a task ID. Its own file cannot
    # independently establish which goals the observer implements.
    reference = load(DEFAULT_LABS / CURRICULUM / "tier2" / (name + ".json"))
    keys = ("goals", "changes", "liveUpgrade", "firstOpen", "inspectModelRequests")
    return all(item["evaluation"].get(key) == reference["evaluation"].get(key)
               for key in keys)


def load_curriculum(path, tier=None, item_id=None, skip_spec_check=False, *, paths=None):
    path = Path(path)
    files = [path] if path.is_file() else sorted(
        p for p in path.rglob("*.json") if p.parent.name in ("tier1", "tier2", "tier3"))
    items = {}
    for file in files:
        item = load(file)
        name = item["id"]
        level = int(item.get("tier") or item.get("evaluation", {}).get("tier")
                    or file.parent.name.removeprefix("tier"))
        if (tier and tier != level) or (item_id and item_id != name):
            continue
        if not re.fullmatch(r"[\w-]+", name) or name in items or level not in (1, 2, 3):
            raise ValueError(f"Invalid or duplicate curriculum ID/tier in {file}")
        item["tier"] = level
        ev = item["evaluation"]
        for key in ("goals", "changes", "mustNotSee"):
            ev[key] = ev.get(key) or []
            if not isinstance(ev[key], list):
                raise ValueError(f"{file}: expected array for {key}")
        if not isinstance(item["spec"], dict):
            raise ValueError(f"{file}: expected a spec object")
        for change in ev["changes"]:
            if (not isinstance(change, dict) or change.get("expect") not in ("state", "nothing", "source")
                    or not all(isinstance(change.get(k), str) for k in ("from", "text"))):
                raise ValueError(f"{file}: invalid change")
        if not isinstance(ev.get("inspectModelRequests", False), bool):
            raise ValueError(f"{file}: inspectModelRequests must be a boolean")
        if "liveUpgrade" in ev and (not isinstance(ev["liveUpgrade"], str)
                                    or not ev["liveUpgrade"].strip()
                                    or not any(c["expect"] == "source" for c in ev["changes"])):
            raise ValueError(f"{file}: liveUpgrade needs a description and a source change")
        if not skip_spec_check:
            spec = item["spec"].copy()
            idea = spec.get("idea")
            if isinstance(idea, dict):
                spec["idea"] = {k: v for k, v in idea.items()
                                if k not in ("look", "agent") or v}
            # Tier 3 describes a possible use for an agent, not a requirement.
            if issues := check(spec, item, require_evaluation_agent=level != 3):
                raise ValueError(f"{file}: {issues}")
        items[name] = item
        if paths is not None:
            paths[name] = file.resolve()
    if not items:
        raise ValueError(f"No matching tier 1, 2, or 3 curriculum items in {path}")
    return [items[k] for k in sorted(items)]


def public_spec(item):
    spec = item["spec"]
    idea = spec.get("idea", {})
    return dict(id=item["id"], title=item["title"],
                idea={key: idea[key] for key in ("name", "does", "people", "why", "scenario", "look", "agent")
                      if key in idea},
                **{key: spec[key] for key in ("verbs", "sections", "visibility") if key in spec})


def files(root, *, pattern=False):
    for path in sorted(root.iterdir()):
        if pattern and (path.name in {"docs", "node_modules", ".git", ".codex", "feedback.md"} or
                        path.name.startswith(".check.")):
            continue
        if path.is_symlink() or not (path.is_dir() or path.is_file()):
            raise ValueError(f"Unsafe workspace entry {path}")
        if path.is_file():
            yield Path(path.name)
        else:
            for child in files(path, pattern=pattern):
                yield Path(path.name) / child


def assert_no_evaluation_leak(workspace_dir, curriculum_item):
    root = Path(workspace_dir)
    spec = load(root / "spec.json")
    if spec != public_spec(curriculum_item):
        raise AssertionError("Unexpected public spec contents")

    def inspect(value, location):
        if isinstance(value, dict):
            if PRIVATE.intersection(value) or ("agent" in value and location != ("spec.json", "idea")):
                raise AssertionError("Held-out field in workspace")
            for key, child in value.items():
                inspect(child, (*location, key))
        elif isinstance(value, list):
            for child in value:
                inspect(child, (*location, "[]"))

    # Roles, names and primitives like UI are shared vocabulary. Check the
    # actual private instructions, including prose embedded in a comment.
    # Tier 3 must repeat public data names verbatim in visibility. A change
    # can name the very same data to retain (e.g. "receipts"). Do not let
    # arbitrary candidate prose exempt itself from the leak check.
    ev = curriculum_item["evaluation"]
    names = set()
    if curriculum_item.get("tier") == 3 and ev.get("publicDataNames"):
        names = set(ev["publicDataNames"]).intersection(
            rule["data"] for rule in spec.get("visibility", [])
            if isinstance(rule, dict) and isinstance(rule.get("data"), str))
    private = [s.strip() for k, s in strings(ev)
               if s.strip() and s not in names
               and re.search(r"(?:^|\.)(tries|succeedsWhen|text|keeps|notes|liveUpgrade|what|agent|surface)(?:$|\[)", k)]
    for rel in files(root):
        if rel.parts and rel.parts[0].startswith(".check."):
            continue
        try:
            text = read(root / rel)
        except UnicodeDecodeError:
            # Binary guest files may contain embedded text.
            text = (root / rel).read_bytes().decode("utf-8", errors="replace")
        if rel.suffix == ".json":
            inspect(json.loads(text), (str(rel),))
        key = TS_KEY if rel.suffix in (".ts", ".tsx", ".js", ".mjs") else KEY
        fields = TS_FIELD.sub("", text) if rel == Path("feedback.md") else text
        if key.search(fields) or rel.stem in PRIVATE:
            raise AssertionError(f"Held-out key in {rel}")
        folded = text.casefold()
        if any((s.casefold() in folded if len(s) > 12 else s in text and
                (s.isupper() or "_" in s or json.dumps(s) in text or s == text.strip()))
               for s in private):
            raise AssertionError(f"Held-out content in {rel}")


def stage_workspace(root, item, labs=DEFAULT_LABS, *, examples="full"):
    selected = EXAMPLE_SETS[examples]
    root = Path(root)
    root.mkdir(parents=True)
    write(root / "spec.json", public_spec(item), mode=0o444)
    sources = dict(GUIDES)
    for directory in selected:
        # Preserve the original examples' flat paths for baseline prompts.
        target = Path(directory).name
        if directory in ("examples/presence-status", "examples/guest-counter", "examples/guest-list"):
            # Older baseline checkouts predate these optional examples.
            if examples == "full" and not (Path(labs) / "patterns" / directory).exists():
                continue
            target = directory
        for name in EXAMPLES[directory]:
            sources[f"examples/{target}/{name}"] = f"patterns/{directory}/{name}"
    for target, source in sources.items():
        dest = root / "docs" / target
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(Path(labs) / source, dest)
        dest.chmod(0o444)
    guest_mod = Path(labs).resolve() / "base/pattern-language/guest/mod.ts"
    deep_equal = Path(labs).resolve() / "base/js-values/src/deep-equal.ts"
    if guest_mod.is_file() and deep_equal.is_file():
        write(root / "deno.json", {
            "imports": {
                "@commonfabric/pattern-language/guest": str(guest_mod),
                "@commonfabric/js-values/deep-equal": str(deep_equal),
            }
        }, mode=0o444)
    assert_no_evaluation_leak(root, item)


def copy_pattern(source, dest, *, tests=True):
    """Allow only pattern files, never previous locks, reports or agent inputs."""
    # guest_media_type falls back to application/octet-stream. A closed
    # extension list loses valid assets. Exclude runner inputs and tool configs.
    reserved = {"spec.json", "evaluation.json", "change.json", "change_action.json", "root.lock",
                "eval.test.tsx", "eval.test.ts", "eval_notes.json", "report.json", "summary.json",
                "summary.md", "deno.json", "deno.jsonc", "deno.lock", "package.json", ".npmrc",
                "AGENTS.md", "AGENTS.override.md"}
    for rel in files(source, pattern=True):
        if rel.parts[0].startswith("."):
            continue
        if rel.name in reserved or re.fullmatch(r"step[0-9]+_eval\.test\.tsx?", rel.name):
            continue
        if not tests and rel.name.endswith((".test.ts", ".test.tsx")):
            continue
        (dest / rel).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / rel, dest / rel)
