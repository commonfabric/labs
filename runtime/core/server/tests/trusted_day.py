"""Install a non-Lunch authored clock view and check its trusted read and event stamps."""

import argparse
from pathlib import Path
import sqlite3
import tempfile
import time
from uuid import uuid4

from http_acceptance import Actor, call
from installed_pattern import ROOT, host, loader
from view_subscription import subscribe

MILLIS_PER_DAY = 86_400_000
WORKLOAD = "clock-check"


def millis():
    return time.time_ns() // 1_000_000


def check(binary):
    source = ROOT / "base/pattern-compiler/test/fixtures/clock-check.ts"
    artifact = loader.compile_source(source, source.with_suffix(".lock.json"), "Trusted UTC clock")
    with tempfile.TemporaryDirectory(prefix="row-clock-", dir="/tmp") as folder:
        directory = Path(folder)
        database = directory / "clock.sqlite"
        operator = directory / "op"
        with host(binary, database, operator, 0) as (_, port):
            first = millis()
            loader.install(operator, "default", WORKLOAD, artifact)
            alice, bob = Actor(port), Actor(port)
            session, token = call(port, "/api/session?role=reader")
            assert session["actor"]["role"] == "reader"
            reader_cookie = token.split(";", 1)[0]
            first_view = call(port, f"/api/first?workload={WORKLOAD}", reader_cookie)[0]
            reader = call(port, f"/api/view?workload={WORKLOAD}", reader_cookie)[0]
            assert first // MILLIS_PER_DAY <= reader["view"]["day"] <= millis() // MILLIS_PER_DAY
            assert first_view["view"]["day"] <= reader["view"]["day"]
            assert reader["view"]["witnesses"] == []
            assert "prediction" not in reader
            with subscribe(bob, WORKLOAD) as feed:
                event_id = str(uuid4())
                args = {"day": 0, "millis": 0}
                lower = millis()
                accepted = alice.event(WORKLOAD, "sample", args, event_id=event_id)
                upper = millis()
                feed.delta(accepted["revision"])
                witness, = feed.state["view"]["witnesses"]
                assert witness["$key"] == alice.id
                assert lower <= witness["millis"] <= upper
                assert witness["day"] == witness["millis"] // MILLIS_PER_DAY
                assert alice.event(WORKLOAD, "sample", args, event_id=event_id) == accepted
                assert alice.view(WORKLOAD) == feed.state["view"]
        with host(binary, database, operator, port):
            after = alice.view(WORKLOAD)
            assert after["witnesses"] == [witness]
            assert after["day"] >= reader["view"]["day"]
            assert alice.event(WORKLOAD, "sample", args, event_id=event_id) == accepted
            with sqlite3.connect(Path(str(database) + ".restore.sqlite")) as journal:
                saved, = journal.execute("SELECT time_millis FROM admitted_times").fetchone()
                assert saved == witness["millis"]
    print("Installed non-Lunch UTC clock: trusted first/read/SSE, forged input ignored, replay and reopen")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
