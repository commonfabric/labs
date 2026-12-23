//! A person can tap again before the outcome of the first tap is known, and
//! not every outcome says that the action took effect. These tests script the
//! answers of a server and count the events that it receives.
use super::*;
use std::{cell::RefCell, collections::VecDeque, rc::Rc, time::Duration};
use tokio::sync::Semaphore;

#[derive(Clone)]
struct Server(Rc<Script>);

struct Script {
    sent: RefCell<Vec<Id>>,
    asked: RefCell<Vec<Id>>,
    answers: RefCell<VecDeque<Result<J>>>,
    // Each permit lets the server answer one question about an outcome.
    outcomes: Semaphore,
}

impl Server {
    fn new(answers: impl IntoIterator<Item = Result<J>>) -> Self {
        Self(Rc::new(Script {
            sent: RefCell::default(),
            asked: RefCell::default(),
            answers: RefCell::new(answers.into_iter().collect()),
            outcomes: Semaphore::new(0),
        }))
    }

    fn sent(&self) -> Vec<Id> {
        self.0.sent.borrow().clone()
    }

    fn answer(&self) -> Result<J> {
        self.0.answers.borrow_mut().pop_front().unwrap()
    }
}

impl Backend for Server {
    type Feed = Option<J>;

    async fn follow(&mut self, _: &Address, _: u64, _: &J) -> Result<Self::Feed> {
        let button = json!({"0":r#"{"verb":"send","args":{}}"#,"1":false,"2":"send",
                            "3":"android-button","4":2,"5":"","6":"Send","7":0});
        Ok(Some(
            json!({"status":"first","edits":[{"op":"update","removed":[],"fields":{"0":button}}]}),
        ))
    }

    async fn next(&mut self, feed: &mut Self::Feed) -> Result<(J, Status)> {
        match feed.take() {
            Some(packet) => Ok((packet, Status::Current)),
            None => std::future::pending().await,
        }
    }

    async fn unfollow(&mut self, _: Self::Feed) -> Result<()> {
        Ok(())
    }

    async fn call(&mut self, _: &Address, _: J, id: Id) -> Result<J> {
        self.0.sent.borrow_mut().push(id);
        self.answer()
    }

    async fn mounted_gesture(&mut self, _: &Address, id: Id, _: &J, _: &J) -> Result<J> {
        self.0.sent.borrow_mut().push(id);
        self.answer()
    }

    async fn replay(&mut self, id: Id) -> Result<J> {
        self.0.outcomes.acquire().await?.forget();
        self.0.asked.borrow_mut().push(id);
        self.answer()
    }
}

struct Person {
    events: channel::Sender<J>,
    frames: Frames,
}

impl Person {
    fn mount() -> Result<(Mount, frames::Publisher, Self)> {
        let did = SigningKey::from_seed(&[7; 32]).did().to_string();
        let view = format!("cf://localhost/{did}/~root/view");
        let verb = format!("cf://localhost/{did}/~root/send");
        let pin = json!({"slot":"[UI.android]","follow":view,"verbs":{"send":verb}});
        let (events, input) = channel::channel(8);
        let (output, frames) = frames::channel();
        Ok((Mount::new(pin, input, 0), output, Self { events, frames }))
    }

