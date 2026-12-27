//! The kit owns the clocks, the scripted peers and the comparison table.

use super::support::*;
use harness_kit::{
    clock::{self, Span},
    temp::TempDir,
};
use harness_records::{EnforcementMode, Span as Text};
use serde_json::{Value, json};
use std::{
    env, fs,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::net::{UnixListener, UnixStream},
    path::PathBuf,
    process::{Command, ExitCode},
    time::{Duration, Instant},
};

fn sibling(name: &str) -> PathBuf {
    env::current_exe().unwrap().with_file_name(name)
}

fn meter() -> PathBuf {
    sibling("examples").join("harness_meter")
}

fn ms(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1000.
}

fn times(n: usize, mut work: impl FnMut()) -> Vec<f64> {
    (0..n)
        .map(|_| {
            let start = Instant::now();
            work();
            ms(start.elapsed())
        })
        .collect()
}

#[derive(Default)]
struct Report(Vec<Value>);
impl Report {
    fn time(&mut self, name: &str, mut values: Vec<f64>, floor: &str, target: Option<(f64, f64)>) {
        values.sort_by(f64::total_cmp);
        let n = values.len();
        let median = (values[(n - 1) / 2] + values[n / 2]) / 2.;
        let p95 = (n >= 300).then(|| values[(95 * n).div_ceil(100) - 1]);
        let reference = self
            .0
            .iter()
            .find(|r| r["name"] == floor)
            .map(|r| r["median"].as_f64().unwrap());
        // A missing p95 can establish a miss on the median alone, but
        // cannot establish a pass for both targets.
        let pass = target.and_then(|(m, p)| {
            if median > m {
                Some(false)
            } else {
                p95.map(|v| v <= p)
            }
        });
        self.0.push(
            json!({"name":name,"pass":pass,"unit":"ms","n":n,"median":median,"p95":p95,
            "floor":floor,"floor_ms":reference,"over_5x":reference.map(|r|median>5.*r),
            "target":target.map(|(m,p)|format!("{m} / {p} ms"))}),
        );
    }
    fn count(&mut self, name: &str, value: f64, unit: &str, target: &str) {
        self.0
            .push(json!({"name":name,"value":value,"unit":unit,"target":target}));
    }
    /// T-HTEST-4 reports the observed resident set and the numeric limit
    /// together so a consumer need not parse the table's units.
    fn memory(&mut self, name: &str, value: f64, unit: &str, limit: f64) {
        self.0.push(json!({"name":name,"value":value,"unit":unit,
            "target":format!("≤{limit:.1}"),"limit":limit,"pass":value <= limit}));
    }

    fn print(self, quick: bool) -> ExitCode {
        let host = String::from_utf8(Command::new("hostname").output().unwrap().stdout).unwrap();
        let host = host.trim();
        let reference = cfg!(target_os = "linux") && host.split('.').next() == Some("watershed");
        let hardware = if reference {
            "reference host"
        } else {
            "other hardware"
        };
        let build = if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        };
        let os = env::consts::OS;
        eprintln!(
            "### Harness measurements on {host} ({os}, {hardware}, {build}, quick={quick})\n"
        );
        eprintln!("Medians below 30 samples are exploratory. p95 requires 300 samples.\n");
        eprintln!(
            "| Operation | n | Median or count | p95 | Floor (ms) | Target (median / p95 or limit) |\n|---|---:|---:|---:|---|---|"
        );
        let show = |v: &Value| v.as_f64().map_or("—".into(), |v| format!("{v:.4}"));
        for row in &self.0 {
            let floor = row["floor"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map_or("—".into(), |s| format!("{s} {}", show(&row["floor_ms"])));
            eprintln!(
                "| {} | {} | {} {} | {} | {} | {} |",
                row["name"].as_str().unwrap(),
                row["n"].as_u64().unwrap_or(1),
                show(row.get("value").unwrap_or(&row["median"])),
                row["unit"].as_str().unwrap(),
                show(&row["p95"]),
                floor,
                row["target"].as_str().unwrap_or("—")
            );
        }
        let missed = self.0.iter().any(|row| row["pass"] == false);
        println!("{}",serde_json::to_string_pretty(&json!({"host":host,"os":os,"hardware":hardware,"build":build,"quick":quick,"figures":self.0})).unwrap());
        if missed {
            eprintln!("Harness measurements exceeded one or more targets.");
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        }
    }
}

