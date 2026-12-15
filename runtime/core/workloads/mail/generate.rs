//! Generates a synthetic mail store from a seed.
//!
//! The shape follows a large connector store: about one message in eight
//! joins an existing conversation, a subject of three to nine words, a
//! snippet of 200 characters, and a body whose length is exponentially
//! distributed around a stated mean. Words are drawn from a fixed vocabulary
//! with a Zipf distribution, so a text search has both common and rare terms.
//! Every message ends with a token that no other message holds.

/// One generated message.
#[derive(Clone, Debug)]
pub struct Message {
    /// The ordinal of the message, from 1.
    pub ordinal: u64,
    pub key: String,
    /// The ordinal of the conversation, from 1.
    pub conversation: u64,
    pub sender: String,
    pub subject: String,
    pub snippet: String,
    pub body: String,
    pub sent_at: i64,
    pub from_me: bool,
}

impl Message {
    /// The name a pattern stores for the conversation.
    pub fn conversation_name(&self) -> String {
        format!("c{}", self.conversation)
    }

    /// The token that only this message's body holds.
    pub fn rare_token(ordinal: u64) -> String {
        format!("ref{ordinal:07}")
    }

    /// The bytes of text this message holds.
    pub fn text_bytes(&self) -> usize {
        self.body.len() + self.snippet.len() + self.subject.len() + self.sender.len()
    }
}

/// What the generator varies.
#[derive(Clone, Copy, Debug)]
pub struct Shape {
    pub seed: u64,
    /// The mean body length in bytes. Zero generates a body that holds only
    /// the rare token.
    pub body_bytes: usize,
    /// The longest body in bytes. Zero sets no bound.
    pub body_cap: usize,
    /// The probability that a message starts a conversation.
    pub new_conversation: f64,
}

impl Default for Shape {
    fn default() -> Self {
        Self {
            seed: 1,
            body_bytes: 7_300,
            body_cap: 0,
            new_conversation: 0.88,
        }
    }
}

/// SplitMix64, which gives the same sequence on every platform.
struct Random(u64);

impl Random {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A value in `[0, 1)`.
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// A value in `[low, high]`.
    fn between(&mut self, low: u64, high: u64) -> u64 {
        low + self.next() % (high - low + 1)
    }
}

/// Ranks drawn with probability proportional to `1 / (rank + 1)`.
struct Zipf(Vec<f64>);

impl Zipf {
    fn new(size: usize) -> Self {
        let mut total = 0.0;
        Self(
            (0..size)
                .map(|rank| {
                    total += 1.0 / (rank + 1) as f64;
                    total
                })
                .collect(),
        )
    }

    fn draw(&self, random: &mut Random) -> usize {
        let at = random.unit() * self.0[self.0.len() - 1];
        self.0
            .partition_point(|&sum| sum <= at)
            .min(self.0.len() - 1)
    }
}

const VOCABULARY: usize = 30_000;
const PARAGRAPHS: usize = 4_000;
const SENDERS: usize = 3_000;
const RECENT_CONVERSATIONS: usize = 5_000;
const SNIPPET_BYTES: usize = 200;

/// An endless, deterministic sequence of messages.
pub struct Generator {
    shape: Shape,
    random: Random,
    vocabulary: Vec<String>,
    words: Zipf,
    paragraphs: Vec<String>,
    mean_paragraph: f64,
    senders: Zipf,
    recent: std::collections::VecDeque<u64>,
    conversations: u64,
    ordinal: u64,
    sent_at: i64,
}

