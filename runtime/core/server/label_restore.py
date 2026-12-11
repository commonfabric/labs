"""Reconcile the approved label metadata of a stopped host during restore."""

from hashlib import sha256
import json


TABLES = (
    ("crr_confidentiality", "space,id,meaning", 2),
    ("crr_integrity", "space,id,meaning", 2),
    ("crr_declared_policy", "space,name,confidentiality,integrity", 2),
    ("crr_view_grant", "space,id,actor,subject,revoked", 2),
    ("crr_label_position", "space,policy,grant", 1),
)


def schema(db, table):
    return db.execute(
        "SELECT sql FROM sqlite_schema WHERE type='table' AND name=?", (table,)
    ).fetchone()


def capture(db):
    material = {"format": 1}
    present = [schema(db, table) is not None for table, _, _ in TABLES]
    if any(present) and not all(present):
        raise ValueError("Incomplete label schema")
    for table, columns, keys in TABLES:
        order = "1,2" if keys == 2 else "1"
        material[table] = [
            [list(value) if isinstance(value, bytes) else value for value in row]
            for row in db.execute(f"SELECT {columns} FROM {table} ORDER BY {order}")
        ] if all(present) else []
    return material


def contains(older, newer):
    for table, _, keys in TABLES:
        after = {tuple(row[:keys]): row for row in newer[table]}
        before = {tuple(row[:keys]): row for row in older[table]}
        column = {"crr_declared_policy": 1, "crr_view_grant": 2}.get(table)
        if column is not None:
            new_positions = {row[0]: row[column] for row in newer["crr_label_position"]}
            old_positions = {row[0]: row[column] for row in older["crr_label_position"]}
            if any(
                before.get(key) != row
                and new_positions.get(row[0], 0) <= old_positions.get(row[0], 0)
                for key, row in after.items()
            ):
                return False
        for row in older[table]:
            current = after.get(tuple(row[:keys]))
            if current is None:
                return False
            if table == "crr_view_grant":
                same_or_later = row[:4] == current[:4] and row[4] <= current[4]
            elif table == "crr_label_position":
                same_or_later = row[1] <= current[1] and row[2] <= current[2]
            else:
                same_or_later = row == current
            if not same_or_later:
                return False
    return True


def reconcile_labels(stage, current, journal, store_id):
    """Installs the checkpointed monotone plane inside the staged transaction."""
    staged = capture(stage)
    live = capture(current)
    checkpoint = None
    if schema(journal, "label_journal"):
        checkpoint = journal.execute(
            "SELECT checkpoint,digest FROM label_journal WHERE store_id=? "
            "ORDER BY sequence DESC LIMIT 1", (store_id,)
        ).fetchone()
    if checkpoint is None:
        if any(staged[table] or live[table] for table, _, _ in TABLES):
            raise ValueError("The restore journal does not cover the label state")
        return
    blob, recorded = checkpoint
    if recorded != sha256(blob).digest() or json.loads(blob) != live:
        raise ValueError("The current label plane does not match its latest durable checkpoint")
    if not contains(staged, live):
        raise ValueError("Snapshot label state disagrees with the current label plane")

    for table, columns, keys in TABLES:
        if not schema(stage, table):
            stage.execute(schema(current, table)[0])
        field_count = len(columns.split(","))
        update = {
            "crr_view_grant": "DO UPDATE SET revoked=excluded.revoked",
            "crr_label_position": "DO UPDATE SET policy=excluded.policy,grant=excluded.grant",
        }.get(table, "DO NOTHING")
        primary_key = ",".join(columns.split(",")[:keys])
        args = ",".join("?" for _ in range(field_count))
        stage.executemany(
            f"INSERT INTO {table}({columns}) VALUES({args}) ON CONFLICT({primary_key}) {update}",
            (
                [bytes(value) if isinstance(value, list) else value for value in row]
                for row in live[table]
            ),
        )
    if capture(stage) != live:
        raise ValueError("The restored label plane does not match its checkpoint")
