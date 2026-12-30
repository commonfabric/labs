use commonfabric_core_protocol::session::{Closing, Control};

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
        let mut bytes = message.encode().unwrap();
        assert_eq!(bytes.last(), Some(&(number as u8)));
        assert_eq!(Control::decode(&bytes), Some(message));
        *bytes.last_mut().unwrap() = 5;
        let unknown = Control::Closing {
            reason: Closing::Unknown(5),
            retry_after_ms: None,
        };
        assert_eq!(Control::decode(&bytes), Some(unknown));
    }
}
