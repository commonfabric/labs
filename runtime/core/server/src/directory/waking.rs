//! Opens a parked space for the requests of people who may have access to it.
//!
//! Opening a space loads its rows and starts the work that waits there. The
//! files of a parked space say who its members are, so a request that the space
//! would refuse gets its answer without that (SERVER-30).

use commonfabric_core_abi::space::{preview, space_verb};
use commonfabric_core_address::Entity;
use commonfabric_core_exec::space_instance::{SpaceVerb, SpaceVerbId};
use rusqlite::params;

use super::{Peer, Shared, SpaceId, create::SpaceSlot, layout, restore};
use crate::{HostResult, http::socket::Request, protocol::ClientMessage};

/// What a request can use in a space where its session has no role.
enum Open {
    Nothing,

    /// The invitation with this identifier.
    Invitation([u8; 16]),

    /// The releases that the space publishes for everybody.
    Releases,
}

impl Open {
    fn of(request: Option<&Request>, root: SpaceId) -> Self {
        // Admission replaces the arguments with the identifier of the
        // invitation. It refuses those that name none, also after a wake.
        let invitation = |arguments: &[u8], read: Option<[u8; 16]>| {
            let id = arguments.try_into().ok().or(read);
            id.map_or(Self::Nothing, Self::Invitation)
        };
        match request {
            Some(Request::View(ClientMessage::Subscribe(m), options)) => match m.view {
                5 if options.once && (m.instance.is_empty() || m.instance == root) => {
                    invitation(&m.parameters, preview(&m.parameters).map(|(id, _)| id))
                }
                16 if options.page.is_none() && m.instance == root => Self::Releases,
                _ => Self::Nothing,
            },
            Some(Request::View(ClientMessage::Event(m), _))
                if m.handler == SpaceVerbId::Redeem as u32 && m.instance == root =>
            {
                let read = match space_verb(m.handler, &m.arguments) {
                    Some(SpaceVerb::Redeem(id, _)) => Some(id),
                    _ => None,
                };
                invitation(&m.arguments, read)
            }
            Some(Request::Resolve(_, Some(address)))
                if address.entity() == Some(&Entity::SpaceInstance)
                    && address.tokens() == ["releases"] =>
            {
                Self::Releases
            }
            _ => Self::Nothing,
        }
    }
}

impl Shared {
    /// Opens the space `id` for a request of `peer`, or returns `false` if it is
    /// parked and would refuse the request. Its slot then looks to the caller
    /// like that of a space that does not exist, and gives the same answer.
    pub(super) fn wake_as(
        &self,
        slot: &mut SpaceSlot,
        id: SpaceId,
        peer: &Peer,
        request: Option<&Request>,
    ) -> HostResult<bool> {
        if let Some(root) = slot.parked(self, id)?
            // Files that cannot be read decide nothing. Opening the space
            // finds out what is wrong with them.
            && self.refuses(id, peer, Open::of(request, root)).unwrap_or(false)
        {
            return Ok(false);
        }
        slot.wake(self, id)?;
        Ok(true)
    }

