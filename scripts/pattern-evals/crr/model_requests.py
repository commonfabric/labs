"""Check the requests that reached the offline model connector in goal tests."""

from contextlib import closing
from hashlib import sha256
import json
from pathlib import Path
import re
import sqlite3
import time


# The `model` sink ID observed in a native test store. The integration
# test checks this against `content_hash` in the Rust test connector.
# Python reads the stored ID without implementing the connector's naming.
MODEL_SINK = bytes.fromhex(
    "9372c470eeadd5ecd9c3c74c2b3cb633f8e2f2fad799250a0f70d652b6b825e4"
)

# Each goal starts with a fresh space. The retry goal replays both cooks.
FOCUSES = (
    (),
    ("vegan lunch",),
    ("vegan lunch", "vegetarian lunch", "vegetarian lunch for two",
     "vegetarian lunch for three"),
)


def _requests(path):
    """Read the same bytes as the connector, in batch order.

    In `workloads/src/pattern_test/effects.rs`, a refusal can settle a
    request without an exchange. Only an exchange records an egress.
    """
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        # A custom sink can also handle model requests. Without a contract
        # for its payload we cannot certify the entire sequence.
        other = db.execute("SELECT 1 FROM outbox WHERE sink_id != ?",
                           (MODEL_SINK,))
        if other.fetchone():
            return None
        return db.execute("""
            SELECT o.batch, o.payload_bytes, o.digest, e.outcome IS NOT NULL
            FROM outbox o LEFT JOIN outbox_egress e
              ON e.request_id = o.request_id AND e.attempt = o.attempt
            ORDER BY o.batch
        """).fetchall()


def _mismatch(payload, expected):
    """Require the updated stock and the prescribed focus in the user input."""
    try:
        request = json.loads(payload.decode("utf-8"))
    except (ValueError, RecursionError):
        return "invalid_model_payload"
    if not (isinstance(request, dict)
            and isinstance(request.get("prompt"), str)):
        return "missing_prompt"
    prompt = request["prompt"].casefold()
    system = request.get("system", "")
    if not isinstance(system, str):
        return "invalid_model_payload"
    words = set(re.findall(r"\w+", prompt))
    if not {"chickpeas", "tomatoes", "lemon"} <= words:
        return "missing_ingredient"
    words.update(re.findall(r"\w+", system.casefold()))
    if "rice" in words:
        return "removed_ingredient"
    other = "vegetarian" if expected == "vegan lunch" else "vegan"
    if other in words:
        return "other_focus"
    # Keep the serving size attached. A partial match of "lunch" alone
    # must not conceal an invalid suffix on "lunch for two".
    pattern = (r"(?<![\w-])(?:vegan|vegetarian) lunch(?:\s+for\s+\w+)?"
               r"(?![\w-]|['’]\w|\s+for\b)")
    if re.findall(pattern, prompt) != [expected]:
        return "wrong_focus"
    return None


def check(item, stores, result):
    """Inspect native goal stores without logging prompt contents."""
    start = time.monotonic()
    counts = []

    def verdict(status, reason, **details):
        return dict(status=status, reason=reason, passed=status == "verified",
                    infra=status == "infra", counts=counts, **details,
                    seconds=round(time.monotonic() - start, 4))

    if item["id"] != "t2-recipe-assistant":
        return verdict("unverified", "unsupported_model_task")
    if result.get("infra"):
        return verdict("infra", "native_test_infra")
    seen = set()
    goals = []
    try:
        root = Path(stores).resolve(strict=True)
        if not root.is_dir():
            return verdict("infra", "invalid_store_directory")
        for index in range(len(FOCUSES)):
            tests = [t for t in result.get("tests", [])
                     if t["name"].startswith(f"goal_{index}_")]
            if len(tests) != 1 or not tests[0]["passed"]:
                return verdict("unverified", "incomplete_goal", goal=index)
            store = tests[0].get("store")
            if not isinstance(store, str) or not Path(store).is_absolute():
                return verdict("infra", "missing_goal_store", goal=index)
            path = Path(store).resolve(strict=True)
            if (not path.is_relative_to(root) or not path.is_file()
                    or path in seen):
                return verdict("infra", "invalid_goal_store", goal=index)
            seen.add(path)
            rows = _requests(path)
            if rows is None:
                return verdict("unverified", "unknown_sink", goal=index)
            goals.append(rows)
            counts.append(sum(sent for _, _, _, sent in rows))
    except (KeyError, OSError, sqlite3.Error, TypeError, ValueError):
        return verdict("infra", "unreadable_goal_store")

    if not any(counts):
        return verdict("unverified", "no_native_model_dispatch")
    for index, (rows, focuses) in enumerate(zip(goals, FOCUSES)):
        if len(rows) != len(focuses):
            return verdict("failed", "request_count", goal=index)
        if len({row[0] for row in rows}) != len(rows):
            return verdict("unverified", "ambiguous_batch_order", goal=index)
        for position, (_, payload, digest, sent) in enumerate(rows):
            if not sent:
                return verdict("failed", "missing_egress",
                               goal=index, request=position)
            if (not isinstance(payload, bytes)
                    or sha256(payload).digest() != digest):
                return verdict("infra", "invalid_payload_digest",
                               goal=index, request=position)
            reason = _mismatch(payload, focuses[position])
            if reason:
                return verdict("failed", reason, goal=index, request=position)
    return verdict("verified", "model_inputs_match")