fn socket<T: Read + Write + Send + 'static>(n: usize, mut client: T, mut peer: T) -> Vec<f64> {
    let echo = std::thread::spawn(move || {
        let mut byte = [0];
        for _ in 0..n {
            peer.read_exact(&mut byte).unwrap();
            peer.write_all(&byte).unwrap();
        }
    });
    let result = times(n, || {
        client.write_all(b"x").unwrap();
        let mut byte = [0];
        client.read_exact(&mut byte).unwrap();
        assert_eq!(byte, *b"x");
    });
    echo.join().unwrap();
    result
}

fn floors(r: &mut Report, n: usize) {
    let root = TempDir::new("floor").unwrap();
    r.time(
        "process",
        times(n, || {
            assert!(
                Command::new(env::current_exe().unwrap())
                    .args(["floors", "--exit"])
                    .status()
                    .unwrap()
                    .success()
            )
        }),
        "",
        None,
    );
    let sql = Command::new(meter())
        .arg("sqlite")
        .arg(root.path())
        .arg(n.to_string())
        .output()
        .unwrap();
    assert!(
        sql.status.success(),
        "{}",
        String::from_utf8_lossy(&sql.stderr)
    );
    r.time(
        "WAL row",
        serde_json::from_slice(&sql.stdout).unwrap(),
        "",
        None,
    );
    for (name, kib) in [("JSON 256 KiB", 256), ("JSON 1 MiB", 1024)] {
        let doc = json!({"text":"a".repeat(kib*1024-11)});
        r.time(
            name,
            times(n, || {
                assert_eq!(
                    std::hint::black_box(serde_json::to_vec(&doc).unwrap()).len(),
                    kib * 1024
                )
            }),
            "",
            None,
        );
    }
    let (a, b) = UnixStream::pair().unwrap();
    r.time("Unix RTT", socket(n, a, b), "", None);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let a = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
    let (b, _) = listener.accept().unwrap();
    r.time("TCP RTT", socket(n, a, b), "", None);
}

fn plain(script: Vec<Value>) -> World {
    World::new(
        script,
        json!({"enforcement":"enforce-explicit","loop_tools":[],"providers":[]}),
    )
}

