//! Measures an event and a delivery over 1,000 lines by 1, 10 and 100 authors.
//! It is not a check: it prints processor time and allocations of the whole
//! process, which runs the server and two pages.

#![cfg(not(target_arch = "wasm32"))]

#[allow(dead_code)]
#[path = "support/bundle.rs"]
mod bundle;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/gesture.rs"]
mod gesture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use std::{
    alloc::{GlobalAlloc, Layout, System},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

use commonfabric_core_server::protocol::Outcome;
use gesture::{Harness, click, compile};

struct Counted;

static ALLOCATIONS: AtomicU64 = AtomicU64::new(0);

// SAFETY: every operation goes unchanged to the system's allocator.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        ALLOCATIONS.fetch_add(1, Relaxed);
        unsafe { System.realloc(ptr, layout, size) }
    }
}

#[global_allocator]
static ALLOCATOR: Counted = Counted;

const SOURCE: &str = r#"
import {
  type AuthoredByCurrentUser, type Default, handler, pattern, type PatternState, principalOf, UI,
} from "@commonfabric/pattern-language";
interface Line { text: AuthoredByCurrentUser<string>; hidden: boolean }
interface State {
  lines: Default<Line[], []>;
  presses: Default<number, 0>;
  found: Default<number, 0>;
}
const add = handler<void, State>((_, s) => {
  for (let n = 0; n < 10; n += 1) s.lines.push({ text: `line ${n}`, hidden: false });
});
const press = handler<void, State>((_, s) => { s.presses += 1; });
const scan = handler<void, State>((_, s) => {
  let found = 0;
  for (const line of s.lines) {
    if (!line.hidden && line.text !== "line 3") found += 1;
  }
  s.found = found + s.found;
});
const touch = handler<void, State>((_, s) => {
  const line = s.lines.find((line) => line.text === "line 3");
  if (line) line.hidden = !line.hidden;
});
export default pattern((s: PatternState<State>) => ({ [UI]: <main>
  <button onClick={add(s)}>Add</button><button onClick={press(s)}>Press</button>
  <button onClick={scan(s)}>Scan</button><button onClick={touch(s)}>Touch</button>
  <p>{s.presses} {s.found}</p>
  {s.lines.filter((line) => !line.hidden && line.text !== "line 7").slice(0, 100).map((line) =>
    <div>{line.text}<i>{principalOf(line.text, "authored-by") === undefined ? "nobody" : "somebody"}</i></div>)}
</main> }));"#;

/// The processor time of this process in milliseconds.
fn processor() -> f64 {
    let stat = std::fs::read_to_string("/proc/self/stat").unwrap();
    let fields: Vec<_> = stat
        .rsplit(')')
        .next()
        .unwrap()
        .split_whitespace()
        .collect();
    let ticks: f64 = fields[11..13]
        .iter()
        .map(|n| n.parse::<f64>().unwrap())
        .sum();
    // A tick is a hundredth of a second on Linux.
    ticks * 10.0
}

#[tokio::test]
async fn measure_lines_of_many_authors() {
    const PRESSES: u32 = 60;
    let compiled = compile(SOURCE);
    println!("| authors | press | processor ms per press | allocations per press |");
    println!("| ---: | --- | ---: | ---: |");
    for authors in [1_u8, 10, 100] {
        let signers: Vec<u8> = (1..=authors).collect();
        let mut app = Harness::everyone_writes(compiled.clone(), &signers).await;
        for _ in 0..100 / u32::from(authors) {
            for author in 0..signers.len() {
                let done = app.fire(author, click("Add")).await;
                assert!(matches!(done.outcome, Some(Outcome::Committed { .. })));
            }
        }
        let mut app = app.restart(compiled.clone(), &[1, 2]).await;
        assert_eq!(app.view(1).all("i").count(), 100);
        assert!(app.view(1).all("i").all(|i| i.text == "somebody"));
        for name in ["Press", "Scan", "Touch"] {
            for _ in 0..5 {
                app.fire(0, click(name)).await;
            }
            let (time, count) = (processor(), ALLOCATIONS.load(Relaxed));
            for _ in 0..PRESSES {
                let done = app.fire(0, click(name)).await;
                assert!(matches!(done.outcome, Some(Outcome::Committed { .. })));
            }
            let time = (processor() - time) / f64::from(PRESSES);
            let count = (ALLOCATIONS.load(Relaxed) - count) / u64::from(PRESSES);
            println!("| {authors} | {name} | {time:.2} | {count} |");
        }
        app.shutdown().await;
    }
}
