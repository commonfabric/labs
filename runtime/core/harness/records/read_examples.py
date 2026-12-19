#!/usr/bin/env python3
"""Decodes every committed example with decoders built from the committed schemas.

The decoders come from `schemas/harness-records.schema.json` and
`schemas/index.json` alone, and from no Rust source, so a pass shows that a
reader in another language can read the records from the schemas (RUN-17,
T-RUN-8). The script uses only the standard library.

Run it from any directory:

    python3 -B harness/records/read_examples.py

It exits with 0 when every example decodes, and with 1 after printing each
mismatch with its file, its place in the document, and the schema position
that refused it.
"""

import json
import pathlib
import re
import sys

HERE = pathlib.Path(__file__).resolve().parent
SCHEMAS = HERE / "schemas"
EXAMPLES = HERE / "examples"

# Keywords that say nothing about whether a document decodes.
ANNOTATIONS = {"$schema", "$defs", "title", "description", "default"}

# The largest value of each integer format the schemas state.
INTEGER_FORMATS = {"uint32": 2**32 - 1, "uint64": 2**64 - 1}
NUMBER_FORMATS = {"double"}


class Mismatch(Exception):
    """A document that a schema refuses."""


class Named:
    """A decoded value of a named schema."""

    def __init__(self, schema, value):
        self.schema = schema
        self.value = value


def encode(decoded):
    """Returns the JSON document a decoded value came from."""
    if isinstance(decoded, Named):
        return encode(decoded.value)
    if isinstance(decoded, dict):
        return {name: encode(member) for name, member in decoded.items()}
    if isinstance(decoded, list):
        return [encode(item) for item in decoded]
    return decoded


def is_integer(value):
    return isinstance(value, int) and not isinstance(value, bool)


def is_number(value):
    return isinstance(value, (int, float)) and not isinstance(value, bool)


TYPES = {
    "null": lambda value: value is None,
    "boolean": lambda value: isinstance(value, bool),
    "string": lambda value: isinstance(value, str),
    "array": lambda value: isinstance(value, list),
    "object": lambda value: isinstance(value, dict),
    "integer": is_integer,
    "number": is_number,
}


def same(left, right):
    """Whether two JSON values are equal. `1` and `true` are not."""
    if isinstance(left, bool) or isinstance(right, bool):
        return left is right
    if isinstance(left, dict) and isinstance(right, dict):
        return left.keys() == right.keys() and all(same(left[k], right[k]) for k in left)
    if isinstance(left, list) and isinstance(right, list):
        return len(left) == len(right) and all(map(same, left, right))
    if isinstance(left, (dict, list)) or isinstance(right, (dict, list)):
        return False
    return left == right


