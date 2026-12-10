"""Apply verified effect reservation and egress history to a stopped restore."""

from hashlib import sha256
import json

from label_restore import schema

ATTEMPTS = """SELECT o.id,o.actor,o.retry,o.sink,o.payload,o.digest,o.label,o.expires,a.endpoint,a.idempotent
              FROM crr_effect_attempt a JOIN crr_outbox o USING(id)"""
EGRESS = "SELECT id,kind,body,label FROM crr_effect_egress"
TABLES = ("crr_outbox", "crr_effect_attempt", "crr_effect_egress", "crr_effect_response")


def capture(db):
    present = [schema(db, table) is not None for table in TABLES]
    if any(present) and not all(present):
        raise ValueError("Incomplete effect schema")
    if not any(present):
        return {}
    return {
        (row[0], step): [list(value) if isinstance(value, bytes) else value for value in row]
        for step, sql in ((1, ATTEMPTS), (2, EGRESS))
        for row in db.execute(sql)
    }


def database_fields(record):
    return [bytes(value) if isinstance(value, list) else value for value in record]


def reconcile_effects(stage, current, journal, store):
    live = capture(current)
    prior = capture(stage)
    recorded = {}
    if schema(journal, "effect_journal"):
        for request, step, blob, checksum in journal.execute(
            "SELECT id,stage,record,digest FROM effect_journal WHERE store_id=? "
            "ORDER BY stage,id", (store,)
        ):
            if sha256(blob).digest() != checksum:
                raise ValueError("Effect journal checksum mismatch")
            recorded[(request, step)] = json.loads(blob)
    if live != recorded or any(recorded.get(key) != values for key, values in prior.items()):
        raise ValueError("Effect recovery disagrees with the durable journal")
    if not recorded:
        return
    for table in TABLES:
        if not schema(stage, table):
            stage.execute(schema(current, table)[0])
    for (request, step), values in recorded.items():
        fields = database_fields(values)
        if step == 1:
            stage.execute(
                "INSERT INTO crr_outbox(id,actor,retry,sink,payload,digest,label,expires) "
                "VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(id) DO NOTHING", fields[:8]
            )
            stage.execute(
                "INSERT INTO crr_effect_attempt VALUES(?,?,?,?,?) ON CONFLICT(id) DO NOTHING",
                (request, fields[8], fields[1], fields[5], fields[9]),
            )
        else:
            stage.execute(
                "INSERT INTO crr_effect_egress VALUES(?,?,?,?) ON CONFLICT(id) DO NOTHING", fields
            )
            stage.execute(
                "INSERT INTO crr_effect_response VALUES(?,?,?,?) ON CONFLICT(id) DO NOTHING", fields
            )
            response = stage.execute(
                "SELECT id,kind,body,label FROM crr_effect_response WHERE id=?", (request,)
            ).fetchone()
            if list(response) != fields:
                raise ValueError("A restored response differs from its egress record")
    if capture(stage) != recorded:
        raise ValueError("Staged effect recovery did not match the journal")
