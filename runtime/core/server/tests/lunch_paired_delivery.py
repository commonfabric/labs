"""Compare public Lunch Poll delivery with reordered retries from the same checkpoint."""

import argparse
from contextlib import ExitStack, closing
from copy import deepcopy
from datetime import date
import json
from pathlib import Path
import random
import sqlite3
import subprocess
from tempfile import TemporaryDirectory
from types import SimpleNamespace
from uuid import UUID

from http_acceptance import Actor, call, running_server
from lunch_poll_generated import COLORS, OPTIONS, Gesture, expected_views, generated_play, recompute
from view_subscription import subscribe

WORKLOAD = "lunch_poll"
ZONE = "America/Los_Angeles"
PUBLISHED = date(2099, 1, 15)
DAY = (PUBLISHED - date(1970, 1, 1)).days
VOTERS = set(range(10))
SEED = 10481


def uuid(number):
    return str(UUID(int=number, version=4))


def durable_receipts(database):
    with closing(sqlite3.connect(database)) as db:
        return db.execute("""
            SELECT actor,action,event_id,request,status,response FROM receipts
            WHERE workload='lunch_poll' AND scope='' ORDER BY actor,action,event_id
        """).fetchall()


def checkpoint(binary, original):
    subprocess.check_call([binary, "--lunch-timezone", original, ZONE], stdout=subprocess.DEVNULL)
    with running_server(binary, original) as port:
        writers = [Actor(port) for _ in VOTERS]
        for voter, actor in enumerate(writers):
            actor.event(WORKLOAD, "join", {"name": f"Voter {voter}"}, event_id=uuid(1000 + voter))
        observer, cookie = call(port, "/api/session?role=reader")
        assert observer["actor"]["role"] == "reader"
        identities = [(actor.id, actor.cookie) for actor in writers]
        identities.append((observer["actor"]["id"], cookie.split(";")[0]))
        assert len({actor_id for actor_id, _ in identities}) == 11
        assert writers[0].view(WORKLOAD)["period"]["timezone"] == ZONE

    # Use the same persisted, already-published civil date in each synthetic
    # world. A midnight or a backwards clock cannot change the paired inputs.
    assert date.today() < PUBLISHED
    with closing(sqlite3.connect(original)) as db, db:
        assert db.execute("UPDATE row_view_days SET day=? WHERE workload=? AND scope=''",
                          (DAY, WORKLOAD)).rowcount == 1
    return identities, port


def fork_store(original, branch):
    for suffix in ("", ".restore.sqlite"):
        with closing(sqlite3.connect(f"{original}{suffix}")) as source, closing(
            sqlite3.connect(f"{branch}{suffix}")
        ) as snapshot:
            source.backup(snapshot)


def scheduled_ballots(seed):
    randomizer = random.Random(seed)
    order = randomizer.sample(list(OPTIONS), len(OPTIONS))
    votes = [
        Gesture(voter, option, COLORS[voter % len(COLORS)])
        for voter, (option, _) in enumerate(order)
    ]
    votes.extend(entry for entry in generated_play(randomizer) if isinstance(entry, Gesture))
    # The first two actors use the same valid UUID. Its identity is scoped
    # by actor, so their two different votes must both apply.
    return [(uuid(max(1, index)), vote) for index, vote in enumerate(votes)]


