//! Counts what the server does again each time a person opens the same page, and
//! checks that a session which has opened one is refused once its authority ends.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

use commonfabric_core_abi::{describe::Describe, session::Closing};
use commonfabric_core_server::directory::measurement::{OBSERVER, Observation};

use super::{
    refused_plans::PAGE,
    socket::{get, hex},
    *,
};

/// The variable that marks the process which runs only the counting test.
const CHILD: &str = "CF_OPENING_CHILD";

/// Registrations read, locks parsed and descriptions signed.
static WORK: [AtomicUsize; 3] = [const { AtomicUsize::new(0) }; 3];

fn count(event: Observation) {
    let kind = match event {
        Observation::RegistrationRead => 0,
        Observation::LockParsed => 1,
        Observation::DescriptionSigned => 2,
        _ => return,
    };
    WORK[kind].fetch_add(1, Relaxed);
}

/// A page in a space of person 1, whose home is on the same server, and a
/// device that represents the person.
struct Opened {
    server: Server,
    owner: Socket,
    home: Space,
    page: Space,
    view: u32,
    link: Delegation,
}

impl Opened {
    async fn start(dir: &Path) -> Self {
        let server = Server::configured(dir, 99, SessionConfig::default()).await;
        let mut owner = server.connect(1).await;
        let start = now() / 1000 * 1000;
        let home = (id(1), create(&mut owner, &genesis(1, 1, start)).await);
        let modules = [("main.tsx", PAGE)];
        let bindings = |_: &commonfabric_core_compiler::PlanLock| [].into();
        let (frame, lock, space) =
            install_instance_of(&server, 1, 10, "main.tsx", &modules, bindings, true).await;
        let Value::Bytes(root) = result(&frame) else {
            panic!("{frame:?}")
        };
        let device = Delegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(key(99).did().clone()),
            Kind::Represents,
            Scope::ALL,
            start,
            Some(start + 86_400_000),
        );
        Self {
            server,
            owner,
            home,
            page: (space.0, root.as_slice().try_into().unwrap()),
            view: lock.views.active["entry#Page.[UI]"],
            link: device.unwrap(),
        }
    }

    async fn session(&self) -> (Socket, Control) {
        self.server.open(2, vec![self.link.encode().unwrap()]).await
    }

    fn describe(&self) -> Vec<u8> {
        let request = Describe {
            space: self.page.0,
            instance: self.page.1,
            request_id: 1,
        };
        request.encode().unwrap()
    }

    /// Makes the requests of a browser that opens the page.
    async fn open(&self) -> Socket {
        let (status, _) = get(self.server.addr, "/.well-known/cf-server").await;
        assert_eq!(status, 200);
        let (mut tab, reply) = self.session().await;
        assert!(matches!(reply, Control::Welcome { .. }), "{reply:?}");
        let address = format!(
            "cf://{}/{}/cfrow1:{}",
            self.server.addr,
            did(&self.page.0),
            hex(&self.page.1)
        );
        let found = lookup_address(&mut tab, address).await;
        assert!(matches!(found, Resolved::Found { .. }), "{found:?}");
        let description = exchange(&mut tab, self.describe()).await;
        assert!(Described::decode(&description).is_some());
        subscribe(&mut tab, self.page, self.view).await;
        tab
    }
}

/// The counters belong to the process, so the test counts in a process that
/// runs nothing else.
#[tokio::test]
async fn an_opening_reads_a_homes_record_once_for_each_request_and_parses_no_lock() {
    if std::env::var_os(CHILD).is_none() {
        let thread = std::thread::current();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", thread.name().unwrap(), "--nocapture"])
            .env(CHILD, "1")
            .status();
        assert!(child.unwrap().success());
        return;
    }
    assert!(OBSERVER.set(count).is_ok());
    let dir = tempfile::tempdir().unwrap();
    let opened = Opened::start(dir.path()).await;
    let mut counts = vec![];
    for _ in 0..5 {
        drop(opened.open().await);
        counts.push(WORK.each_ref().map(|count| count.swap(0, Relaxed)));
    }
    eprintln!("{counts:?}");
    assert_eq!(counts[2..], [[0, 0, 0]; 3]);
    opened.server.stop().await;
}

/// How the authority of a device ends.
#[derive(Clone, Copy, Debug)]
enum End {
    SignOut,
    DeletedHome,
}

#[tokio::test]
async fn a_device_that_opened_a_page_is_refused_after_a_sign_out_and_without_the_home() {
    for end in [End::SignOut, End::DeletedHome] {
        let dir = tempfile::tempdir().unwrap();
        let mut opened = Opened::start(dir.path()).await;
        let mut tab = opened.open().await;
        match end {
            End::SignOut => {
                let proof = commonfabric_core_identity::Revocation::sign(
                    &key(1),
                    key(1).did().clone(),
                    Target::Id(opened.link.id),
                );
                let proof = Value::Bytes(proof.unwrap().encode().unwrap());
                let args = arguments(&[(1, proof)].into()).unwrap();
                let revoke = event(opened.home, 7, SpaceVerbId::RevokeDelegation, args, None);
                let reply = invoke(&mut opened.owner, revoke).await;
                assert!(matches!(reply.outcomes[0].kind, Outcome::Committed { .. }));
            }
            End::DeletedHome => {
                let delete = SpaceVerb::Delete(opened.home.0);
                commit(&mut opened.owner, opened.home, 7, delete).await;
            }
        }
        // The server can have closed the session already.
        let request = Message::Binary(opened.describe().into());
        let _ = tab.send(request).await;
        let closing = Control::decode(&receive(&mut tab).await);
        assert!(
            matches!(
                closing,
                Some(Control::Closing {
                    reason: Closing::Authority,
                    ..
                })
            ),
            "{end:?}: {closing:?}"
        );
        let (_, reply) = opened.session().await;
        assert!(
            matches!(reply, Control::Refused { .. }),
            "{end:?}: {reply:?}"
        );
        opened.server.stop().await;
    }
}