class Decoders:
    """The decoders of one bundle of schemas, one for each definition."""

    def __init__(self, bundle):
        self.definitions = bundle["$defs"]
        for name, schema in self.definitions.items():
            self.check_schema(schema, f"#/$defs/{name}")

    def check_schema(self, schema, path):
        """Refuses a schema that uses a keyword this reader does not read."""
        if isinstance(schema, bool):
            return
        if not isinstance(schema, dict):
            raise SystemExit(f"{path} is not a schema")
        for keyword, rule in schema.items():
            if keyword in ANNOTATIONS or keyword in SIMPLE:
                continue
            if keyword == "$ref":
                self.definition(rule, path)
            elif keyword == "format":
                if rule not in INTEGER_FORMATS and rule not in NUMBER_FORMATS:
                    raise SystemExit(f"{path}: this reader does not read the format {rule!r}")
            elif keyword == "properties":
                for name, member in rule.items():
                    self.check_schema(member, f"{path}/properties/{name}")
            elif keyword in ("items", "additionalProperties", "not"):
                self.check_schema(rule, f"{path}/{keyword}")
            elif keyword in ("oneOf", "anyOf", "allOf"):
                for index, part in enumerate(rule):
                    self.check_schema(part, f"{path}/{keyword}/{index}")
            else:
                raise SystemExit(f"{path}: this reader does not read the keyword {keyword!r}")

    def definition(self, reference, path):
        prefix = "#/$defs/"
        name = reference[len(prefix):]
        if not reference.startswith(prefix) or name not in self.definitions:
            raise SystemExit(f"{path}: {reference} is not a definition of the bundle")
        return name

    def decode(self, name, value, at=""):
        """Decodes a document as the definition `name`."""
        path = f"#/$defs/{name}"
        return Named(name, self.read(self.definitions[name], path, value, at))

    def read(self, schema, path, value, at):
        if schema is True:
            return value
        if schema is False:
            raise Mismatch(f"{at or '/'}: {path} admits nothing")
        for keyword, rule in schema.items():
            check = SIMPLE.get(keyword)
            if check is not None:
                reason = check(rule, value)
                if reason:
                    raise Mismatch(f"{at or '/'}: {reason} ({path}/{keyword})")
        if "format" in schema and is_integer(value):
            largest = INTEGER_FORMATS.get(schema["format"])
            if largest is not None and not 0 <= value <= largest:
                raise Mismatch(f"{at or '/'}: {value} is no {schema['format']} ({path}/format)")

        if "not" in schema:
            try:
                self.read(schema["not"], f"{path}/not", value, at)
            except Mismatch:
                pass
            else:
                raise Mismatch(f"{at or '/'}: the value is what the schema excludes ({path}/not)")

        decoded = value
        if "$ref" in schema:
            decoded = self.decode(self.definition(schema["$ref"], path), value, at)
        for index, part in enumerate(schema.get("allOf", ())):
            decoded = self.merge(decoded, self.read(part, f"{path}/allOf/{index}", value, at))
        for keyword in ("oneOf", "anyOf"):
            if keyword in schema:
                taken = self.alternative(schema[keyword], f"{path}/{keyword}", value, at, keyword)
                decoded = self.merge(decoded, taken)

        if isinstance(value, dict):
            members = {}
            properties = schema.get("properties", {})
            for name, member in properties.items():
                if name in value:
                    members[name] = self.read(
                        member, f"{path}/properties/{name}", value[name], f"{at}/{name}"
                    )
            if "additionalProperties" in schema:
                rest = schema["additionalProperties"]
                for name in value:
                    if name in properties:
                        continue
                    if rest is False:
                        raise Mismatch(
                            f"{at or '/'}: the member {name!r} is not one the schema states "
                            f"({path}/additionalProperties)"
                        )
                    members[name] = self.read(
                        rest, f"{path}/additionalProperties", value[name], f"{at}/{name}"
                    )
            decoded = self.merge(decoded, members)
        elif isinstance(value, list) and "items" in schema:
            decoded = [
                self.read(schema["items"], f"{path}/items", item, f"{at}/{index}")
                for index, item in enumerate(value)
            ]
        return decoded

    def alternative(self, alternatives, path, value, at, keyword):
        taken, refusals = [], []
        for index, alternative in enumerate(alternatives):
            try:
                taken.append(self.read(alternative, f"{path}/{index}", value, at))
            except Mismatch as refusal:
                refusals.append(str(refusal))
        if not taken:
            reasons = "".join(f"\n      {reason}" for reason in refusals)
            raise Mismatch(f"{at or '/'}: no alternative of {path} admits the value:{reasons}")
        if keyword == "oneOf" and len(taken) > 1:
            raise Mismatch(f"{at or '/'}: {len(taken)} alternatives of {path} admit the value")
        return taken[0]

    @staticmethod
    def merge(decoded, more):
        """Joins what two keywords decoded of one object."""
        if isinstance(decoded, dict) and isinstance(more, dict):
            return {**decoded, **more}
        return decoded if isinstance(decoded, Named) else more


def check_type(rule, value):
    names = rule if isinstance(rule, list) else [rule]
    if not any(TYPES[name](value) for name in names):
        return f"{json.dumps(value)[:80]} is not of the type {' or '.join(names)}"
    return None


def check_const(rule, value):
    return None if same(rule, value) else f"{json.dumps(value)[:80]} is not {json.dumps(rule)}"


def check_enum(rule, value):
    if any(same(allowed, value) for allowed in rule):
        return None
    return f"{json.dumps(value)[:80]} is not one of {json.dumps(rule)}"


def check_required(rule, value):
    if isinstance(value, dict):
        absent = [name for name in rule if name not in value]
        if absent:
            return f"the required member {absent[0]!r} is absent"
    return None


def check_pattern(rule, value):
    if not isinstance(value, str):
        return None
    # In Python a final `$` also matches before a line break that ends the
    # text, which the `$` of a schema's pattern does not.
    if re.search(rule, value) is None or (rule.endswith("$") and value.endswith("\n")):
        return f"{value!r} does not match {rule}"
    return None


def bound(applies, within, what):
    def check(rule, value):
        if applies(value) and not within(value, rule):
            return f"{json.dumps(value)[:80]} breaks the {what} {rule}"
        return None

    return check


def is_list(value):
    return isinstance(value, list)


def is_text(value):
    return isinstance(value, str)


# The keywords that are checked against a value without reading into it.
SIMPLE = {
    "type": check_type,
    "const": check_const,
    "enum": check_enum,
    "required": check_required,
    "pattern": check_pattern,
    "minimum": bound(is_number, lambda value, rule: value >= rule, "minimum"),
    "exclusiveMinimum": bound(is_number, lambda value, rule: value > rule, "exclusive minimum"),
    "maximum": bound(is_number, lambda value, rule: value <= rule, "maximum"),
    "minItems": bound(is_list, lambda value, rule: len(value) >= rule, "least count"),
    "maxItems": bound(is_list, lambda value, rule: len(value) <= rule, "greatest count"),
    "maxLength": bound(is_text, lambda value, rule: len(value) <= rule, "greatest length"),
}


def documents(path):
    """Yields each document of an example file with the place it came from."""
    text = path.read_text(encoding="utf-8")
    if path.suffix == ".jsonl":
        for number, line in enumerate(text.splitlines(), start=1):
            yield f"{path.name}:{number}", line
    elif path.suffix == ".json":
        yield path.name, text
    else:
        raise SystemExit(f"examples/{path.name} is neither a `.json` nor a `.jsonl` file")


