//! The release of the person's data to a site (agent browsing, rule 13,
//! contract C and "The declassifiers and the release"; CFC §13.13.19.8).
//! A search of the person's data returns hits, each with its label and the
//! facts trusted ingest recorded; the declassifiers, trusted code, decide
//! from a hit's facts, the release's site, the words of the run's requests
//! and the sites `site-of` gives, and from nothing else. A released hit is
//! relabeled for the site and carries the evidence of its release.

use commonfabric_core_kernel::{Atom, IntegrityAtom};
use harness_loop::BoxFuture;
use harness_records::{Digest, Label};
use serde_json::{Value, json};
use std::collections::BTreeSet;

use crate::{channel::Unusable, labels};

/// What a hit is.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    Mail,
    Message,
    EmailAddress,
    PhoneNumber,
    PostalAddress,
    /// A value a stated need named.
    Need,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Self::Mail => "mail",
            Self::Message => "message",
            Self::EmailAddress => "email-address",
            Self::PhoneNumber => "phone-number",
            Self::PostalAddress => "postal-address",
            Self::Need => "need",
        }
    }
}

/// What trusted ingest recorded of a hit, which the declassifiers read.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Facts {
    /// A mail's From domain.
    pub from_domain: Option<String>,
    /// The person sent it.
    pub sent_by_person: bool,
    /// The receiving server recorded a DMARC pass aligned with the From
    /// domain.
    pub dmarc_aligned: bool,
    /// The person received it.
    pub received_by_person: bool,
    /// It was shortened, or ends or starts with an ellipsis.
    pub clipped: bool,
    /// A detail that is the person's own.
    pub owner: bool,
}

/// One hit of a search of the person's data.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    /// The source it came from.
    pub source: String,
    pub kind: Kind,
    /// A mail's subject.
    pub title: String,
    /// A message's or a mail's text.
    pub snippet: String,
    /// A detail's value.
    pub value: Option<String>,
    pub facts: Facts,
    pub label: Label,
}

/// A source a declassifier needs that the search does not have.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Missing {
    pub declassifier: &'static str,
    pub source: String,
    pub reason: String,
}

/// What became of one source of the person's data in a search.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Source {
    /// The search asked it, and it answered.
    Read,
    /// The search asked it, and it did not answer, or cut its hits short.
    Unread,
    /// The search did not ask it, because the person switched it off.
    SwitchedOff,
    /// The search did not ask it, because the person never connected it.
    NotConnected,
}

/// What a search returned.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Searched {
    pub hits: Vec<Hit>,
    pub missing: Vec<Missing>,
    /// The search stopped short of every hit.
    pub truncated: bool,
    /// What became of each source the search may read, by its name. A
    /// search that names no source it read read none.
    pub sources: std::collections::BTreeMap<String, Source>,
}

impl Searched {
    /// Why finding nothing in it does not show that the person has no such
    /// data: `source-unread` where it read no source it asked, and
    /// `source-unanswered` where it did not read one, or cut its hits short;
    /// None where it read every source it asked in full.
    pub fn unread(&self) -> Option<&'static str> {
        let sources = self.sources.values();
        if !sources.clone().any(|s| *s == Source::Read) {
            Some("source-unread")
        } else if self.truncated || sources.clone().any(|s| *s == Source::Unread) {
            Some("source-unanswered")
        } else {
            None
        }
    }

    /// The sources it did not ask because the person left them out, as a
    /// need's outcome names them.
    pub fn left_out(&self) -> Vec<Value> {
        self.sources
            .iter()
            .filter_map(|(source, reading)| {
                let reason = match reading {
                    Source::SwitchedOff => "switched-off",
                    Source::NotConnected => "not-connected",
                    Source::Read | Source::Unread => return None,
                };
                Some(json!({"source": source, "reason": reason}))
            })
            .collect()
    }
}

/// The search of the person's data. A deployment's is a search of the rows
/// the person's spaces hold, which trusted ingest wrote with their facts.
pub trait Search: Send + Sync {
    fn search<'a>(&'a self, query: &'a str) -> BoxFuture<'a, Result<Searched, Unusable>>;
}

