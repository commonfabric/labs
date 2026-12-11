"""Reconcile external review consumption during stopped restore."""

from label_restore import schema


def reconcile_reviews(stage, current, journal, store_id):
    """Restore tombstones without reactivating pending reviews."""
    table = "row_review_claims"
    staged_schema = schema(stage, table)
    current_schema = schema(current, table)
    journal_schema = schema(journal, "review_journal")
    if not staged_schema and not current_schema and not journal_schema:
        return
    if not journal_schema:
        raise ValueError("Review state requires its matching restore journal")

    claims = journal.execute(
        "SELECT nonce FROM review_journal WHERE store_id=? ORDER BY nonce", (store_id,)
    )
    if not staged_schema and not current_schema:
        if claims.fetchone() is not None:
            raise ValueError("Review journal has no matching claim schema")
        return

    if not staged_schema:
        stage.execute(current_schema[0])
    for db in (stage, current):
        if not schema(db, table):
            continue
        for nonce, in db.execute(
            "SELECT nonce FROM row_review_claims WHERE snapshot IS NULL"
        ):
            if journal.execute(
                "SELECT 1 FROM review_journal WHERE store_id=? AND nonce=?",
                (store_id, nonce),
            ).fetchone() is None:
                raise ValueError("Current review consumption needs recovery before restore")
    stage.execute("DELETE FROM row_review_claims WHERE snapshot IS NOT NULL")
    stage.executemany(
        "INSERT INTO row_review_claims VALUES (?, NULL, NULL, NULL) "
        "ON CONFLICT(nonce) DO NOTHING",
        claims,
    )
