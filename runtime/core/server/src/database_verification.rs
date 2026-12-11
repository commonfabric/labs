//! Checks a committed database image without opening the writer or changing schema.

use std::path::Path;

use rusqlite::{Connection, OpenFlags};

pub(crate) fn verify(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let mut db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    commonfabric_core_store::search::register(&db)?;
    let tx = db.transaction()?;
    {
        let mut check = tx.prepare("PRAGMA integrity_check")?;
        let mut results = check.query_map([], |row| row.get::<_, String>(0))?;
        if results.next().transpose()?.as_deref() != Some("ok") || results.next().is_some() {
            return Err("Database integrity check failed".into());
        }
    }
    {
        let mut check = tx.prepare("PRAGMA foreign_key_check")?;
        if check.query([])?.next()?.is_some() {
            return Err("Broken row store references".into());
        }
    }
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Scratch(std::path::PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn check_needs_the_registered_tokenizer_and_refuses_broken_references() {
        let directory = std::env::temp_dir().join(format!("row-check-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&directory).unwrap();
        let scratch = Scratch(directory);
        let path = scratch.0.join("check.sqlite");
        let mut db = Connection::open(&path).unwrap();
        commonfabric_core_store::search::register(&db).unwrap();
        let tx = db.transaction().unwrap();
        use commonfabric_core_store::search::{Document, install, put};
        install(&tx).unwrap();
        put(
            &tx,
            Document {
                key: "example",
                class: 1,
                position: 0,
                title: "test",
                body: "fixture",
            },
        )
        .unwrap();
        tx.commit().unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys=OFF;
             CREATE TABLE parent(id INTEGER PRIMARY KEY);
             CREATE TABLE child(parent REFERENCES parent(id));",
        )
        .unwrap();

        let plain = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let error = plain
            .query_row("SELECT count(*) FROM row_topic_fts", [], |row| {
                row.get::<_, i64>(0)
            })
            .unwrap_err();
        assert!(error.to_string().contains("no such tokenizer"), "{error}");
        let raw_check =
            plain.query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0));
        eprintln!(
            "Unregistered SQLite {} integrity check: {raw_check:?}",
            rusqlite::version()
        );
        if let Err(error) = raw_check {
            assert!(error.to_string().contains("no such tokenizer"), "{error}");
        } else {
            assert_eq!(raw_check.unwrap(), "ok");
        }
        drop(plain);

        let before = std::fs::read(&path).unwrap();
        verify(&path).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), before);
        db.execute("INSERT INTO child VALUES(1)", []).unwrap();
        assert_eq!(
            verify(&path).unwrap_err().to_string(),
            "Broken row store references",
        );
        let invalid = scratch.0.join("invalid.sqlite");
        std::fs::write(&invalid, b"not a database").unwrap();
        assert!(verify(&invalid).is_err());
        let missing = scratch.0.join("missing.sqlite");
        assert!(verify(&missing).is_err());
        assert!(!missing.exists());
    }
}
