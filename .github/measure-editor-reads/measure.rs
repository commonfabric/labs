fn cpu_ms() -> f64 {
    unsafe extern "C" {
        fn clock() -> std::ffi::c_ulong;
    }
    (unsafe { clock() }) as f64 / 1000.0
}
struct Counted;

static LIVE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

#[global_allocator]
static HEAP: Counted = Counted;

fn live() -> f64 {
    LIVE.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1024.0 / 1024.0
}

unsafe impl std::alloc::GlobalAlloc for Counted {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as isize, std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.alloc(layout) }
    }

    unsafe fn dealloc(&self, at: *mut u8, layout: std::alloc::Layout) {
        LIVE.fetch_sub(layout.size() as isize, std::sync::atomic::Ordering::Relaxed);
        unsafe { std::alloc::System.dealloc(at, layout) }
    }
}

fn numbered(n: usize) -> [u8; 32] {
    let mut key = [0xee; 32];
    key[..8].copy_from_slice(&(n as u64).to_le_bytes());
    key
}

/// Makes an instance of the note, or of `linking` for another instance.
async fn made(
    owner: &mut Socket,
    front: &Front,
    n: usize,
    linking: Option<(&PlanLock, Space)>,
) -> Space {
    let place = front.spaces[1];
    let lock = linking.map_or(&front.card, |(lock, _)| lock);
    let input = |name: &str| lock.exports.active[&format!("input:entry#Page.{name}")];
    let mut bindings = vec![(input("title"), text(&format!("title {n}")))];
    if let Some((_, other)) = linking {
        bindings.push((input("other"), Value::Ref(other.1)));
    }
    let mut request = instantiate(place, lock, bindings.into_iter().collect());
    request.client_event_id = numbered(n).to_vec();
    loop {
        let reply = invoke(owner, request.clone()).await;
        if let Outcome::Busy { retry_after_ms } = reply.outcomes[0].kind {
            tokio::time::sleep(std::time::Duration::from_millis(retry_after_ms.into())).await;
            continue;
        }
        let Value::Bytes(id) = result(&reply) else {
            panic!("{reply:?}")
        };
        return (place.0, id.as_slice().try_into().unwrap());
    }
}

async fn calls(front: &mut Front, app: Space, verb: &str, args: serde_json::Value, n: usize) {
    let verb = front.at(app, &[verb]);
    let mut confirm = |_: &serde_json::Value| Ok(false);
    let call = front.client.call(&verb, args, numbered(n), &mut confirm);
    let reply = call.await.unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
}

/// Runs a case that prints its own figures, and reports it if it fails.
async fn figures(name: String, case: impl Future<Output = ()> + 'static) {
    let local = tokio::task::LocalSet::new();
    let run = local.spawn_local(case);
    if local.run_until(run).await.is_err() {
        eprintln!("MEASURE {name} | FAILED");
    }
}


/// A page that shows a value of each of its rows' instances. It keeps its page
/// where a value is not available, so that main has a page to compare.
fn many(editing: bool) -> String {
    let source = r#"
import {handler,isUnavailable,pattern,type Default,type InstanceRef,type PatternState,type RequiresOwner,type Text,UI} from "@commonfabric/pattern-language";
type Titled = {title:string};
type State = {rows:Default<{shown:InstanceRef<Titled>}[],[]>;body:Default<Text,"">};
const show = handler<RequiresOwner<{shown:InstanceRef<Titled>}>,Pick<State,"rows">>(({shown},s)=>{s.rows.push({shown});});
export const Page = pattern((s:PatternState<State>)=>({
    show:show(s), [UI]:<div>EDITOR<ul>{s.rows.map(row=><li>{isUnavailable(row.shown.title)?"gone":row.shown.title}</li>)}</ul></div>
}));
"#;
    source.replace("EDITOR", if editing { "<cf-code-editor $value={s.body}/>" } else { "" })
}

fn middle(mut times: Vec<f64>) -> f64 {
    times.sort_by(f64::total_cmp);
    times[times.len() / 2]
}

/// A card that shows the title of another instance.
const LINKING: &str = r#"
import {isUnavailable,pattern,type InstanceRef,type PatternState,UI} from "@commonfabric/pattern-language";
type State = {title:string;other?:InstanceRef<{title:string}>};
export const Page = pattern((s:PatternState<State>)=>({
    title:s.other===undefined?s.title:isUnavailable(s.other.title)?"gone":s.other.title, [UI]:<p>{s.title}</p>
}));
"#;