impl Generator {
    pub fn new(shape: Shape) -> Self {
        let mut random = Random(shape.seed);
        let onsets = [
            "b", "c", "d", "f", "g", "h", "l", "m", "n", "p", "r", "s", "t", "v", "st", "tr", "pl",
            "gr",
        ];
        let vowels = ["a", "e", "i", "o", "u", "ai", "ou", "ea"];
        let mut seen = std::collections::BTreeSet::new();
        while seen.len() < VOCABULARY {
            let mut word = String::new();
            for _ in 0..random.between(1, 4) {
                word.push_str(onsets[random.between(0, onsets.len() as u64 - 1) as usize]);
                word.push_str(vowels[random.between(0, vowels.len() as u64 - 1) as usize]);
            }
            seen.insert(word);
        }
        let vocabulary = seen.into_iter().collect::<Vec<_>>();
        let words = Zipf::new(VOCABULARY);
        let mut generator = Self {
            shape,
            random,
            vocabulary,
            words,
            paragraphs: vec![],
            mean_paragraph: 0.0,
            senders: Zipf::new(SENDERS),
            recent: Default::default(),
            conversations: 0,
            ordinal: 0,
            sent_at: 1_300_000_000_000,
        };
        for _ in 0..PARAGRAPHS {
            let count = generator.random.between(60, 140);
            let paragraph = generator.text(count);
            generator.paragraphs.push(paragraph);
        }
        generator.mean_paragraph =
            generator.paragraphs.iter().map(String::len).sum::<usize>() as f64 / PARAGRAPHS as f64;
        generator
    }

    fn text(&mut self, count: u64) -> String {
        let mut out = String::new();
        for i in 0..count {
            if i != 0 {
                out.push(' ');
            }
            out.push_str(&self.vocabulary[self.words.draw(&mut self.random)]);
        }
        out
    }

    /// Two common words that the vocabulary's most frequent ranks hold.
    pub fn common_words(&self, rank: usize) -> String {
        // The vocabulary is sorted by name and the Zipf rank indexes it, so
        // low indexes are the frequent words.
        format!(
            "{} {}",
            self.vocabulary[rank % 16],
            self.vocabulary[(rank / 16) % 16 + 16]
        )
    }
}

impl Iterator for Generator {
    type Item = Message;

    fn next(&mut self) -> Option<Message> {
        self.ordinal += 1;
        let conversation =
            if self.recent.is_empty() || self.random.unit() < self.shape.new_conversation {
                self.conversations += 1;
                self.recent.push_back(self.conversations);
                if self.recent.len() > RECENT_CONVERSATIONS {
                    self.recent.pop_front();
                }
                self.conversations
            } else {
                self.recent[self.random.between(0, self.recent.len() as u64 - 1) as usize]
            };
        self.sent_at += self.random.between(1_000, 4_000_000) as i64;
        let sender = format!("person{}@example.com", self.senders.draw(&mut self.random));
        let subject_words = self.random.between(3, 9);
        let subject = self.text(subject_words);
        let from_me = self.random.unit() < 0.2;
        let rare = Message::rare_token(self.ordinal);
        let body = if self.shape.body_bytes == 0 {
            // A header-only message keeps its rare token in a short body, so
            // the search for one message has the same answer in both shapes.
            rare
        } else {
            let mut target =
                (-(1.0 - self.random.unit()).ln() * self.shape.body_bytes as f64).max(200.0);
            if self.shape.body_cap != 0 {
                target = target.min(self.shape.body_cap as f64);
            }
            let count = ((target / self.mean_paragraph).round() as u64).max(1);
            let mut body = String::with_capacity(target as usize + 256);
            for _ in 0..count {
                let at = self.random.between(0, PARAGRAPHS as u64 - 1) as usize;
                body.push_str(&self.paragraphs[at]);
                body.push_str("\n\n");
            }
            if self.shape.body_cap != 0 {
                // The token stays a word of its own after a cut paragraph.
                body.truncate(self.shape.body_cap.saturating_sub(rare.len() + 2));
                body.push_str("\n\n");
            }
            body.push_str(&rare);
            body
        };
        // The vocabulary is ASCII, so a byte offset is a character boundary.
        let snippet = if self.shape.body_bytes == 0 {
            let words = self.random.between(20, 30);
            let mut text = self.text(words);
            text.truncate(SNIPPET_BYTES);
            text
        } else {
            body[..body.len().min(SNIPPET_BYTES)].to_owned()
        };
        Some(Message {
            ordinal: self.ordinal,
            key: format!("msg-{:07}", self.ordinal),
            conversation,
            sender,
            subject,
            snippet,
            body,
            sent_at: self.sent_at,
            from_me,
        })
    }
}
