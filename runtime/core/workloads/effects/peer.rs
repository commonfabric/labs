//! A loopback HTTP model with an independent delivery log and response cache.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::TcpStream,
};

pub const CHUNKS: usize = 500;

pub fn part(index: usize) -> String {
    format!("<b>{index}🌿</b>")
}

#[derive(Default)]
pub struct Model {
    attempts: Vec<String>,
    effects: BTreeMap<String, (Value, String, String)>,
    titles: usize,
    turns: usize,
}

impl Model {
    async fn request(socket: &mut TcpStream) -> (String, Value) {
        let mut reader = BufReader::new(socket);
        let mut line = String::new();
        reader.read_line(&mut line).await.unwrap();
        assert_eq!(line, "POST /model HTTP/1.1\r\n");
        let mut headers = BTreeMap::new();
        loop {
            line.clear();
            assert_ne!(reader.read_line(&mut line).await.unwrap(), 0);
            if line == "\r\n" {
                break;
            }
            let (name, value) = line.trim_end().split_once(": ").unwrap();
            assert!(
                headers
                    .insert(name.to_ascii_lowercase(), value.to_owned())
                    .is_none()
            );
        }
        assert_eq!(headers["content-type"], "application/json");
        let key = headers.remove("idempotency-key").unwrap();
        assert_eq!(key.len(), 64);
        let len = headers["content-length"].parse::<usize>().unwrap();
        assert!(len < super::space::LIMIT);
        let mut bytes = vec![0; len];
        reader.read_exact(&mut bytes).await.unwrap();
        (key, serde_json::from_slice(&bytes).unwrap())
    }

    fn generate(&mut self, request: &Value) -> (String, String) {
        assert_eq!(request["model"], "small");
        // The model writes its answer as text.
        let json_reply = |answer: Value| {
            let message = json!({"role":"assistant","content":answer.to_string()});
            let body = json!({"choices":[{"message":message}]});
            ("application/json".into(), body.to_string())
        };
        let [system, prompt] = [0, 1].map(|n| request["messages"][n]["content"].as_str().unwrap());
        if let Some(format) = request.get("response_format") {
            let input = super::generate::input();
            assert_eq!(format["json_schema"]["schema"], input["schema"]);
            assert_eq!(
                [system, prompt],
                ["system", "prompt"].map(|key| input[key].as_str().unwrap())
            );
            self.titles += 1;
            return json_reply(json!({"title":"Monday Plumbing"}));
        }
        self.turns += 1;
        let rows: Vec<Value> = serde_json::from_str(prompt).unwrap();
        let context: Value = serde_json::from_str(system.lines().nth(1).unwrap()).unwrap();
        let handle = context["handles"][0].as_str().unwrap();
        let last = rows.last().unwrap();
        let call = |name: &str, text: &str| json!({"name":name,"input":text,"handle":handle});
        match last["content"].as_str().unwrap() {
            "File notes" => json_reply(
                json!({"text":"Draft","calls":[call("createNote", "Capture Log"), call("publish", "Capture Log")]}),
            ),
            "Ask me" => {
                json_reply(json!({"text":"Review","calls":[call("confirm", "Approved draft")]}))
            }
            "Hello" | "Committed" => {
                if last["role"] == "tool" {
                    assert!(rows.iter().any(|row| row["content"] == "Ask me"));
                }
                let mut body = String::new();
                for i in 0..CHUNKS {
                    let event = json!({"choices":[{"delta":{"content":part(i)}}]});
                    body.push_str(&format!("data: {event}\n\n"));
                }
                body.push_str("data: [DONE]\n\n");
                ("text/event-stream".into(), body)
            }
            other => panic!("unexpected prompt {other:?}"),
        }
    }

    pub async fn serve(&mut self, mut socket: TcpStream) {
        let (key, request) = Self::request(&mut socket).await;
        self.attempts.push(key.clone());
        let fresh = !self.effects.contains_key(&key);
        if fresh {
            let (mime, body) = self.generate(&request);
            self.effects
                .insert(key.clone(), (request.clone(), mime, body));
        }
        let (original, mime, body) = &self.effects[&key];
        assert_eq!(original, &request);
        // Lose the first generation after carrying it out. Only a retry with
        // the same key can obtain this result without paying a second time.
        if fresh && self.titles == 1 && request.get("response_format").is_some() {
            return;
        }
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        socket.write_all(header.as_bytes()).await.unwrap();
        if self.attempts.len() == 1 {
            let (first, _) = body.split_once("\n\n").unwrap();
            socket
                .write_all(format!("{first}\n\n").as_bytes())
                .await
                .unwrap();
            // Hold the remaining events until the worker actually exits.
            assert_eq!(socket.read(&mut [0]).await.unwrap(), 0);
        } else {
            socket.write_all(body.as_bytes()).await.unwrap();
        }
    }

    pub fn figures(&self, approved: Vec<String>) -> Value {
        // Compare the HTTP log with actual request IDs from successful turns.
        // The journal can resend only the interrupted turn and the lost title.
        assert_eq!(approved.len(), 7);
        let extra = self
            .attempts
            .iter()
            .filter(|k| !approved.contains(k))
            .count();
        assert_eq!(extra, 0);
        for (index, key) in approved.iter().enumerate() {
            let attempts = self.attempts.iter().filter(|k| *k == key).count();
            assert_eq!(attempts, if matches!(index, 0 | 4) { 2 } else { 1 });
        }
        let duplicates = self.turns + self.titles - self.effects.len();
        assert_eq!(duplicates, 0);
        assert_eq!((self.turns, self.titles), (4, 3));
        assert_eq!(self.attempts.len(), 9);
        assert_eq!(self.effects.len(), approved.len());
        json!({
            "http_attempts": self.attempts.len(),
            "logical_effects": self.effects.len(),
            "duplicate_effects": duplicates,
            "over_ceiling_requests": extra,
        })
    }
}