fn rss(serving: &Serving) -> f64 {
    let output = Command::new("ps")
        .args(["-o", "rss=", "-p", &serving.child.id().to_string()])
        .output()
        .unwrap();
    String::from_utf8(output.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}

fn cold(r: &mut Report, n: usize) {
    let world = plain(vec![says("Done."); n]);
    let describe = || world.command("describe").output().unwrap();
    r.time(
        "describe",
        times(n, || assert!(describe().status.success())),
        "process",
        Some((10., 25.)),
    );
    let mac = cfg!(target_os = "macos");
    let args = if mac { vec!["-l"] } else { vec!["-f", "%M"] };
    let output = Command::new("/usr/bin/time")
        .args(args)
        .arg(sibling("cf-harness"))
        .arg("describe")
        .arg("--home")
        .arg(world.place.home())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let raw = String::from_utf8(output.stderr).unwrap();
    let peak: f64 = raw
        .lines()
        .find(|line| !mac || line.contains("maximum resident set size"))
        .unwrap()
        .split_whitespace()
        .next()
        .unwrap()
        .parse()
        .unwrap();
    r.memory(
        "describe peak",
        peak / if mac { 1048576. } else { 1024. },
        "MiB",
        10.,
    );
    let mut starts = Vec::new();
    for _ in 0..n {
        let mut command = world.command("run");
        command.args(["--profile", "main", "Hello."]);
        starts.push(clock::now());
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
    let requests = world.gateway.recorded();
    assert_eq!(requests.len(), n);
    r.time(
        "run to gateway receipt",
        requests
            .iter()
            .zip(starts)
            .map(|(req, t)| ms(req.arrived - t))
            .collect(),
        "process",
        Some((10., 25.)),
    );
}

fn read_step(i: usize) -> Value {
    let mut step = calls("list_flavors", json!({"step":i}));
    step["respond"]["message"]["text"] = json!("a".repeat(4096));
    step
}

fn endpoint(script: Vec<Value>) -> World {
    let mut tool = bakery();
    tool.calls[0].outcome.view.as_mut().unwrap().text = vec![Text::Text("b".repeat(10240))];
    let mut world = World::with_endpoint(script, tool, 0);
    world.profile.enforcement = EnforcementMode::EnforceExplicit;
    world.write_profiles();
    world
}

fn steps(r: &mut Report, n: usize, sync: bool) {
    let world = endpoint((0..n).flat_map(|i| [read_step(i), says("Done.")]).collect());
    let mut serving = if sync {
        world.serve()
    } else {
        world.serve_command(harness_kit::binary::command(
            &meter(),
            &world.place,
            "no-sync",
        ))
    };
    let prompt = "p".repeat(256 * 1024);
    for _ in 0..n {
        let client = &mut serving.client;
        let id = client.open(None).unwrap().session;
        client.say(&id, &prompt).unwrap();
        let events = client.after_runs(&id, 1);
        assert_eq!(events.last().unwrap()["kind"], "run-completed");
    }
    assert!(serving.end().success());
    let requests = world.gateway.recorded();
    let tool = world.endpoint.as_ref().unwrap();
    assert_eq!(requests.len(), n * 2);
    assert_eq!(tool.calls().len(), n);
    let waits = tool.waits();
    let times = requests
        .as_chunks::<2>()
        .0
        .iter()
        .map(|p| {
            ms(clock::harness_time(
                Span {
                    from: p[0].left.unwrap(),
                    to: p[1].arrived,
                },
                &waits,
            )
            .harness)
        })
        .collect();
    if sync {
        r.time("step durable", times, "WAL row", Some((5., 12.)));
    } else {
        r.time("step no sync", times, "JSON 256 KiB", Some((1., 3.)));
    }
}

pub fn run() -> ExitCode {
    let mut args = env::args().skip(2);
    let mut n = None;
    let mut quick = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--exit" => return ExitCode::SUCCESS,
            "--quick" => quick = true,
            "--samples" => n = Some(args.next().unwrap().parse::<usize>().unwrap()),
            _ => panic!("Usage: harness-kit floors [--samples N] [--quick]"),
        }
    }
    let n = n.unwrap_or(if quick { 5 } else { 300 });
    assert!(n > 0);
    assert!(
        meter().is_file() && sibling("cf-harness").is_file(),
        "Build harness-binary with --bin cf-harness --example harness_meter in the same profile first"
    );
    let mut r = Report::default();
    floors(&mut r, n);
    cold(&mut r, n);
    steps(&mut r, n, false);
    steps(&mut r, n, true);
    structural(&mut r);
    encode_and_follow(&mut r, n);
    replay(&mut r, if quick { 1 } else { n });
    startup(&mut r, if quick { 1 } else { n });
    concurrent(&mut r, n);
    r.print(quick)
}

struct Trace {
    syncs: Vec<Duration>,
    rows: usize,
    scans: usize,
}

impl Trace {
    // The process sends one byte per successful VFS sync. Timestamp
    // its release on the same clock as the gateway and follower.
    fn start(world: &World) -> (Serving, std::thread::JoinHandle<Self>) {
        let root = TempDir::new("sync").unwrap();
        let path = root.path().join("control");
        let listener = UnixListener::bind(&path).unwrap();
        let mut cmd = harness_kit::binary::command(&meter(), &world.place, "durable");
        cmd.arg(path);
        let serving = world.serve_command(cmd);
        let control = std::thread::spawn(move || {
            let _root = root;
            let (mut channel, _) = listener.accept().unwrap();
            let mut syncs = Vec::new();
            loop {
                let mut tag = [0];
                channel.read_exact(&mut tag).unwrap();
                if tag == *b"E" {
                    break;
                }
                assert_eq!(tag, *b"S");
                syncs.push(clock::now());
                channel.write_all(b"+").unwrap();
            }
            let mut line = String::new();
            channel.read_to_string(&mut line).unwrap();
            let counts: Vec<usize> = line
                .split_whitespace()
                .map(|n| n.parse().unwrap())
                .collect();
            let [count, rows, scans] = counts[..] else {
                panic!("missing SQLite counts")
            };
            assert_eq!(count, syncs.len());
            Self { syncs, rows, scans }
        });
        (serving, control)
    }

    fn between(&self, from: Duration, to: Duration) -> Vec<Duration> {
        self.syncs
            .iter()
            .copied()
            .filter(|&t| from <= t && t <= to)
            .collect()
    }
}

