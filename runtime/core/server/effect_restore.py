"""Apply verified effect reservation and egress history to a stopped restore."""

from hashlib import sha256
import json

from label_restore import schema

ATTEMPTS = """SELECT o.id,o.actor,o.retry,o.sink,o.payload,o.digest,o.label,o.expires,a.endpoint,a.idempotent
              FROM crr_effect_attempt a JOIN crr_outbox o USING(id)"""
OUTBOX = "id,actor,retry,sink,payload,digest,label,expires"
CANCELLED = f"SELECT {OUTBOX} FROM crr_outbox WHERE cancelled=1"
REFUSED = """SELECT o.id,o.actor,o.retry,o.sink,o.payload,o.digest,o.label,o.expires,r.kind,r.body,r.label
             FROM crr_effect_response r JOIN crr_outbox o USING(id)
             WHERE NOT EXISTS(SELECT 1 FROM crr_effect_egress e WHERE e.id=o.id)"""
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
        for step, sql in ((1, ATTEMPTS), (2, EGRESS), (3, CANCELLED), (4, REFUSED))
        for row in db.execute(sql)
    }


def database_fields(record):
    return [bytes(value) if isinstance(value, list) else value for value in record]


def matches(left, right, stage, terminal):
    if left == right:
        return True
    if stage == 2 or not terminal or left is None or right is None:
        return False
    if left[4] is not None and right[4] is not None:
        return False
    present = left if left[4] is not None else right
    if not isinstance(present[4], str) or sha256(present[4].encode()).digest() != bytes(present[5]):
        return False
    return left[:4] == right[:4] and left[5:] == right[5:]


def reconcile_effects(stage, current, journal, store):
    live = capture(current)
    prior = capture(stage)
    recorded = {}
    for table in ("effect_journal", "effect_stops"):
        if not schema(journal, table):
            continue
        for request, step, blob, checksum in journal.execute(
            f"SELECT id,stage,record,digest FROM {table} WHERE store_id=? "
            "ORDER BY stage,id", (store,)
        ):
            if sha256(blob).digest() != checksum:
                raise ValueError("Effect journal checksum mismatch")
            recorded[(request, step)] = json.loads(blob)
    terminal = {key for key, step in recorded if step in (2, 4)}
    if set(live) != set(recorded) or any(
        not matches(row, recorded.get(key), key[1], key[0] in terminal)
        for source in (live, prior) for key, row in source.items()
    ):
        raise ValueError("Effect recovery disagrees with the durable journal")
    if not recorded:
        return
    for table in TABLES:
        if not schema(stage, table):
            stage.execute(schema(current, table)[0])
    for (request, step), values in recorded.items():
        fields = database_fields(values)
        if step in (1, 3, 4):
            stage.execute(
                "INSERT INTO crr_outbox(id,actor,retry,sink,payload,digest,label,expires) "
                "VALUES(?,?,?,?,?,?,?,?) ON CONFLICT(id) DO NOTHING", fields[:8]
            )
            saved = stage.execute(f"SELECT {OUTBOX} FROM crr_outbox WHERE id=?", (request,)).fetchone()
            if not matches(list(saved), fields[:8], step, request in terminal):
                raise ValueError("A restored outbox request differs from its journal")
        if step == 3:
            stage.execute("UPDATE crr_outbox SET cancelled=1 WHERE id=?", (request,))
        elif step == 4:
            stage.execute(
                "INSERT INTO crr_effect_response VALUES(?,?,?,?) ON CONFLICT(id) DO NOTHING",
                [request, *fields[8:]],
            )
        elif step == 1:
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
    stage.execute("UPDATE crr_outbox SET payload=NULL WHERE payload IS NOT NULL AND EXISTS "
                  "(SELECT 1 FROM crr_effect_response r WHERE r.id=crr_outbox.id)")
    staged = capture(stage)
    if set(staged) != set(recorded) or any(
        not matches(staged[key], row, key[1], key[0] in terminal) for key, row in recorded.items()
    ):
        raise ValueError("Staged effect recovery did not match the journal")


def reconcile_scheduled_effects(stage, current):
    name = "crr_scheduled_effect"
    source_schema = schema(current, name)
    if source_schema is None:
        return
    if not schema(stage, name):
        stage.execute(source_schema[0])
        stage.execute("CREATE INDEX IF NOT EXISTS crr_scheduled_pending "
                      "ON crr_scheduled_effect(ingress) WHERE done=0")
    columns = "id,workload,plan,endpoint,idempotent,ingress"
    for record in current.execute(f"SELECT {columns} FROM crr_scheduled_effect"):
        request = record[0]
        if stage.execute("SELECT 1 FROM crr_outbox WHERE id=?", (request,)).fetchone() is None:
            continue
        stage.execute(f"INSERT INTO crr_scheduled_effect({columns}) VALUES(?,?,?,?,?,?) "
                      "ON CONFLICT(id) DO NOTHING", record)
        saved = stage.execute(f"SELECT {columns} FROM crr_scheduled_effect WHERE id=?", (request,)).fetchone()
        if saved != record:
            raise ValueError("Restored scheduled effect changed its installed sink")
    stage.execute("UPDATE crr_scheduled_effect SET done=EXISTS("
                  "SELECT 1 FROM crr_effect_response r WHERE r.id=crr_scheduled_effect.id)")
