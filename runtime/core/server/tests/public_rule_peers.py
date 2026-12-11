"""Exercise two durable public commits over the real mutually authenticated wire."""

import argparse
from contextlib import ExitStack
import hashlib
import json
from pathlib import Path
import sqlite3
import tempfile
import threading
import time

from http_acceptance import running_process
from many_spaces import session
from peer_reads import Relay, config, credentials, port, run
from public_rules import await_outcomes, backup, fetch, file, restore, topic_titles


def inboxes(directory, grants):
    path = directory / "peers.json"
    data = json.loads(path.read_text())
    data["rule_inboxes"] = grants
    path.write_text(json.dumps(data))


def wait_for_inbox(database, count):
    deadline = time.monotonic() + 8
    while fetch(database, "SELECT count(*) FROM row_public_inbox") != [(count,)]:
        assert time.monotonic() < deadline
        time.sleep(0.02)


def kill(process):
    process.kill()
    process.wait(timeout=5)


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-rule-peers-") as scratch, ExitStack() as stack:
        root = Path(scratch)
        run([
            "openssl", "req", "-x509", "-newkey", "ed25519", "-nodes",
            "-keyout", "ca-key.pem", "-out", "ca.pem", "-days", "1", "-subj", "/CN=Rule CA",
            "-addext", "basicConstraints=critical,CA:TRUE",
            "-addext", "keyUsage=critical,keyCertSign,cRLSign",
        ], root)
        source, target = root / "source", root / "target"
        source_did, target_did = credentials(source, root), credentials(target, root)
        source_http, target_http = port(), port()
        source_peer, target_peer = port(), port()
        relay = Relay(target_peer)
        threading.Thread(target=relay.serve_forever, daemon=True).start()
        stack.callback(relay.server_close)
        stack.callback(relay.shutdown)
        stack.callback(relay.reply_release.set)
        stack.callback(relay.release.set)
        config(source, source_peer, ["sending"], imports=[{
            "space": "sending", "name": "rule-peer", "source_did": target_did,
            "handle": "receive-rules", "address": f"127.0.0.1:{relay.server_address[1]}",
            "tls_name": "localhost",
        }])
        config(target, target_peer, ["receiving"])
        with running_process(binary, source, source_http):
            _, source_token, source_actor = session(source_http, "sending")
        with running_process(binary, target, target_http):
            _, target_token, target_actor = session(target_http, "receiving")
            _, readonly_token, _ = session(target_http, "receiving")
        source_db, target_db = source / "sending.sqlite", target / "receiving.sqlite"
        older_target = root / "older-target.sqlite"
        store_id, generation = fetch(source_db, "SELECT store_id,generation FROM writer_meta")[0]
        rule = {
            "source": "sending", "source_actor": source_actor, "source_workload": "topics",
            "source_action": "file", "target": "receiving", "target_actor": target_actor,
            "target_workload": "topics", "target_action": "file",
            "fields": {"body": "title", "title": "body"}, "remote": "rule-peer",
        }
        operation = hashlib.sha256(json.dumps(rule, separators=(",", ":")).encode()).hexdigest()
        (source / "spaces.json").write_text(json.dumps({"spaces": ["sending"], "rules": [rule]}))
        grant = {
            "source_did": source_did, "source_store": store_id, "source_generation": generation,
            "operation": operation, "target": "receiving", "workload": "topics",
            "action": "file", "target_actor": target_actor,
        }
        inboxes(target, [grant])

        # Finish one delivery to establish the persistent peer channel.
        with running_process(binary, target, target_http), running_process(binary, source, source_http) as (sending, _):
            file(source_http, "sending", source_token, "Source control", "Control")
            assert await_outcomes(source_db, 1)[0] == {"status": 200, "reply": {"ok": True}}
            assert target_title(target_http, target_token, "Control")
            # Block the next offer after the source has committed. Kill the
            # source before any packet in this offer reaches the target.
            relay.release.clear()
            file(source_http, "sending", source_token, "Source queued", "Queued")
            assert relay.held.wait(4)
            assert fetch(source_db, "SELECT count(*) FROM row_public_feed WHERE outcome IS NULL") == [(1,)]
            assert fetch(target_db, "SELECT count(*) FROM row_public_inbox") == [(1,)]
            kill(sending)
            relay.disconnect()
            relay.release.set()

        with running_process(binary, target, target_http) as (receiving, _), running_process(binary, source, source_http) as (sending, _):
            assert [result["status"] for result in await_outcomes(source_db, 2)] == [200, 200]
            assert target_title(target_http, target_token, "Queued")
            assert fetch(target_db, "SELECT count(*) FROM row_public_inbox") == [(2,)]
            backup(target_db, older_target, binary=binary)
            target_generation, = fetch(target_db, "SELECT generation FROM writer_meta")[0]
            # Now let the target commit but keep the acknowledgment in flight.
            relay.reply_release.clear()
            file(source_http, "sending", source_token, "Source lost reply", "Once")
            assert relay.reply_held.wait(4)
            wait_for_inbox(target_db, 3)
            assert target_title(target_http, target_token, "Once")
            committed_receipts = fetch(
                target_db, "SELECT source,position,ordinal,digest,outcome FROM row_public_inbox ORDER BY position"
            )
            assert fetch(source_db, "SELECT count(*) FROM row_public_feed WHERE outcome IS NULL") == [(1,)]
            kill(receiving)
            kill(sending)
            relay.disconnect()
            relay.reply_release.set()

        # Restore ordinary rows to an older snapshot while preserving durable
        # delivery receipts. The source still lacks the lost acknowledgment.
        restore(older_target, target_db, binary=binary)
        assert fetch(target_db, "SELECT generation FROM writer_meta") == [(target_generation + 1,)]
        assert fetch(
            target_db, "SELECT source,position,ordinal,digest,outcome FROM row_public_inbox ORDER BY position"
        ) == committed_receipts
        assert fetch(source_db, "SELECT count(*) FROM row_public_feed WHERE outcome IS NULL") == [(1,)]

        # The operator withdraws the exact fixture grant across a target restart.
        # The durable target result still exists, but the sender cannot claim it
        # until it can receive an authenticated, matching receipt.
        inboxes(target, [{**grant, "source_generation": generation + 1}])
        denial = root / "source-denial.log"
        with denial.open("w") as log, running_process(binary, target, target_http), running_process(binary, source, source_http, stderr=log):
            deadline = time.monotonic() + 8
            while "Remote public rule outcome unconfirmed" not in denial.read_text():
                assert time.monotonic() < deadline, denial.read_text()
                time.sleep(0.02)
            assert fetch(source_db, "SELECT count(*) FROM row_public_feed WHERE outcome IS NULL") == [(1,)]
            assert fetch(target_db, "SELECT count(*) FROM row_public_inbox") == [(3,)]
            assert sorted(topic_titles(target_http, "receiving", target_token)) == ["Control", "Queued"]
        inboxes(target, [grant])
        with running_process(binary, target, target_http), running_process(binary, source, source_http):
            assert [result["status"] for result in await_outcomes(source_db, 3)] == [200, 200, 200]
            assert sorted(topic_titles(target_http, "receiving", target_token)) == ["Control", "Queued"]
            assert fetch(
                target_db, "SELECT source,position,ordinal,digest,outcome FROM row_public_inbox ORDER BY position"
            ) == committed_receipts

            file(source_http, "sending", source_token, "After target restore", "Fresh")
            assert await_outcomes(source_db, 4)[-1] == {"status": 200, "reply": {"ok": True}}
            assert sorted(topic_titles(target_http, "receiving", target_token)) == ["Control", "Fresh", "Queued"]
            assert fetch(target_db, "SELECT count(*) FROM row_public_inbox") == [(4,)]

        # Ordinary target writer authorization still governs a permitted peer.
        with sqlite3.connect(target_db) as db:
            db.execute("INSERT INTO session_observers(actor) VALUES(?)", (target_actor,))
        with running_process(binary, target, target_http), running_process(binary, source, source_http):
            file(source_http, "sending", source_token, "Source writer only", "Refused")
            assert await_outcomes(source_db, 5)[-1] == {
                "status": 403, "reply": {"ok": False, "error": {"code": 403}},
            }
            assert "Refused" not in topic_titles(target_http, "receiving", readonly_token)
            assert fetch(target_db, "SELECT count(*) FROM row_public_inbox") == [(5,)]
        # A restored source never reoffers an old generation's queued event,
        # even if the old destination grant is available again.
        queued = root / "queued-source.sqlite"
        inboxes(target, [])
        with running_process(binary, target, target_http), running_process(binary, source, source_http) as (sending, _):
            file(source_http, "sending", source_token, "Before source restore", "Old generation")
            assert fetch(source_db, "SELECT count(*) FROM row_public_feed WHERE outcome IS NULL") == [(1,)]
            backup(source_db, queued, binary=binary)
            kill(sending)
        restore(queued, source_db, binary=binary)
        assert fetch(source_db, "SELECT generation FROM writer_meta") == [(generation + 1,)]
        inboxes(target, [grant])
        with running_process(binary, target, target_http), running_process(binary, source, source_http):
            assert await_outcomes(source_db, 6)[-1] == {
                "status": 409,
                "reply": {"ok": False, "error": {"code": "source_generation_changed"}},
            }
            assert fetch(target_db, "SELECT count(*) FROM row_public_inbox") == [(5,)]
        print(f"Rule fixture forwarded {relay.bytes_forwarded} encrypted bytes across {relay.opens} TLS connections")
    print("Passed two real mTLS rule commits, source crash before delivery, lost acknowledgment, restored-target receipt replay, generation refusal, writer revocation, and restored-source fencing")


def target_title(port_number, cookie, title):
    return topic_titles(port_number, "receiving", cookie).count(title) == 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("binary", type=Path)
    args = parser.parse_args()
    check(str(args.binary.resolve()))