fn structural(r: &mut Report) {
    let world = endpoint(vec![read_step(0), says("Done.")]);
    let (mut serving, control) = Trace::start(&world);
    let client = &mut serving.client;
    let id = client.open(Some("count")).unwrap().session;
    client.say(&id, &"p".repeat(256 * 1024)).unwrap();
    assert!(world.gateway.wait_for_requests(2, LIMIT));
    let events = client.after_runs(&id, 1);
    assert_eq!(events.last().unwrap()["kind"], "run-completed");
    let from = events.last().unwrap()["position"].as_u64().unwrap();
    assert!(serving.end().success());
    let requests = world.gateway.recorded();
    assert_eq!(requests.len(), 2);
    let syncs = control
        .join()
        .unwrap()
        .between(requests[0].left.unwrap(), requests[1].arrived);
    assert_eq!(syncs.len(), 2);
    r.count("read step syncs", syncs.len() as f64, "waits", "2");
    let bodies = requests
        .iter()
        .map(|request| request.wire_bodies().unwrap())
        .sum::<usize>();
    assert_eq!(bodies, requests.len());
    r.count(
        "JSON bodies on wire",
        bodies as f64 / requests.len() as f64,
        "per request",
        "1",
    );
    // Start with an empty trace so that reading the first follow's backlog
    // cannot count toward an incremental follow.
    let (mut serving, control) = Trace::start(&world);
    serving.client.connect(None, &["count"]).unwrap();
    let follow = serving.client.follow(&id, from);
    serving.client.events(&follow, |e| e.len() == 1);
    assert!(serving.end().success());
    let trace = control.join().unwrap();
    assert_eq!((trace.rows, trace.scans), (1, 0));
    r.count("one-event follow", trace.rows as f64, "rows", "1");
    let output = Command::new(meter())
        .arg("growth")
        .arg(world.store().parent().unwrap())
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: Value = serde_json::from_slice(&output.stdout).unwrap();
    let written = result["written"].as_f64().unwrap();
    let bytes = result["events"].as_f64().unwrap();
    r.count(
        "SQLite writes over 100 steps",
        written,
        "bytes",
        &format!("≤{:.0}", 4. * bytes),
    );
    r.count(
        "WAL writes",
        result["wal"].as_f64().unwrap(),
        "bytes",
        "included",
    );
    r.count(
        "database writes",
        result["database"].as_f64().unwrap(),
        "bytes",
        "included",
    );
    assert!(
        written <= 4. * bytes,
        "{written} written for {bytes} event bytes"
    );
    r.count("event bodies over 100 steps", bytes, "bytes", "denominator");
    r.count("write amplification", written / bytes, "×", "≤4");
    r.count(
        "context from replacement",
        result["since"].as_f64().unwrap(),
        "events",
        "3 + retained prompts",
    );
    r.count(
        "retained prompts",
        result["prompts"].as_f64().unwrap(),
        "events",
        "1",
    );
}

fn encode_and_follow(r: &mut Report, n: usize) {
    let mut body = Vec::new();
    let mut latency = Vec::new();
    // A fresh store for each pair keeps unrelated checkpoints out of
    // the interval used to identify the response and outcome syncs.
    for i in 0..n {
        let world = endpoint(vec![says("Done."), read_step(i), says("Done.")]);
        let (mut serving, control) = Trace::start(&world);
        let client = &mut serving.client;
        let session = client.open(None).unwrap().session;
        let follow = client.follow(&session, 1);
        let text = "a".repeat(1024);
        let start = clock::now();
        client.say(&session, &text).unwrap();
        let events = client.events(&follow, |e| e.iter().any(is_end));
        assert_eq!(events.last().unwrap()["kind"], "run-completed");
        let turn_start = client
            .connection
            .received()
            .iter()
            .position(|frame| frame["follow"] == follow && frame["event"]["kind"] == "turn-started")
            .unwrap();
        let arrived = client.connection.arrivals()[turn_start];

        let large = client.open(None).unwrap().session;
        client.say(&large, &"a".repeat(1024 * 1024)).unwrap();
        let events = client.after_runs(&large, 1);
        assert_eq!(events.last().unwrap()["kind"], "run-completed");
        assert!(serving.end().success());
        let trace = control.join().unwrap();
        let requests = world.gateway.recorded();
        assert_eq!(requests.len(), 3);
        let syncs = trace.between(start, requests[0].arrived);
        assert_eq!(syncs.len(), 1);
        latency.push(ms(arrived - syncs[0]));

        let req = &requests[2];
        assert!(req.body.len() >= 1024 * 1024);
        let syncs = trace.between(requests[1].left.unwrap(), req.arrived);
        assert_eq!(syncs.len(), 2);
        body.push(ms(req.arrived - syncs[1]) * 1048576. / req.body.len() as f64);
    }
    assert_eq!((body.len(), latency.len()), (n, n));
    r.time(
        "outcome sync to gateway receipt per MiB",
        body,
        "JSON 1 MiB",
        Some((2., 5.)),
    );
    r.time(
        "durable turn start to follower (1 KiB prompt)",
        latency,
        "Unix RTT",
        Some((0.2, 1.)),
    );
}

