//! The messages of the browser protocol, as both ends write and read them
//! (agent browsing, "The browser protocol"). The harness writes requests and
//! reads results; a host does the reverse, so each type does both.

use crate::wire::{Fields, Malformed, Read};

/// Declares an enumeration that a field holds as one of a closed list of
/// words.
macro_rules! words {
    ($(#[$doc:meta])* $name:ident { $($variant:ident = $word:literal),* $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
        pub enum $name { $($variant),* }

        impl $name {
            /// The word that names this value.
            pub fn word(self) -> &'static str {
                match self { $(Self::$variant => $word),* }
            }

            /// The value a word names.
            pub fn parse(word: &str) -> Result<Self, Malformed> {
                match word { $($word => Ok(Self::$variant),)* _ => Err(Malformed) }
            }
        }
    };
}

words!(
    /// A session's kind.
    Kind { ReadOnly = "read-only", LockedDown = "locked-down" }
);
words!(
    /// Where a scroll goes.
    Direction { Up = "up", Down = "down", Left = "left", Right = "right" }
);
words!(
    /// What `get` reads.
    Get { Title = "title", Url = "url", Text = "text" }
);
words!(
    /// A load state `wait` waits for.
    LoadState { DomContentLoaded = "domcontentloaded", Load = "load", NetworkIdle = "networkidle" }
);
words!(
    /// A key `press` may name: one that moves, submits or dismisses, and
    /// none that puts a character into the page.
    Key {
        Enter = "Enter", Tab = "Tab", Escape = "Escape", Backspace = "Backspace",
        Delete = "Delete", ArrowUp = "ArrowUp", ArrowDown = "ArrowDown",
        ArrowLeft = "ArrowLeft", ArrowRight = "ArrowRight", Home = "Home", End = "End",
        PageUp = "PageUp", PageDown = "PageDown",
    }
);
words!(
    /// Why the person is asked to act on a page (rule 14).
    Reason { OneTimeCode = "one-time-code", Challenge = "challenge", Choice = "choice" }
);
words!(
    /// Where a sign-in copies from (rule 10).
    From { OwnProfile = "own-profile", Owner = "owner" }
);
words!(
    /// How the person ended a hand-off or a sign-in from `owner`.
    Handoff { Done = "done", Declined = "declined" }
);
words!(
    /// A result's status.
    Status {
        Ok = "ok", StaleRef = "stale-ref", OwnerOnlyField = "owner-only-field",
        SessionEnded = "session-ended", OffSite = "off-site", WrongKind = "wrong-kind",
        Invalid = "invalid", Failed = "failed", Unsupported = "unsupported",
    }
);
words!(
    /// Why a host ended a scope.
    Ended { Quit = "quit", Person = "person", Fault = "fault" }
);

/// What `open` or `session-open` goes to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Address {
    Url(String),
    UrlRef(Vec<u8>),
    /// A value entered from a reference, which no agent saw.
    Held(String),
}

/// A value an input enters.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Value {
    /// Text the agent composed.
    Text(String),
    /// A value entered from a reference, which the host keeps out of every
    /// later observation, and what it is.
    Held { text: String, description: String },
    /// A payment card number entered from a reference (rule 15).
    Card(String),
}

/// What `wait` waits for.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Wait {
    Ref(Vec<u8>),
    LoadState(LoadState),
    UrlPattern(String),
}

/// What `click` aims at.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Target {
    Ref(Vec<u8>),
    Point { x: u32, y: u32 },
}