def run_trace(binary, database, port, identities, ballots, *, retry):
    history, receipts, observations = [], [], []
    scopes = (0, 1, None)

    def watch(stack, port):
        actors = [SimpleNamespace(port=port, id=actor_id, cookie=cookie)
                  for actor_id, cookie in identities]
        feeds = [
            stack.enter_context(subscribe(
                actors[viewer if viewer is not None else -1],
                WORKLOAD, role="writer" if viewer is not None else "reader",
            ))
            for viewer in scopes
        ]
        return actors, feeds

    def observe(feeds):
        marks = recompute(history)
        verify_view = expected_views(VOTERS, history)
        predicted = {(identities[voter][0], option): color
                     for (voter, option), color in marks.items()}
        for viewer, feed in zip(scopes, feeds, strict=True):
            verify_view(viewer, feed.state["view"])
            assert feed.state["view"]["period"] == {"date": PUBLISHED.isoformat(), "timezone": ZONE}
            if viewer is None:
                assert set(feed.state) == {"view"}
            else:
                offer = feed.state["prediction"]
                assert set(offer) == {"actor", "digest", "snapshot", "time"}
                assert offer["actor"] == {"id": identities[viewer][0], "role": "writer"}
                assert offer["time"] == DAY * 86_400_000
                rows = list(offer["snapshot"].get("periodVotes", {}).values())
                assert len(rows) == len(predicted)
                assert all(row["day"] == DAY and row["round"] == 0 for row in rows)
                assert {(row["issuer"], row["optionId"]): row["color"] for row in rows} == predicted
        return [(feed.revision, deepcopy(feed.state)) for feed in feeds]

    def cast(port, actors, event_id, vote, status=200):
        result, _ = call(port, "/api/event", actors[vote.voter].cookie, {
            "id": event_id, "workload": WORKLOAD, "action": "cast", "args": vote.args,
        }, status=status)
        assert result["ok"] == (status == 200), result
        return result

    def replay(port, actors, index):
        event_id, vote = ballots[index]
        assert cast(port, actors, event_id, vote) == receipts[index], (index, vote)

    def accept(port, actors, feeds, index):
        event_id, vote = ballots[index]
        receipt = cast(port, actors, event_id, vote)
        revision = initial_revision + index + 1
        assert receipt["revision"] == revision, (index, vote, receipt)
        assert "fuel" not in receipt and "fuelUsed" not in receipt, receipt
        receipts.append(receipt)
        history.append(vote)
        # A fresh event is the end sentinel for any unexpected frame
        # emitted by the preceding retries or refused requests.
        changes = [feed.delta(revision) for feed in feeds]
        observations.append((changes, observe(feeds)))

    with running_server(binary, database, port), ExitStack() as stack:
        actors, feeds = watch(stack, port)
        observations.append(observe(feeds))
        initial_revision = feeds[0].revision
        for index in range(len(ballots) - 1):
            if retry and index and index % 4 == 0:
                before = durable_receipts(database)
                for previous in (index - 1, 0, index // 2, index - 1):
                    replay(port, actors, previous)
                if index == 4:
                    first_id, first = ballots[0]
                    different = Gesture(first.voter, first.option, "yellow")
                    assert different.args != first.args
                    cast(port, actors, first_id, different, status=409)
                    observer_attempt, _ = call(port, "/api/event", actors[-1].cookie, {
                        "id": first_id, "workload": WORKLOAD, "action": "cast", "args": first.args,
                    }, status=403)
                    assert observer_attempt["ok"] is False
                assert durable_receipts(database) == before
                for feed in feeds:
                    feed.assert_fresh()

            accept(port, actors, feeds, index)

    retained = durable_receipts(database)
    with running_server(binary, database, port), ExitStack() as stack:
        actors, feeds = watch(stack, port)
        assert observe(feeds) == observations[-1][1]
        for index in (len(ballots) - 2, 1, 0, len(ballots) // 2):
            replay(port, actors, index)
        assert durable_receipts(database) == retained
        for feed in feeds:
            feed.assert_fresh()
        accept(port, actors, feeds, len(ballots) - 1)

    retained = durable_receipts(database)
    casts = [(actor, event_id) for actor, action, event_id, _, status, _ in retained
             if action == "cast" and status == 200]
    assert len(casts) == len(ballots)
    assert set(casts) == {(identities[vote.voter][0], event_id) for event_id, vote in ballots}
    with closing(sqlite3.connect(database)) as db:
        batches = db.execute("""
            SELECT count(*),sum(json_array_length(events)) FROM event_batches
            WHERE workload='lunch_poll'
        """).fetchone()
        ballot_rows = [
            json.loads(body) for (body,) in db.execute("""
                SELECT body FROM row_values WHERE workload='lunch_poll' AND scope=''
                AND relation='periodVotes'
            """)
        ]
    stored = {(row["issuer"], row["optionId"]): row["color"] for row in ballot_rows}
    assert stored == {(identities[voter][0], option): color
                      for (voter, option), color in recompute(history).items()}
    assert len(stored) == len(ballot_rows)
    assert all(row["day"] == DAY and row["round"] == 0 for row in ballot_rows)
    expected_turns = len(ballots) + len(VOTERS)
    assert batches == (expected_turns, expected_turns)
    return observations, receipts, retained


def check(binary, seed):
    ballots = scheduled_ballots(seed)
    assert {vote.voter for _, vote in ballots} == VOTERS
    assert {vote.option for _, vote in ballots} == {key for key, _ in OPTIONS}
    with TemporaryDirectory(prefix="row-paired-lunch-") as scratch:
        root = Path(scratch)
        original, plain, repeated = (root / f"{name}.sqlite" for name in ("issue", "plain", "repeated"))
        identities, port = checkpoint(binary, original)
        for branch in (plain, repeated):
            fork_store(original, branch)
        expected = run_trace(binary, plain, port, identities, ballots, retry=False)
        actual = run_trace(binary, repeated, port, identities, ballots, retry=True)
        for index, (left, right) in enumerate(zip(expected[0], actual[0], strict=True)):
            assert left == right, (seed, index)
        assert expected[1:] == actual[1:], seed
    print(f"Matched {len(ballots)} public ballot deliveries per viewer, scoped receipts and reopen (seed {seed})")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--seed", type=int, default=SEED)
    args = parser.parse_args()
    try:
        check(args.binary.resolve(), args.seed)
    except Exception as error:
        error.add_note(f"Paired Lunch Poll seed: {args.seed}")
        raise
