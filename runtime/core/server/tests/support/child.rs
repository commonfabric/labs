//! A test build of the compiler that attempts one operation inside the
//! production child sandbox. Exit 75 distinguishes denial from a crash.

#[path = "../../../compiler/src/confinement.rs"]
mod confinement;

use std::{io, net::UdpSocket, process};

use commonfabric_core_compiler::{
    CompileRequest, compile_in_process,
    isolated::{read_frame, write_frame},
};

fn main() {
    let executable = std::env::current_exe().unwrap();
    let mut args = std::env::args().skip(1);
    let memory = args.next().unwrap().parse().unwrap();
    let seconds = args.next().unwrap();
    let seconds = seconds.strip_prefix("--cpu-seconds=").unwrap();
    confinement::enter(memory, Some(seconds.parse().unwrap()));
    let frame = read_frame(io::stdin()).unwrap();
    let request = CompileRequest::decode(&frame).unwrap();
    let denied = match request.modules["main.ts"].as_str() {
        "file" => std::fs::File::open(executable).is_err(),
        "socket" => UdpSocket::bind("127.0.0.1:0").is_err(),
        "environment" => std::env::vars_os().next().is_none(),
        "memory" => {
            std::hint::black_box(vec![0u8; 64 << 20]);
            false
        }
        "loop" => loop {
            std::hint::spin_loop();
        },
        "signal" => process::abort(),
        "failure" => process::exit(1),
        "invalid" => return write_frame(io::stdout(), b"bad").unwrap(),
        _ => false,
    };
    if denied {
        process::exit(75);
    }
    let response = compile_in_process(&request).encode().unwrap();
    write_frame(io::stdout(), &response).unwrap();
}
