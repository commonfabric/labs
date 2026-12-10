"""Check that the actual writer journal preserves revocations over an older backup."""

import argparse
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

from http_acceptance import running_server

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from backup import backup, connect, metadata, restore


def check(binary):
    with tempfile.TemporaryDirectory(prefix="row-label-backup-") as directory:
        root = Path(directory)
        primary = root / "row.sqlite"
        snapshot = root / "old.sqlite"
        journal = Path(str(primary) + ".restore.sqlite")
        with running_server(binary, primary):
            pass
        with connect(primary, "rw") as db, db:
            # A verified fixture display grant, written while the host is inactive.
            db.execute("INSERT INTO crr_confidentiality VALUES('room',1,?)", (b'[[{"displayable_to_user":"ada"}]]',))
            db.execute("INSERT INTO crr_integrity VALUES('room',1,?)", (b"[]",))
            db.execute("INSERT INTO crr_declared_policy VALUES('room','screen',1,1)")
            db.execute("INSERT INTO crr_view_grant VALUES('room','grant','bea','ada',0)")
            db.execute("INSERT INTO crr_label_position VALUES('room',1,1)")
        with running_server(binary, primary):
            backup(primary, snapshot, binary=binary)
        with connect(primary, "rw") as db, db:
            db.execute("UPDATE crr_view_grant SET revoked=1")
            db.execute("UPDATE crr_label_position SET grant=2")
        try:
            restore(snapshot, primary, binary=binary)
            raise AssertionError("restore accepted primary metadata ahead of the journal")
        except ValueError as failure:
            assert "does not match its latest durable checkpoint" in str(failure)
        with running_server(binary, primary):
            pass

        obsolete = root / "obsolete.sqlite"
        shutil.copyfile(snapshot, obsolete)
        shutil.copyfile(journal, Path(str(obsolete) + ".restore.sqlite"))
        older = subprocess.run([binary, obsolete, "0"], capture_output=True, timeout=10)
        assert older.returncode != 0, "writer accepted an older authority plane"
        with connect(Path(str(obsolete) + ".restore.sqlite"), "ro") as evidence:
            assert evidence.execute("SELECT max(sequence) FROM label_journal").fetchone() == (2,)

        with connect(primary, "ro") as before:
            generation = metadata(before)[1]
        restore(snapshot, primary, binary=binary)
        with connect(primary, "ro") as restored:
            assert metadata(restored)[1] == generation + 1
            assert restored.execute("SELECT policy,grant FROM crr_label_position").fetchone() == (1, 2)
            assert restored.execute("SELECT revoked FROM crr_view_grant").fetchone() == (1,)
            assert restored.execute("SELECT confidentiality,integrity FROM crr_declared_policy").fetchone() == (1, 1)
        with running_server(binary, primary):
            pass
        with connect(journal, "ro") as evidence:
            assert evidence.execute("SELECT max(sequence) FROM label_journal").fetchone() == (2,)
    print("Passed label revocation checkpoint, unsafe restore refusal, and older snapshot restore")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    check(parser.parse_args().binary.resolve())
