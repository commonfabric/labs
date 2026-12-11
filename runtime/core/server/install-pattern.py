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
    verb = target["child"]["verb"]
    mutation = consumer["plan"]["events"][verb]
    def code(node):
        return {**node, "child": {key: value for key, value in node["child"].items()
                                  if key not in ("siteId", "path")}}

    if code(target) != code(origin) or mutation != provider["plan"]["events"].get(verb):
        raise ValueError("The standalone child does not match the compiled binding")
    consumer["display"]["childImport"] = {
        "provider": provider_name, "planDigest": digest(provider["plan"]),
        "componentDigest": digest([origin, mutation]), "site": site,
    }
    target["item"] = None
    del consumer["plan"]["events"][verb]
    return json.dumps(consumer).encode()



def install(operator_dir, space, name, artifact):
    if not all(re.fullmatch("[a-z0-9-]{1,64}", slug) for slug in (name, space)):
        raise ValueError("Use a lowercase space and pattern ID")
    with closing(OperatorConnection(operator_dir)) as connection:
        connection.request("POST", f"/spaces/{space}/install/{name}", body=artifact,
                           headers={"Content-Type": "application/json"})
        with connection.getresponse() as response:
            value = json.loads(response.read())
            if response.status != 200:
                raise ValueError(f"Installation returned HTTP {response.status}: {value}")
            return value


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--operator-dir", type=Path, required=True)
    parser.add_argument("--space", default="default")
    parser.add_argument("--id", required=True)
    parser.add_argument("--title", required=True)
    parser.add_argument("--source-debug", action="store_true")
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
    print(json.dumps(install(args.operator_dir, args.space, args.id, artifact)))
