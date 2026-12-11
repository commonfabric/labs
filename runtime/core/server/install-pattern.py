"""Compile a TypeScript pattern and install it in a running local row server."""
import argparse
from contextlib import closing
import hashlib
import http.client
import json
from pathlib import Path
import re
import socket
import subprocess


ROOT = Path(__file__).resolve().parents[3]


class OperatorConnection(http.client.HTTPConnection):
    def __init__(self, directory):
        super().__init__("localhost", timeout=30)
        self.socket_path = str(directory / "install.sock")

    def connect(self):
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self.socket_path)


def compile_source(source, lock, title, *, view_inputs=False, debug=False):
    if view_inputs and debug:
        raise ValueError("Choose either a view-input artifact or a debug artifact")
    mode = "--debug-artifact" if debug else "--artifact-view-inputs" if view_inputs else "--artifact"
    result = subprocess.run([
        "deno", "run", "--frozen", "--no-prompt", "--allow-read", "--allow-env",
        "base/pattern-compiler/src/cli.ts",
        mode, str(source.resolve()),
        str(lock.resolve()), title,
    ], cwd=ROOT, check=True, stdout=subprocess.PIPE)
    return result.stdout


def child_node(template, site):
    def visit(node):
        if isinstance(node, list):
            for item in node:
                yield from visit(item)
        elif isinstance(node, dict):
            if node.get("child", {}).get("site") == site:
                yield node
            for key in ("children", "item", "yes", "no"):
                yield from visit(node.get(key))

    matches = list(visit(template))
    if len(matches) != 1:
        raise ValueError("Choose one declared child site")
    return matches[0]


def digest(value):
    encoded = json.dumps(value, sort_keys=True, ensure_ascii=False, separators=(",", ":"))
    return hashlib.sha256(encoded.encode()).hexdigest()


def link_child(consumer, provider, provider_name, site):
    """Make the operator resolve the child fragment against an installed artifact."""
    consumer, provider = json.loads(consumer), json.loads(provider)
    target = child_node(consumer["display"]["template"], site)
    origin = child_node(provider["display"]["template"], site)
    verbs = [origin["child"]["verb"], *origin["child"].get("additionalVerbs", [])]
    if not 1 <= len(verbs) <= 8 or len(verbs) != len(set(verbs)):
        raise ValueError("Choose one to eight distinct child verbs")
    mutations = {}
    for verb in verbs:
        body = consumer["plan"]["events"].get(verb)
        if body is None or body != provider["plan"]["events"].get(verb):
            raise ValueError("The standalone child does not match the compiled binding")
        mutations[verb] = body

    def code(node):
        compatible = {key: value for key, value in node.items() if key != "inputs"}
        compatible["child"] = {key: value for key, value in node["child"].items()
                               if key not in ("siteId", "path")}
        return compatible

    if code(target) != code(origin):
        raise ValueError("The standalone child does not match the compiled binding")
    consumer["display"]["childImport"] = {
        "provider": provider_name, "planDigest": digest(provider["plan"]),
        "componentDigest": digest([origin, mutations[verbs[0]] if len(verbs) == 1 else mutations]),
        "site": site,
    }
    target["item"] = None
    for verb in verbs:
        del consumer["plan"]["events"][verb]
    return json.dumps(consumer).encode()



def install(operator_dir, space, name, artifact):
    return submit(operator_dir, space, name, "install", artifact)


def upgrade(operator_dir, space, name, artifact, expected_digest, expected_lock_revision, defaults=None):
    request = {
        "expectedDigest": expected_digest, "expectedLockRevision": expected_lock_revision,
        "artifact": json.loads(artifact), "defaults": {} if defaults is None else defaults,
    }
    return submit(operator_dir, space, name, "upgrade", json.dumps(request))


def submit(operator_dir, space, name, operation, payload):
    if not all(re.fullmatch("[a-z0-9-]{1,64}", slug) for slug in (name, space)):
        raise ValueError("Use a lowercase space and pattern ID")
    with closing(OperatorConnection(operator_dir)) as connection:
        connection.request("POST", f"/spaces/{space}/{operation}/{name}", body=payload,
                           headers={"Content-Type": "application/json"})
        with connection.getresponse() as response:
            value = json.loads(response.read())
            if response.status != 200:
                label = "Installation" if operation == "install" else "Upgrade"
                raise ValueError(f"{label} returned HTTP {response.status}: {value}")
            return value


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--operator-dir", type=Path, required=True)
    parser.add_argument("--space", default="default")
    parser.add_argument("--id", required=True)
    parser.add_argument("--title", required=True)
    parser.add_argument("--source-debug", action="store_true")
    parser.add_argument("--room-admission", choices=("ownerSelectedRoster",))
    parser.add_argument("--attachment-view", type=Path, help="verified attachment projection JSON")
    parser.add_argument("--boolean-undo", type=Path, help="verified boolean inverse declaration JSON")
    parser.add_argument("--collection-inputs", type=Path, help="verified companion relation declarations JSON")
    parser.add_argument("--expected-digest")
    parser.add_argument("--expected-lock-revision", type=int)
    parser.add_argument("--defaults", type=Path)
    parser.add_argument("--child-provider")
    parser.add_argument("--child-artifact", type=Path)
    parser.add_argument("--child-site")
    parser.add_argument("source", type=Path)
    parser.add_argument("lock", type=Path)
    args = parser.parse_args()
    artifact = compile_source(args.source, args.lock, args.title, debug=args.source_debug)
    if any((args.child_provider, args.child_artifact, args.child_site)):
        if not all((args.child_provider, args.child_artifact, args.child_site)):
            parser.error("Provide all of --child-provider, --child-artifact, and --child-site")
        artifact = link_child(artifact, args.child_artifact.read_bytes(),
                              args.child_provider, args.child_site)
    if args.boolean_undo:
        payload = json.loads(artifact)
        payload["booleanUndo"] = json.loads(args.boolean_undo.read_text())
        artifact = json.dumps(payload)
    if args.collection_inputs:
        payload = json.loads(artifact)
        payload["collectionInputs"] = json.loads(args.collection_inputs.read_text())
        artifact = json.dumps(payload)
    if args.attachment_view:
        payload = json.loads(artifact)
        payload["attachmentView"] = json.loads(args.attachment_view.read_text())
        artifact = json.dumps(payload)
    if args.room_admission:
        payload = json.loads(artifact)
        payload["roomAdmission"] = args.room_admission
        artifact = json.dumps(payload)
    online = args.expected_digest is not None or args.expected_lock_revision is not None
    if online:
        if args.expected_digest is None or args.expected_lock_revision is None:
            parser.error("Supply both --expected-digest and --expected-lock-revision")
        defaults = json.loads(args.defaults.read_text()) if args.defaults else None
        print(json.dumps(upgrade(args.operator_dir, args.space, args.id, artifact,
                                 args.expected_digest, args.expected_lock_revision, defaults)))
    elif args.defaults is not None:
        parser.error("--defaults is available for online upgrades")
    else:
        print(json.dumps(install(args.operator_dir, args.space, args.id, artifact)))
