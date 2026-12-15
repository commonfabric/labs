//! Checks the mail workload's generator and its hand-written floor.

#![cfg(not(target_arch = "wasm32"))]

#[path = "floor.rs"]
mod floor;
#[path = "generate.rs"]
mod generate;

use generate::{Generator, Message, Shape};

#[test]
fn generator_repeats_for_a_seed() {
    let first = Generator::new(Shape::default())
        .take(50)
        .collect::<Vec<_>>();
    let again = Generator::new(Shape::default())
        .take(50)
        .collect::<Vec<_>>();
    for (a, b) in first.iter().zip(&again) {
        assert_eq!((&a.key, &a.body, &a.subject), (&b.key, &b.body, &b.subject));
        assert_eq!((a.conversation, a.sent_at), (b.conversation, b.sent_at));
    }
    assert!(
        first
            .windows(2)
            .all(|pair| pair[0].sent_at < pair[1].sent_at)
    );
    assert!(
        first
            .iter()
            .all(|m| m.body.ends_with(&Message::rare_token(m.ordinal)))
    );
}

#[test]
fn header_only_message_keeps_its_rare_token() {
    let shape = Shape {
        body_bytes: 0,
        ..Shape::default()
    };
    let message = Generator::new(shape).nth(4).unwrap();
    assert_eq!(message.body, Message::rare_token(5));
    assert!(message.snippet.len() <= 200);
    assert_eq!(
        message.text_bytes(),
        message.body.len() + message.snippet.len() + message.subject.len() + message.sender.len()
    );
    assert_eq!(
        message.conversation_name(),
        format!("c{}", message.conversation)
    );
}

#[test]
fn capped_body_ends_in_its_rare_token_as_a_word() {
    let shape = Shape {
        body_bytes: 7_300,
        body_cap: 600,
        ..Shape::default()
    };
    for message in Generator::new(shape).take(50) {
        assert!(message.body.len() <= 600);
        let token = Message::rare_token(message.ordinal);
        // A cut paragraph ends before the token, so a search for the token
        // as a word finds the message.
        assert_eq!(message.body.split_whitespace().last(), Some(token.as_str()));
    }
}

#[test]
fn floor_returns_what_was_written() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = floor::Floor::create(&dir.path().join("floor.db")).unwrap();
    let mut generator = Generator::new(Shape::default());
    let messages = generator.by_ref().take(120).collect::<Vec<_>>();
    store.write(&messages).unwrap();
    assert_eq!(store.recent().unwrap().1, 50);
    let conversation = messages[7].conversation;
    let expected = messages
        .iter()
        .filter(|m| m.conversation == conversation)
        .count();
    assert_eq!(store.thread(conversation).unwrap().1, expected);
    assert_eq!(store.by_key("msg-0000008").unwrap().1, 1);
    assert_eq!(store.search(&Message::rare_token(8)).unwrap().1, 1);
    assert!(store.search(&generator.common_words(3)).unwrap().1 > 0);
    assert!(store.threads().unwrap().1 <= 50);
    store.update("msg-0000008", "changed").unwrap();
    store.checkpoint().unwrap();
}