/// What a declassifier releases of a hit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Released {
    /// A value to enter: a code, an identifier, a detail.
    Value(String),
    /// A mail's subject and text, for a reader.
    Mail { title: String, snippet: String },
}

/// A hit released to a site: what of it the site may have, and its label.
#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub declassifier: &'static str,
    pub source: String,
    pub kind: Kind,
    pub released: Released,
    pub label: Label,
}

impl Release {
    /// The released value as JSON with sorted keys, whose digest the
    /// release's evidence holds.
    pub fn value(&self) -> Value {
        match &self.released {
            Released::Value(value) => {
                json!({"kind": self.kind.word(), "sourceSystem": self.source, "value": value})
            }
            Released::Mail { title, snippet } => json!({
                "kind": self.kind.word(), "snippet": snippet, "sourceSystem": self.source,
                "title": title,
            }),
        }
    }
}

/// The hosts whose sites the declassifiers ask of `hits`.
pub fn hosts(hits: &[Hit]) -> Vec<String> {
    let mut hosts = Vec::new();
    for hit in hits {
        match hit.kind {
            Kind::Mail => hosts.extend(hit.facts.from_domain.clone()),
            Kind::Message => {
                if let Some(otp) = web_otp(&hit.snippet) {
                    hosts.push(otp.host.to_owned());
                    hosts.extend(otp.embedded.map(str::to_owned));
                }
            }
            _ => {}
        }
    }
    hosts.sort();
    hosts.dedup();
    hosts
}

/// The release of `hit` to `site` for `person`, on the consent of the
/// capture `intent`, whose words are `words`; `site_of` gives a host's site.
/// None where no declassifier releases it, or its label is not the
/// person's to release.
pub fn release(
    hit: &Hit,
    person: &str,
    site: &str,
    intent: &str,
    words: &str,
    site_of: impl Fn(&str) -> Option<String>,
) -> Option<Release> {
    let (declassifier, released, wrote) = my_identity(hit)
        .map(|r| ("my-identity", r, None))
        .or_else(|| {
            site_correspondence(hit, site, &site_of)
                .map(|(r, w)| ("site-correspondence", r, Some(w)))
        })
        .or_else(|| called_for(hit, words).map(|r| ("called-for", r, None)))?;
    let mut label = relabeled(&hit.label, person, site)?;
    // Text another party wrote carries both caveats of where it came from.
    if let Some(wrote) = wrote {
        for caveat in commonfabric_core_kernel::web_page_caveats(&wrote) {
            if !label.0.confidentiality.contains(&caveat) {
                label.0.confidentiality.push(caveat);
            }
        }
    }
    let mut release = Release {
        declassifier,
        source: hit.source.clone(),
        kind: hit.kind,
        released,
        label,
    };
    release.label.0.integrity = vec![IntegrityAtom::ReleaseDecided {
        declassifier: declassifier.into(),
        site: site.into(),
        intent_id: intent.into(),
        value_digest: Digest::of(release.value().to_string().as_bytes())
            .as_str()
            .into(),
    }];
    Some(release)
}

/// `label` with `released-to-site(site)` beside `User(person)` in every
/// clause that has it, and its caveat clauses as they are; None where any
/// other clause stands, a value read in a signed-in session among them
/// (§13.13.19.8).
pub fn relabeled(label: &Label, person: &str, site: &str) -> Option<Label> {
    relabeled_from(label, person, site, None)
}

/// As [`relabeled`], for a value read at `read_at` in a signed-in session
/// (BD36), whose clauses may hold that site's account data and no other's.
pub fn relabeled_from(
    label: &Label,
    person: &str,
    site: &str,
    read_at: Option<&str>,
) -> Option<Label> {
    persons_at(label, person, read_at).then(|| {
        let mut out = label.clone();
        let released = labels::released(person, site);
        for clause in &mut out.0.confidentiality {
            if clause.contains(&Atom::User(person.into())) && !clause.contains(&released) {
                clause.push(released.clone());
            }
        }
        out.0.integrity.clear();
        out
    })
}