fn replay(r: &mut Report, n: usize) {
    let world = plain(vec![]);
    let mut serving = world.serve();
    let id = serving.client.open(Some("replay")).unwrap().session;
    assert!(serving.end().success());
    let count = 10_000;
    assert!(
        Command::new(meter())
            .arg("replay")
            .arg(world.store().parent().unwrap())
            .arg(count.to_string())
            .status()
            .unwrap()
            .success()
    );
    let mut values = Vec::new();
    for _ in 0..n {
        let serving = world.listen();
        let mut client = serving.open();
        client
            .connect(Some(serving.secret("default")), &["replay"])
            .unwrap();
        let start = Instant::now();
        let follow = client.follow(&id, 1);
        client
            .connection
            .until(LIMIT, |lines| {
                let last = lines.last()?;
                (last["follow"] == follow && last["event"]["position"] == count).then_some(())
            })
            .expect("replay incomplete");
        values.push(ms(start.elapsed()));
        assert_eq!(client.connection.frames().len(), count);
        drop(client);
        assert!(serving.terminate().success());
    }
    r.time(
        "Unix socket follow 10,000 × 1 KiB",
        values,
        "Unix RTT",
        Some((100., 250.)),
    );
}

fn startup(r: &mut Report, n: usize) {
    let world = plain(vec![held(says("Done.")); 10 * (n + 1)]);
    let mut serving = world.serve();
    serving.client.connect(None, &[]).unwrap();
    let baseline = rss(&serving);
    let mut sessions = Vec::new();
    for i in 0..1000 {
        sessions.push(
            serving
                .client
                .open(Some(&format!("idle-{i}")))
                .unwrap()
                .session,
        );
    }
    r.memory("serve empty", baseline / 1024., "MiB", 20.);
    r.memory(
        "idle session delta",
        (rss(&serving) - baseline) / 1000.,
        "KiB",
        64.,
    );
    for id in &sessions[..10] {
        serving.client.say(id, "Resume.").unwrap();
    }
    assert!(world.gateway.wait_for_requests(10, LIMIT));
    serving.kill();
    // Each process sees exactly the same crash image, even if a
    // recovering process managed to append events before teardown.
    let db = world.store();
    let wal = db.with_extension("sqlite-wal");
    let shm = db.with_extension("sqlite-shm");
    let image = fs::read(&db).unwrap();
    let log = fs::read(&wal).unwrap();
    let mut values = Vec::new();
    for _ in 0..n {
        fs::write(&db, &image).unwrap();
        fs::write(&wal, &log).unwrap();
        if shm.exists() {
            fs::remove_file(&shm).unwrap();
        }
        let start = Instant::now();
        let server = world.listen();
        let connection = UnixStream::connect(&server.socket).unwrap();
        values.push(ms(start.elapsed()));
        drop(connection);
        drop(server);
    }
    r.time(
        "serve 1,000 stored / 10 in flight",
        values,
        "process",
        Some((50., 150.)),
    );
}

const JOBS: usize = 100;

fn job_id(view: &harness_kit::wire::RequestView) -> Result<usize, String> {
    view.texts()
        .into_iter()
        .find_map(|text| text.strip_prefix("job-"))
        .and_then(|marker| marker.split_once(' ')?.0.parse().ok())
        .filter(|&id| id < JOBS)
        .ok_or_else(|| "Missing concurrent job identifier".into())
}

