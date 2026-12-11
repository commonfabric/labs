"""Restore independently checkpointed public peers and rejoin with current grants."""

import argparse
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
from tempfile import TemporaryDirectory
import time

from http_acceptance import call, running_process
from many_spaces import session
from peer_reads import config, credentials, port, run, sign
from public_rule_peers import inboxes
from public_rules import await_outcomes, backup, fetch, file, restore, topic_titles

HANDLE = "board-cards"
BINDING = {
    "consumer": "bridge", "source": "board", "name": "cards", "workload": "topics",
    "export": "topics", "lock": {"title": {"id": 3}, "number": {"id": 4}},
    "fields": [{"id": 7, "name": "title", "kind": "string"},
               {"id": 12, "name": "number", "kind": "integer"}],
}
INBOX = "SELECT source,position,ordinal,digest,outcome FROM row_public_inbox ORDER BY position,ordinal"


class Destination:
    def __init__(self, root, name, source_did, source_wire):
        self.folder = root / name
        self.did = credentials(self.folder, root)
        self.name = name
        self.http, self.wire = port(), port()
        self.database = self.folder / f"{name}.sqlite"
        config(self.folder, self.wire, [name], imports=[{
            "space": name, "name": "recent", "source_did": source_did,
            "handle": HANDLE, "address": f"127.0.0.1:{source_wire}",
            "tls_name": "localhost", "mirror_source": "board",
        }])

    def start(self, binary, stack):
        stack.enter_context(running_process(binary, self.folder, self.http))

    def session(self):
        self.prefix, self.cookie, self.actor = session(self.http, self.name)

    def route(self):
        return {"space": "board", "name": self.name, "source_did": self.did,
                "handle": "receive-rules", "address": f"127.0.0.1:{self.wire}",
                "tls_name": "localhost"}

    def rule(self, source_actor):
        return {
            "source": "board", "source_actor": source_actor,
            "source_workload": "topics", "source_action": "file",
            "target": self.name, "target_actor": self.actor,
            "target_workload": "topics", "target_action": "file",
            "fields": {"body": "title", "title": "body"}, "remote": self.name,
        }

    def grant(self, rule, source_did, store, generation):
        operation = hashlib.sha256(json.dumps(rule, separators=(",", ":")).encode()).hexdigest()
        inboxes(self.folder, [{
            "source_did": source_did, "source_store": store, "source_generation": generation,
            "operation": operation, "target": self.name, "workload": "topics",
            "action": "file", "target_actor": self.actor,
        }])

    def peer(self, key, source_did, generation):
        proof = json.loads(sign(key, {
            "consumer": self.did, "recipient": self.actor, "source": source_did,
            "export": HANDLE, "generation": generation, "expires": int(time.time()) + 180,
        }))
        return self.http, self.prefix + "/remote/recent", self.cookie, proof

    def check_topics(self, *titles):
        assert sorted(topic_titles(self.http, self.name, self.cookie)) == sorted(titles)

    def filing_order(self):
        return [title for (title,) in fetch(self.database, """
            SELECT json_extract(body, '$.title') FROM row_values
            WHERE workload='topics' AND relation='topics' AND scope=''
            ORDER BY json_extract(body, '$.number')
        """)]

    def receipt_rows(self):
        return fetch(self.database, INBOX)

    def floor(self):
        return fetch(self.database, "SELECT generation FROM row_peer_generations")


def assert_mirror(peer, generation, titles):
    view, _ = call(*peer)
    assert view["generation"] == generation, view
    assert sorted(row["7"] for row in view["rows"]) == sorted(titles), view
    assert all(set(row) == {"7", "12"} for row in view["rows"]), view
    return view["position"]


