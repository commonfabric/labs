//! Reads command evidence from the binary's stored turn.

impl super::support::World {
    /// The recorded subject of the command that started the only turn.
    pub fn command_subject(&self) -> String {
        let body: Vec<u8> = rusqlite::Connection::open(self.store())
            .unwrap()
            .query_row(
                "SELECT body FROM event WHERE kind = 'turn-started'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        let event: harness_records::Event = serde_json::from_slice(&body).unwrap();
        let harness_records::EventBody::TurnStarted(start) = event.body else {
            panic!("Expected a turn")
        };
        let evidence = start.parts[0]
            .raw
            .as_ref()
            .unwrap()
            .evidence
            .as_ref()
            .unwrap();
        evidence.influence.0.subject.clone()
    }
}
