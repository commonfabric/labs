//! Which requests open a parked space.

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use commonfabric_core_abi::{
        outcome_query::OutcomeQuery,
        resolve::Resolve,
        source::SourceMessage,
        space::{Review, invitation_arguments},
    };
    use commonfabric_core_exec::space_instance::{SpaceVerb, SpaceVerbId};
    use commonfabric_core_identity::SigningKey;
    use commonfabric_core_store::{
        binding::Store,
        members::{Role, Subject},
    };

    use super::super::{
        DeliveryQueue, Directory, Peer, SpaceId,
        fence::tests::Fixture,
        routing::{
            Admission,
            tests::{AuthorityCase, connect_as},
        },
    };
    use crate::{
        HostResult,
        http::socket::Request,
        lifecycle::{Deployment, Lease},
        protocol::{
            ClientMessage, Describe, EventMessage, ReadOptions, SubscribeMessage, ViewWindow,
        },
    };

    type Session = (Lease, Arc<Peer>, DeliveryQueue);

    const INVITATION: [u8; 16] = [8; 16];

    fn session(case: AuthorityCase, seed: u8) -> HostResult<Session> {
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        Ok(connect_as(&host, case, seed))
    }

    fn describe(space: SpaceId, instance: SpaceId) -> Request {
        Request::Describe(Describe {
            space,
            instance,
            request_id: 7,
        })
    }

    fn resolve(space: SpaceId, path: &str) -> Request {
        let address = format!("cf://localhost/{}/{path}", crate::auth::did(&space));
        let parsed = commonfabric_core_address::parse_strict(&address).unwrap();
        let resolve = Resolve {
            request_id: 7,
            address,
        };
        Request::Resolve(resolve, Some(parsed))
    }

    fn subscribe(space: SpaceId, instance: &[u8], view: u32, parameters: Vec<u8>) -> Request {
        let message = SubscribeMessage {
            sub_id: 1,
            request_id: 7,
            space: space.to_vec(),
            instance: instance.to_vec(),
            view,
            parameters,
            window: ViewWindow {
                cursor: vec![],
                count: 1,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        };
        let options = ReadOptions {
            once: true,
            ..Default::default()
        };
        Request::View(ClientMessage::Subscribe(message), options)
    }

    fn event(space: SpaceId, instance: SpaceId, handler: u32, arguments: Vec<u8>) -> Request {
        let message = EventMessage {
            space: space.to_vec(),
            instance: instance.to_vec(),
            handler,
            client_event_id: vec![9; 32],
            plan: None,
            created_at_ms: crate::lifecycle::now() as f64,
            arguments,
            evidence: None,
            session_values: vec![],
            owning_row: None,
            dependencies: vec![],
        };
        Request::View(ClientMessage::Event(message), Default::default())
    }

    /// The requests that a person can send to a space without knowing more than
    /// its identifiers.
    fn requests(space: SpaceId, instance: SpaceId) -> Vec<(&'static str, Request)> {
        let unknown = || invitation_arguments(SpaceVerb::Redeem(INVITATION, None)).unwrap();
        vec![
            ("describe", describe(space, instance)),
            (
                "review",
                Request::Review(Review {
                    space_id: space,
                    request_id: 7,
                    verb_id: 1,
                }),
            ),
            (
                "outcome",
                Request::Outcome(OutcomeQuery {
                    request_id: 7,
                    space_id: space,
                    target: [1; 32],
                    client_event_id: [1; 32],
                }),
            ),
            (
                "source",
                Request::Source(SourceMessage::FetchSource {
                    request_id: 7,
                    space: space.to_vec(),
                    plan_hash: [1; 32],
                }),
            ),
            ("subscribe", subscribe(space, &instance, 1, vec![])),
            ("releases", subscribe(space, &instance, 16, vec![0; 41])),
            ("preview", subscribe(space, &[], 5, unknown())),
            ("bad preview", subscribe(space, &[], 5, vec![1; 3])),
            ("event", event(space, instance, 1, vec![])),
            (
                "bad redemption",
                event(space, instance, SpaceVerbId::Redeem as u32, vec![1; 3]),
            ),
            ("resolve", resolve(space, "~space")),
            ("resolve releases", resolve(space, "~space/releases")),
        ]
    }

    async fn is_open(directory: &Directory, id: SpaceId) -> HostResult<bool> {
        Ok(directory.shared.turn(id).await?.slot.live.is_some())
    }

    /// Admits and dispatches `request` as a connection does after a restart of
    /// the server, which keeps no queue of a parked space.
    async fn answer(
        directory: &Directory,
        (_, peer, output): &mut Session,
        space: SpaceId,
        mut request: Request,
    ) -> HostResult<Vec<u8>> {
        let shared = &directory.shared;
        if !is_open(directory, space).await? {
            shared.ingress.lock().unwrap().remove(&space);
        }
        if let Some(admission) = shared.admit(peer, &mut request, true) {
            shared.dispatch(
                Some(shared.turn(space).await?),
                admission,
                peer,
                request,
                Default::default(),
                Default::default(),
            )?;
        }
        Ok(output.try_recv()?.0)
    }

    #[tokio::test]
    async fn a_request_without_access_leaves_a_parked_space_closed() -> HostResult<()> {
        let space = Fixture::new()?;
        let (directory, id, instance) = (&space.directory, space.id, space.instance);
        let mut outsider = session(AuthorityCase::Direct, 5)?;

        assert!(is_open(directory, id).await?);
        let mut answers = vec![];
        for (_, request) in requests(id, instance) {
            answers.push(answer(directory, &mut outsider, id, request).await?);
        }
        assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1);
        let mut opened = vec![];
        for ((name, request), expected) in requests(id, instance).into_iter().zip(&answers) {
            let reply = answer(directory, &mut outsider, id, request).await?;
            assert_eq!(&reply, expected, "{name}, while the space is parked");
            if is_open(directory, id).await? {
                opened.push(name);
                assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1);
            }
        }
        assert!(opened.is_empty(), "opened by {opened:?}");
        let unknown = [77; 32];
        for ((name, request), expected) in requests(unknown, instance).into_iter().zip(&answers) {
            let reply = answer(directory, &mut outsider, unknown, request).await?;
            assert_eq!(&reply, expected, "{name}, in a space that does not exist");
        }
        Ok(())
    }

    #[tokio::test]
    async fn looking_up_an_outcome_or_a_file_opens_no_space_without_access() -> HostResult<()> {
        let space = Fixture::new()?;
        let (directory, id) = (&space.directory, space.id);
        let (_lease, outsider, _output) = session(AuthorityCase::Direct, 5)?;
        let pool = crate::http::lookup_pool()?;
        let shared = &directory.shared;
        assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1);

        let query = OutcomeQuery {
            request_id: 7,
            space_id: id,
            target: [1; 32],
            client_event_id: [1; 32],
        };
        let mut admission = Admission::default();
        let turn = directory
            .outcome_turn(&pool, &outsider, &query, &mut admission, None)
            .await?;
        assert!(turn.slot.live.is_none());
        drop(turn);

        let recorded = directory
            .save_recorded(&pool, &outsider, None, id, &[9; 32])
            .await?;
        assert!(!recorded);
        assert!(!is_open(directory, id).await?);

        let turn = shared.turn(id).await?;
        let uploaded = shared.upload(turn, &outsider, "text/plain".into(), b"text");
        assert!(matches!(uploaded, Ok(None)));
        assert!(!is_open(directory, id).await?);
        Ok(())
    }

    #[tokio::test]
    async fn a_person_with_access_opens_a_parked_space() -> HostResult<()> {
        let mut space = Fixture::new()?;
        let grant = space.grant(5).await?;
        space.send(&grant).await?;
        let (directory, id, instance) = (&space.directory, space.id, space.instance);

        let member = session(AuthorityCase::Direct, 5)?;
        let owner = session(AuthorityCase::Direct, 2)?;
        let reads_for_owner = session(AuthorityCase::ReadsFor(2, id), 6)?;
        for (name, mut someone) in [
            ("member", member),
            ("owner", owner),
            ("reader for the owner", reads_for_owner),
        ] {
            assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1, "{name}");
            let reply = answer(directory, &mut someone, id, describe(id, instance)).await?;
            assert!(
                commonfabric_core_abi::describe::Described::decode(&reply).is_some(),
                "{name}"
            );
            assert!(is_open(directory, id).await?, "{name}");
        }

        // A role for everybody admits a person whom no entry names.
        assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1);
        let mut store = Store::open(space.file("data")?.join("space.sqlite"))?;
        store.set_member(Subject::Everyone, Some(Role::Reader))?;
        store.park()?;
        let mut anybody = session(AuthorityCase::Direct, 7)?;
        let reply = answer(directory, &mut anybody, id, describe(id, instance)).await?;
        assert!(commonfabric_core_abi::describe::Described::decode(&reply).is_some());
        assert!(is_open(directory, id).await?);
        Ok(())
    }

    #[tokio::test]
    async fn a_role_that_only_the_journal_holds_opens_a_parked_space() -> HostResult<()> {
        let mut space = Fixture::new()?;
        let grant = space.grant(5).await?;
        space.send(&grant).await?;
        let (directory, id, instance) = (&space.directory, space.id, space.instance);
        assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1);

        let mut member = session(AuthorityCase::Direct, 5)?;
        let db = rusqlite::Connection::open(space.file("data")?.join("space.sqlite"))?;
        let position: u64 =
            db.query_row("SELECT max(position) FROM authority_log", [], |r| r.get(0))?;
        for table in ["authority_log", "member_changes"] {
            let remove = format!("DELETE FROM {table} WHERE position=?");
            assert_eq!(db.execute(&remove, [position])?, 1, "{table}");
        }
        let member_key = member.1.session.principal.0;
        assert_eq!(
            db.execute("DELETE FROM members WHERE subject=?", [member_key])?,
            1
        );
        drop(db);

        let reply = answer(directory, &mut member, id, describe(id, instance)).await?;
        assert!(commonfabric_core_abi::describe::Described::decode(&reply).is_some());
        assert!(is_open(directory, id).await?);
        Ok(())
    }

    #[tokio::test]
    async fn files_that_cannot_be_read_leave_the_decision_to_opening() -> HostResult<()> {
        let space = Fixture::new()?;
        let (directory, id, instance) = (&space.directory, space.id, space.instance);
        let mut outsider = session(AuthorityCase::Direct, 5)?;
        assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1);
        let journal = space.file("restore")?;
        std::fs::rename(&journal, journal.with_extension("aside"))?;
        let failed = answer(directory, &mut outsider, id, describe(id, instance)).await;
        assert!(failed.is_err());
        Ok(())
    }
}