/// One operation of a request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Operation {
    Open(Address),
    Back,
    Forward,
    Reload,
    Console,
    Errors,
    Scroll {
        direction: Direction,
        node: Option<Vec<u8>>,
    },
    Snapshot {
        interactive: bool,
    },
    Get {
        get: Get,
        target: Option<String>,
    },
    Screenshot,
    Wait(Wait),
    Click(Target),
    Check(Vec<u8>),
    Press {
        key: Key,
        node: Option<Vec<u8>>,
    },
    Fill {
        node: Vec<u8>,
        value: Value,
    },
    Type {
        node: Vec<u8>,
        value: Value,
    },
    Select {
        node: Vec<u8>,
        value: Value,
    },
    Handoff(Reason),
    Evaluate(String),
    Describe(Vec<u8>),
    SessionOpen {
        kind: Kind,
        address: Address,
    },
    SessionClose,
    SessionList,
    SiteOf(Vec<String>),
    SignIn(From),
    Keep(Vec<u8>),
}

mod op {
    pub const ACTION: u8 = 1;
    pub const URL: u8 = 2;
    pub const URL_REF: u8 = 3;
    pub const REF: u8 = 4;
    pub const DIRECTION: u8 = 5;
    pub const INTERACTIVE: u8 = 6;
    pub const GET: u8 = 7;
    pub const TARGET: u8 = 8;
    pub const LOAD_STATE: u8 = 9;
    pub const URL_PATTERN: u8 = 10;
    pub const X: u8 = 11;
    pub const Y: u8 = 12;
    pub const KEY: u8 = 13;
    pub const TEXT: u8 = 14;
    pub const HELD: u8 = 15;
    pub const DESCRIPTION: u8 = 16;
    pub const REASON: u8 = 17;
    pub const HOST: u8 = 18;
    pub const FROM: u8 = 19;
    pub const SCRIPT: u8 = 20;
    pub const KIND: u8 = 21;
    pub const LABEL: u8 = 22;
    pub const CARD: u8 = 23;
}

/// The most hosts one `site-of` names.
pub const MAX_SITE_OF: usize = 1000;