def read_result(decoders, results, methods, message):
    """Decodes a response's result as the result of its request's method.

    `methods` holds the method of each request read so far, by the request's
    identifier. A member named `result` is an unknown member, which is
    skipped, in a request and in a message sent for a follow, and a response
    that holds `error` has no result to decode.
    """
    if "method" in message:
        methods[message["id"]] = message["method"]
        return
    if "follow" in message and ("event" in message or "notice" in message):
        return
    if "result" not in message or "error" in message:
        return
    method = methods.get(message.get("id"))
    if method is None:
        raise Mismatch(f"no request of the file has the identifier {message.get('id')!r}")
    if method not in results:
        raise Mismatch(
            f"the response is to a request of {method!r}, which index.json does not list, "
            "so its result has no schema"
        )
    decoders.decode(results[method], message["result"], "/result")


def read_examples(decoders, index):
    """Decodes every example. Returns the mismatches and the schemas read."""
    results = {method["name"]: method["result"] for method in index["methods"]}
    mismatches, counts = [], {}
    for path in sorted(EXAMPLES.iterdir()):
        schema = path.name.split(".")[0]
        if schema not in decoders.definitions:
            mismatches.append(f"{path.name}: the bundle has no schema named {schema!r}")
            continue
        # The method of each request of a file of messages, by the request's
        # identifier, so that a result is decoded as its method's result.
        methods = {}
        for place, text in documents(path):
            try:
                document = json.loads(text)
                decoded = decoders.decode(schema, document)
                if not same(encode(decoded), document):
                    raise Mismatch("the decoded document does not encode back to itself")
                if schema == "Message":
                    read_result(decoders, results, methods, document)
            except (Mismatch, json.JSONDecodeError) as refusal:
                mismatches.append(f"{place} is not a {schema}:\n    {refusal}")
            counts[schema] = counts.get(schema, 0) + 1
    return mismatches, counts


def check_index(decoders, index, counts):
    """Checks that the index names schemas of the bundle, each with an example."""
    problems = []
    named = [record["name"] for record in index["records"]]
    for method in index["methods"]:
        named += [method["params"], method["result"]]
    for request in index["endpoint_requests"]:
        named += [request[key] for key in ("body", "returns") if request[key]]
    named += [file["schema"] for file in index["export_files"] if file["schema"]]
    for name in dict.fromkeys(named):
        if name not in decoders.definitions:
            problems.append(f"index.json names {name!r}, which the bundle does not define")
        elif name not in counts:
            problems.append(f"`examples/` has no example of {name!r}")
    for record in index["records"]:
        if not is_integer(record["revision"]) or record["revision"] < 1:
            problems.append(f"index.json gives {record['name']!r} no revision")
    return problems


def check_refusals(decoders):
    """Checks that the decoders refuse documents the schemas do not admit.

    Decoders that admitted every document would decode every example, so this
    changes examples into documents that must not decode.
    """

    def example(name):
        return json.loads((EXAMPLES / name).read_text(encoding="utf-8"))

    profile = example("Profile.assistant.json")
    profile["model"]["temperature"] = 1
    stamped = example("Snapshot.session.json")
    stamped["schema"]["name"] = "TerminalReport"
    event = example("Event.turn-started.json")
    event["kind"] = "turn-paused"
    secret = example("Snapshot.session.json")
    endpoints = [
        entry["source"]["tool_endpoint"]
        for entry in secret["profile"]["providers"]
        if "tool_endpoint" in entry["source"]
    ]
    endpoints[0]["secret"] = {"value": "example-secret"}
    share = example("Profile.assistant.json")
    share["context_replacement"] = {"when": "at-share", "share": 0}
    cases = [
        ("Profile", profile, "a profile with a field outside its schema (T-RUN-14)"),
        ("Profile", share, "a profile that replaces the context at a share of 0"),
        ("Snapshot", stamped, "a snapshot that names another schema"),
        ("Snapshot", secret, "a snapshot that holds a secret and not its digest"),
        ("Event", event, "an event of a kind the schema does not state"),
    ]
    problems = []
    for schema, document, what in cases:
        try:
            decoders.decode(schema, document)
        except Mismatch:
            continue
        problems.append(f"the decoder of {schema} admits {what}")
    return problems


def main():
    index = json.loads((SCHEMAS / "index.json").read_text(encoding="utf-8"))
    bundle = json.loads((SCHEMAS / index["bundle"]).read_text(encoding="utf-8"))
    decoders = Decoders(bundle)
    problems, counts = read_examples(decoders, index)
    problems += check_index(decoders, index, counts)
    problems += check_refusals(decoders)
    if problems:
        for problem in problems:
            print(problem, file=sys.stderr)
        print(f"\n{len(problems)} mismatches between the schemas and the examples", file=sys.stderr)
        return 1
    print(
        f"decoded {sum(counts.values())} example documents of {len(counts)} schemas "
        f"with decoders built from {len(decoders.definitions)} definitions"
    )
    return 0


if __name__ == "__main__":
    sys.exit(main())
