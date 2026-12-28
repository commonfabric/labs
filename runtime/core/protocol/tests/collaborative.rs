use commonfabric_core_ir::collaborative::Change;
use commonfabric_core_protocol::{collaborative::*, session::Routing};

fn at() -> Occurrence {
    Occurrence {
        space: [0xa1; 32],
        instance: [0xa2; 32],
        path: vec![Step {
            template: 7,
            row: [0xa4; 32],
            slot: 8,
        }],
        plan: [0xa3; 32],
        template: 5,
        row: Some([0xa5; 32]),
        mount: 6,
    }
}

const EDITOR: Editor = Editor {
    sub_id: 3,
    view: 2,
    hole: 1,
    at: None,
};

fn requests() -> Vec<Action> {
    let selection = Selection {
        version: 2,
        from: 0,
        to: 1,
        name: vec![65],
    };
    vec![
        Action::Snapshot,
        Action::Join,
        Action::Leave,
        Action::Resume {
            base: 2,
            event: Some(vec![205]),
        },
        Action::Publish(selection),
    ]
}

fn updates() -> Vec<Update> {
    let record = Record {
        session: 7,
        principal: [0x21; 32],
        selection: Selection {
            version: 2,
            from: 0,
            to: 1,
            name: vec![65],
        },
    };
    vec![
        Update::Snapshot {
            version: 1,
            value: vec![0xd83d, 0xde00],
        },
        Update::Edit {
            version: 2,
            event: Some(vec![0xab]),
            changes: vec![Change {
                from: 0,
                to: 1,
                insert: vec![65],
            }],
        },
        Update::Closed(End::Withheld),
        Update::Presence {
            admitted: true,
            records: vec![record],
        },
        Update::Presence {
            admitted: false,
            records: vec![],
        },
    ]
}

/// The reasons that only a session with [`FEATURE`] gets.
fn reasons() -> [Update; 4] {
    [End::Limit, End::Changed, End::Unsupported, End::Unavailable].map(Update::Closed)
}

/// The message as a second session on the connection sends or gets it.
fn routed(bytes: Vec<u8>) -> Vec<u8> {
    let route = Routing {
        session: 7,
        ..Default::default()
    };
    let bytes = route.attach(bytes).unwrap();
    assert_eq!(Routing::decode(&bytes), Some(route));
    bytes
}

/// The client reads the same file.
#[test]
fn shared_editor_vectors() {
    let mut vectors = include_str!("collaborative.hex").lines().map(bytes);
    for at in [None, Some(at())] {
        let placed = at.is_some();
        let editor = Editor { at, ..EDITOR };
        for action in requests() {
            let editor = editor.clone();
            let request = Request { editor, action };
            let bytes = vectors.next().unwrap();
            assert_eq!(request.encode().unwrap(), bytes);
            assert_eq!(Request::decode(&bytes), Some(request.clone()));
            assert_eq!(Request::decode(&routed(bytes)), Some(request));
        }
        for update in updates()
            .into_iter()
            .chain(reasons().into_iter().filter(|_| placed))
        {
            let delivery = Delivery {
                editor: editor.clone(),
                update: update.into(),
            };
            let bytes = vectors.next().unwrap();
            assert_eq!(delivery.clone().encode().unwrap(), bytes);
            assert_eq!(Delivery::decode(&bytes), Some(vec![delivery.clone()]));
            assert_eq!(Delivery::decode(&routed(bytes)), Some(vec![delivery]));
        }
        if placed {
            let mut second = editor.clone();
            second.at.as_mut().unwrap().mount = 7;
            let editors = vec![editor, second];
            let all = updates().into_iter().chain(reasons());
            let all: Vec<_> = all.map(|update| (update, editors.clone())).collect();
            let bytes = vectors.next().unwrap();
            assert_eq!(pack(&all).unwrap(), std::slice::from_ref(&bytes));
            let each = all.into_iter().flat_map(|(update, editors)| {
                let to = move |editor| Delivery {
                    editor,
                    update: update.clone().into(),
                };
                editors.into_iter().map(to)
            });
            assert_eq!(Delivery::decode(&bytes), Some(each.collect()));
        }
    }
    for at in [None, Some(at())] {
        let edit = Submission {
            editor: Editor { at, ..EDITOR },
            base: 1,
            changes: vec![Change {
                from: 0,
                to: 0,
                insert: vec![65],
            }],
        };
        let bytes = vectors.next().unwrap();
        assert_eq!(edit.encode().unwrap(), bytes);
        assert_eq!(Submission::decode(&bytes), Some(edit));
    }
    assert_eq!(vectors.next(), None);
}

#[test]
fn a_session_without_occurrences_gets_one_reason() {
    let delivery = |end| Delivery {
        editor: EDITOR,
        update: Update::Closed(end).into(),
    };
    assert_eq!(
        delivery(End::Limit).encode(),
        delivery(End::Withheld).encode()
    );
}

#[test]
fn mixed_addresses_keep_their_order_and_share_the_text() {
    let placed = Editor {
        at: Some(at()),
        ..EDITOR
    };
    let update = Update::Snapshot {
        version: 1,
        value: vec![65; 50_000],
    };
    let mut editors = vec![placed.clone(); MAX_STREAMS + 1];
    editors.extend([EDITOR, placed]);
    let messages = pack(&[(update, editors.clone())]).unwrap();
    let deliveries: Vec<_> = messages
        .iter()
        .flat_map(|m| Delivery::decode(m).unwrap())
        .collect();
    assert!(std::sync::Arc::ptr_eq(
        &deliveries[0].update,
        &deliveries[MAX_STREAMS - 1].update
    ));
    assert!(deliveries.iter().map(|d| &d.editor).eq(&editors));
}

#[test]
fn starts_another_message_when_one_is_long() {
    let editor = |mount| Editor {
        at: Some(Occurrence { mount, ..at() }),
        ..EDITOR
    };
    let text = |version| Update::Snapshot {
        version,
        value: vec![65; 50_000],
    };
    let updates = (1..=6).map(|n| (text(n), vec![editor(n as u32)]));
    let updates: Vec<_> = updates.collect();
    let messages = pack(&updates).unwrap();
    assert_eq!(messages.len(), 3);
    let read = messages.iter();
    let read = read.flat_map(|bytes| Delivery::decode(bytes).unwrap());
    let read: Vec<_> = read
        .map(|d| (std::sync::Arc::unwrap_or_clone(d.update), vec![d.editor]))
        .collect();
    assert!(read == updates);
}

#[test]
fn refuses_an_address_with_two_or_incomplete_occurrences() {
    let editor = Editor {
        at: Some(at()),
        ..EDITOR
    };
    let request = Request {
        editor,
        action: Action::Join,
    };
    let bytes = request.encode().unwrap();
    // The list ends the message: a count, then a tag, a length and 181 bytes.
    let list = bytes.len() - 4 - 5 - 181;
    let with = |fields: &[&[u8]]| {
        let mut out = bytes[..list].to_vec();
        out.extend((fields.len() as u32).to_le_bytes());
        out.extend(fields.concat());
        let len = (out.len() - 10) as u32;
        out[6..10].copy_from_slice(&len.to_le_bytes());
        Request::decode(&out)
    };
    let field = &bytes[list + 4..];
    let unknown = [87, 1, 0, 0, 0, 9];
    assert_eq!(with(&[&unknown, field]), Some(request));
    assert_eq!(with(&[field, field]), None);
    let short = [&[1, 180, 0, 0, 0], &field[5..185]].concat();
    assert_eq!(with(&[&short]), None);
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}
