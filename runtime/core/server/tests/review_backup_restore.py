"""Exercise stopped restore with internal review claims spanning the backup."""

import argparse
from hashlib import sha256
from pathlib import Path
import tempfile

from backup_restore import backup, connect, metadata, restore
from http_acceptance import running_server


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-review-backup-") as tmp:
        db = Path(tmp) / "rows.sqlite"
        snap = Path(tmp) / "backup.sqlite"
        with running_server(binary, db):
            pass
        with connect(db, "rw") as primary, connect(
            Path(str(db) + ".restore.sqlite"), "rw"
        ) as journal:
            store_id, generation, _, _ = metadata(primary)
            primary.execute("""
                CREATE TABLE row_review_claims (
                    nonce BLOB PRIMARY KEY, binding TEXT, digest BLOB, snapshot BLOB
                ) STRICT, WITHOUT ROWID
            """)
            journal.execute("""
                CREATE TABLE review_journal (
                    store_id TEXT NOT NULL, nonce BLOB NOT NULL, PRIMARY KEY(store_id, nonce)
                ) STRICT, WITHOUT ROWID
            """)
            consumed, pending, other = (bytes((i,)) * 32 for i in range(3))
            snapshot = b"identical fixture review"
            for nonce in (consumed, pending):
                primary.execute(
                    "INSERT INTO row_review_claims VALUES (?, '{}', ?, ?)",
                    (nonce, sha256(snapshot).digest(), snapshot),
                )
            primary.commit()
            journal.commit()
            backup(db, snap, binary=binary)
            primary.execute(
                "UPDATE row_review_claims SET binding=NULL,digest=NULL,snapshot=NULL WHERE nonce=?",
                (consumed,),
            )
            primary.commit()
            try:
                restore(snap, db, binary=binary)
            except ValueError as error:
                assert str(error) == "Current review consumption needs recovery before restore"
            else:
                raise AssertionError("restored past an uncheckpointed consumption")
            assert metadata(primary)[1] == generation
            journal.execute("INSERT INTO review_journal VALUES (?, ?)", ("independent-store", other))
            journal.commit()
        with running_server(binary, db), connect(Path(str(db) + ".restore.sqlite"), "ro") as journal:
            assert journal.execute(
                "SELECT nonce FROM review_journal WHERE store_id=?", (store_id,)
            ).fetchall() == [(consumed,)]

        restore(snap, db, binary=binary)
        with running_server(binary, db), connect(db, "ro") as primary:
            assert metadata(primary)[1] == generation + 1
            assert primary.execute("SELECT * FROM row_review_claims").fetchall() == [
                (consumed, None, None, None)
            ]
    print("Passed review restore, journal lag refusal, pending invalidation and store isolation")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
