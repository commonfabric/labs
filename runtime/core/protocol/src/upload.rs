//! What an upload states beside its bytes, which travel alone in the body.

/// The header that states one web fetch an upload's bytes came from.
pub const FETCHED_HEADER: &str = "x-cf-fetched";

/// An anonymous web fetch (CFC §5.6.1) an upload states its bytes came
/// from. A server keeps the statement only from a key its deployment trusts
/// to fetch for agents.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fetched {
    /// When the bytes were received, as RFC 3339 in UTC.
    pub received_at: String,
    /// The address asked for.
    pub url: String,
    /// The target of each redirect the fetch followed, in order, the address
    /// that answered excluded.
    pub redirects: Vec<String>,
    /// The address that answered, after every redirect.
    pub final_url: String,
}

impl Fetched {
    /// The value of a [`FETCHED_HEADER`] header: the time, the address asked
    /// for, each redirect's target and the address that answered, separated
    /// by single spaces. `None` where a field is empty or holds a space,
    /// which no such value can carry.
    pub fn header(&self) -> Option<String> {
        let fields: Vec<&str> = [&self.received_at, &self.url]
            .into_iter()
            .chain(&self.redirects)
            .chain([&self.final_url])
            .map(String::as_str)
            .collect();
        fields
            .iter()
            .all(|field| !field.is_empty() && !field.contains(' '))
            .then(|| fields.join(" "))
    }

    /// The fetch a [`FETCHED_HEADER`] header's value states, or `None` where
    /// the value is not at least three non-empty fields separated by single
    /// spaces.
    pub fn parse(value: &str) -> Option<Self> {
        let fields: Vec<&str> = value.split(' ').collect();
        let [received_at, url, redirects @ .., final_url] = fields.as_slice() else {
            return None;
        };
        fields.iter().all(|field| !field.is_empty()).then(|| Self {
            received_at: (*received_at).into(),
            url: (*url).into(),
            redirects: redirects.iter().map(|&r| r.into()).collect(),
            final_url: (*final_url).into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fetch_round_trips_through_its_header_and_a_malformed_value_does_not_parse() {
        let fetch = Fetched {
            received_at: "2026-12-20T10:00:00Z".into(),
            url: "https://a.example/go".into(),
            redirects: Vec::new(),
            final_url: "https://b.example/p.png".into(),
        };
        let header = fetch.header().unwrap();
        assert_eq!(
            header,
            "2026-12-20T10:00:00Z https://a.example/go https://b.example/p.png"
        );
        assert_eq!(Fetched::parse(&header), Some(fetch.clone()));
        let redirected = Fetched {
            redirects: vec!["https://c.example/1".into(), "https://d.example/2".into()],
            ..fetch.clone()
        };
        let header = redirected.header().unwrap();
        assert_eq!(
            header,
            "2026-12-20T10:00:00Z https://a.example/go https://c.example/1 https://d.example/2 https://b.example/p.png"
        );
        assert_eq!(Fetched::parse(&header), Some(redirected));
        for spoiled in [
            Fetched {
                url: "https://a.example/a b".into(),
                ..fetch.clone()
            },
            Fetched {
                final_url: String::new(),
                ..fetch.clone()
            },
            Fetched {
                redirects: vec![String::new()],
                ..fetch.clone()
            },
        ] {
            assert_eq!(spoiled.header(), None);
        }
        for malformed in [
            "",
            "2026-12-20T10:00:00Z https://a.example/go",
            "2026-12-20T10:00:00Z  https://b.example/",
            "2026-12-20T10:00:00Z https://a.example/go https://b.example/ ",
            "2026-12-20T10:00:00Z  https://b.example/",
        ] {
            assert_eq!(Fetched::parse(malformed), None, "{malformed:?}");
        }
    }
}