impl Operation {
    /// The word of the operation's action.
    pub fn action(&self) -> &'static str {
        match self {
            Self::Open(_) => "open",
            Self::Back => "back",
            Self::Forward => "forward",
            Self::Reload => "reload",
            Self::Console => "console",
            Self::Errors => "errors",
            Self::Scroll { .. } => "scroll",
            Self::Snapshot { .. } => "snapshot",
            Self::Get { .. } => "get",
            Self::Screenshot => "screenshot",
            Self::Wait(_) => "wait",
            Self::Click(_) => "click",
            Self::Check(_) => "check",
            Self::Press { .. } => "press",
            Self::Fill { .. } => "fill",
            Self::Type { .. } => "type",
            Self::Select { .. } => "select",
            Self::Handoff(_) => "handoff",
            Self::Evaluate(_) => "evaluate",
            Self::Describe(_) => "describe",
            Self::SessionOpen { .. } => "session-open",
            Self::SessionClose => "session-close",
            Self::SessionList => "session-list",
            Self::SiteOf(_) => "site-of",
            Self::SignIn(_) => "sign-in",
            Self::Keep(_) => "keep",
        }
    }

    /// Whether the operation names no session: it is about the scope.
    pub fn is_of_scope(&self) -> bool {
        matches!(self, Self::SessionList | Self::SiteOf(_))
    }

    /// Writes the operation as a record.
    pub fn record(&self) -> Fields {
        let mut f = Fields::new();
        f.text(op::ACTION, self.action());
        let address = |f: &mut Fields, address: &Address| match address {
            Address::Url(url) => {
                f.text(op::URL, url);
            }
            Address::UrlRef(token) => {
                f.bytes(op::URL_REF, token);
            }
            Address::Held(text) => {
                f.text(op::HELD, text);
            }
        };
        let value = |f: &mut Fields, value: &Value| match value {
            Value::Text(text) => {
                f.text(op::TEXT, text);
            }
            Value::Held { text, description } => {
                f.text(op::HELD, text).text(op::DESCRIPTION, description);
            }
            Value::Card(digits) => {
                f.text(op::CARD, digits);
            }
        };
        match self {
            Self::Back
            | Self::Forward
            | Self::Reload
            | Self::Console
            | Self::Errors
            | Self::Screenshot
            | Self::SessionClose
            | Self::SessionList => {}
            Self::Open(a) => address(&mut f, a),
            Self::Scroll { direction, node } => {
                f.text(op::DIRECTION, direction.word());
                if let Some(node) = node {
                    f.bytes(op::REF, node);
                }
            }
            Self::Snapshot { interactive } => {
                f.flag(op::INTERACTIVE, *interactive);
            }
            Self::Get { get, target } => {
                f.text(op::GET, get.word());
                if let Some(target) = target {
                    f.text(op::TARGET, target);
                }
            }
            Self::Wait(Wait::Ref(node)) => {
                f.bytes(op::REF, node);
            }
            Self::Wait(Wait::LoadState(state)) => {
                f.text(op::LOAD_STATE, state.word());
            }
            Self::Wait(Wait::UrlPattern(pattern)) => {
                f.text(op::URL_PATTERN, pattern);
            }
            Self::Click(Target::Ref(node)) | Self::Check(node) | Self::Describe(node) => {
                f.bytes(op::REF, node);
            }
            Self::Click(Target::Point { x, y }) => {
                f.u32(op::X, *x).u32(op::Y, *y);
            }
            Self::Press { key, node } => {
                f.text(op::KEY, key.word());
                if let Some(node) = node {
                    f.bytes(op::REF, node);
                }
            }
            Self::Fill { node, value: v }
            | Self::Type { node, value: v }
            | Self::Select { node, value: v } => {
                f.bytes(op::REF, node);
                value(&mut f, v);
            }
            Self::Handoff(reason) => {
                f.text(op::REASON, reason.word());
            }
            Self::Evaluate(script) => {
                f.text(op::SCRIPT, script);
            }
            Self::SessionOpen { kind, address: a } => {
                f.text(op::KIND, kind.word());
                address(&mut f, a);
            }
            Self::SiteOf(hosts) => {
                for host in hosts {
                    f.text(op::HOST, host);
                }
            }
            Self::SignIn(from) => {
                f.text(op::FROM, from.word());
            }
            Self::Keep(label) => {
                f.bytes(op::LABEL, label);
            }
        }
        f
    }

    /// Reads an operation from its record. A record with a field its
    /// action does not take, or without one it needs, is malformed, except
    /// for tags this end does not know.
    pub fn read(read: &Read<'_>) -> Result<Self, Malformed> {
        use op::*;
        let action = read.text(ACTION)?.ok_or(Malformed)?;
        let known: &[u8] = &[
            ACTION,
            URL,
            URL_REF,
            REF,
            DIRECTION,
            INTERACTIVE,
            GET,
            TARGET,
            LOAD_STATE,
            URL_PATTERN,
            X,
            Y,
            KEY,
            TEXT,
            HELD,
            DESCRIPTION,
            REASON,
            HOST,
            FROM,
            SCRIPT,
            KIND,
            LABEL,
            CARD,
        ];
        // Each action names the known tags it takes; any other known tag
        // present makes the operation malformed.
        let takes = |allowed: &[u8]| -> Result<(), Malformed> {
            let present = known.iter().filter(|tag| {
                **tag != ACTION && read.one(**tag).ok().flatten().is_some()
                    || **tag == HOST && read.many(HOST).next().is_some()
            });
            present
                .clone()
                .all(|tag| allowed.contains(tag))
                .then_some(())
                .ok_or(Malformed)
        };
        let node = || read.one(REF).map(|v| v.map(<[u8]>::to_vec));
        let required_node = || node()?.ok_or(Malformed);
        let text = |tag| read.text(tag).map(|v| v.map(str::to_owned));
        let address = || -> Result<Address, Malformed> {
            match (text(URL)?, read.one(URL_REF)?, text(HELD)?) {
                (Some(url), None, None) => Ok(Address::Url(url)),
                (None, Some(token), None) => Ok(Address::UrlRef(token.to_vec())),
                (None, None, Some(held)) => Ok(Address::Held(held)),
                _ => Err(Malformed),
            }
        };
        let value = || -> Result<Value, Malformed> {
            match (text(TEXT)?, text(HELD)?, text(DESCRIPTION)?, text(CARD)?) {
                (Some(t), None, None, None) => Ok(Value::Text(t)),
                (None, Some(text), Some(description), None) => {
                    Ok(Value::Held { text, description })
                }
                (None, None, None, Some(card)) => Ok(Value::Card(card)),
                _ => Err(Malformed),
            }
        };
        let word = |tag| read.text(tag)?.ok_or(Malformed);
        let operation = match action {
            "back" | "forward" | "reload" | "console" | "errors" | "screenshot"
            | "session-close" | "session-list" => {
                takes(&[])?;
                match action {
                    "back" => Self::Back,
                    "forward" => Self::Forward,
                    "reload" => Self::Reload,
                    "console" => Self::Console,
                    "errors" => Self::Errors,
                    "screenshot" => Self::Screenshot,
                    "session-close" => Self::SessionClose,
                    _ => Self::SessionList,
                }
            }
            "open" => {
                takes(&[URL, URL_REF, HELD])?;
                Self::Open(address()?)
            }
            "scroll" => {
                takes(&[DIRECTION, REF])?;
                Self::Scroll {
                    direction: Direction::parse(word(DIRECTION)?)?,
                    node: node()?,
                }
            }
            "snapshot" => {
                takes(&[INTERACTIVE])?;
                Self::Snapshot {
                    interactive: read.flag(INTERACTIVE)?,
                }
            }
            "get" => {
                takes(&[GET, TARGET])?;
                let get = Get::parse(word(GET)?)?;
                let target = text(TARGET)?;
                if target.is_some() != (get == Get::Text) {
                    return Err(Malformed);
                }
                Self::Get { get, target }
            }
            "wait" => {
                takes(&[REF, LOAD_STATE, URL_PATTERN])?;
                Self::Wait(match (node()?, text(LOAD_STATE)?, text(URL_PATTERN)?) {
                    (Some(node), None, None) => Wait::Ref(node),
                    (None, Some(state), None) => Wait::LoadState(LoadState::parse(&state)?),
                    (None, None, Some(pattern)) => Wait::UrlPattern(pattern),
                    _ => return Err(Malformed),
                })
            }
            "click" => {
                takes(&[REF, X, Y])?;
                Self::Click(match (node()?, read.u32(X)?, read.u32(Y)?) {
                    (Some(node), None, None) => Target::Ref(node),
                    (None, Some(x), Some(y)) => Target::Point { x, y },
                    _ => return Err(Malformed),
                })
            }
            "check" | "describe" => {
                takes(&[REF])?;
                let node = required_node()?;
                if action == "check" {
                    Self::Check(node)
                } else {
                    Self::Describe(node)
                }
            }
            "press" => {
                takes(&[KEY, REF])?;
                Self::Press {
                    key: Key::parse(word(KEY)?)?,
                    node: node()?,
                }
            }
            "fill" | "type" | "select" => {
                takes(&[REF, TEXT, HELD, DESCRIPTION, CARD])?;
                let node = required_node()?;
                let value = value()?;
                match action {
                    "fill" => Self::Fill { node, value },
                    "type" => Self::Type { node, value },
                    _ => Self::Select { node, value },
                }
            }
            "handoff" => {
                takes(&[REASON])?;
                Self::Handoff(Reason::parse(word(REASON)?)?)
            }
            "evaluate" => {
                takes(&[SCRIPT])?;
                Self::Evaluate(text(SCRIPT)?.ok_or(Malformed)?)
            }
            "session-open" => {
                takes(&[KIND, URL, URL_REF])?;
                Self::SessionOpen {
                    kind: Kind::parse(word(KIND)?)?,
                    address: address()?,
                }
            }
            "site-of" => {
                takes(&[HOST])?;
                let hosts: Vec<String> = read.texts(HOST)?.into_iter().map(str::to_owned).collect();
                if hosts.len() > MAX_SITE_OF {
                    return Err(Malformed);
                }
                Self::SiteOf(hosts)
            }
            "sign-in" => {
                takes(&[FROM])?;
                Self::SignIn(From::parse(word(FROM)?)?)
            }
            "keep" => {
                takes(&[LABEL])?;
                Self::Keep(read.required(LABEL)?.to_vec())
            }
            _ => return Err(Malformed),
        };
        Ok(operation)
    }
}