    /// Whether the files of the parked space `id` show that `peer` has no role
    /// in it and cannot use `open` either. The space itself decides about
    /// everything else, such as an invitation that has expired.
    fn refuses(&self, id: SpaceId, peer: &Peer, open: Open) -> HostResult<bool> {
        if !peer.active() || !peer.verified.covers(&id) {
            return Ok(true);
        }
        let root = self.space_root(id);
        let data = layout::locate(&root.join("data"), id)?;
        let db = restore::reader(&data.join("space.sqlite"))?;
        let actor = peer.session.principal;
        // A session can read for another person than the one it acts for.
        let reader = peer.verified.reader(&id).unwrap_or(actor);
        // The entry without a subject is for everybody.
        let member: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM members WHERE subject IN (?,?,x''))",
            params![actor.0, reader.0],
            |row| row.get(0),
        )?;
        let open = match open {
            _ if member => true,
            Open::Nothing => false,
            Open::Invitation(invitation) => db.query_row(
                "SELECT EXISTS(SELECT 1 FROM invitations WHERE id=?)",
                [invitation],
                |row| row.get(0),
            )?,
            Open::Releases => db.query_row(
                "SELECT EXISTS(SELECT 1 FROM publications WHERE NOT members_only)",
                [],
                |row| row.get(0),
            )?,
        };
        if open {
            return Ok(false);
        }
        // A database that lost its last changes of membership can lack a role.
        // Opening the space takes them from the journal.
        let known: u64 = db.query_row(
            "SELECT coalesce(max(position),0) FROM authority_log",
            [],
            |row| row.get(0),
        )?;
        let journal = layout::locate(&root.join("restore"), id)?;
        Ok(restore::authority_position(&journal)? <= known)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use commonfabric_core_abi::{
        administration::Options,
        outcome_query::OutcomeQuery,
        resolve::Resolve,
        source::SourceMessage,
        space::{Review, invitation_arguments},
    };
    use commonfabric_core_exec::space_instance::{Invite, SpaceVerb, SpaceVerbId};
    use commonfabric_core_identity::SigningKey;
    use commonfabric_core_store::{
        binding::Store,
        members::{Role, Subject},
    };

    use rusqlite::params;

    use super::super::{
        DeliveryQueue, Directory, Peer, SpaceId,
        fence::tests::Fixture,
        files::Location,
        routing::{
            Admission,
            tests::{AuthorityCase, connect_as},
        },
    };
    use super::Open;
    use crate::{
        HostResult,
        http::socket::Request,
        lifecycle::{Deployment, Lease},
        protocol::{
            ClientMessage, Describe, EventMessage, Outcome, ReadOptions, Refusal, RefusalMessage,
            ServerMessage, SubscribeMessage, ViewWindow,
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
            statement: vec![],
        };
        Request::View(ClientMessage::Event(message), Default::default())
    }

    /// The parameters of a view that takes one identifier.
    fn parameters(id: &[u8]) -> Vec<u8> {
        let mut bytes = 1u32.to_le_bytes().to_vec();
        bytes.push(5);
        bytes.extend((id.len() as u32).to_le_bytes());
        bytes.extend(id);
        bytes
    }

    fn redeem(space: SpaceId, instance: SpaceId) -> Request {
        let arguments = invitation_arguments(SpaceVerb::Redeem(INVITATION, None)).unwrap();
        event(space, instance, SpaceVerbId::Redeem as u32, arguments)
    }

    /// The requests that a person can send to a space without knowing more than
    /// its identifiers.
    fn requests(space: SpaceId, instance: SpaceId) -> Vec<(&'static str, Request)> {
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
            (
                "releases",
                subscribe(space, &instance, 16, parameters(&[4; 32])),
            ),
            ("preview", subscribe(space, &[], 5, parameters(&INVITATION))),
            ("bad preview", subscribe(space, &[], 5, vec![1; 3])),
            ("event", event(space, instance, 1, vec![])),
            ("redemption", redeem(space, instance)),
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
        if let Some(admission) = shared.admit(peer, &mut request, true, None) {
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
    async fn no_other_way_to_read_opens_a_space_without_access() -> HostResult<()> {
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
        assert!(!shared.may_download(turn, &outsider)?);
        assert!(!is_open(directory, id).await?);

        let turn = shared.turn(id).await?;
        let uploaded = shared.upload(turn, &outsider, "text/plain".into(), b"text", false);
        assert!(matches!(uploaded, Ok(None)));
        assert!(!is_open(directory, id).await?);

        let at = Location {
            instance: space.instance,
            view: 1,
            row: [1; 32],
            column: 1,
            path: vec![],
            file: None,
        };
        let file = shared.read_file(&pool, id, outsider.clone(), at).await;
        assert!(file.is_none());
        assert!(!is_open(directory, id).await?);

        let mut turn = shared.turn(id).await?;
        let read = shared.read_source(&mut turn, &outsider, &[], |_| ())?;
        assert!(read.is_none() && turn.slot.live.is_none());

        // The address that a page asks for first.
        assert!(shared.bootstrap(turn, &outsider).is_none());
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
    async fn an_invitation_and_a_publication_open_a_parked_space() -> HostResult<()> {
        let space = Fixture::new()?;
        let (directory, id, instance) = (&space.directory, space.id, space.instance);
        let (_lease, guest, _output) = session(AuthorityCase::Direct, 5)?;
        assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1);
        let uses = [
            ("preview", subscribe(id, &[], 5, parameters(&INVITATION))),
            ("redemption", redeem(id, instance)),
            ("releases", subscribe(id, &instance, 16, vec![])),
            ("address of releases", resolve(id, "~space/releases")),
        ];
        let refused = || -> HostResult<Vec<&'static str>> {
            let mut names = vec![];
            for (name, request) in &uses {
                if directory
                    .shared
                    .refuses(id, &guest, Open::of(Some(request), instance))?
                {
                    names.push(*name);
                }
            }
            Ok(names)
        };
        assert_eq!(refused()?.len(), uses.len());

        let db = rusqlite::Connection::open(space.file("data")?.join("space.sqlite"))?;
        db.execute(
            "INSERT INTO invitations(id,space,role,addressee,max_uses,expires_at_ms,note,
                issuer,created_at_position) VALUES(?,?,1,?,1,0,'',?,1)",
            params![INVITATION, id, guest.session.principal.0, [2u8; 32]],
        )?;
        assert_eq!(refused()?, ["releases", "address of releases"]);

        // Members alone can read a release that is published for members.
        db.execute(
            "INSERT INTO publications VALUES(?,?,1,0,x'',x'')",
            params![[3u8; 32], [2u8; 32]],
        )?;
        assert_eq!(refused()?, ["releases", "address of releases"]);
        db.execute("UPDATE publications SET members_only=0", [])?;
        assert_eq!(refused()?, [""; 0]);

        directory.shared.dispatch(
            Some(directory.shared.turn(id).await?),
            Admission::default(),
            &guest,
            subscribe(id, &instance, 16, vec![]),
            Options {
                branch: Some(1),
                ..Default::default()
            },
            Default::default(),
        )?;
        assert!(!is_open(directory, id).await?);

        let mut page = subscribe(id, &instance, 16, vec![]);
        let Request::View(_, options) = &mut page else {
            unreachable!()
        };
        options.page = Some(Default::default());
        let mut turn = directory.shared.turn(id).await?;
        assert!(
            !directory
                .shared
                .wake_as(&mut turn.slot, id, &guest, Some(&page))?
        );
        assert!(turn.slot.live.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn a_guest_uses_an_invitation_to_a_parked_space() -> HostResult<()> {
        let mut space = Fixture::new()?;
        let mut guest = session(AuthorityCase::Direct, 5)?;
        let invite = space
            .event(
                5,
                SpaceVerb::Invite(Invite {
                    id: INVITATION,
                    role: Role::Reader,
                    addressee: Some(guest.1.session.principal),
                    secret: None,
                    max_uses: 1,
                    expires_at_ms: crate::lifecycle::now() as i64 + 3_600_000,
                    note: "",
                    space_name: None,
                    inviter_name: None,
                }),
            )
            .await?;
        let sent = space.send(&invite).await?;
        assert!(matches!(sent, Outcome::Committed { .. }), "{sent:?}");
        let (directory, id, instance) = (&space.directory, space.id, space.instance);

        // The server keeps the queue of a space that parks within a second of
        // its last event. Admission then reads the invitation before the wake.
        let shared = &directory.shared;
        for queued in [true, false] {
            assert!(shared.ingress.lock().unwrap().contains_key(&id));
            assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1);
            if queued {
                let queue = crate::directory::routing::Ingress::new(instance, &shared.policy);
                shared.ingress.lock().unwrap().insert(id, queue);
            } else {
                shared.ingress.lock().unwrap().remove(&id);
            }
            let mut preview = subscribe(id, &[], 5, parameters(&INVITATION));
            let admission = shared.admit(&guest.1, &mut preview, true, None).unwrap();
            let turn = shared.turn(id).await?;
            shared.dispatch(
                Some(turn),
                admission,
                &guest.1,
                preview,
                Default::default(),
                Default::default(),
            )?;
            let reply = ServerMessage::decode(&guest.2.try_recv()?.0)?;
            assert!(matches!(reply, ServerMessage::First(_)), "{reply:?}");
        }

        assert_eq!(directory.park_idle(std::time::Duration::ZERO)?, 1);
        answer(directory, &mut guest, id, redeem(id, instance)).await?;
        let reply = answer(directory, &mut guest, id, describe(id, instance)).await?;
        assert!(commonfabric_core_abi::describe::Described::decode(&reply).is_some());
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
        let reply = answer(directory, &mut outsider, id, describe(id, instance)).await?;
        assert!(matches!(
            ServerMessage::decode(&reply)?,
            ServerMessage::Refusal(RefusalMessage {
                reason: Refusal::Busy { .. },
                ..
            })
        ));
        assert!(directory.shared.turn(id).await?.slot.fenced());
        Ok(())
    }
}
