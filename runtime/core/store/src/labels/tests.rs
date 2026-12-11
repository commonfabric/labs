use super::*;
use commonfabric_core_kernel::join_labels;

struct TempDb(std::path::PathBuf);

impl TempDb {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("crr-labels-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn open(&self) -> Connection {
        let connection = Connection::open(self.0.join("db.sqlite")).unwrap();
        connection
            .execute_batch(
                "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON;",
            )
            .unwrap();
        install_schema(&connection).unwrap();
        connection
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

fn labels() -> (Label, Label) {
    let witness = IntegrityAtom::PolicyCertified {
        policy_id: "reviewed".into(),
    };
    (
        Label {
            confidentiality: vec![vec![
                Atom::User("ada".into()),
                Atom::DisplayableToUser("ada".into()),
            ]],
            integrity: vec![witness.clone()],
        },
        Label {
            confidentiality: vec![vec![Atom::User("bea".into())]],
            integrity: vec![witness],
        },
    )
}

#[test]
fn dictionary_policy_grant_and_revocation_survive_a_real_reopen() {
    let scratch = TempDb::new();
    let (owner, other) = labels();
    let joined = join_labels(&owner, &other);
    let id = {
        let mut connection = scratch.open();
        let transaction = connection.transaction().unwrap();
        let owner_id = intern(&transaction, "main", &owner).unwrap();
        let id = intern(&transaction, "main", &joined).unwrap();
        let mut rearranged = joined.clone();
        rearranged.confidentiality.reverse();
        rearranged.confidentiality[1].reverse();
        assert_eq!(intern(&transaction, "main", &rearranged).unwrap(), id);
        declare_policy(&transaction, "main", "restricted", &id).unwrap();
        grant_display(&transaction, "main", "grant-1", "bea", "ada").unwrap();
        let dictionary = Dictionary::load(&transaction, "main").unwrap();
        assert_eq!(
            dictionary.position(),
            Position {
                policy: 1,
                grant: 1
            }
        );
        assert!(
            dictionary
                .confidentiality_flows_to(&owner_id, "restricted")
                .unwrap()
        );
        assert!(dictionary.can_display(&id, "bea", 10, Some(10)).unwrap());
        assert!(!dictionary.can_display(&id, "bea", 11, Some(10)).unwrap());
        assert!(!dictionary.can_display(&id, "other", 10, None).unwrap());
        assert!(matches!(
            dictionary.resolve(&LabelId::from_stored("main", 100, 100)),
            Err(Error::UnknownLabel)
        ));
        transaction.commit().unwrap();
        id
    };
    {
        let mut connection = scratch.open();
        let read = connection.transaction().unwrap();
        let dictionary = Dictionary::load(&read, "main").unwrap();
        assert_eq!(
            dictionary.position(),
            Position {
                policy: 1,
                grant: 1
            }
        );
        assert!(dictionary.can_display(&id, "bea", 10, None).unwrap());
        assert_eq!(dictionary.resolve(&id).unwrap().integrity, joined.integrity);
        read.commit().unwrap();
        let write = connection.transaction().unwrap();
        assert!(revoke_display(&write, "main", "grant-1").unwrap());
        assert!(!revoke_display(&write, "main", "grant-1").unwrap());
        write.commit().unwrap();
    }
    let mut connection = scratch.open();
    let read = connection.transaction().unwrap();
    let dictionary = Dictionary::load(&read, "main").unwrap();
    assert_eq!(
        dictionary.position(),
        Position {
            policy: 1,
            grant: 2
        }
    );
    assert!(!dictionary.can_display(&id, "bea", 10, None).unwrap());
    assert!(matches!(
        Dictionary::load(&read, "different-space")
            .unwrap()
            .resolve(&id),
        Err(Error::WrongSpace)
    ));
}

#[test]
fn rollback_keeps_the_first_labeled_row_and_evidence_absent_together() {
    let scratch = TempDb::new();
    let mut connection = scratch.open();
    connection
        .execute_batch("CREATE TABLE fixture_rows (label INTEGER NOT NULL);")
        .unwrap();
    let (label, _) = labels();
    let id = {
        let transaction = connection.transaction().unwrap();
        let id = intern(&transaction, "main", &label).unwrap();
        declare_policy(&transaction, "main", "restricted", &id).unwrap();
        grant_display(&transaction, "main", "grant-1", "bea", "ada").unwrap();
        transaction
            .execute(
                "INSERT INTO fixture_rows(label) VALUES(?)",
                [id.confidentiality],
            )
            .unwrap();
        transaction.rollback().unwrap();
        id
    };
    drop(connection);
    let mut connection = scratch.open();
    let transaction = connection.transaction().unwrap();
    let count: i64 = transaction
        .query_row("SELECT COUNT(*) FROM fixture_rows", [], |row| row.get(0))
        .unwrap();
    assert_eq!(count, 0);
    let dictionary = Dictionary::load(&transaction, "main").unwrap();
    assert_eq!(dictionary.position(), Position::default());
    assert!(matches!(dictionary.resolve(&id), Err(Error::UnknownLabel)));
    let mut invalid = label;
    invalid.confidentiality.push(vec![Atom::Expires(55)]);
    assert!(matches!(
        intern(&transaction, "main", &invalid),
        Err(Error::TemporalAtom)
    ));
}

#[test]
fn child_label_commit_checkpoint() {
    let Some(path) = std::env::var_os("CRR_LABEL_FAULT_DB_FOR_TESTING_ONLY") else {
        return;
    };
    let committed =
        std::env::var("CRR_LABEL_FAULT_AFTER_COMMIT_FOR_TESTING_ONLY").unwrap() == "yes";
    let mut connection = Connection::open(path).unwrap();
    connection
        .execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;")
        .unwrap();
    let tx = connection.transaction().unwrap();
    let (label, _) = labels();
    let id = intern(&tx, "main", &label).unwrap();
    declare_policy(&tx, "main", "restricted", &id).unwrap();
    grant_display(&tx, "main", "grant-1", "bea", "ada").unwrap();
    tx.execute(
        "INSERT INTO fixture_rows VALUES(?,?)",
        params![id.confidentiality, id.integrity],
    )
    .unwrap();
    if committed {
        tx.commit().unwrap();
    }
    // Leave recovery to the next process, including the uncommitted case.
    std::process::exit(91);
}

#[test]
fn process_exit_keeps_row_and_label_facts_atomic_on_reopen() {
    for committed in [false, true] {
        let scratch = TempDb::new();
        {
            let connection = scratch.open();
            connection.execute_batch(
                "CREATE TABLE fixture_rows (confidentiality INTEGER NOT NULL, integrity INTEGER NOT NULL);",
            ).unwrap();
        }
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "labels::tests::child_label_commit_checkpoint"])
            .env(
                "CRR_LABEL_FAULT_DB_FOR_TESTING_ONLY",
                scratch.0.join("db.sqlite"),
            )
            .env(
                "CRR_LABEL_FAULT_AFTER_COMMIT_FOR_TESTING_ONLY",
                if committed { "yes" } else { "no" },
            )
            .output()
            .unwrap();
        assert_eq!(child.status.code(), Some(91), "{child:?}");
        let mut connection = scratch.open();
        let tx = connection.transaction().unwrap();
        let row = tx
            .query_row(
                "SELECT confidentiality,integrity FROM fixture_rows",
                [],
                |row| Ok(LabelId::from_stored("main", row.get(0)?, row.get(1)?)),
            )
            .optional()
            .unwrap();
        let dictionary = Dictionary::load(&tx, "main").unwrap();
        match (committed, row) {
            (true, Some(id)) => {
                assert!(dictionary.can_display(&id, "bea", 1, None).unwrap());
                assert!(
                    dictionary
                        .confidentiality_flows_to(&id, "restricted")
                        .unwrap()
                );
                assert_eq!(
                    dictionary.position(),
                    Position {
                        policy: 1,
                        grant: 1
                    }
                );
            }
            (false, None) => {
                assert_eq!(dictionary.position(), Position::default());
                assert!(matches!(
                    dictionary.resolve(&LabelId::from_stored("main", 1, 1)),
                    Err(Error::UnknownLabel)
                ));
            }
            other => panic!("row recovery disagrees with commit position: {other:?}"),
        }
    }
}