/// An update of a page that shows the first of some notes. Each note reads all the
/// notes after it, so the number of paths doubles with each note.
#[tokio::test(flavor = "current_thread")]
async fn measure_a_page_of_notes_that_read_each_other() {
    const LINKED: &str = r#"
import {handler,isUnavailable,pattern,type Default,type InstanceRef,type PatternState,type RequiresOwner} from "@commonfabric/pattern-language";
type Note = InstanceRef<{title:string}>;
type State = {title:string;notes:Default<{note:Note}[],[]>};
const link = handler<RequiresOwner<{note:Note}>,State>(({note},s)=>{s.notes.push({note});});
const rename = handler<{title:string},State>(({title},s)=>{s.title=title;});
export const Page = pattern((s:PatternState<State>)=>({
    title:s.title+s.notes.map(n=>isUnavailable(n.note.title)?" gone":" and").join(""), link:link(s), rename:rename(s)
}));
"#;
    for count in [4usize, 8, 10, 12, 13, 14, 16] {
        for (kind, editing, rooted) in [("editor page", true, false), ("root", false, true), ("ordinary page", false, false)] {
            let name = format!("linked | {kind} | {count} notes");
            figures(name.clone(), async move {
                let dir = tempfile::tempdir().unwrap();
                let mut front = Front::new(dir.path(), &guarded(front_page(editing)), LINKED, rooted, false).await;
                let mut owner = front.server.connect(1).await;
                let mut notes = vec![front.note];
                for n in 1..count {
                    notes.push(made(&mut owner, &front, 10_000 + n, None).await);
                }
                let mut call = 20_000;
                for from in (0..count).rev() {
                    for to in from + 1..count {
                        let note = front.at(notes[to], &[]).to_string();
                        calls(&mut front, notes[from], "link", serde_json::json!({ "note": note }), call).await;
                        call += 1;
                    }
                }
                front.show_note(20).await;
                let start = (std::time::Instant::now(), cpu_ms());
                if !matches!(front.open(2).await, ServerMessage::First(_)) {
                    return eprintln!("MEASURE {name} | refused after {:.1} ms", start.0.elapsed().as_secs_f64() * 1000.0);
                }
                let opened = (start.0.elapsed().as_secs_f64() * 1000.0, cpu_ms() - start.1);
                let mut alone = vec![];
                let alone_cpu = cpu_ms();
                for n in 0..5 {
                    let start = std::time::Instant::now();
                    calls(&mut front, notes[0], "rename", serde_json::json!({ "title": format!("alone {n}") }), 30_000 + n).await;
                    alone.push(start.elapsed().as_secs_f64() * 1000.0);
                }
                let alone_cpu = (cpu_ms() - alone_cpu) / 5.0;
                let (mut reader, _) = front.read(2).await;
                let mut shown = vec![];
                let shown_cpu = cpu_ms();
                for n in 0..5 {
                    let start = std::time::Instant::now();
                    calls(&mut front, notes[0], "rename", serde_json::json!({ "title": format!("shown {n}") }), 40_000 + n).await;
                    loop {
                        let ServerMessage::Frame(frame) = timeout(LIMIT, socket::receive(&mut reader)).await.unwrap() else {
                            panic!("the page ended")
                        };
                        if !frame.deltas.is_empty() {
                            break;
                        }
                    }
                    shown.push(start.elapsed().as_secs_f64() * 1000.0);
                }
                let shown_cpu = (cpu_ms() - shown_cpu) / 5.0;
                eprintln!(
                    "MEASURE {name} | open {:.1} ms, {:.1} ms CPU | rename without a page {:.1} ms, {alone_cpu:.1} ms CPU | rename until the page shows it {:.1} ms, {shown_cpu:.1} ms CPU",
                    opened.0, opened.1, middle(alone), middle(shown)
                );
            })
            .await;
        }
    }
}

/// What an open page does when it is given an instance of a pattern that the space
/// did not have when it opened.
#[tokio::test(flavor = "current_thread")]
async fn measure_a_page_that_gets_a_later_pattern() {
    for (kind, editing, rooted) in [("editor page", true, false), ("root", false, true), ("root with an editor", true, true), ("ordinary page", false, false)] {
        let name = format!("later | {kind}");
        figures(name.clone(), async move {
            let dir = tempfile::tempdir().unwrap();
            let mut front = Front::new(dir.path(), &front_page(editing), NOTE, rooted, false).await;
            front.show_note(20).await;
            let (mut reader, _) = front.read(2).await;
            let personal = r#"
import {pattern,type Default,type PatternState,type PerUser} from "@commonfabric/pattern-language";
type State = {title:string;mine:PerUser<Default<string,"mine">>};
export const Page = pattern((s:PatternState<State>)=>({title:s.title+" "+s.mine}));
"#;
            let mut owner = front.server.connect(1).await;
            let place = front.spaces[0];
            let lock = pattern(&mut owner, place, personal, 30).await;
            let later = instance(&mut owner, place, &lock, 31, &[("title", text("later"))]).await;
            front.show(front.app, later, 21).await;
            loop {
                let end = match timeout(LIMIT, reader.next()).await {
                    Err(_) => "nothing arrived".to_string(),
                    Ok(Some(Ok(Message::Binary(bytes)))) => match ServerMessage::decode(&bytes).unwrap() {
                        ServerMessage::Frame(frame) if frame.deltas.iter().any(|d| contains_value(&d.delta, text("later mine"))) => "the open page shows the value".into(),
                        ServerMessage::Frame(_) => continue,
                        other => format!("the page ended: {other:?}").chars().take(200).collect(),
                    },
                    Ok(other) => format!("the connection ended: {other:?}").chars().take(200).collect(),
                };
                break eprintln!("MEASURE {name} | {end}");
            }
        })
        .await;
    }
}

