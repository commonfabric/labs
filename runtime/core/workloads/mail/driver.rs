//! The mail store driver.
//!
//! The driver starts `cf serve` in a process of its own, installs the
//! mail pattern, writes generated messages through the pattern's own verbs,
//! and times each read and write as a row client. It prints one JSON line
//! per figure and stops at each stated size to take the read and write
//! figures there, so one run shows how each figure grows with the store.

#[path = "floor.rs"]
mod floor;
#[path = "generate.rs"]
mod generate;

use std::{
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use commonfabric_core_client::{
    Address, Client, Credentials, Failure, Journal, Read, Result, parse_lenient, random,
};
use commonfabric_core_identity::SigningKey;
use generate::{Generator, Message, Shape};
use serde_json::{Value, json};

struct Options {
    work: PathBuf,
    cf: PathBuf,
    port: u16,
    sizes: Vec<u64>,
    shape: Shape,
    batch_rows: usize,
    batch_bytes: usize,
    samples: usize,
    floor: bool,
    text_units: usize,
}

const USAGE: &str = "mail-store --work DIR [--cf PATH] [--port 8794] \
[--sizes 1000,10000,215000] [--body-bytes 7300] [--body-cap 0] [--seed 1] \
[--batch-rows 40] [--batch-bytes 400000] [--samples 30] [--floor] \
[--text-units 1048576]";

fn options() -> Result<Options> {
    let mut out = Options {
        work: PathBuf::new(),
        cf: std::env::current_exe()?
            .parent()
            .and_then(Path::parent)
            .ok_or("No target directory")?
            .join("cf"),
        port: 8794,
        sizes: vec![1_000, 10_000],
        shape: Shape::default(),
        batch_rows: 40,
        // Text crosses the interface as UTF-16, at two bytes for each of these.
        batch_bytes: 400_000,
        samples: 30,
        floor: false,
        text_units: 1 << 20,
    };
    let mut args = std::env::args().skip(1);
    while let Some(flag) = args.next() {
        let mut value = || args.next().ok_or(USAGE);
        match flag.as_str() {
            "--work" => out.work = value()?.into(),
            "--cf" => out.cf = value()?.into(),
            "--port" => out.port = value()?.parse()?,
            "--sizes" => {
                out.sizes = value()?
                    .split(',')
                    .map(str::parse)
                    .collect::<std::result::Result<_, _>>()?
            }
            "--body-bytes" => out.shape.body_bytes = value()?.parse()?,
            "--seed" => out.shape.seed = value()?.parse()?,
            "--batch-rows" => out.batch_rows = value()?.parse()?,
            "--batch-bytes" => out.batch_bytes = value()?.parse()?,
            "--samples" => out.samples = value()?.parse()?,
            "--floor" => out.floor = true,
            "--body-cap" => out.shape.body_cap = value()?.parse()?,
            "--text-units" => out.text_units = value()?.parse()?,
            _ => return Err(USAGE.into()),
        }
    }
    if out.work.as_os_str().is_empty() || out.sizes.is_empty() || out.sizes.contains(&0) {
        return Err(USAGE.into());
    }
    out.sizes.sort_unstable();
    Ok(out)
}

/// The server process and the deployment it serves.
struct Server {
    cf: PathBuf,
    deployment: PathBuf,
    child: Child,
}

impl Server {
    /// Starts the server and returns once it has printed that it listens.
    fn spawn(cf: &Path, deployment: &Path) -> Result<Child> {
        use std::io::{BufRead, Write};
        let mut log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(deployment.join("../server.log"))?;
        let mut child = Command::new(cf)
            .arg("serve")
            .arg(deployment)
            // The server's own time and store work for each request.
            .env("CF_WORK_LOG", work_log(deployment))
            .stdout(log.try_clone()?)
            .stderr(Stdio::piped())
            .spawn()?;
        let output = child.stderr.take().ok_or("No server output")?;
        let (ready, listening) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(output)
                .lines()
                .map_while(|l| l.ok())
            {
                let _ = writeln!(log, "{line}");
                if line.contains("listening") {
                    let _ = ready.send(());
                }
            }
        });
        listening
            .recv()
            .map_err(|_| "The server ended before it listened")?;
        Ok(child)
    }

    fn pid(&self) -> u32 {
        self.child.id()
    }

    /// Ends the process, as an operator's restart does, and starts another.
    fn restart(&mut self) -> Result<()> {
        Command::new("kill").arg(self.pid().to_string()).status()?;
        self.child.wait()?;
        self.child = Self::spawn(&self.cf, &self.deployment)?;
        Ok(())
    }

    /// Resident memory of the server process in megabytes.
    fn resident_mb(&self) -> Result<f64> {
        let out = Command::new("ps")
            .args(["-o", "rss=", "-p", &self.pid().to_string()])
            .output()?;
        Ok(String::from_utf8(out.stdout)?.trim().parse::<f64>()? / 1024.0)
    }

    fn disk_bytes(&self) -> Result<u64> {
        fn walk(path: &Path) -> std::io::Result<u64> {
            let mut total = 0;
            for entry in path.read_dir()? {
                let entry = entry?;
                let info = entry.metadata()?;
                total += if info.is_dir() {
                    walk(&entry.path())?
                } else {
                    info.len()
                };
            }
            Ok(total)
        }
        Ok(walk(&self.deployment.join("data"))?)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn run(cf: &Path, env: &[(&str, &str)], args: &[&str]) -> Result<Value> {
    let out = Command::new(cf)
        .args(args)
        .envs(env.iter().copied())
        .stderr(Stdio::inherit())
        .output()?;
    if !out.status.success() {
        return Err(format!("cf {} failed", args.join(" ")).into());
    }
    if out.stdout.iter().all(u8::is_ascii_whitespace) {
        return Ok(Value::Null);
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}

/// Where the server records each request's time and store work.
fn work_log(deployment: &Path) -> PathBuf {
    deployment.join("../work.jsonl")
}

/// What a request came to: its time in milliseconds at the client and in the
/// server, and its reply or refusal.
struct Sample {
    ms: f64,
    /// From the request's entry into the space's turn to its outcome (TGT-2),
    /// as the server recorded it.
    server_ms: Option<f64>,
    reply: std::result::Result<Value, Value>,
}

fn refusal(error: Box<dyn std::error::Error + Send + Sync>) -> Value {
    match error.downcast::<Failure>() {
        Ok(failure) => failure.0,
        Err(error) => json!({"status": "error", "message": error.to_string()}),
    }
}

async fn arrival(
    arrivals: &mut tokio::sync::mpsc::UnboundedReceiver<Result<Instant>>,
    missing: &str,
) -> std::result::Result<Instant, Value> {
    match tokio::time::timeout(Duration::from_secs(30), arrivals.recv()).await {
        Ok(Some(result)) => result.map_err(refusal),
        Ok(None) => Err(json!({"status": "closed", "message": missing})),
        Err(_) => Err(json!({"status": "timeout", "message": missing})),
    }
}

impl Sample {
    /// Times one request. A request that ends without a reply, as when the
    /// server closes the session, counts as refused with the error's text.
    async fn of(work: impl Future<Output = Result<Value>>) -> Self {
        let start = Instant::now();
        let outcome = work.await;
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        let reply = outcome.map_err(refusal);
        Self {
            ms,
            server_ms: None,
            reply,
        }
    }

    /// Whether the request ended without a reply from the server.
    fn lost(&self) -> bool {
        matches!(&self.reply, Err(reply) if reply["status"] == "error")
    }
}

/// One timed quantity across its samples.
#[derive(Default)]
struct Series {
    ms: Vec<f64>,
    server_ms: Vec<f64>,
    refusal: Option<Value>,
    wrong: Option<String>,
}

impl Series {
    fn add(&mut self, sample: &Sample) -> bool {
        match &sample.reply {
            Ok(_) => {
                self.ms.push(sample.ms);
                self.server_ms.extend(sample.server_ms);
                true
            }
            Err(refusal) => {
                self.refusal.get_or_insert_with(|| refusal.clone());
                false
            }
        }
    }

    fn expect(&mut self, what: &str, expected: usize, found: usize) {
        if expected != found && self.wrong.is_none() {
            self.wrong = Some(format!("{what}: expected {expected}, found {found}"));
        }
    }

    fn percentile(&self, fraction: f64) -> Option<f64> {
        percentile(&self.ms, fraction)
    }

    /// The server's times, where it recorded one for every sample.
    fn server(&self) -> Option<&[f64]> {
        (!self.ms.is_empty() && self.server_ms.len() == self.ms.len()).then_some(&self.server_ms)
    }
}

fn percentile(ms: &[f64], fraction: f64) -> Option<f64> {
    let mut ordered = ms.to_vec();
    ordered.sort_by(f64::total_cmp);
    let at = ((ordered.len() as f64 * fraction) as usize).min(ordered.len().checked_sub(1)?);
    Some(ordered[at])
}

/// A target of the brief, in milliseconds.
struct Target(Option<f64>, Option<f64>);

fn report(figure: &str, rows: u64, series: &Series, target: Target, floor: Option<&Series>) {
    println!("{}", figure_record(figure, rows, series, target, floor));
}

fn figure_record(
    figure: &str,
    rows: u64,
    series: &Series,
    target: Target,
    floor: Option<&Series>,
) -> Value {
    let round = |v: Option<f64>| v.map(|v| (v * 1000.0).round() / 1000.0);
    let median = series.percentile(0.5);
    // A 95th percentile from fewer than 300 samples is not one.
    let p95 = (series.ms.len() >= 300)
        .then(|| series.percentile(0.95))
        .flatten();
    // A target is a server figure, so it is judged on the server's time
    // where the server recorded one, and on the client's otherwise.
    let server = series.server();
    let server_median = server.and_then(|ms| percentile(ms, 0.5));
    let server_p95 = server
        .filter(|ms| ms.len() >= 300)
        .and_then(|ms| percentile(ms, 0.95));
    let judged = server_median.or(median);
    let status = if series.refusal.is_some() {
        "refused"
    } else if series.wrong.is_some() {
        "wrong"
    } else {
        match (judged, target.0, server_p95.or(p95), target.1) {
            (Some(found), Some(wanted), _, _) if found > wanted => "missed",
            (Some(_), Some(_), Some(found), Some(wanted)) if found > wanted => "missed",
            (Some(_), Some(_), None, Some(_)) => "measured",
            (Some(_), Some(_), _, _) => "met",
            _ => "measured",
        }
    };
    json!({
        "figure": figure,
        "rows": rows,
        "unit": "ms",
        "samples": series.ms.len(),
        "median": round(median),
        "p95": round(p95),
        "max": round(series.percentile(1.0)),
        "server_median": round(server_median),
        "server_p95": round(server_p95),
        "judged_on": if server_median.is_some() { "server" } else { "client" },
        "target_median": target.0,
        "target_p95": target.1,
        "floor_median": floor.and_then(|f| round(f.percentile(0.5))),
        "status": status,
        "refusal": series.refusal,
        "wrong": series.wrong,
    })
}

fn note(figure: &str, rows: u64, value: Value) {
    println!(
        "{}",
        json!({"figure": figure, "rows": rows, "value": value})
    );
}

/// The fields of the pattern's incoming record, in the order of their
/// names, which is the order a nested record crosses the interface in.
fn incoming(message: &Message, body: &str) -> Value {
    json!({
        "0": body,
        "1": message.conversation_name(),
        "2": message.from_me,
        "3": message.key,
        "4": message.sender,
        "5": message.sent_at,
        "6": message.snippet,
        "7": message.subject,
    })
}

/// The rows of a list read: a row view's rows, or the elements of a list
/// that an output holds as one value.
fn listed(reply: &Value) -> usize {
    for edit in reply["edits"].as_array().into_iter().flatten() {
        if edit["op"] == "update" {
            for value in edit["fields"].as_object().into_iter().flatten() {
                if let Some(list) = value.1.as_array() {
                    return list.len();
                }
            }
        }
    }
    reply["rows"].as_array().map_or(0, Vec::len)
}

/// The value of an output that holds one scalar.
fn scalar(reply: &Value) -> Option<f64> {
    reply["edits"].as_array()?.iter().find_map(|edit| {
        (edit["op"] == "update")
            .then(|| edit["fields"].as_object()?.values().next()?.as_f64())
            .flatten()
    })
}

struct Mail {
    options: Options,
    server: Server,
    endpoint: String,
    credentials: Arc<Credentials>,
    client: Client,
    journal: PathBuf,
    app: String,
    generator: Generator,
    /// The conversation of each written message, by ordinal less one.
    conversations: Vec<u64>,
    written: u64,
    text_bytes: u64,
    extra: u64,
    /// How far into the server's work log `served` has read.
    work_read: u64,
    last_work: [u64; 3],
    search_floors: SearchFloors,
}

impl Mail {
    fn address(&self, export: &str) -> Result<Address> {
        Ok(
            parse_lenient(&format!("{}/{export}", self.app), None)
                .map_err(|_| "Invalid address")?,
        )
    }

    async fn call(&mut self, verb: &str, args: Value) -> Result<Sample> {
        let address = self.address(verb)?;
        self.mark();
        let mut sample = Sample::of(
            self.client
                .call(&address, args, random()?, &mut |_| Ok(false)),
        )
        .await;
        sample.server_ms = self.served(&["event"]).await;
        // The client keeps each request and its receipt as files.
        for entry in self.journal.read_dir()? {
            std::fs::remove_file(entry?.path())?;
        }
        if sample.lost() {
            self.reconnect().await?;
        }
        Ok(match sample.reply {
            Ok(reply) if reply["status"] != "committed" => Sample {
                reply: Err(reply),
                ..sample
            },
            _ => sample,
        })
    }

    async fn read(&mut self, export: &str, count: u32) -> Result<Sample> {
        self.mark();
        self.read_since_mark(export, count, &["subscribe", "window"])
            .await
    }

    /// A read whose server time is that of the requests of `kinds` since the
    /// caller's mark. With no kinds it is that of every request.
    async fn read_since_mark(
        &mut self,
        export: &str,
        count: u32,
        kinds: &[&str],
    ) -> Result<Sample> {
        let address = self.address(export)?;
        let mut sample = Sample::of(self.client.read(
            &address,
            Read {
                count: Some(count),
                ..Read::default()
            },
        ))
        .await;
        sample.server_ms = self.served(kinds).await;
        if sample.lost() {
            self.reconnect().await?;
        }
        Ok(sample)
    }

    /// Skips what the server has recorded so far, before a timed request.
    fn mark(&mut self) {
        self.work_read =
            std::fs::metadata(work_log(&self.server.deployment)).map_or(0, |file| file.len());
    }

    /// The server's time for the requests of `kinds` it has recorded since
    /// the last mark, in milliseconds, or `None` where it recorded none. The
    /// server writes a request's line after its outcome exists, which can be
    /// after the client has the reply, so this waits a short time for it.
    async fn served(&mut self, kinds: &[&str]) -> Option<f64> {
        use std::io::{Read as _, Seek as _, SeekFrom};
        let path = work_log(&self.server.deployment);
        let mut micros = None;
        self.last_work = [0; 3];
        for _ in 0..50 {
            let mut text = String::new();
            let mut file = std::fs::File::open(&path).ok()?;
            file.seek(SeekFrom::Start(self.work_read)).ok()?;
            file.read_to_string(&mut text).ok()?;
            // A line still being written is read on the next pass.
            let whole = text.rfind('\n').map_or(0, |end| end + 1);
            self.work_read += whole as u64;
            for line in text[..whole].lines() {
                let Ok(line) = serde_json::from_str::<Value>(line) else {
                    continue;
                };
                if kinds.is_empty() || kinds.iter().any(|kind| line["request"] == *kind) {
                    for (n, key) in ["rows_read", "rows_decoded", "pages_read"]
                        .iter()
                        .enumerate()
                    {
                        self.last_work[n] += line[*key].as_u64()?;
                    }
                    *micros.get_or_insert(0.0) += line["micros"].as_f64()?;
                }
            }
            if micros.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
        micros.map(|micros| micros / 1000.0)
    }

    async fn reconnect(&mut self) -> Result<()> {
        self.client = connect(&self.endpoint, &self.credentials, &self.journal).await?;
        Ok(())
    }

    /// Writes generated messages through `append` until the store holds
    /// `size` of them, and reports the rate at the start and at the end.
    /// Returns whether every call was accepted.
    async fn fill(&mut self, size: u64) -> Result<bool> {
        let from = self.written;
        let started = Instant::now();
        let mut calls: Vec<(f64, usize, usize)> = vec![];
        let mut refusal = None;
        while self.written < size && refusal.is_none() {
            let mut batch = vec![];
            let mut bytes = 0;
            let mut conversations = vec![];
            while self.written + (batch.len() as u64) < size
                && batch.len() < self.options.batch_rows
                && bytes < self.options.batch_bytes
            {
                let message = self.generator.next().ok_or("Generator ended")?;
                bytes += message.text_bytes();
                conversations.push(message.conversation);
                batch.push(incoming(&message, &message.body));
            }
            let rows = batch.len();
            let sample = self.call("append", json!({ "batch": batch })).await?;
            match sample.reply {
                Ok(_) => {
                    calls.push((sample.ms, rows, bytes));
                    self.written += rows as u64;
                    self.text_bytes += bytes as u64;
                    self.conversations.extend(conversations);
                }
                Err(reply) => refusal = Some(reply),
            }
            if calls.len().is_multiple_of(200) {
                eprintln!(
                    "{} rows, {:.0} rows/s, last call {:.1} ms, server {:.0} MB",
                    self.written,
                    (self.written - from) as f64 / started.elapsed().as_secs_f64(),
                    sample.ms,
                    self.server.resident_mb()?
                );
            }
        }
        let rate = |part: &[(f64, usize, usize)]| {
            let seconds = part.iter().map(|c| c.0).sum::<f64>() / 1000.0;
            let mut ms = part.iter().map(|c| c.0).collect::<Vec<_>>();
            ms.sort_by(f64::total_cmp);
            let rows = part.iter().map(|c| c.1).sum::<usize>() as f64;
            let bytes = part.iter().map(|c| c.2).sum::<usize>() as f64;
            json!({
                "calls": part.len(),
                "rows_per_s": (rows / seconds).round(),
                "text_mb_per_s": (bytes / seconds / 1e4).round() / 100.0,
                "median_call_ms": ms.get(ms.len() / 2),
            })
        };
        let tenth = (calls.len() / 10).max(1).min(calls.len());
        note(
            "bulk",
            self.written,
            json!({
                "from_rows": from,
                "rows_per_call": self.options.batch_rows,
                "bytes_per_call": self.options.batch_bytes,
                "all": rate(&calls),
                "first_tenth": rate(&calls[..tenth]),
                "last_tenth": rate(&calls[calls.len() - tenth..]),
                "target": {"rows_per_s": 400, "text_mb_per_s": 3, "rows_per_call": 1000, "bytes_per_call": 8_000_000},
                "refusal": &refusal,
                "server_mb": self.server.resident_mb()?,
            }),
        );
        if refusal.is_some() {
            self.recover().await?;
        }
        Ok(refusal.is_none())
    }

    /// Restarts the server where the space no longer answers a read, and
    /// returns whether it answered.
    async fn recover(&mut self) -> Result<bool> {
        let usable = self.read("ingested", 1).await?.reply.is_ok();
        if !usable {
            self.server.restart()?;
            self.reconnect().await?;
        }
        Ok(usable)
    }

    /// A message that no generated message shares a key with.
    fn fresh(&mut self) -> Message {
        self.extra += 1;
        let n = self.extra;
        Message {
            ordinal: 0,
            key: format!("fresh-{n:07}"),
            conversation: 0,
            sender: "person1@example.com".into(),
            subject: format!("new message {n}"),
            snippet: "new".into(),
            body: "new".into(),
            // Later than every generated message, so it leads each window.
            sent_at: 9_000_000_000_000 + n as i64,
            from_me: false,
        }
    }

    /// Takes each read and write figure at the store's present size.
    async fn figures(&mut self) -> Result<()> {
        let rows = self.written;
        let samples = self.options.samples;
        let window = 50.min(rows as usize);

        let mut number = Series::default();
        let first = self.read("ingested", 1).await?;
        if let Ok(reply) = &first.reply {
            number.expect(
                "ingested",
                (rows + self.extra) as usize,
                scalar(reply).unwrap_or(-1.0) as usize,
            );
        }
        for _ in 0..samples {
            let sample = self.read("ingested", 1).await?;
            number.add(&sample);
        }
        report(
            "read.number.repeated",
            rows,
            &number,
            Target(None, None),
            None,
        );

        let (mut insert, mut recent, mut threads) =
            (Series::default(), Series::default(), Series::default());
        for _ in 0..samples {
            let message = self.fresh();
            let mut written = incoming(&message, &message.body);
            written["1"] = json!(format!("fresh-{}", self.extra));
            let sample = self.call("upsert", json!({ "batch": [written] })).await?;
            if !insert.add(&sample) {
                self.extra -= 1;
                break;
            }
            let sample = self.read("recent", 50).await?;
            if recent.add(&sample) {
                recent.expect("recent", window, listed(sample.reply.as_ref().unwrap()));
            }
            let sample = self.read("threads", 50).await?;
            if threads.add(&sample) {
                threads.expect("threads", window, listed(sample.reply.as_ref().unwrap()));
            }
        }
        report(
            "event.insert_by_key",
            rows,
            &insert,
            Target(Some(1.5), Some(4.0)),
            None,
        );
        if insert.refusal.is_some() {
            // The reads still say what they do with no write before them.
            for _ in 0..samples {
                let sample = self.read("recent", 50).await?;
                recent.add(&sample);
                let sample = self.read("threads", 50).await?;
                threads.add(&sample);
            }
        }
        report(
            "read.window.after_write",
            rows,
            &recent,
            Target(Some(0.1), Some(0.4)),
            None,
        );
        report(
            "read.newest_per_key.after_write",
            rows,
            &threads,
            Target(Some(5.0), None),
            None,
        );

        let mut update = Series::default();
        for n in 0..samples {
            // Spread the updated keys across the whole store.
            let ordinal = 1 + (n as u64 * 7_919) % rows;
            let message = Message {
                ordinal,
                key: format!("msg-{ordinal:07}"),
                conversation: self.conversations[ordinal as usize - 1],
                sender: "person1@example.com".into(),
                subject: format!("updated {n} at {rows}"),
                snippet: "updated".into(),
                body: Message::rare_token(ordinal),
                sent_at: 1_300_000_000_000 + ordinal as i64,
                from_me: false,
            };
            let sample = self
                .call(
                    "upsert",
                    json!({ "batch": [incoming(&message, &message.body)] }),
                )
                .await?;
            if !update.add(&sample) {
                break;
            }
        }
        report(
            "event.update_by_key",
            rows,
            &update,
            Target(Some(1.5), Some(4.0)),
            None,
        );

        let (mut select, mut thread) = (Series::default(), Series::default());
        for n in 0..samples {
            let ordinal = 1 + (n as u64 * 104_729) % rows;
            let conversation = self.conversations[ordinal as usize - 1];
            let expected = self
                .conversations
                .iter()
                .filter(|&&c| c == conversation)
                .count();
            let sample = self
                .call(
                    "select",
                    json!({ "conversation": format!("c{conversation}") }),
                )
                .await?;
            if !select.add(&sample) {
                break;
            }
            let sample = self.read("thread", 50).await?;
            if sample.server_ms.is_some() {
                let [read, decoded, pages] = self.last_work;
                note(
                    "work.rows_with_key",
                    rows,
                    json!({
                        "rows_read":read, "rows_decoded":decoded, "pages_read":pages,
                        "expected":expected.min(50)
                    }),
                );
            }
            if thread.add(&sample) {
                thread.expect(
                    "thread",
                    expected.min(50),
                    listed(sample.reply.as_ref().unwrap()),
                );
            }
        }
        report(
            "event.unrelated_value",
            rows,
            &select,
            Target(Some(1.5), Some(4.0)),
            None,
        );
        report(
            "read.rows_with_key.after_write",
            rows,
            &thread,
            Target(Some(0.1), Some(0.4)),
            None,
        );

        let (mut rare, mut common) = (Series::default(), Series::default());
        for n in 0..samples {
            let ordinal = 1 + (n as u64 * 15_485_863) % rows;
            let (text, series) = if n % 3 == 0 {
                (Message::rare_token(ordinal), &mut rare)
            } else {
                (common_query(&self.generator, n), &mut common)
            };
            let sample = self.call("search", json!({ "text": text })).await?;
            if sample.reply.is_err() {
                series.add(&sample);
                break;
            }
            let sample = self.read("hits", 50).await?;
            if series.add(&sample) {
                let found = listed(sample.reply.as_ref().unwrap());
                if n % 3 == 0 {
                    series.expect("hits", 1, found);
                }
                if sample.server_ms.is_some() {
                    let [read, decoded, pages] = self.last_work;
                    note(
                        "work.search",
                        rows,
                        json!({
                            "rare":n%3==0,"hits":found,
                            "rows_read":read,"rows_decoded":decoded,"pages_read":pages,
                        }),
                    );
                    // Query and selection each occupy a singleton input row.
                    if decoded > found as u64 + 2 {
                        series.wrong.get_or_insert_with(|| {
                            format!("Search decoded {decoded} rows for {found} hits")
                        });
                    }
                }
            }
        }
        for (i, (name, series)) in [
            ("read.search.rare_term", &rare),
            ("read.search.common_terms", &common),
        ]
        .into_iter()
        .enumerate()
        {
            let floor = self.search_floors.get(&rows).map(|pair| &pair[i]);
            let bound = |fraction, absolute: f64| {
                let ratio = floor.and_then(|f| f.percentile(fraction)).map(|ms| ms * 2.);
                if rows <= 100_000 {
                    Some(absolute.min(ratio.unwrap_or(absolute)))
                } else {
                    ratio
                }
            };
            report(
                name,
                rows,
                series,
                Target(bound(0.5, 8.), bound(0.95, 20.)),
                floor,
            );
        }
        // An empty query and selection keep later writes from paying for a search.
        self.call("search", json!({ "text": "" })).await?;
        self.call("select", json!({ "conversation": "" })).await?;
        note(
            "memory.after_figures",
            rows,
            json!({"server_mb": self.server.resident_mb()?}),
        );
        Ok(())
    }

    /// A new message until a subscriber of the thread list holds it.
    async fn freshness(&mut self) -> Result<()> {
        let rows = self.written;
        let (seen, mut arrivals) = tokio::sync::mpsc::unbounded_channel();
        let follower = self
            .client
            .open_further_session(self.credentials.clone())
            .await?;
        let address = self.address("threads")?;
        let task = tokio::task::spawn_local(async move {
            let result = follower
                .follow(
                    &address,
                    Read {
                        count: Some(50),
                        ..Read::default()
                    },
                    |_| {
                        let _ = seen.send(Ok(Instant::now()));
                        Ok(())
                    },
                )
                .await;
            if let Err(error) = result {
                let _ = seen.send(Err(error));
            }
        });
        let mut series = Series::default();
        // The first delivery is the baseline.
        if let Err(failure) = arrival(&mut arrivals, "no baseline").await {
            series.refusal = Some(failure);
        } else {
            for _ in 0..self.options.samples {
                let message = self.fresh();
                let mut written = incoming(&message, &message.body);
                written["1"] = json!(format!("fresh-{}", self.extra));
                let start = Instant::now();
                let sample = self.call("upsert", json!({ "batch": [written] })).await?;
                if sample.reply.is_err() {
                    series.add(&sample);
                    break;
                }
                match arrival(&mut arrivals, "no delivery").await {
                    Ok(at) => series
                        .ms
                        .push(at.duration_since(start).as_secs_f64() * 1000.0),
                    Err(failure) => {
                        series.refusal = Some(failure);
                        break;
                    }
                }
            }
        }
        note(
            "memory.with_subscriber",
            rows,
            json!({"server_mb": self.server.resident_mb()?, "target_mb": 200}),
        );
        task.abort();
        report(
            "fresh.write_to_subscriber",
            rows,
            &series,
            Target(Some(10.0), None),
            None,
        );
        Ok(())
    }

    /// The first read in a server process that has opened nothing: one
    /// number, and a window of rows.
    async fn wake(&mut self) -> Result<()> {
        for (figure, export, count) in [
            ("wake.first_read.number", "ingested", 1),
            ("wake.first_read.window", "recent", 50),
        ] {
            let mut series = Series::default();
            for _ in 0..self.options.samples.min(10) {
                self.server.restart()?;
                // The request that wakes the space can come before the
                // read, so the server's time is that of every request
                // since the restart.
                self.mark();
                self.reconnect().await?;
                let sample = self.read_since_mark(export, count, &[]).await?;
                if !series.add(&sample) {
                    break;
                }
            }
            report(
                figure,
                self.written,
                &series,
                Target(Some(15.0), Some(40.0)),
                None,
            );
        }
        Ok(())
    }

    /// Calls past a limit: what each refusal says, and whether the space
    /// answers afterwards. The first call's arguments are twice the bound on
    /// one event. The second call's arguments are within that bound, and its
    /// rows are more than one commit has held.
    async fn limit(&mut self) -> Result<()> {
        for (figure, bytes) in [
            ("limit.event_bytes", 2 << 20),
            ("limit.commit_size", 1_000_000),
        ] {
            let mut batch = vec![];
            let mut size = 0;
            while size < bytes {
                let mut message = self.fresh();
                message.key = format!("limit-{:07}", self.extra);
                message.body = "limit ".repeat(100);
                // Text crosses the interface as UTF-16.
                size += 2 * message.text_bytes() + 64;
                batch.push(incoming(&message, &message.body));
            }
            let rows = batch.len();
            let sample = self.call("append", json!({ "batch": batch })).await?;
            let accepted = sample.reply.is_ok();
            if !accepted {
                self.extra -= rows as u64;
            }
            let usable = self.recover().await?;
            note(
                figure,
                self.written,
                json!({
                    "rows_in_call": rows,
                    "argument_bytes": size,
                    "accepted": accepted,
                    "refusal": sample.reply.err(),
                    "space_usable_after": usable,
                    "target": "a refusal that names the limit and its value; the space stays usable",
                }),
            );
        }
        Ok(())
    }

    /// One text value of the stated length, written and read back.
    async fn text(&mut self) -> Result<()> {
        let units = self.options.text_units;
        let mut message = self.fresh();
        message.key = "text-value".into();
        let conversation = "text-value";
        let body = "a".repeat(units);
        let mut written = incoming(&message, &body);
        written["1"] = json!(conversation);
        let outcome = self
            .call("append", json!({ "batch": [written] }))
            .await?
            .reply
            .map(|_| ());
        let mut read_back = None;
        if outcome.is_ok() {
            self.call("select", json!({ "conversation": conversation }))
                .await?;
            let sample = self.read("thread", 50).await?;
            read_back = Some(match sample.reply {
                Ok(reply) => {
                    json!({"reply_bytes": reply.to_string().len(), "rows": listed(&reply)})
                }
                Err(refusal) => refusal,
            });
            self.call("select", json!({ "conversation": "" })).await?;
        } else {
            self.extra -= 1;
        }
        note(
            "text.one_value",
            self.written,
            json!({
                "utf16_units": units,
                "written": outcome.is_ok(),
                "refusal": outcome.err(),
                "read_back": read_back,
                "target_units": 1 << 20,
            }),
        );
        Ok(())
    }

    fn disk(&self) -> Result<()> {
        let bytes = self.server.disk_bytes()?;
        note(
            "disk",
            self.written,
            json!({
                "store_bytes": bytes,
                "text_bytes": self.text_bytes,
                "ratio": (bytes as f64 / self.text_bytes.max(1) as f64 * 100.0).round() / 100.0,
                "target_ratio": 3,
                "ceiling_ratio": 5,
            }),
        );
        Ok(())
    }
}

/// The same reads and writes on the hand-written store.
/// Use the same three distinct frequent terms for the floor and the pattern.
fn common_query(generator: &Generator, n: usize) -> String {
    let pair = generator.common_words(n);
    let other = generator.common_words(n.wrapping_add(1));
    format!("{pair} {}", other.split_once(' ').unwrap().0)
}

type SearchFloors = std::collections::BTreeMap<u64, [Series; 2]>;

fn floors(options: &Options) -> Result<SearchFloors> {
    let mut search_floors = SearchFloors::new();
    let samples = options.samples.max(300);
    let path = options.work.join("floor.db");
    let mut store = floor::Floor::create(&path)?;
    let size = *options.sizes.last().unwrap();
    let mut generator = Generator::new(options.shape);
    let mut conversations = vec![];
    let mut text_bytes = 0u64;
    let mut written = 0;
    let mut bulk_seconds = 0.;
    let mut started = Instant::now();
    for &target in &options.sizes {
        while written < target {
            let batch = generator
                .by_ref()
                .take((target - written).min(options.batch_rows as u64) as usize)
                .collect::<Vec<_>>();
            text_bytes += batch.iter().map(Message::text_bytes).sum::<usize>() as u64;
            conversations.extend(batch.iter().map(|m| m.conversation));
            store.write(&batch)?;
            written += batch.len() as u64;
        }
        bulk_seconds += started.elapsed().as_secs_f64();
        let mut pair = [Series::default(), Series::default()];
        for n in 0..samples {
            let ordinal = 1 + (n as u64 * 15_485_863) % target;
            pair[0]
                .ms
                .push(store.search(&Message::rare_token(ordinal))?.0);
            pair[1]
                .ms
                .push(store.search(&common_query(&generator, n))?.0);
        }
        for (name, series) in [
            "floor.read.search.rare_term",
            "floor.read.search.common_terms",
        ]
        .into_iter()
        .zip(&pair)
        {
            report(name, target, series, Target(None, None), None);
        }
        search_floors.insert(target, pair);
        started = Instant::now();
    }
    let seconds = bulk_seconds;
    store.checkpoint()?;
    note(
        "floor.bulk",
        size,
        json!({
            "rows_per_s": (size as f64 / seconds).round(),
            "text_mb_per_s": (text_bytes as f64 / seconds / 1e4).round() / 100.0,
            "rows_per_transaction": options.batch_rows,
            "store_bytes": path.metadata()?.len(),
            "text_bytes": text_bytes,
        }),
    );
    let series = |run: &mut dyn FnMut(usize) -> rusqlite::Result<(f64, usize)>| -> Result<Series> {
        let mut series = Series::default();
        for n in 0..samples {
            series.ms.push(run(n)?.0);
        }
        Ok(series)
    };
    report(
        "floor.read.window",
        size,
        &series(&mut |_| store.recent())?,
        Target(None, None),
        None,
    );
    report(
        "floor.read.newest_per_key",
        size,
        &series(&mut |_| store.threads())?,
        Target(None, None),
        None,
    );
    report(
        "floor.read.rows_with_key",
        size,
        &series(&mut |n| store.thread(conversations[(n * 104_729) % size as usize]))?,
        Target(None, None),
        None,
    );
    report(
        "floor.read.one_by_key",
        size,
        &series(&mut |n| store.by_key(&format!("msg-{:07}", 1 + (n * 7_919) % size as usize)))?,
        Target(None, None),
        None,
    );
    let mut insert = Series::default();
    let mut update = Series::default();
    for (n, message) in generator.by_ref().take(samples).enumerate() {
        let start = Instant::now();
        store.write(std::slice::from_ref(&message))?;
        insert.ms.push(start.elapsed().as_secs_f64() * 1000.0);
        let start = Instant::now();
        store.update(
            &format!("msg-{:07}", 1 + (n * 7_919) % size as usize),
            "updated",
        )?;
        update.ms.push(start.elapsed().as_secs_f64() * 1000.0);
    }
    report(
        "floor.event.insert",
        size,
        &insert,
        Target(None, None),
        None,
    );
    report(
        "floor.event.update_by_key",
        size,
        &update,
        Target(None, None),
        None,
    );
    drop(store);
    for suffix in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(options.work.join(format!("floor.db{suffix}")));
    }
    Ok(search_floors)
}

async fn connect(endpoint: &str, credentials: &Arc<Credentials>, journal: &Path) -> Result<Client> {
    Client::connect(
        endpoint,
        credentials.clone(),
        Journal(journal.to_owned()),
        None,
    )
    .await
}

async fn measure(options: Options) -> Result<()> {
    std::fs::create_dir_all(&options.work)?;
    let search_floors = if options.floor {
        floors(&options)?
    } else {
        Default::default()
    };
    let work = options.work.canonicalize()?;
    let key = work.join("owner.key");
    let deployment = work.join("deployment");
    let journal = work.join("journal");
    if deployment.exists() {
        return Err("The work directory already holds a deployment".into());
    }
    let cf = options.cf.clone();
    let text = |path: &Path| path.to_str().map(str::to_owned).ok_or("Path is not UTF-8");
    run(&cf, &[], &["keygen", &text(&key)?])?;
    let listen = format!("127.0.0.1:{}", options.port);
    run(
        &cf,
        &[],
        &[
            "init",
            &text(&deployment)?,
            "--creator-key",
            &text(&key)?,
            "--creator-limit",
            "64",
            "--listen",
            &listen,
        ],
    )?;
    let server = Server {
        child: Server::spawn(&cf, &deployment)?,
        cf: cf.clone(),
        deployment,
    };
    let endpoint = format!("ws://{listen}");
    let seed: [u8; 32] = std::fs::read(&key)?
        .try_into()
        .map_err(|_| "Expected a 32-byte seed")?;
    let credentials = Arc::new(Credentials {
        signer: SigningKey::from_seed(&seed),
        chain: vec![],
        scope: None,
        deployment: None,
    });
    let client = connect(&endpoint, &credentials, &journal).await?;
    let setup = work.join("journal-setup");
    let env = [
        ("CF_SERVER", endpoint.as_str()),
        ("CF_KEY_FILE", &text(&key)?),
        ("CF_JOURNAL", &text(&setup)?),
    ];
    let pattern = Path::new(env!("CARGO_MANIFEST_DIR")).join("mail/main.ts");
    let space = run(&cf, &env, &["create"])?["address"]
        .as_str()
        .ok_or("No space address")?
        .to_owned();
    let lineage = run(&cf, &env, &["save", &space, &text(&pattern)?, "--first"])?["lineage"]
        .as_str()
        .ok_or("No lineage")?
        .to_owned();
    let app = run(&cf, &env, &["instantiate", &space, &lineage])?["instance"]
        .as_str()
        .ok_or("No instance")?
        .to_owned();
    note(
        "run",
        0,
        json!({
            "pattern": "workloads/mail/main.ts",
            "sizes": options.sizes,
            "body_bytes_mean": options.shape.body_bytes,
            "seed": options.shape.seed,
            "samples": options.samples,
            "path": "row client over a loopback socket; each read and call is a resolve, a describe, and the operation",
            "endpoint": "from the client's request to its reply; a call's reply follows the durable commit",
            "load_average": std::fs::read_to_string("/proc/loadavg").ok().or_else(|| {
                Command::new("sysctl").args(["-n", "vm.loadavg"]).output().ok().and_then(|o| String::from_utf8(o.stdout).ok())
            }).map(|s| s.trim().to_owned()),
        }),
    );
    let mut mail = Mail {
        generator: Generator::new(options.shape),
        options,
        server,
        endpoint,
        credentials,
        client,
        journal,
        app,
        conversations: vec![],
        written: 0,
        text_bytes: 0,
        extra: 0,
        work_read: 0,
        last_work: [0; 3],
        search_floors,
    };
    for size in mail.options.sizes.clone() {
        let filled = mail.fill(size).await?;
        if mail.written != 0 {
            mail.figures().await?;
            mail.disk()?;
        }
        if !filled {
            break;
        }
    }
    mail.freshness().await?;
    mail.text().await?;
    mail.limit().await?;
    mail.wake().await?;
    Ok(())
}

pub fn main() -> Result<()> {
    let options = options()?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    tokio::task::LocalSet::new().block_on(&runtime, measure(options))
}

#[test]
fn a_target_requires_both_percentiles_on_the_judged_clock() {
    let mut series = Series {
        ms: vec![1.; 300],
        ..Default::default()
    };
    let status = |series: &Series| {
        figure_record("test", 1, series, Target(Some(1.), Some(2.)), None)["status"].clone()
    };
    assert_eq!(status(&series), "met");
    series.server_ms = vec![1.; 300];
    series.server_ms[280..].fill(3.);
    assert_eq!(status(&series), "missed");
    series.server_ms[280..].fill(2.);
    assert_eq!(status(&series), "met");
    series.ms.pop();
    assert_eq!(status(&series), "measured");
    assert_eq!(
        figure_record("test", 1, &series, Target(Some(1.), None), None)["status"],
        "met"
    );
}

#[tokio::test]
async fn a_refused_thread_list_reports_the_bound_instead_of_a_missing_baseline() {
    let refusal = json!({"status":"refused","class":"budget","detail":{"Limit":{"limit":"elements","value":4096}}});
    let (seen, mut arrivals) = tokio::sync::mpsc::unbounded_channel();
    seen.send(Err(Failure(refusal.clone()).into())).unwrap();
    assert_eq!(arrival(&mut arrivals, "no baseline").await, Err(refusal));
}