/// Whether a context of `label` may send a need's text to `site`: each
/// clause is caveats alone, or the person's, whose account data and released
/// values are those of `site` and no other (BD36).
pub fn confined_to(label: &Label, person: &str, site: &str) -> bool {
    let user = Atom::User(person.into());
    label.0.confidentiality.iter().all(|clause| {
        clause.iter().all(|a| matches!(a, Atom::Caveat { .. }))
            || clause.contains(&user)
                && clause.iter().all(|a| match a {
                    Atom::Resource { class, scope, .. }
                        if class == "web-account-data" || class == "released-to-site" =>
                    {
                        scope.get("site").map(String::as_str) == Some(site)
                    }
                    Atom::Caveat { .. } | Atom::Expires(_) => false,
                    _ => true,
                })
    })
}

/// The site a clause is scoped to: that of its account data or of a value
/// released to a site.
pub fn scoped(clause: &[Atom]) -> Option<&str> {
    clause.iter().find_map(|a| match a {
        Atom::Resource { class, scope, .. }
            if class == "web-account-data" || class == "released-to-site" =>
        {
            scope.get("site").map(String::as_str)
        }
        _ => None,
    })
}

/// The sites the clauses of `label` are scoped to.
pub fn scoped_sites(label: &Label) -> Vec<String> {
    let sites: BTreeSet<&str> = label
        .0
        .confidentiality
        .iter()
        .filter_map(|c| scoped(c))
        .collect();
    sites.into_iter().map(str::to_owned).collect()
}

/// Whether a starter whose context is `label` may start a browsing run:
/// each clause is caveats alone, or the person's, with no expiry or caveat
/// beside them (§13.13.19.8); one of a site's own stays with the run.
pub fn starts(label: &Label, person: &str) -> bool {
    let user = Atom::User(person.into());
    label.0.confidentiality.iter().all(|clause| {
        clause.iter().all(|a| matches!(a, Atom::Caveat { .. }))
            || clause.contains(&user)
                && !clause
                    .iter()
                    .any(|a| matches!(a, Atom::Caveat { .. } | Atom::Expires(_)))
    })
}

/// Whether `label` is the person's to release: each clause is caveats alone,
/// or has `User(person)` among its alternatives with no expiry, caveat or
/// account data of a site beside it, and at least one is the person's.
pub fn persons(label: &Label, person: &str) -> bool {
    persons_at(label, person, None)
}

fn persons_at(label: &Label, person: &str, read_at: Option<&str>) -> bool {
    let user = Atom::User(person.into());
    let read_here = |a: &Atom| read_at.is_some_and(|site| *a == labels::account_data(person, site));
    let mine = |clause: &Vec<Atom>| {
        clause.contains(&user)
            && !clause.iter().any(|a| {
                matches!(a, Atom::Caveat { .. } | Atom::Expires(_))
                    || matches!(a, Atom::Resource { class, .. } if class == "web-account-data")
                        && !read_here(a)
            })
    };
    let caveats = |clause: &Vec<Atom>| clause.iter().all(|a| matches!(a, Atom::Caveat { .. }));
    let clauses = &label.0.confidentiality;
    clauses.iter().all(|c| caveats(c) || mine(c)) && clauses.iter().any(mine)
}

/// The person's own email addresses and phone numbers.
fn my_identity(hit: &Hit) -> Option<Released> {
    matches!(hit.kind, Kind::EmailAddress | Kind::PhoneNumber)
        .then_some(())
        .filter(|()| hit.facts.owner)
        .and(hit.value.clone())
        .map(Released::Value)
}

