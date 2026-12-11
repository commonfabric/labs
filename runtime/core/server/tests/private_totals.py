"""Install an authored Number reduction and exercise issuer-private event/read paths."""

import argparse
import json
from pathlib import Path
from tempfile import TemporaryDirectory

from http_acceptance import Actor
from installed_pattern import ROOT, host, loader


def check(binary):
    source = ROOT / "row-patterns/samples/private-totals.ts"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Private totals", view_inputs=True)
    with TemporaryDirectory(prefix="row-fold-") as folder, TemporaryDirectory(
        dir="/tmp", prefix="row-fold-op-"
    ) as short:
        database = Path(folder) / "rows.sqlite"
        operator = Path(short)
        with host(binary, database, operator, 0) as (_, port):
            invalid = json.loads(artifact)
            invalid["plan"]["view"]["total"]["field"] = "issuer"
            try:
                loader.install(operator, "default", "bad-total", json.dumps(invalid))
                raise AssertionError("A nonnumeric aggregate was installed")
            except ValueError:
                pass
            assert loader.install(operator, "default", "private-totals", artifact)["installed"]
            ada, ben = Actor(port), Actor(port)
            assert ada.id != ben.id
            for actor, key, value in (
                (ada, "c", -9007199254740991),
                (ben, "b", 91),
                (ada, "a", 9007199254740991),
                (ada, "b", 2),
            ):
                actor.event("private-totals", "set", {"key": key, "value": value})
            assert ada.view("private-totals") == {"total": 1}
            assert ben.view("private-totals") == {"total": 91}
            assert Actor(port).view("private-totals") == {"total": 0}
            ben.event("private-totals", "set", {"key": "a", "value": 7})
            assert ada.view("private-totals") == {"total": 1}
            assert ben.view("private-totals") == {"total": 98}
        with host(binary, database, operator, port):
            assert ada.view("private-totals") == {"total": 1}
            assert ben.view("private-totals") == {"total": 98}
    print("Installed Number fold preserves issuer visibility and row order across restart")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