/// The page a result shows.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Page {
    pub url: String,
    pub title: String,
    /// The main frame's site, absent when it has none.
    pub site: Option<String>,
    /// The sites of every frame the session held during the operation,
    /// sorted by bytes and distinct; `None` stands for frames with no site.
    pub sites: Vec<Option<String>>,
    pub away: bool,
    pub tls: bool,
}

impl Page {
    fn record(&self) -> Fields {
        let mut f = Fields::new();
        f.text(1, &self.url).text(2, &self.title);
        if let Some(site) = &self.site {
            f.text(3, site);
        }
        for site in &self.sites {
            f.text(4, site.as_deref().unwrap_or(""));
        }
        f.flag(5, self.away).flag(6, self.tls);
        f
    }

    fn read(read: &Read<'_>) -> Result<Self, Malformed> {
        let sites: Vec<Option<String>> = read
            .texts(4)?
            .into_iter()
            .map(|s| (!s.is_empty()).then(|| s.to_owned()))
            .collect();
        // Strictly ascending by bytes, with the frames that have no site
        // last, as their empty field sorts first but stands for `null`.
        let keys: Vec<&[u8]> = sites
            .iter()
            .map(|s| s.as_deref().map_or(&b"null"[..], str::as_bytes))
            .collect();
        if !keys.windows(2).all(|pair| pair[0] < pair[1]) {
            return Err(Malformed);
        }
        let page = Self {
            url: read.text(1)?.ok_or(Malformed)?.to_owned(),
            title: read.text(2)?.ok_or(Malformed)?.to_owned(),
            site: read.text(3)?.map(str::to_owned),
            sites,
            away: read.flag(5)?,
            tls: read.flag(6)?,
        };
        // `sites` holds the main frame's too, and only an https page's
        // document can have loaded over TLS.
        if page.away && (!page.url.is_empty() || !page.title.is_empty() || page.tls)
            || !page.sites.contains(&page.site)
            || page.tls && !page.url.starts_with("https://")
        {
            return Err(Malformed);
        }
        Ok(page)
    }
}

