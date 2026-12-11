"""Compare generated Lunch Poll turns with a recomputation from accepted gestures."""

import argparse
from collections import Counter
from dataclasses import dataclass
from itertools import count, groupby
from pathlib import Path
import random
import tempfile
import uuid

from http_acceptance import Actor, running_server


OPTIONS = (
    ("noodles", "Noodles"),
    ("salad", "Salad"),
    ("tacos", "Tacos"),
    ("pizza", "Pizza"),
    ("sushi", "Sushi"),
    ("dumplings", "Dumplings"),
    ("soup", "Soup"),
    ("curry", "Curry"),
    ("sandwiches", "Sandwiches"),
    ("falafel", "Falafel"),
)
COLORS = ("red", "green", "yellow")
DEFAULT_SEED = 10481


@dataclass(frozen=True)
class Gesture:
    voter: int
    option: str
    color: str

    @property
    def args(self):
        return {"optionId": self.option, "color": self.color}


def recompute(history):
    """Reduce each voter/option history by parity of its last same-color run."""
    by_vote = sorted(history, key=lambda g: (g.voter, g.option))
    marks = {}
    for pair, events in groupby(by_vote, key=lambda g: (g.voter, g.option)):
        runs = [(color, sum(1 for _ in run)) for color, run in groupby(
            events, key=lambda g: g.color
        )]
        color, length = runs[-1]
        if length % 2:
            marks[pair] = color
    return marks


def expected_views(roster, history):
    marks = recompute(history)
    count = Counter((option, color) for (_, option), color in marks.items())
    options = [{"$key": key, "title": title} for key, title in OPTIONS]
    ranking = [
        {**option, "ordinal": ordinal,
         **{color: count[option["$key"], color] for color in COLORS}}
        for ordinal, option in enumerate(options)
    ]
    ranking.sort(key=lambda row: (row["red"], -row["green"], row["ordinal"]))
    tallies = {
        color: [
            {"key": option, "count": count[option, color]}
            for option, _ in sorted(OPTIONS)
            if count[option, color]
        ]
        for color in COLORS
    }
    participants = Counter(f"Voter {voter}" for voter in roster)

    def verify(viewer, view):
        assert view["options"] == options, (viewer, view["options"], options)
        assert view["ranking"] == ranking, (viewer, view["ranking"], ranking)
        assert view["tallies"] == tallies, (viewer, view["tallies"], tallies)
        assert view["joined"] == (viewer in roster), (viewer, view["joined"])
        assert Counter(row["name"] for row in view["participants"]) == participants
        own = [
            {"optionId": option, "color": color}
            for (voter, option), color in sorted(marks.items())
            if voter == viewer
        ]
        assert view["ownVotes"] == own, (viewer, view["ownVotes"], own)

    return verify


def verify_viewers(actors, viewers, roster, history):
    verify = expected_views(roster, history)
    for viewer in viewers:
        verify(viewer, actors[viewer].view("lunch_poll"))


def generated_play(randomizer):
    """Interleave ten joins and targeted cast/recast/withdraw triples."""
    voter_order = list(range(2, 10))
    randomizer.shuffle(voter_order)
    option_order = [option for option, _ in OPTIONS]
    randomizer.shuffle(option_order)
    roster = [0, 1]
    for round_index in range(1, 25):
        option = option_order[(round_index - 1) % len(option_order)]
        if voter_order and round_index % 3 == 0:
            voter = voter_order.pop()
            roster.append(voter)
            yield voter
        else:
            voter = randomizer.choice(roster)
        color, replacement = randomizer.sample(COLORS, 2)
        yield Gesture(voter, option, color)
        yield Gesture(voter, option, replacement)
        yield Gesture(voter, option, replacement)


