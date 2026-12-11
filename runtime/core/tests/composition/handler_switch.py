"""Run a grouped switch in an installed shipment handler and reopen its store."""

import argparse
from pathlib import Path
import sys
import tempfile

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "server/tests"))
from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary):
    name = "shipment-status"
    source = ROOT / f"base/pattern-compiler/test/fixtures/{name}.ts"
    package = loader.compile_source(source, source.with_suffix(".lock.json"),
                                    "Shipment Status", view_inputs=True)
    with tempfile.TemporaryDirectory(prefix="row-shipment-", dir="/tmp") as scratch:
        db, operator = Path(scratch) / "shipments.sqlite", Path(scratch) / "op"
        with host(binary, db, operator, 0) as (_, port):
            loader.install(operator, "default", name, package)
            writer = Actor(port)
            for marker, label in ((" loaded ", "In transit"), ("delivered", "Delivered"),
                                  ("sorted", "In transit")):
                writer.event(name, "scan", {"tracking": "parcel", "marker": marker})
                expected = [{"tracking": "parcel", "label": label}]
                assert writer.view(name)["shipments"] == expected
            writer.event(name, "scan", {"tracking": "parcel", "marker": "unknown"}, status=422)
            assert writer.view(name)["shipments"] == expected
        with host(binary, db, operator, 0) as (_, port):
            writer = Actor(port)
            assert writer.view(name)["shipments"] == expected
            writer.event(name, "scan", {"tracking": "parcel", "marker": "remove"})
            assert writer.view(name)["shipments"] == []
    print("Installed shipment switch supports grouped scans, refusal, and durable removal")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