/// What a locked-down session's result says of the person's state in it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Account {
    pub input: bool,
    pub sign_on: bool,
    pub sites: Vec<String>,
}

/// Facts `describe` reports about one element.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Element {
    pub role: String,
    pub tag: String,
    pub input_type: Option<String>,
    pub autocomplete: Option<String>,
    pub name: String,
    pub submit: bool,
    pub form_password: bool,
    pub form_one_time_code: bool,
    pub form_card: bool,
}

/// One session that `session-list` reports.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Listed {
    pub name: String,
    pub kind: Kind,
    pub site: Option<String>,
    pub away: bool,
    /// What the harness kept with the session, oldest first.
    pub labels: Vec<Vec<u8>>,
}

/// The result of one request.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Answer {
    pub id: u64,
    pub status: Status,
    pub message: Option<String>,
    pub page: Option<Page>,
    pub text: Option<String>,
    pub png: Option<Vec<u8>>,
    pub url_ref: Option<Vec<u8>>,
    pub handoff: Option<Handoff>,
    pub account: Option<Account>,
    pub opened: Option<(Kind, Option<String>)>,
    pub sessions: Vec<Listed>,
    pub sites: Vec<Option<String>>,
    pub copied: Option<u32>,
    pub element: Option<Element>,
    /// What the harness kept with the request's session, or with the scope
    /// for `session-list`, oldest first.
    pub labels: Vec<Vec<u8>>,
}