/// A code or message the site sent the person, and the site that wrote it.
fn site_correspondence(
    hit: &Hit,
    site: &str,
    site_of: &impl Fn(&str) -> Option<String>,
) -> Option<(Released, String)> {
    match hit.kind {
        Kind::Mail => {
            let domain = hit.facts.from_domain.as_deref()?;
            let sent_by_site = hit.facts.received_by_person
                && !hit.facts.sent_by_person
                && hit.facts.dmarc_aligned
                && !shared(site)
                && site_of(domain).as_deref() == Some(site);
            sent_by_site.then(|| {
                let released = match code_of(&format!("{} {}", hit.title, hit.snippet)) {
                    Some(code) => Released::Value(code),
                    None => Released::Mail {
                        title: hit.title.clone(),
                        snippet: hit.snippet.clone(),
                    },
                };
                (released, site.to_owned())
            })
        }
        Kind::Message => {
            if !hit.facts.received_by_person || hit.facts.clipped {
                return None;
            }
            // The browser enters a code only on a page whose top level is
            // the origin it names, and only into the frame it names, so a
            // code for a frame embedded in another site's page is entered on
            // no session of ours.
            let otp = web_otp(&hit.snippet)?;
            let written_for = site_of(otp.host)?;
            (otp.embedded.is_none() && written_for == site)
                .then(|| (Released::Value(otp.code.to_owned()), written_for))
        }
        _ => None,
    }
}

/// A detail of the person's own that a request's words plainly call for:
/// a postal address, by explicit delivery wording that is not negated.
fn called_for(hit: &Hit, words: &str) -> Option<Released> {
    (hit.kind == Kind::PostalAddress && hit.facts.owner && delivers(words))
        .then(|| hit.value.clone())
        .flatten()
        .map(Released::Value)
}

/// Whether `words` ask for something to be delivered to the person: they
/// hold delivery wording and no word of negation anywhere, since a negation
/// can stand many words, or a sentence, from what it negates ("do not, under
/// any circumstances, ship it to me"). Words that hold one release nothing,
/// and the main agent may state a need instead.
fn delivers(words: &str) -> bool {
    let words: Vec<String> = words
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '\u{2019}')
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase().replace('\u{2019}', "'"))
        .collect();
    let negation = |w: &String| {
        w.ends_with("n't")
            || matches!(
                w.as_str(),
                "not"
                    | "no"
                    | "never"
                    | "without"
                    | "nor"
                    | "neither"
                    | "instead"
                    | "rather"
                    | "dont"
                    | "doesnt"
                    | "didnt"
                    | "wont"
                    | "cant"
                    | "shouldnt"
            )
    };
    let to_me = |rest: &[String]| match rest {
        [to, me, ..] if to == "to" && me == "me" => true,
        [to, my, place, ..] if to == "to" && my == "my" => {
            matches!(
                place.as_str(),
                "home" | "house" | "address" | "place" | "door"
            )
        }
        _ => false,
    };
    let asks = (0..words.len()).any(|at| {
        let rest = &words[at + 1..];
        let verb = matches!(words[at].as_str(), "ship" | "send" | "deliver" | "mail");
        let object = |rest: &[String]| match rest {
            [it, rest @ ..] if matches!(it.as_str(), "it" | "them" | "this" | "these" | "that") => {
                to_me(rest)
            }
            rest => to_me(rest),
        };
        let address = words[at] == "use"
            && matches!(rest, [my, kind, address, ..] if my == "my"
                && matches!(kind.as_str(), "shipping" | "delivery" | "home" | "postal")
                && address == "address");
        verb && object(rest) || address
    });
    asks && !words.iter().any(negation)
}

/// The one-time code a site's mail names, when exactly one number of four
/// to eight digits stands alone in its subject and text and the word
/// "code" comes before it.
fn code_of(text: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let mut numbers = Vec::new();
    let mut at = 0;
    let bytes = lower.as_bytes();
    while at < bytes.len() {
        if bytes[at].is_ascii_digit() && (at == 0 || !bytes[at - 1].is_ascii_alphanumeric()) {
            let end = (at..bytes.len())
                .find(|&i| !bytes[i].is_ascii_digit())
                .unwrap_or(bytes.len());
            if (4..=8).contains(&(end - at))
                && bytes.get(end).is_none_or(|b| !b.is_ascii_alphanumeric())
            {
                numbers.push((at, &lower[at..end]));
            }
            at = end;
        } else {
            at += 1;
        }
    }
    match numbers.as_slice() {
        // "code" as a word, and not within "postcode" or "barcode".
        [(at, code)]
            if lower[..*at]
                .split(|c: char| !c.is_alphanumeric())
                .any(|w| w == "code") =>
        {
            Some((*code).to_owned())
        }
        _ => None,
    }
}