#[test]
fn refused_and_missing_rows_have_the_same_observation_without_reading_payload() {
    let mut db = Connection::open_in_memory().unwrap();
    install_schema(&db).unwrap();
    let tx = db.transaction().unwrap();
    let (label, _) = labels();
    let id = intern(&tx, "main", &label).unwrap();
    let unknown = LabelId::from_stored("main", 30, 30);
    let present =
        |actor, label, payload| read_authorized(&tx, "main", actor, 0, label, payload).unwrap();
    let unreadable = || -> Result<&'static str> { panic!("unauthorized payload was evaluated") };
    assert_eq!(
        present("unknown", Some((&id, None)), unreadable),
        Disclosure::Withheld
    );
    assert_eq!(
        present("unknown", Some((&unknown, None)), unreadable),
        Disclosure::Withheld
    );
    assert_eq!(present("unknown", None, unreadable), Disclosure::Withheld);
    assert_eq!(
        read_authorized(&tx, "main", "ada", 0, Some((&id, None)), || Ok("visible")).unwrap(),
        Disclosure::Visible("visible")
    );
}

#[test]
fn decoding_an_integrity_witness_refuses_unknown_fields() {
    use commonfabric_core_kernel::IntegrityAtom;
    let missing = r#"{"authored_by":{"sender":"ada"}}"#;
    assert_eq!(
        serde_json::from_str::<IntegrityAtom>(missing).unwrap(),
        IntegrityAtom::AuthoredBy {
            sender: "ada".into(),
            message_id: None
        },
    );
    let misspelled = r#"{"authored_by":{"sender":"ada","message_i_d":"wrong"}}"#;
    assert!(serde_json::from_str::<IntegrityAtom>(misspelled).is_err());
    let unknown = r#"{"policy_certified":{"policy_id":"local","scope":"wider"}}"#;
    assert!(serde_json::from_str::<IntegrityAtom>(unknown).is_err());
}