impl Answer {
    /// Constructs a result of `status` with nothing else.
    pub fn of(id: u64, status: Status) -> Self {
        Self {
            id,
            status,
            message: None,
            page: None,
            text: None,
            png: None,
            url_ref: None,
            handoff: None,
            account: None,
            opened: None,
            sessions: Vec::new(),
            sites: Vec::new(),
            copied: None,
            element: None,
            labels: Vec::new(),
        }
    }

    fn record(&self) -> Fields {
        let mut f = Fields::new();
        f.u64(1, self.id).text(2, self.status.word());
        if let Some(message) = &self.message {
            f.text(3, message);
        }
        if let Some(page) = &self.page {
            f.record(4, &page.record());
        }
        if let Some(text) = &self.text {
            f.text(5, text);
        }
        if let Some(png) = &self.png {
            f.bytes(6, png);
        }
        if let Some(token) = &self.url_ref {
            f.bytes(7, token);
        }
        if let Some(handoff) = self.handoff {
            f.text(8, handoff.word());
        }
        if let Some(account) = &self.account {
            let mut a = Fields::new();
            a.flag(1, account.input).flag(2, account.sign_on);
            for site in &account.sites {
                a.text(3, site);
            }
            f.record(9, &a);
        }
        if let Some((kind, site)) = &self.opened {
            let mut o = Fields::new();
            o.text(1, kind.word());
            if let Some(site) = site {
                o.text(2, site);
            }
            f.record(10, &o);
        }
        for listed in &self.sessions {
            let mut l = Fields::new();
            l.text(1, &listed.name).text(2, listed.kind.word());
            if let Some(site) = &listed.site {
                l.text(3, site);
            }
            l.flag(4, listed.away);
            for label in &listed.labels {
                l.bytes(5, label);
            }
            f.record(11, &l);
        }
        for site in &self.sites {
            f.text(12, site.as_deref().unwrap_or(""));
        }
        if let Some(copied) = self.copied {
            f.u32(13, copied);
        }
        if let Some(e) = &self.element {
            let mut r = Fields::new();
            r.text(1, &e.role).text(2, &e.tag);
            if let Some(t) = &e.input_type {
                r.text(3, t);
            }
            if let Some(a) = &e.autocomplete {
                r.text(4, a);
            }
            r.text(5, &e.name)
                .flag(6, e.submit)
                .flag(7, e.form_password)
                .flag(8, e.form_one_time_code)
                .flag(9, e.form_card);
            f.record(14, &r);
        }
        for label in &self.labels {
            f.bytes(15, label);
        }
        f
    }