def check(binary):
    with TemporaryDirectory(prefix="row-public-rejoin-") as scratch:
        root = Path(scratch)
        run([
            "openssl", "req", "-x509", "-newkey", "ed25519", "-nodes",
            "-keyout", "ca-key.pem", "-out", "ca.pem", "-days", "1", "-subj", "/CN=Rejoin CA",
            "-addext", "basicConstraints=critical,CA:TRUE",
            "-addext", "keyUsage=critical,keyCertSign,cRLSign",
        ], root)
        source = root / "source"
        did = credentials(source, root)
        http, wire = port(), port()
        early, current = [Destination(root, name, did, wire) for name in ("early", "current")]
        destinations = (early, current)
        viewer_key = root / "viewer.pem"
        run(["openssl", "genpkey", "-algorithm", "ED25519", "-out", str(viewer_key)], root)
        viewer = sign(viewer_key)
        config(source, wire, ["board", "bridge"], exports=[
            {"consumer_did": dest.did, "handle": HANDLE, "space": "bridge",
             "binding": "cards", "mirror": True} for dest in destinations
        ], imports=[dest.route() for dest in destinations], bindings=[BINDING])

        with ExitStack() as stack:
            stack.enter_context(running_process(binary, source, http))
            _, cookie, actor = session(http, "board")
            file(http, "board", cookie, "Bootstrap", "Public setup")
            for dest in destinations:
                dest.start(binary, stack)
                dest.session()

        database = source / "board.sqlite"
        source_copy, destination_copy = root / "source-before.sqlite", root / "early-before.sqlite"
        backup(early.database, destination_copy, binary=binary)
        store, generation = fetch(database, "SELECT store_id,generation FROM writer_meta")[0]
        digest, = fetch(database, "SELECT plan_hash FROM spaces WHERE workload='topics'")[0]
        rules = [dest.rule(actor) for dest in destinations]
        manifest = source / "spaces.json"
        manifest.write_text(json.dumps({**json.loads(manifest.read_text()), "rules": rules}))
        (source / "board.exports.json").write_text(json.dumps([
            {"peer": dest.did, "consumer": "bridge", "binding": "cards", "workload": "topics",
             "export": "topics", "viewer": viewer, "fields": {"3": "title", "4": "number"},
             "plan_digest": digest}
            for dest in destinations
        ]))
        for dest, rule in zip(destinations, rules):
            dest.grant(rule, did, store, generation)
        old_proofs = [dest.peer(viewer_key, did, generation) for dest in destinations]

        with ExitStack() as stack:
            stack.enter_context(running_process(binary, source, http))
            for dest in destinations:
                dest.start(binary, stack)
            file(http, "board", cookie, "Baseline", "Baseline delivered")
            assert [item["status"] for item in await_outcomes(database, 2)] == [200, 200]
            backup(database, source_copy, binary=binary)
            file(http, "board", cookie, "Beyond checkpoint", "Second delivered")
            assert [item["status"] for item in await_outcomes(database, 4)] == [200] * 4
            previous_positions = [
                assert_mirror(proof, generation, ["Bootstrap", "Baseline", "Beyond checkpoint"])
                for proof in old_proofs
            ]
            for dest in destinations:
                dest.check_topics("Baseline delivered", "Second delivered")
                assert dest.floor() == [(generation,)]
            retained = [dest.receipt_rows() for dest in destinations]
            assert all(len(rows) == 2 for rows in retained)

        restore(source_copy, database, binary=binary)
        restore(destination_copy, early.database, binary=binary)
        assert fetch(database, "SELECT store_id,generation FROM writer_meta") == [(store, generation + 1)]
        assert early.receipt_rows() == retained[0] and current.receipt_rows() == retained[1]
        assert early.floor() == [(generation,)]

        new_generation = generation + 1
        # Restart with old inbox grants, then submit fresh work. Both peers may
        # rejoin their independently signed read channels, while rule grants
        # still refuse the source's new generation.
        proofs = [dest.peer(viewer_key, did, new_generation) for dest in destinations]
        with ExitStack() as stack:
            log_path = root / "source.log"
            log = stack.enter_context(log_path.open("w"))
            stack.enter_context(running_process(binary, source, http, stderr=log))
            for dest in destinations:
                dest.start(binary, stack)
            early.check_topics()
            current.check_topics("Baseline delivered", "Second delivered")
            for dest, old, proof, previous in zip(destinations, old_proofs, proofs, previous_positions):
                assert call(*old, status=503)[0] == {"kind": "unavailable"}
                assert assert_mirror(proof, new_generation, ["Bootstrap", "Baseline"]) < previous
                assert dest.floor() == [(new_generation,)]
            file(http, "board", cookie, "New generation", "Fresh delivered")
            file(http, "board", cookie, "Second new filing", "Second fresh delivered")
            deadline = time.monotonic() + 8
            while "Remote public rule outcome unconfirmed" not in log_path.read_text():
                assert time.monotonic() < deadline, log_path.read_text()
                time.sleep(0.02)
            assert fetch(database, "SELECT count(*) FROM row_public_feed WHERE outcome IS NULL") == [(4,)]
            assert [dest.receipt_rows() for dest in destinations] == retained

        # Restore the older destination image again. It must retain the
        # higher observed peer generation and both original rule receipts.
        restore(destination_copy, early.database, binary=binary)
        assert early.floor() == [(new_generation,)]
        assert early.receipt_rows() == retained[0]
        assert [fetch(dest.database, "SELECT generation FROM writer_meta")[0][0]
                for dest in destinations] == [generation + 2, generation]
        # Rejoin the later destination first, leaving the source's earliest
        # delivery blocked. Its peer must still commit both offers in order.
        current.grant(rules[1], did, store, new_generation)
        new_titles = ["Fresh delivered", "Second fresh delivered"]
        with ExitStack() as stack:
            stack.enter_context(running_process(binary, source, http))
            for dest in destinations:
                dest.start(binary, stack)
            assert [item["status"] for item in await_outcomes(database, 4)] == [200] * 4
            early.check_topics()
            assert current.filing_order() == ["Baseline delivered", "Second delivered", *new_titles]
            current_receipts = current.receipt_rows()
            assert current_receipts[:2] == retained[1] and len(current_receipts) == 4
            assert early.receipt_rows() == retained[0]
            assert fetch(database, """
                SELECT target, outcome IS NULL FROM row_public_feed
                ORDER BY position DESC, ordinal LIMIT 4
            """) == [(early.name, 1), (current.name, 0)] * 2

        early.grant(rules[0], did, store, new_generation)
        with ExitStack() as stack:
            stack.enter_context(running_process(binary, source, http))
            for dest in destinations:
                dest.start(binary, stack)
            assert [item["status"] for item in await_outcomes(database, 6)] == [200] * 6
            assert early.filing_order() == new_titles
            assert current.filing_order() == ["Baseline delivered", "Second delivered", *new_titles]
            assert current.receipt_rows() == current_receipts
            for dest, proof, old_rows in zip(destinations, proofs, retained):
                assert_mirror(proof, new_generation, ["Bootstrap", "Baseline", "New generation", "Second new filing"])
                rows = dest.receipt_rows()
                assert rows[:2] == old_rows and len(rows) == 4
                assert rows[2][1] > old_rows[-1][1] and rows[3][1] > rows[2][1]
                assert dest.floor() == [(new_generation,)]

        print("Rejoined source generation 2 and destination generations 3/1 over mTLS; "
              "kept old inbox receipts and preserved progress and order per destination")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
