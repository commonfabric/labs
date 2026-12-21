"""Supply curriculum records at creation and check initial content before an interaction."""

import json
import math


def validate(config):
    """Only the selected curriculum can supply the expected text and fixture records."""
    if not isinstance(config, dict) or config.keys() - {"visible", "collections"}:
        raise ValueError("Expected firstOpen.visible and optional firstOpen.collections")
    visible = config.get("visible")
    if (not isinstance(visible, list) or not visible or
            not all(isinstance(v, str) and any(c.isalnum() for c in v) for v in visible)):
        raise ValueError("Expected nonempty text in firstOpen.visible")
    collections = config.get("collections", {})
    if not isinstance(collections, dict):
        raise ValueError("Expected an object for firstOpen.collections")
    for name, rows in collections.items():
        if not name or not isinstance(rows, list) or not rows:
            raise ValueError(f"Expected first-open records for {name}")
        for row in rows:
            if (not isinstance(row, dict) or not row or row.keys() != rows[0].keys()
                    or not all(isinstance(v, (str, bool, int)) or
                               isinstance(v, float) and math.isfinite(v) for v in row.values())):
                raise ValueError(f"Expected matching scalar fields for {name}")
    return config


def supply(config, bindings, saved):
    """Resolve fields in the saved entry relation, never in a builder-provided lock."""
    collections = config.get("collections", {})
    if not collections or any(bindings.get(name) != [] for name in collections):
        return
    lock = json.loads(saved["lock"])
    records = {}
    for name, rows in collections.items():
        paths = [key.removeprefix("input:") for key in lock["exports"]["active"]
                 if key.startswith("input:entry#") and key.endswith("." + name)]
        if len(paths) != 1:
            raise ValueError(f"Cannot identify the entry input for {name}")
        relation = lock["relations"]["active"].get(paths[0])
        if relation is None:
            raise ValueError(f"Expected a stored collection for {name}")
        fields = lock["fields"][str(relation)]["active"]
        if fields.keys() != rows[0].keys():
            raise ValueError(f"First-open fixture does not match the installed fields of {name}")
        records[name] = [{str(fields[k]): v for k, v in row.items()} for row in rows]
    bindings.update(records)


def recorded(item):
    """Missing evidence for a requested check cannot pass a saved comparison."""
    status = item.get("first_open_status")
    if status is None and item.get("first_open_config") is None:
        return None
    return status if status in ("verified", "failed", "unverified") else "infra"


def verdict(smoke):
    """A render error or missing viewport cannot prove that starting values are absent."""
    if smoke["status"] != "verified":
        return "unverified"
    missing = [(smoke.get(view) or {}).get("missingText") for view in ("desktop", "mobile")]
    if not all(isinstance(items, list) for items in missing):
        return "infra"
    return "failed" if any(missing) else "verified"