    fn read(read: &Read<'_>) -> Result<Self, Malformed> {
        let owned = |v: Option<&str>| v.map(str::to_owned);
        let account = read
            .record(9)?
            .map(|a| -> Result<Account, Malformed> {
                Ok(Account {
                    input: a.flag(1)?,
                    sign_on: a.flag(2)?,
                    sites: a.texts(3)?.into_iter().map(str::to_owned).collect(),
                })
            })
            .transpose()?;
        let opened = read
            .record(10)?
            .map(|o| -> Result<(Kind, Option<String>), Malformed> {
                Ok((
                    Kind::parse(o.text(1)?.ok_or(Malformed)?)?,
                    owned(o.text(2)?),
                ))
            })
            .transpose()?;
        let sessions = read
            .records(11)?
            .into_iter()
            .map(|l| -> Result<Listed, Malformed> {
                Ok(Listed {
                    name: l.text(1)?.ok_or(Malformed)?.to_owned(),
                    kind: Kind::parse(l.text(2)?.ok_or(Malformed)?)?,
                    site: owned(l.text(3)?),
                    away: l.flag(4)?,
                    labels: l.many(5).map(<[u8]>::to_vec).collect(),
                })
            })
            .collect::<Result<_, _>>()?;
        let element = read
            .record(14)?
            .map(|r| -> Result<Element, Malformed> {
                Ok(Element {
                    role: r.text(1)?.ok_or(Malformed)?.to_owned(),
                    tag: r.text(2)?.ok_or(Malformed)?.to_owned(),
                    input_type: owned(r.text(3)?),
                    autocomplete: owned(r.text(4)?),
                    name: r.text(5)?.ok_or(Malformed)?.to_owned(),
                    submit: r.flag(6)?,
                    form_password: r.flag(7)?,
                    form_one_time_code: r.flag(8)?,
                    form_card: r.flag(9)?,
                })
            })
            .transpose()?;
        Ok(Self {
            id: read.u64(1)?.ok_or(Malformed)?,
            status: Status::parse(read.text(2)?.ok_or(Malformed)?)?,
            message: owned(read.text(3)?),
            page: read.record(4)?.map(|p| Page::read(&p)).transpose()?,
            text: owned(read.text(5)?),
            png: read.one(6)?.map(<[u8]>::to_vec),
            url_ref: read.one(7)?.map(<[u8]>::to_vec),
            handoff: read.text(8)?.map(Handoff::parse).transpose()?,
            account,
            opened,
            sessions,
            sites: read
                .texts(12)?
                .into_iter()
                .map(|s| (!s.is_empty()).then(|| s.to_owned()))
                .collect(),
            copied: read.u32(13)?,
            element,
            labels: read.many(15).map(<[u8]>::to_vec).collect(),
        })
    }
}

/// A request of the harness.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Request {
    pub id: u64,
    pub session: Option<String>,
    pub holds_account: bool,
    /// Whether the host delivers the operation only to a page whose main
    /// frame loaded over verified TLS, refusing it otherwise as `off-site`.
    pub audience: bool,
    pub operation: Operation,
    /// Bytes the host adds to what it keeps with the session before it
    /// performs the operation, which it never reads.
    pub keep: Option<Vec<u8>>,
}

/// Whether `name` is a session's name: 1 to 64 ASCII letters, digits, `_`
/// or `-`.
pub fn is_session_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// A message the harness sends.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ToHost {
    Hello {
        features: Vec<String>,
        scope: [u8; 16],
        reading: bool,
    },
    Request(Request),
    Withdraw(u64),
    EndScope,
    /// A receipt for the person's display, a record of its own fields.
    Receipt(Vec<u8>),
    /// A cited passage for the person's display, a record of its own fields.
    Passage(Vec<u8>),
}

/// A message a host sends.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ToHarness {
    Hello { features: Vec<String> },
    Result(Box<Answer>),
    Ended(Ended),
}

const HELLO: u8 = 1;
const REQUEST: u8 = 2;
const WITHDRAW: u8 = 3;
const END_SCOPE: u8 = 4;
const RECEIPT: u8 = 5;
const PASSAGE: u8 = 6;
const RESULT: u8 = 7;
const ENDED: u8 = 8;

/// What a reader found in a message it was sent.
#[derive(Debug, Eq, PartialEq)]
pub enum Received<T> {
    /// A message of a kind it knows.
    Known(T),
    /// A message of a kind it does not know, which it skips.
    Unknown,
    /// A request it cannot read: its number, where it has one, so that the
    /// host can answer it `invalid`.
    Unreadable(Option<u64>),
}