    async fn look(&self) -> Result<J> {
        let read = async {
            loop {
                if let Ok(frame) = self.frames.try_recv() {
                    return frame;
                }
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
        };
        Ok(tokio::time::timeout(Duration::from_secs(20), read).await?)
    }

    async fn tap(&self, frame: &J) -> Result<J> {
        let action = &frame["root"]["action"];
        self.events
            .send(json!({"action":action,"value":0,"text":""}))
            .await?;
        self.look().await
    }
}

fn busy() -> Result<J> {
    Ok(json!({"status":"busy","retry_after_ms":1}))
}

#[tokio::test(flavor = "current_thread")]
async fn a_second_tap_waits_for_the_outcome_of_a_busy_action() -> Result<()> {
    let committed = || Ok(json!({"status":"committed"}));
    let server = Server::new([busy(), busy(), committed(), committed()]);
    let (mut mount, output, person) = Person::mount()?;
    let drive = mount.drive(server.clone(), &output, None);
    let tapping = async {
        let first = person.look().await?;
        let waiting = person.tap(&first).await?;
        let repeated = person.tap(&waiting).await?;
        let sent = server.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(waiting["actionError"], CHECKING);
        assert_eq!(repeated["actionError"], CHECKING);

        server.0.outcomes.add_permits(2);
        let settled = person.look().await?;
        assert_eq!(*server.0.asked.borrow(), [sent[0], sent[0]]);
        assert!(settled.get("actionError").is_none());
        assert_ne!(settled["root"]["action"], first["root"]["action"]);

        person
            .events
            .send(json!({"action":settled["root"]["action"],"value":0,"text":""}))
            .await?;
        drop(person);
        Result::Ok(())
    };
    let (driven, tapped) = tokio::join!(drive, tapping);
    tapped?;
    driven?;
    let sent = server.sent();
    assert_eq!(sent.len(), 2);
    assert_ne!(sent[0], sent[1]);
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn a_repeated_tap_is_sent_once_the_first_did_not_run() -> Result<()> {
    let server = Server::new([
        busy(),
        Ok(json!({"status":"fresh-gesture-required"})),
        Ok(json!({"status":"refused"})),
    ]);
    let (mut mount, output, person) = Person::mount()?;
    let drive = mount.drive(server.clone(), &output, None);
    let tapping = async {
        let first = person.look().await?;
        person.tap(&first).await?;
        server.0.outcomes.add_permits(1);
        let settled = person.look().await?;
        assert_eq!(settled["actionError"], NOT_RUN);
        assert_eq!(settled["root"], first["root"]);
        let refused = person.tap(&settled).await?;
        assert_eq!(refused["actionError"], "Action refused");
        drop(person);
        Result::Ok(())
    };
    let (driven, tapped) = tokio::join!(drive, tapping);
    tapped?;
    driven?;
    let sent = server.sent();
    assert_eq!(sent.len(), 2);
    assert_ne!(sent[0], sent[1]);
    assert_eq!(*server.0.asked.borrow(), [sent[0]]);
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn a_new_connection_settles_the_action_that_the_last_one_sent() -> Result<()> {
    let lost = io::Error::from(io::ErrorKind::ConnectionReset);
    let before = Server::new([Err(lost.into())]);
    let after = Server::new([Ok(json!({"status":"unknowable"}))]);
    let (mut mount, output, person) = Person::mount()?;
    let drive = async {
        let error = mount
            .drive(before.clone(), &output, None)
            .await
            .unwrap_err();
        assert!(ClientError::classify(error).is_unreachable());
        mount.drive(after.clone(), &output, None).await
    };
    let tapping = async {
        let first = person.look().await?;
        let waiting = person.tap(&first).await?;
        assert_eq!(waiting["actionError"], CHECKING);
        assert_eq!(person.tap(&waiting).await?["actionError"], CHECKING);
        assert!(after.sent().is_empty());
        after.0.outcomes.add_permits(1);
        assert_eq!(person.look().await?["actionError"], UNKNOWN);
        drop(person);
        Result::Ok(())
    };
    let (driven, tapped) = tokio::join!(drive, tapping);
    tapped?;
    driven?;
    assert!(after.sent().is_empty());
    assert_eq!(*after.0.asked.borrow(), before.sent());
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn a_view_stays_open_and_says_what_happened_to_each_action() -> Result<()> {
    let told = [
        (json!({"status":"undisclosed"}), RECEIVED),
        (json!({"status":"fault"}), FAILED),
        (json!({"status":"plan-changed"}), NOT_APPLIED),
    ];
    let server = Server::new(told.iter().map(|(reply, _)| Ok(reply.clone())));
    let (mut mount, output, person) = Person::mount()?;
    let drive = mount.drive(server.clone(), &output, None);
    let tapping = async {
        let mut frame = person.look().await?;
        for (count, (reply, text)) in told.iter().enumerate() {
            frame = person.tap(&frame).await?;
            assert_eq!(frame["actionError"], *text, "{reply}");
            assert_eq!(frame["status"], "current");
            assert_eq!(server.sent().len(), count + 1);
        }
        drop(person);
        Result::Ok(())
    };
    let (driven, tapped) = tokio::join!(drive, tapping);
    tapped?;
    driven?;
    assert!(server.0.asked.borrow().is_empty());
    Ok(())
}