/// The time to open a page, its memory for each of ten people, and the time until
/// an open page shows a changed title.
#[tokio::test(flavor = "current_thread")]
async fn measure_a_page_that_reads_instances() {
    let cases = [(0usize, false), (1, false), (100, false), (1000, false), (1, true), (100, true), (1000, true)];
    for (count, linked) in cases {
        for (kind, editing, rooted) in [("editor page", true, false), ("root", false, true), ("ordinary page", false, false)] {
            let second = if linked { " that each show another" } else { "" };
            let name = format!("{kind} | {count} instances{second}");
            figures(name.clone(), async move {
                let dir = tempfile::tempdir().unwrap();
                let mut front = Front::new(dir.path(), &many(editing), NOTE, rooted, false).await;
                let (app, changing) = (front.app, front.note);
                let mut owner = front.server.connect(1).await;
                for (n, viewer) in (3..12u8).enumerate() {
                    let grant = SpaceVerb::Grant(person(viewer), Role::Reader);
                    commit(&mut owner, front.spaces[0], 60 + n as u8, grant).await;
                }
                let linking = pattern(&mut owner, front.spaces[1], LINKING, 80).await;
                for n in 0..count {
                    let mut note = if n == 0 { changing } else { made(&mut owner, &front, 10_000 + n, None).await };
                    if linked {
                        note = made(&mut owner, &front, 50_000 + n, Some((&linking, note))).await;
                    }
                    let shown = front.at(note, &[]).to_string();
                    calls(&mut front, app, "show", serde_json::json!({ "shown": shown }), 20_000 + n).await;
                }
                drop(owner);

                // A new server has loaded nothing yet.
                let Front { server, client, spaces, page, note, card, .. } = front;
                drop(client);
                server.stop().await;
                let server = Server::start(dir.path(), 99).await;
                let client = Front::client(&server, dir.path()).await;
                let mut front = Front { server, client, spaces, app, page, note, card };
                let idle = live();
                let start = (std::time::Instant::now(), cpu_ms());
                let (first_tab, first) = front.read(2).await;
                let cold = (start.0.elapsed().as_secs_f64() * 1000.0, cpu_ms() - start.1);
                let shown = contains_value(&first.rows, text("first"));
                let bytes = first.rows.len() + first.support_rows.len();
                drop(first);
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                let one = live() - idle;
                let mut tabs = vec![first_tab];
                let mut warm = vec![];
                for viewer in 3..12u8 {
                    let start = std::time::Instant::now();
                    tabs.push(front.read(viewer).await.0);
                    warm.push(start.elapsed().as_secs_f64() * 1000.0);
                }
                tokio::time::sleep(std::time::Duration::from_millis(500)).await;
                let each = (live() - idle - one) / 9.0;
                tabs.truncate(1);
                let mut change = String::from("not shown");
                if shown {
                    let mut times = vec![];
                    let start_cpu = cpu_ms();
                    for n in 0..11 {
                        let title = format!("changed {n}");
                        let start = std::time::Instant::now();
                        calls(&mut front, changing, "rename", serde_json::json!({ "title": title }), 30_000 + n).await;
                        page_shows(&mut tabs[0], &title).await;
                        times.push(start.elapsed().as_secs_f64() * 1000.0);
                    }
                    let cpu = (cpu_ms() - start_cpu) / 11.0;
                    change = format!("{:.1} ms, {cpu:.1} ms CPU", middle(times));
                }
                eprintln!(
                    "MEASURE {name} | value {} | first open {:.1} ms, {:.1} ms CPU | next person {:.1} ms | {bytes} bytes | memory {one:.2} MiB, {each:.2} MiB for each further person | one title {change}",
                    if shown { "shown" } else { "missing" }, cold.0, cold.1, middle(warm)
                );
            })
            .await;
        }
    }
}