fn concurrent(r: &mut Report, n: usize) {
    let mut values = Vec::new();
    let mut memory = Vec::new();
    let mut largest_request = 0;
    const STEPS: usize = 3;
    // Keep serving reads to faster sessions until every session's third
    // measured step has reached the gateway. Only then can any run end.
    const LIMIT_PER_JOB: usize = 32;
    for _ in 0..n.div_ceil(JOBS * STEPS) {
        let script = (0..JOBS * LIMIT_PER_JOB)
            .map(|i| match i / JOBS {
                0 => held(read_step(i)),
                round if round == LIMIT_PER_JOB - 1 => says("Done."),
                _ => read_step(i),
            })
            .collect();
        let world = endpoint(script);
        let mut rounds = [0; JOBS];
        world.gateway.route(move |view| {
            let job = job_id(view)?;
            let round = rounds[job];
            rounds[job] += 1;
            if rounds.iter().all(|&r| r > STEPS) {
                Ok((LIMIT_PER_JOB - 1) * JOBS + job)
            } else if round >= LIMIT_PER_JOB - 1 {
                Err("Concurrent session exhausted its script".into())
            } else {
                Ok(round * JOBS + job)
            }
        });
        let mut serving = world.serve();
        let sessions: Vec<_> = (0..JOBS)
            .map(|_| serving.client.open(None).unwrap().session)
            .collect();
        let idle = rss(&serving);
        for (i, id) in sessions.iter().enumerate() {
            serving
                .client
                .say(id, &format!("job-{i} {}", "x".repeat(256 * 1024)))
                .unwrap();
        }
        assert!(world.gateway.wait_for_requests(JOBS, LIMIT));
        memory.push((rss(&serving) - idle) / JOBS as f64);
        world.gateway.release_all(0..JOBS);
        // Keep transcript retrieval outside the sample window.
        assert!(
            world
                .gateway
                .wait_for_step((LIMIT_PER_JOB - 1) * JOBS, LIMIT)
        );

        for id in &sessions {
            let events = serving.client.after_runs(id, 1);
            assert_eq!(events.last().unwrap()["kind"], "run-completed");
        }
        assert!(serving.end().success());
        let requests = world.gateway.recorded();
        let received = world.endpoint.as_ref().unwrap().received();
        assert!(world.gateway.problems().is_empty());
        largest_request = largest_request.max(requests.iter().map(|r| r.body.len()).max().unwrap());
        let calls: std::collections::HashMap<_, _> = received
            .iter()
            .filter_map(|hit| {
                let c = hit.call()?;
                Some((c.input["step"].as_u64().unwrap() as usize, hit.wait()))
            })
            .collect();
        assert_eq!(calls.len() + JOBS, requests.len());
        let mut per_job: [Vec<_>; JOBS] = std::array::from_fn(|_| Vec::new());
        for req in &requests {
            // The router already decoded the wire body and identified
            // the job. Every round reserves one slot per job.
            per_job[req.step.unwrap() % JOBS].push(req);
        }
        let last_sample = per_job.iter().map(|job| job[STEPS].arrived).max().unwrap();
        for (id, job) in per_job.iter().enumerate() {
            let done = job.last().unwrap();
            assert_eq!(done.step, Some((LIMIT_PER_JOB - 1) * JOBS + id));
            assert!(done.left.unwrap() >= last_sample);
            assert!(job.len() > STEPS);
            for (round, pair) in job.windows(2).take(STEPS).enumerate() {
                let i = round * JOBS + id;
                assert_eq!(pair[0].step, Some(i));
                let span = Span {
                    from: pair[0].left.unwrap(),
                    to: pair[1].arrived,
                };
                values.push(ms(clock::harness_time(span, &[calls[&i]]).harness));
            }
        }
    }
    r.time(
        "step with 100 active sessions",
        values,
        "WAL row",
        Some((12., 20.)),
    );
    r.memory(
        "in-flight session delta",
        memory.into_iter().reduce(f64::max).unwrap(),
        "KiB",
        4096. + 2. * largest_request as f64 / 1024.,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_and_timing_misses_fail_verification() {
        for (median, tail, memory) in [
            (12., 20., 64.),
            (13., 20., 64.),
            (12., 21., 64.),
            (12., 20., 65.),
        ] {
            let mut report = Report::default();
            let mut samples = vec![median; 300];
            samples[284..].fill(tail);
            report.time("step", samples, "", Some((12., 20.)));
            report.memory("idle", memory, "KiB", 64.);
            let expected = if median > 12. || tail > 20. || memory > 64. {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            };
            assert_eq!(report.print(false), expected);
        }
    }

    #[test]
    fn a_short_run_cannot_certify_a_percentile() {
        let mut report = Report::default();
        report.time("step", vec![12.; 299], "", Some((12., 20.)));
        assert!(report.0[0]["pass"].is_null());
    }
}
