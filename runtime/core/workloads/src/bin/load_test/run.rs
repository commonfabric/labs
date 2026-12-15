//! Separates authentication, cold subscription, ping and open-loop write traffic.
use super::{
    fixture::{Fixture, key},
    stats::{Observations, distribution, summarize},
    wire::{self, Socket},
};
use commonfabric_core_client::{Result, random};
use commonfabric_core_protocol::protocol::{Disposition, FrameMessage, Outcome};
use futures_util::{SinkExt, StreamExt, stream};
use serde_json::json;
use std::{
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::time::{sleep_until, timeout, timeout_at};
use tokio_tungstenite::tungstenite::Message;

#[derive(Clone, Copy)]
pub struct Load {
    events: usize,
    duration: Duration,
    burst: usize,
}

impl Load {
    pub fn parse(events: &str, seconds: &str, burst: &str) -> Result<Self> {
        let events = events.parse()?;
        let duration = Duration::from_secs(seconds.parse()?);
        let burst = burst.parse()?;
        if duration.is_zero() || burst == 0 || duration.as_secs() > 3600 {
            return Err("Expected 1..3600 seconds and a positive login burst".into());
        }
        Ok(Self {
            events,
            duration,
            burst,
        })
    }

    /// Counts assigned writes even when the final cycle or room is partial.
    fn expected(self, room: usize, rooms: usize, users: usize) -> usize {
        let assigned = |n: usize| n.saturating_sub(room).div_ceil(rooms);
        (self.events / users) * assigned(users) + assigned(self.events % users)
    }

    fn due(self, index: usize) -> Duration {
        self.duration.mul_f64(index as f64 / self.events as f64)
    }
}

async fn activity(
    socket: &mut Socket,
    f: &Fixture,
    load: Load,
    start: Instant,
    row: &mut Observations,
) -> Result<()> {
    let room = row.user % f.rooms.len();
    let expected = load.expected(room, f.rooms.len(), f.users);
    let mut next = row.user;
    while next < load.events || !row.pending.is_empty() || row.deltas.len() < expected {
        let due = start + load.due(next.min(load.events));
        tokio::select! {
            _ = sleep_until(due.into()), if next < load.events => {
                if start.elapsed() >= load.duration {
                    next = load.events;
                    continue;
                }
                let id = random()?;
                let message = wire::edit(f, f.rooms[room], id, &format!("Meeting {next:010}"))?;
                let sent = Instant::now();
                row.lateness.push((sent - due).as_secs_f64());
                row.pending.insert(id, sent);
                socket.send(message).await?;
                next = next.saturating_add(f.users);
            }
            msg = wire::receive(socket) => {
                observe(row, &msg?.into_data(), Instant::now())?;
            }
        }
    }
    Ok(())
}

/// Each fixture changes one shared output per commit. All subscribers start
/// together and see the same order. A writer's receipt identifies its delta
/// within that order, even when projection positions repeat.
fn observe(row: &mut Observations, data: &[u8], at: Instant) -> Result<()> {
    let (frame, ended) = FrameMessage::decode_batch(data)?;
    if !ended.is_empty() {
        return Err("Subscription ended".into());
    }
    if frame.deltas.len() > 1 || frame.replies.len() > 1 {
        return Err("Ambiguous delivery batch".into());
    }
    row.frames.push(at);
    let delivered = frame.deltas.first().map(|_| row.deltas.len() as u64);
    for delta in frame.deltas {
        if delta.sub_id != 1 {
            return Err("Unknown subscription".into());
        }
        let changes = commonfabric_core_protocol::payload::decode_projection(&delta.delta, true)
            .ok_or("Invalid delta")?;
        if changes.values().all(|edits| edits.is_empty()) {
            return Err("Empty delta".into());
        }
        row.deltas.push(at);
    }
    for reply in frame.replies {
        let sent = row
            .pending
            .remove(reply.client_event_id.as_slice())
            .ok_or("Unknown receipt")?;
        if let Outcome::Receipt(r) = &reply.kind
            && let Disposition::Committed { .. } = &r.disposition
        {
            let ordinal = delivered.ok_or("No delta with commit")?;
            row.commits.push((ordinal, sent, at));
        } else {
            if row.refusals == 0 && row.user == 0 {
                eprintln!("First refusal {:?}", reply.kind);
            }
            row.refusals += 1;
        }
    }
    Ok(())
}

const LIMIT: Duration = Duration::from_secs(60);

pub async fn run(path: &Path, url: &str, load: Load) -> Result<()> {
    let f: Arc<Fixture> = Arc::new(serde_json::from_slice(&std::fs::read(path)?)?);
    if f.rooms.is_empty() || f.rooms.len() > f.users {
        return Err("Invalid room count".into());
    }
    let url = Arc::new(url.to_owned());
    let mut failures = Vec::new();
    let mut login = Vec::new();
    let mut sockets = Vec::new();
    let mut wake = Vec::new();
    let mut pings = Vec::new();
    eprintln!("phase login");
    let begin = Instant::now();
    let mut opening = stream::iter(0..f.users)
        .map(|i| {
            let url = url.clone();
            let seed = f.seed;
            tokio::spawn(async move {
                let signer = key(seed, i);
                let t = Instant::now();
                let s = timeout(LIMIT, wire::login(&url, signer)).await;
                (i, t.elapsed().as_secs_f64(), s)
            })
        })
        .buffer_unordered(load.burst);
    while let Some(task) = opening.next().await {
        let (i, elapsed, result) = task?;
        match result {
            Ok(Ok(s)) => {
                login.push(elapsed);
                sockets.push((i, s));
            }
            Ok(Err(e)) => failures.push(e.to_string()),
            Err(_) => failures.push("Login timeout".into()),
        }
    }
    let login_s = begin.elapsed().as_secs_f64();
    let logged_in = sockets.len();
    eprintln!("phase subscribe");
    let begin = Instant::now();
    let mut subscribing = stream::iter(sockets)
        .map(|(i, mut s)| {
            let room = f.rooms[i % f.rooms.len()];
            let view = f.view;
            tokio::spawn(async move {
                let t = Instant::now();
                let result = timeout(LIMIT, wire::subscribe(&mut s, room, view)).await;
                (i, s, t.elapsed().as_secs_f64(), result)
            })
        })
        .buffer_unordered(load.burst);
    let mut ready = Vec::new();
    while let Some(task) = subscribing.next().await {
        let (i, s, elapsed, result) = task?;
        match result {
            Ok(Ok(())) => {
                wake.push(elapsed);
                ready.push((i, s));
            }
            Ok(Err(e)) => failures.push(e.to_string()),
            Err(_) => failures.push("Subscribe timeout".into()),
        }
    }
    let subscribe_s = begin.elapsed().as_secs_f64();
    let subscribed = ready.len();
    eprintln!("phase ping");
    let mut probing = stream::iter(ready)
        .map(|(i, mut s)| {
            tokio::spawn(async move {
                let t = Instant::now();
                let result: Result<()> = async {
                    s.send(Message::Ping(b"load".to_vec().into())).await?;
                    let reply = timeout(LIMIT, wire::receive(&mut s)).await??;
                    if !matches!(reply,Message::Pong(data) if data.as_ref()==b"load") {
                        return Err("Missing pong".into());
                    }
                    Ok(())
                }
                .await;
                (i, s, t.elapsed().as_secs_f64(), result)
            })
        })
        .buffer_unordered(load.burst);
    let mut active = Vec::new();
    while let Some(task) = probing.next().await {
        let (i, s, elapsed, result) = task?;
        match result {
            Ok(()) => {
                pings.push(elapsed);
                active.push((i, s));
            }
            Err(e) => failures.push(e.to_string()),
        }
    }
    let mut record = json!({
        "users": f.users, "spaces": f.rooms.len(), "pattern": f.pattern,
        "burst": load.burst, "events": load.events, "seconds": load.duration.as_secs(),
        "logged_in": logged_in, "login_ms": distribution(login),
        "login_s": login_s, "logins_s": logged_in as f64 / login_s,
        "subscribed": subscribed, "subscribe_ms": distribution(wake),
        "subscribe_s": subscribe_s, "ping_ms": distribution(pings),
        "setup_errors": failures.len(), "setup_first_error": failures.first()
    });
    if load.events > 0 && failures.is_empty() {
        eprintln!("phase active");
        let start = Instant::now();
        let end = start + load.duration;
        let mut tasks = vec![];
        for (user, mut socket) in active {
            let f = f.clone();
            tasks.push(tokio::spawn(async move {
                let mut row = Observations {
                    user,
                    ..Default::default()
                };
                let outcome = timeout_at(
                    (end + Duration::from_secs(5)).into(),
                    activity(&mut socket, &f, load, start, &mut row),
                )
                .await;
                row.error = match outcome {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => Some(e.to_string()),
                    Err(_) => Some("Drain deadline".into()),
                };
                (socket, row)
            }));
        }
        let mut rows = vec![];
        let mut held = vec![];
        for task in tasks {
            let (s, row) = task.await?;
            held.push(s);
            rows.push(row);
        }
        eprintln!("phase finished");
        record["elapsed"] = json!(start.elapsed().as_secs_f64());
        record["traffic"] = summarize(
            &rows,
            f.rooms.len(),
            f.users,
            end,
            load.duration.as_secs_f64(),
        );
    }
    println!("{record}");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn partial_period_preserves_uneven_room_sizes() {
        let load = Load::parse("13", "5", "32").unwrap();
        assert_eq!(load.expected(0, 2, 5), 8);
        assert_eq!(load.expected(1, 2, 5), 5);
    }

    #[test]
    fn pacing_staggers_writers_across_each_period() {
        let load = Load::parse("500", "5", "32").unwrap();
        assert_eq!(load.due(100), Duration::from_secs(1));
        assert!(Load::parse("1", "0", "32").is_err());
        assert!(Load::parse("1", "1", "0").is_err());
    }
}