/// An origin-bound one-time code at the end of a text message:
/// `@<host> #<code>`, and optionally ` @<embedded host>`.
struct WebOtp<'a> {
    host: &'a str,
    code: &'a str,
    embedded: Option<&'a str>,
}

fn web_otp(text: &str) -> Option<WebOtp<'_>> {
    fn host(word: &str) -> Option<&str> {
        word.strip_prefix('@')
            .filter(|h| !h.is_empty() && h.contains('.'))
    }
    fn code(word: &str) -> Option<&str> {
        word.strip_prefix('#').filter(|c| {
            (4..=16).contains(&c.len()) && c.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    match words.as_slice() {
        [.., h, c, e] if host(h).is_some() && code(c).is_some() && host(e).is_some() => {
            Some(WebOtp {
                host: host(h)?,
                code: code(c)?,
                embedded: host(e),
            })
        }
        [.., h, c] => Some(WebOtp {
            host: host(h)?,
            code: code(c)?,
            embedded: None,
        }),
        _ => None,
    }
}

/// Whether `site` is a free mail provider's, a mail service's or a shared
/// platform's, from whose domains every user sends alike. A provider has
/// domains under many public suffixes, so its site is known by the label
/// before the suffix: `yahoo.co.uk` is Yahoo's as `yahoo.com` is. A site
/// taken for shared when it is not refuses a release, which is the safe
/// side.
fn shared(site: &str) -> bool {
    const SHARED: &[&str] = &[
        // Free mail.
        "gmail",
        "googlemail",
        "outlook",
        "hotmail",
        "live",
        "msn",
        "passport",
        "yahoo",
        "ymail",
        "rocketmail",
        "icloud",
        "me",
        "mac",
        "aol",
        "aim",
        "proton",
        "protonmail",
        "pm",
        "gmx",
        "mail",
        "email",
        "inbox",
        "yandex",
        "ya",
        "zoho",
        "zohomail",
        "fastmail",
        "hey",
        "web",
        "tutanota",
        "tuta",
        "tutamail",
        "posteo",
        "mailbox",
        "runbox",
        "disroot",
        "riseup",
        "qq",
        "foxmail",
        "163",
        "126",
        "yeah",
        "sina",
        "sohu",
        "aliyun",
        "naver",
        "daum",
        "hanmail",
        "kakao",
        "rambler",
        "ukr",
        "seznam",
        "wp",
        "o2",
        "interia",
        "onet",
        "libero",
        "virgilio",
        "tiscali",
        "laposte",
        "orange",
        "wanadoo",
        "free",
        "sfr",
        "t-online",
        "freenet",
        "arcor",
        "rediffmail",
        "lycos",
        "comcast",
        "att",
        "verizon",
        "bellsouth",
        "sbcglobal",
        "cox",
        "charter",
        "earthlink",
        "btinternet",
        "sky",
        "virginmedia",
        "talktalk",
        "bigpond",
        "optusnet",
        "rogers",
        "shaw",
        "sympatico",
        "telus",
        // Relays that hide the person's own address.
        "appleid",
        "duck",
        "simplelogin",
        "anonaddy",
        "addy",
        "33mail",
        "firefox",
        // Services that send mail for every sender alike.
        "sendgrid",
        "mailgun",
        "amazonses",
        "mailchimpapp",
        "mcsv",
        "mandrillapp",
        "postmarkapp",
        "sparkpostmail",
        "sendinblue",
        "brevo",
        "mailjet",
        "constantcontact",
        "hubspotemail",
        "exacttarget",
        "substack",
        "github",
        "google",
        "googlegroups",
        "microsoft",
    ];
    let host = site
        .strip_prefix("https://")
        .unwrap_or(site)
        .to_ascii_lowercase();
    let brand = host.split('.').next().unwrap_or_default();
    SHARED.contains(&brand)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PERSON: &str = "did:peer:3alice";
    const SHOP: &str = "https://shop.example";

    fn mine() -> Label {
        let mut label = Label::default();
        label
            .0
            .confidentiality
            .push(vec![Atom::User(PERSON.into())]);
        label
    }

    fn site_of(host: &str) -> Option<String> {
        let host = host.to_ascii_lowercase();
        let parts: Vec<&str> = host.rsplitn(3, '.').collect();
        (parts.len() >= 2).then(|| format!("https://{}.{}", parts[1], parts[0]))
    }

    fn hit(kind: Kind) -> Hit {
        Hit {
            source: "gmail".into(),
            kind,
            title: String::new(),
            snippet: String::new(),
            value: None,
            facts: Facts::default(),
            label: mine(),
        }
    }

    fn mail(from: &str, title: &str, text: &str) -> Hit {
        let mut h = hit(Kind::Mail);
        h.title = title.into();
        h.snippet = text.into();
        h.facts.from_domain = Some(from.into());
        h.facts.dmarc_aligned = true;
        h.facts.received_by_person = true;
        h
    }

    fn released(h: &Hit, words: &str) -> Option<(&'static str, Released)> {
        release(h, PERSON, SHOP, "capture-1", words, site_of).map(|r| (r.declassifier, r.released))
    }

    #[test]
    fn the_persons_own_identifiers_are_released_and_anothers_are_not() {
        let mut email = hit(Kind::EmailAddress);
        email.value = Some("alice@example.org".into());
        assert_eq!(released(&email, ""), None, "not the person's own");
        email.facts.owner = true;
        assert_eq!(
            released(&email, ""),
            Some(("my-identity", Released::Value("alice@example.org".into())))
        );
    }

    #[test]
    fn a_sites_mail_releases_its_code_or_itself_and_no_other_mail_releases() {
        let coded = mail(
            "mail.shop.example",
            "Your sign-in",
            "Your code is 482913. It expires soon.",
        );
        assert_eq!(
            released(&coded, ""),
            Some(("site-correspondence", Released::Value("482913".into())))
        );
        let plain = mail(
            "shop.example",
            "Your order",
            "Order 12 is on its way, ref 4821 and 9931.",
        );
        assert!(
            matches!(released(&plain, ""), Some((_, Released::Mail { .. }))),
            "two numbers: the mail"
        );
        for text in [
            "Your postcode 90210 is on file.",
            "Scan barcode 48213 at the till.",
        ] {
            let named = mail("shop.example", "Your account", text);
            assert!(
                matches!(released(&named, ""), Some((_, Released::Mail { .. }))),
                "{text}"
            );
        }
        let mut sent = coded.clone();
        sent.facts.sent_by_person = true;
        let mut unaligned = coded.clone();
        unaligned.facts.dmarc_aligned = false;
        let mut not_received = coded.clone();
        not_received.facts.received_by_person = false;
        for withheld in [
            sent,
            unaligned,
            not_received,
            mail("evil.example", "Code", "Your code is 123456"),
            mail("gmail.com", "Code", "Your code is 123456"),
        ] {
            assert_eq!(released(&withheld, ""), None, "{withheld:?}");
        }
    }

    #[test]
    fn a_providers_site_is_shared_under_every_public_suffix() {
        for site in [
            "https://yahoo.co.uk",
            "https://hotmail.co.uk",
            "https://outlook.fr",
            "https://gmx.de",
            "https://web.de",
            "https://mail.ru",
            "https://qq.com",
            "https://pm.me",
            "https://tutanota.com",
            "https://appleid.com",
            "gmail.com",
        ] {
            assert!(shared(site), "{site}");
        }
        for site in [
            "https://shop.example",
            "https://bank.co.uk",
            "https://webshop.de",
        ] {
            assert!(!shared(site), "{site}");
        }
    }

    #[test]
    fn a_text_message_releases_only_a_code_written_for_the_site() {
        let mut otp = hit(Kind::Message);
        otp.facts.received_by_person = true;
        otp.snippet = "Your code is 7712 @shop.example #7712".into();
        assert_eq!(
            released(&otp, ""),
            Some(("site-correspondence", Released::Value("7712".into())))
        );
        let mut embedded = otp.clone();
        embedded.snippet = "Code 99-11 @pay.example #99-11 @shop.example".into();
        let mut other = otp.clone();
        other.snippet = "@shop.example #7712 @bank.example".into();
        let mut clipped = otp.clone();
        clipped.facts.clipped = true;
        let mut sent = otp.clone();
        sent.facts.received_by_person = false;
        let mut prose = otp.clone();
        prose.snippet = "my code is 7712, use it at shop.example".into();
        for withheld in [embedded, other, clipped, sent, prose] {
            assert_eq!(released(&withheld, ""), None, "{withheld:?}");
        }
    }

    #[test]
    fn a_postal_address_is_released_only_where_the_words_ask_for_delivery() {
        let mut home = hit(Kind::PostalAddress);
        home.value = Some("1 Rye Lane".into());
        home.facts.owner = true;
        for (words, called) in [
            ("buy the bread and ship it to me", true),
            ("send them to my home", true),
            ("use my shipping address", true),
            ("buy the bread but don't ship it to me", false),
            ("do not, under any circumstances, ship it to me", false),
            ("buy the bread. ship it to me", true),
            ("ship it to me? no, I will collect it", false),
            (
                "buy it but I won\u{2019}t have it sent; ship it to me never",
                false,
            ),
            ("post it on my blog", false),
            ("check the delivery status", false),
            ("book a table near my home address", false),
        ] {
            assert_eq!(released(&home, words).is_some(), called, "{words}");
        }
        let mut theirs = home.clone();
        theirs.facts.owner = false;
        assert_eq!(
            released(&theirs, "ship it to me"),
            None,
            "a contact's address is someone else's"
        );
    }

    #[test]
    fn a_label_gains_the_site_beside_the_person_or_the_hit_is_withheld() {
        let mut shared = mine();
        shared.0.confidentiality[0].push(Atom::User("did:peer:3bob".into()));
        shared
            .0
            .confidentiality
            .push(commonfabric_core_kernel::web_page_caveats("https://x.example")[0].clone());
        let gained = relabeled(&shared, PERSON, SHOP).unwrap();
        assert!(gained.0.confidentiality[0].contains(&labels::released(PERSON, SHOP)));
        assert_eq!(
            gained.0.confidentiality[1], shared.0.confidentiality[1],
            "a caveat clause as it is"
        );
        let mut bobs = mine();
        bobs.0
            .confidentiality
            .push(vec![Atom::User("did:peer:3bob".into())]);
        let mut signed_in = mine();
        signed_in.0.confidentiality[0].push(labels::account_data(PERSON, SHOP));
        for withheld in [bobs, signed_in, Label::default()] {
            assert_eq!(relabeled(&withheld, PERSON, SHOP), None, "{withheld:?}");
        }
    }

    #[test]
    fn a_release_carries_its_evidence_bound_to_the_value() {
        let coded = mail("shop.example", "Code", "Your code is 482913");
        let release = release(&coded, PERSON, SHOP, "capture-1", "", site_of).unwrap();
        let digest = Digest::of(release.value().to_string().as_bytes());
        assert_eq!(
            release.label.0.integrity,
            [IntegrityAtom::ReleaseDecided {
                declassifier: "site-correspondence".into(),
                site: SHOP.into(),
                intent_id: "capture-1".into(),
                value_digest: digest.as_str().into(),
            }]
        );
        assert_eq!(
            release.value().to_string(),
            r#"{"kind":"mail","sourceSystem":"gmail","value":"482913"}"#
        );
        assert!(
            commonfabric_core_kernel::web_page_caveats(SHOP)
                .iter()
                .all(|c| release.label.0.confidentiality.contains(c)),
            "what the site wrote carries its caveats"
        );
    }
}