def run(binary, seed):
    randomizer = random.Random(seed)
    viewers = [0, 1]
    roster = set()
    history = []
    event_ids = (str(uuid.UUID(int=turn)) for turn in count(1))
    with tempfile.TemporaryDirectory(prefix="compiled-row-lunch-") as scratch:
        database = Path(scratch, "rows.sqlite")
        with running_server(binary, database) as port:
            actors = [Actor(port) for _ in range(10)]
            assert len({actor.id for actor in actors}) == 10
            verify_viewers(actors, viewers, roster, history)

            def join(voter):
                args = {"name": f"Voter {voter}"}
                actors[voter].event("lunch_poll", "join", args, event_id=next(event_ids))
                roster.add(voter)
                verify_viewers(actors, viewers, roster, history)

            def cast(gesture, *, args=None, event_id=None):
                receipt = actors[gesture.voter].event(
                    "lunch_poll", "cast", args or gesture.args,
                    event_id=event_id or next(event_ids),
                )
                history.append(gesture)
                verify_viewers(actors, viewers, roster, history)
                return receipt

            join(0)
            impersonated = {**Gesture(1, "noodles", "green").args, "actor": actors[0].id}
            refusal = actors[1].event(
                "lunch_poll", "cast", impersonated,
                event_id=next(event_ids), status=422,
            )
            assert refusal["error"] == {
                "code": "refused", "message": "Event precondition failed"
            }, refusal
            verify_viewers(actors, viewers, roster, history)
            join(1)
            first = Gesture(0, "noodles", "green")
            first_id = next(event_ids)
            first_receipt = cast(first, event_id=first_id)

        with running_server(binary, database, port):
            verify_viewers(actors, viewers, roster, history)
            second = Gesture(0, "salad", "yellow")
            cast(second)
            assert actors[0].view("lunch_poll")["ownVotes"] == [
                first.args, second.args
            ]
            replay = actors[0].event("lunch_poll", "cast", first.args, event_id=first_id)
            assert replay == first_receipt, (replay, first_receipt)
            verify_viewers(actors, viewers, roster, history)

            cast(Gesture(1, "noodles", "green"), args=impersonated)
            for index, event in enumerate(generated_play(randomizer)):
                try:
                    if index == 7:
                        viewers.append(2)
                        verify_viewers(actors, viewers, roster, history)
                    if isinstance(event, int):
                        join(event)
                    else:
                        cast(event)
                except Exception as error:
                    error.add_note(f"Generated event {index}: {event}")
                    raise
            assert len(roster) == 10 and len(viewers) == 3
            assert {row.voter for row in history} == roster
            assert {row.option for row in history} == {option for option, _ in OPTIONS}

        with running_server(binary, database, port):
            verify_viewers(actors, viewers, roster, history)


def check_roster_identity(binary):
    with tempfile.TemporaryDirectory(prefix="row-poll-roster-") as root:
        database = Path(root) / "poll.sqlite"
        with running_server(binary, database) as port:
            first, second, outsider = [Actor(port) for _ in range(3)]
            for user in (first, second):
                user.event("lunch_poll", "join", {"name": "Alex"})
            first.event("lunch_poll", "join", {"name": "Replacement"})
            first.event("lunch_poll", "cast", {"optionId": "tacos", "color": "red"})
            second.event("lunch_poll", "cast", {"optionId": "tacos", "color": "yellow"})
            for user in (first, second, outsider):
                result = user.view("lunch_poll")
                assert result["participants"] == [{"name": "Alex"}, {"name": "Alex"}]
                assert result["tallies"]["red"] == [{"key": "tacos", "count": 1}]
                assert result["tallies"]["yellow"] == [{"key": "tacos", "count": 1}]
            assert first.view("lunch_poll")["ownVotes"] == [{"optionId": "tacos", "color": "red"}]
            assert second.view("lunch_poll")["ownVotes"] == [{"optionId": "tacos", "color": "yellow"}]
            assert outsider.view("lunch_poll")["ownVotes"] == []


if __name__ == "__main__":
    core = Path(__file__).resolve().parents[2]
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "executable", type=Path, nargs="?",
        default=core / "target/release/commonfabric-row-server",
    )
    parser.add_argument("--seed", type=int, default=DEFAULT_SEED)
    args = parser.parse_args()
    try:
        run(args.executable.resolve(), args.seed)
        check_roster_identity(args.executable.resolve())
    except Exception as error:
        error.add_note(f"Generated Lunch Poll seed: {args.seed}")
        raise
    print(f"Passed generated Lunch Poll checks (seed {args.seed})")
