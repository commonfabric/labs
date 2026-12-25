//! Delivers messages that another build of the server sent to the browser core of this build.
use commonfabric_core_abi::Core;

fn text(bytes: &[u8]) -> String {
    let mut out = String::new();
    for chunk in bytes.split(|b| !(0x20..0x7f).contains(b)) {
        if chunk.len() > 2 {
            out += &String::from_utf8_lossy(chunk);
            out += " | ";
        }
    }
    out.chars().take(600).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

#[test]
fn replay() {
    let lines = std::fs::read_to_string(std::env::var("MESSAGES").unwrap()).unwrap();
    let mut core = Core::default();
    let mut now = 0f64;
    let mut run = |core: &mut Core, name: &str, bytes: &[u8]| {
        let reply = core.deliver(bytes);
        now += 20.;
        let frame = core.tick(&[b"CRAB\x01".as_slice(), &now.to_le_bytes()].concat());
        println!(
            "REPLAY   {name}: reply {} bytes {:02x?} {}",
            reply.len(),
            &reply[..reply.len().min(12)],
            text(&reply)
        );
        println!(
            "REPLAY   {name}: tick {} bytes {}",
            frame.len(),
            text(&frame)
        );
    };
    for line in lines.lines() {
        if let Some(name) = line.strip_prefix("PROBE fenced") {
            println!("REPLAY fenced{name}");
            continue;
        }
        let Some((name, message)) = line.strip_prefix("HEX ").and_then(|l| l.split_once(' '))
        else {
            continue;
        };
        let bytes = unhex(message.trim());
        if name == "open" {
            core = Core::default();
        }
        if name == "again" || name == "resumed" {
            run(&mut Core::default(), &format!("{name}, in a new tab"), &bytes);
        }
        run(&mut core, name, &bytes);
    }
}
