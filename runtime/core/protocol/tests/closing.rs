use commonfabric_core_protocol::session::{Closing, Control, Refused};

#[test]
fn a_closing_carries_the_number_of_its_reason() {
    let reasons = [
        Closing::Restart,
        Closing::Expired,
        Closing::Authority,
        Closing::Features,
        Closing::Protocol,
    ];
    for (number, reason) in reasons.into_iter().enumerate() {
        let message = Control::Closing {
            reason,
            retry_after_ms: None,
        };
        let bytes = message.encode().unwrap();
        assert_eq!(bytes.last(), Some(&(number as u8)));
        assert_eq!(Control::decode(&bytes), Some(message));
    }
}

/// T-CONN-17: the time to wait stays readable beside a later reason.
#[test]
fn a_later_reason_is_unknown_and_keeps_its_time_to_wait() {
    for retry_after_ms in [None, Some(700)] {
        let closing = |reason| Control::Closing {
            reason,
            retry_after_ms,
        };
        let refused = |reason| Control::Refused {
            reason,
            features: vec![],
            retry_after_ms,
        };
        for (known, unknown) in [
            (closing(Closing::Restart), closing(Closing::Unknown)),
            (refused(Refused::Features), refused(Refused::Unknown)),
        ] {
            let mut bytes = known.encode().unwrap();
            // Header, count of fields, and the head of the first field.
            let at = 10 + 4 + 5;
            assert_eq!(bytes[at], 0);
            bytes[at] = 200;
            assert_eq!(Control::decode(&bytes), Some(unknown.clone()));
            assert_eq!(unknown.encode(), None);
        }
    }
}
