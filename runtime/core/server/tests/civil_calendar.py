"""Exercise isolated civil calendars through the normal operator and session APIs."""

import argparse
from copy import deepcopy
from datetime import date
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
from uuid import uuid4

from http_acceptance import Actor
from installed_pattern import ROOT, host, loader

WORKLOAD = "equipment-checkouts"
SOURCE = Path(__file__).parent / "fixtures/equipment-checkouts.tsx"


def check(binary, browser):
    with tempfile.TemporaryDirectory(prefix="row-civil-") as folder:
        database = Path(folder) / "calendar.sqlite"
        operator = Path(folder) / "op"
        artifact = json.loads(loader.compile_source(
            SOURCE, SOURCE.with_suffix(".lock.json"), "Equipment Checkouts"
        ))
        artifact["civilCalendar"] = True
        with host(binary, database, operator, 0):
            raw_clock = deepcopy(artifact)
            raw_clock["plan"]["events"]["checkout"][0]["fields"]["day"] = {"$": "time"}
            try:
                loader.install(operator, "default", "raw-checkouts", json.dumps(raw_clock))
                raise AssertionError("A civil calendar accepted an exact instant expression")
            except ValueError as failure:
                assert "civil calendar" in str(failure)
            installed = loader.install(operator, "default", WORKLOAD, json.dumps(artifact))
            assert installed["installed"] and installed["id"] == WORKLOAD

        def configure(workload, zone):
            return subprocess.run(
                [binary, "--civil-timezone", database, workload, zone],
                capture_output=True,
                text=True,
            )

        assert configure(WORKLOAD, "Pacific/Kiritimati").returncode == 0
        assert configure("lunch_poll", "Pacific/Honolulu").returncode == 0
        assert configure("home", "Etc/UTC").returncode != 0

        request = str(uuid4())
        with host(binary, database, operator, 0) as (_, port):
            ada, ben = Actor(port), Actor(port)
            first = ada.view(WORKLOAD)
            day = first["day"]
            assert first["period"]["timezone"] == "Pacific/Kiritimati"
            assert first["period"]["date"] == date.fromordinal(date(1970, 1, 1).toordinal() + day).isoformat()
            poll = ada.view("lunch_poll")["period"]
            assert poll["timezone"] == "Pacific/Honolulu" and poll["date"] < first["period"]["date"]
            a = ada.event(WORKLOAD, "checkout", {"tool": "Tripod"}, event_id=request)
            b = ben.event(WORKLOAD, "checkout", {"tool": "Camera"}, event_id=request)
            assert ada.view(WORKLOAD)["mine"] == [{"day": day, "tool": "Tripod"}]
            assert ben.view(WORKLOAD)["mine"] == [{"day": day, "tool": "Camera"}]
        assert configure(WORKLOAD, "Asia/Tokyo").returncode != 0

        # Move only this partition beyond the current system date, then reopen
        # at the current (earlier) wall time to exercise the persisted floor.
        with sqlite3.connect(database) as connection:
            connection.execute(
                "UPDATE row_view_days SET day=? WHERE workload=?", (day + 2, WORKLOAD),
            )
        with host(binary, database, operator, port):
            assert ada.view(WORKLOAD)["day"] == ben.view(WORKLOAD)["day"] == day + 2
            assert ada.event(WORKLOAD, "checkout", {"tool": "Tripod"}, event_id=request) == a
            assert ben.event(WORKLOAD, "checkout", {"tool": "Camera"}, event_id=request) == b
            ada.event(WORKLOAD, "checkout", {"tool": "Tripod"})
            assert [row["day"] for row in ada.view(WORKLOAD)["mine"]] == [day, day + 2]
            assert ben.view(WORKLOAD)["mine"] == [{"day": day, "tool": "Camera"}]
            assert ada.view("lunch_poll")["period"] == poll
            if browser:
                period = ada.view(WORKLOAD)["period"]
                subprocess.run(
                    ["node", "runtime/row-client/test/civil-calendar.cjs",
                     f"http://127.0.0.1:{port}", period["date"], period["timezone"]],
                    cwd=ROOT, check=True, timeout=30,
                )

    print("Installed calendar keeps disjoint timezones, monotone dates and actor-bound exact receipts")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("server", type=Path)
    parser.add_argument("--browser", action="store_true")
    args = parser.parse_args()
    check(args.server.resolve(), args.browser)
