"""Assign disposable principals to a complete group of curriculum inputs."""

import json


def validate(config):
    """Each slot names a distinct actor. Only the owner opens the browser."""
    if not isinstance(config, dict) or not config:
        raise ValueError("Expected a nonempty object for principalInputs")
    actors = set()
    for name, value in config.items():
        slots = value if isinstance(value, list) else [value]
        if not name.isidentifier() or not slots:
            raise ValueError("Expected a named principal input and at least one actor")
        for slot in slots:
            if not isinstance(slot, str) or not slot or slot != slot.strip() or slot in actors:
                raise ValueError("Expected distinct actor names in principalInputs")
            actors.add(slot)
    if "owner" not in actors:
        raise ValueError("Expected one owner in principalInputs")
    return config


def resolve(config, saved, shapes, owner, fresh):
    """Match the installed entry before generating any actors or changing bindings."""
    exports = json.loads(saved["lock"])["exports"]["active"]
    matches = {}
    for key in exports:
        entry, _, name = key.rpartition(".")
        if entry.startswith("input:entry#") and name in config:
            if name in matches:
                raise ValueError(f"Ambiguous principal input {name}")
            matches[name] = entry
    if not matches and shapes.keys().isdisjoint(config):
        return {}
    if matches.keys() != config.keys() or len(set(matches.values())) != 1:
        raise ValueError("Expected all configured principal inputs on one entry")
    # An unconfigured scalar could inherit the owner's identity solely from
    # its declaration order. A roster could independently grant the same role.
    if extras := shapes.keys() - config.keys():
        raise ValueError(f"Unassigned principal inputs: {', '.join(sorted(extras))}")
    for name, slots in config.items():
        expected = "Principal[]" if isinstance(slots, list) else "Principal"
        if shapes.get(name) != expected:
            raise ValueError(f"Expected a required {expected} input for {name}")

    used = {owner}

    def actor(slot):
        if slot == "owner":
            return owner
        did = fresh()
        if did in used:
            raise RuntimeError("Repeated identity for distinct principal inputs")
        used.add(did)
        return did

    return {name: [actor(slot) for slot in slots] if isinstance(slots, list) else actor(slots)
            for name, slots in sorted(config.items())}


def recorded(item):
    """A missing setup result cannot establish that an entry needs no fixture."""
    config = item.get("principal_inputs")
    outcome = item.get("principal_inputs_status")
    if config is None and outcome is None:
        return None
    if config and outcome in ("applied", "not_applicable"):
        validate(config)
        return outcome
    return "infra"