impl ToHost {
    /// Writes the message.
    pub fn encode(&self) -> Vec<u8> {
        let mut f = Fields::new();
        let kind = match self {
            Self::Hello {
                features,
                scope,
                reading,
            } => {
                for feature in features {
                    f.text(1, feature);
                }
                f.bytes(2, scope).flag(3, *reading);
                HELLO
            }
            Self::Request(r) => {
                f.u64(1, r.id);
                if let Some(session) = &r.session {
                    f.text(2, session);
                }
                f.flag(3, r.holds_account).record(4, &r.operation.record());
                if let Some(keep) = &r.keep {
                    f.bytes(5, keep);
                }
                f.flag(6, r.audience);
                REQUEST
            }
            Self::Withdraw(id) => {
                f.u64(1, *id);
                WITHDRAW
            }
            Self::EndScope => END_SCOPE,
            Self::Receipt(record) => {
                f.bytes(1, record);
                RECEIPT
            }
            Self::Passage(record) => {
                f.bytes(1, record);
                PASSAGE
            }
        };
        f.message(kind)
    }

    /// Reads a message the harness sent.
    pub fn decode(bytes: &[u8]) -> Received<Self> {
        let Ok((kind, read)) = Read::message(bytes) else {
            return Received::Unreadable(None);
        };
        let request = || -> Result<Request, Malformed> {
            let session = read.text(2)?.map(str::to_owned);
            if session
                .as_deref()
                .is_some_and(|name| !is_session_name(name))
            {
                return Err(Malformed);
            }
            Ok(Request {
                id: read.u64(1)?.ok_or(Malformed)?,
                session,
                holds_account: read.flag(3)?,
                audience: read.flag(6)?,
                operation: Operation::read(&read.record(4)?.ok_or(Malformed)?)?,
                keep: read.one(5)?.map(<[u8]>::to_vec),
            })
        };
        let message = match kind {
            HELLO => (|| {
                Ok(Self::Hello {
                    features: read.texts(1)?.into_iter().map(str::to_owned).collect(),
                    scope: read.required(2)?.try_into().map_err(|_| Malformed)?,
                    reading: read.flag(3)?,
                })
            })(),
            REQUEST => match request() {
                Ok(request) => Ok(Self::Request(request)),
                Err(_) => return Received::Unreadable(read.u64(1).ok().flatten()),
            },
            WITHDRAW => read
                .u64(1)
                .and_then(|id| id.ok_or(Malformed))
                .map(Self::Withdraw),
            END_SCOPE => Ok(Self::EndScope),
            RECEIPT => read.required(1).map(|r| Self::Receipt(r.to_vec())),
            PASSAGE => read.required(1).map(|r| Self::Passage(r.to_vec())),
            _ => return Received::Unknown,
        };
        match message {
            Ok(message) => Received::Known(message),
            Err(Malformed) => Received::Unreadable(None),
        }
    }
}

impl ToHarness {
    /// Writes the message.
    pub fn encode(&self) -> Vec<u8> {
        match self {
            Self::Hello { features } => {
                let mut f = Fields::new();
                for feature in features {
                    f.text(1, feature);
                }
                f.message(HELLO)
            }
            Self::Result(answer) => answer.record().message(RESULT),
            Self::Ended(why) => {
                let mut f = Fields::new();
                f.text(1, why.word());
                f.message(ENDED)
            }
        }
    }

    /// Reads a message a host sent.
    pub fn decode(bytes: &[u8]) -> Received<Self> {
        let Ok((kind, read)) = Read::message(bytes) else {
            return Received::Unreadable(None);
        };
        let message = match kind {
            HELLO => read.texts(1).map(|f| Self::Hello {
                features: f.into_iter().map(str::to_owned).collect(),
            }),
            RESULT => Answer::read(&read).map(|answer| Self::Result(Box::new(answer))),
            ENDED => read
                .text(1)
                .and_then(|w| Ended::parse(w.ok_or(Malformed)?))
                .map(Self::Ended),
            _ => return Received::Unknown,
        };
        match message {
            Ok(message) => Received::Known(message),
            Err(Malformed) => Received::Unreadable(None),
        }
    }
}
