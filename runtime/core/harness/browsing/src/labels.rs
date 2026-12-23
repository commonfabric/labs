//! The labels of §13.13.19 as the provider builds them: a page's caveats by
//! site, the person's account data and released values at a site, the
//! browsing task, and the test of whether a label may go to a site. Every
//! join and every test is the kernel's.

use commonfabric_core_kernel::{Atom, Clause, web_page_caveats, within_ceiling};
use commonfabric_core_protocol::{
    payload::evidence,
    wire::{Reader, Writer},
};
use harness_records::Label;

fn resource(class: &str, person: &str, scope: (&str, &str)) -> Atom {
    Atom::Resource {
        class: class.into(),
        subject: person.into(),
        scope: [(scope.0.to_string(), scope.1.to_string())].into(),
    }
}

/// The person's account data at `site`.
pub fn account_data(person: &str, site: &str) -> Atom {
    resource("web-account-data", person, ("site", site))
}

/// A value of the person's released to `site`.
pub fn released(person: &str, site: &str) -> Atom {
    resource("released-to-site", person, ("site", site))
}

/// The browsing task of `scope`.
pub fn task(person: &str, scope: &str) -> Atom {
    resource("browser-task", person, ("browsingScope", scope))
}

/// `label` with the browsing task of `scope` beside `User(person)` in every
/// clause that has it (R-need, CFC §13.13.19.13).
pub fn to_task(label: &Label, person: &str, scope: &str) -> Label {
    let user = Atom::User(person.into());
    let mut label = label.clone();
    for clause in &mut label.0.confidentiality {
        if clause.contains(&user) && !clause.contains(&task(person, scope)) {
            clause.push(task(person, scope));
        }
    }
    label
}

/// Whether `atom` is the person's account data at a site or a value of
/// theirs released to one, which trusted code puts only beside
/// `User(person)` (§13.13.19.2, §13.13.19.8).
pub fn of_a_site(atom: &Atom, person: &str) -> bool {
    matches!(atom, Atom::Resource { class, subject, .. }
        if subject == person && (class == "web-account-data" || class == "released-to-site"))
}

/// Whether `ceiling` admits the clause of `atom` beside `User(person)`.
pub fn admits_beside(ceiling: &Label, person: &str, atom: &Atom) -> bool {
    let clause = commonfabric_core_kernel::Label {
        confidentiality: vec![vec![Atom::User(person.into()), atom.clone()]],
        integrity: Vec::new(),
    };
    within_ceiling(&clause, &ceiling.0)
}

/// An address at `site`, behind a URL reference.
pub fn address(person: &str, site: &str) -> Atom {
    resource("url-address", person, ("site", site))
}

/// `label` without its clauses that hold an address behind a URL reference,
/// which name the address and not what a page answers to it (§13.13.19.2):
/// what a session keeps of an operation that sent one, and what the judges
/// of an action are shown of it.
pub fn unaddressed(label: &Label) -> Label {
    let mut label = label.clone();
    label.0.confidentiality.retain(|clause| {
        !clause
            .iter()
            .any(|atom| matches!(atom, Atom::Resource { class, .. } if class == "url-address"))
    });
    label
}

/// The two caveats of a page of `site`, or of a frame with no site.
pub fn caveats(site: Option<&str>) -> [Atom; 2] {
    web_page_caveats(site.unwrap_or("null")).map(|mut clause| clause.remove(0))
}

/// The clause of the person's account data at `site`, which the person's
/// own readers and that site's account data each admit (§13.13.19.2).
pub fn account_clause(person: &str, site: &str) -> Clause {
    vec![Atom::User(person.into()), account_data(person, site)]
}

/// The label of the person's account data at `site`, its clause alone.
pub fn account(person: &str, site: &str) -> Label {
    Label(commonfabric_core_kernel::Label {
        confidentiality: vec![account_clause(person, site)],
        integrity: Vec::new(),
    })
}

/// Whether `clause` is a task clause of `scope`: the person's, with the
/// browsing task beside them, as R-prompt and R-need leave it (§13.13.19.2).
fn tasked(clause: &[Atom], person: &str, scope: &str) -> bool {
    clause.contains(&Atom::User(person.into())) && clause.contains(&task(person, scope))
}

/// Whether `clause` is a task clause of any browsing scope, as a reading
/// run's session is sent the stating scope's (BD36).
fn tasked_anywhere(clause: &[Atom], person: &str) -> bool {
    clause.contains(&Atom::User(person.into()))
        && clause.iter().any(|atom| {
            matches!(atom, Atom::Resource { class, subject, .. }
                if class == "browser-task" && subject == person)
        })
}

/// Whether `label` holds the person's state at a site: their account data
/// there, or a value of theirs released to it, in a clause that is not a
/// task clause of `scope`, which may go to any site (§13.13.19.2).
pub fn holds_state(label: &Label, person: &str, scope: &str) -> bool {
    label.0.confidentiality.iter().any(|clause| {
        !tasked(clause, person, scope)
            && clause.iter().any(|atom| {
                matches!(atom, Atom::Resource { class, .. }
                    if class == "web-account-data" || class == "released-to-site")
            })
    })
}

/// What a session keeps of the label of an operation that sends something
/// to its page: the operation's task clauses, of whatever scope, whole, and
/// its caveats. The person's account data and values released to the site
/// are kept as the session's holding their account data, and an address
/// behind a URL reference names the address and not what a page answers to
/// it (§13.13.19.2).
pub fn carried(label: &Label, person: &str) -> Label {
    let mut label = label.clone();
    label.0.confidentiality.retain(|clause| {
        tasked_anywhere(clause, person) || clause.iter().all(|a| matches!(a, Atom::Caveat { .. }))
    });
    label.0.integrity.clear();
    label
}

/// Whether `label` holds a clause of material-risk caveats alone, which the
/// main agent's observation policy refuses (§13.13.19.4).
pub fn unscreened(label: &Label) -> bool {
    label.0.confidentiality.iter().any(|clause| {
        clause.iter().all(|atom| {
            matches!(atom, Atom::Caveat { kind, .. }
                if kind == commonfabric_core_kernel::PROMPT_INJECTION)
        })
    })
}

/// `label` joined with the caveats of every site of `sites`.
pub fn with_caveats(label: &Label, sites: &[Option<String>]) -> Label {
    let mut label = label.clone();
    for site in sites {
        for caveat in caveats(site.as_deref()) {
            label.0.confidentiality.push(vec![caveat]);
        }
    }
    label
}

/// `a` joined with `b`.
pub fn join(a: &Label, b: &Label) -> Label {
    Label(commonfabric_core_kernel::join_labels(&a.0, &b.0))
}

/// The join of every label kept with a session, read from the host's record.
/// A record that does not decode counts as one nothing may read.
pub fn kept(record: &[Vec<u8>]) -> Option<Label> {
    let mut label = Label::default();
    for bytes in record {
        label = join(&label, &decode(bytes)?);
    }
    Some(label)
}

/// A label in the row protocol's encoding.
pub fn encode(label: &Label) -> Option<Vec<u8>> {
    let mut out = Writer::payload();
    evidence::encode(&mut out, &label.0).ok()?;
    Some(out.finish())
}

fn decode(bytes: &[u8]) -> Option<Label> {
    let mut read = Reader::payload(bytes);
    let label = evidence::decode(&mut read).ok()?;
    read.finish().ok()?;
    Some(Label(label))
}

/// Whether `label` may go to `site` in a session of the browsing scope
/// `scope`, or, where `site` is None, to every site, a host with no site
/// among them: each clause has an alternative that R-return, R-released,
/// R-task′ or R-urlref releases there, or is caveats alone (§13.13.19.9,
/// step 1). R-return and R-released release the person's account data and
/// released values only to a verified audience, and only where `audience`
/// says the operation may go to one: the host then delivers it only to a
/// page that loaded over verified TLS (§13.13.19.10). Without one, a label
/// goes only where it holds none of the person's state, as the opening and
/// closing of a session must. R-urlref releases no address to a host with no
/// site.
pub fn goes_to(
    label: &Label,
    person: &str,
    site: Option<&str>,
    scope: &str,
    audience: bool,
) -> bool {
    let mut destination = vec![vec![task(person, scope)]];
    if let Some(site) = site {
        destination.push(vec![address(person, site)]);
        if audience {
            destination.push(vec![account_data(person, site)]);
            destination.push(vec![released(person, site)]);
        }
    }
    let destination = commonfabric_core_kernel::Label {
        confidentiality: destination,
        integrity: Vec::new(),
    };
    // A clause of caveats alone flows anywhere; any other clause must hold
    // one of the site's alternatives, whatever caveats stand beside them.
    label.0.confidentiality.iter().all(|clause| {
        clause
            .iter()
            .all(|atom| matches!(atom, Atom::Caveat { .. }))
            || within_ceiling(
                &commonfabric_core_kernel::Label {
                    confidentiality: vec![clause.clone()],
                    integrity: Vec::new(),
                },
                &destination,
            )
    })
}

/// Whether `label` may go to every site, a host with no site among them:
/// each clause is caveats alone or a task clause of `scope` (BD28).
pub fn goes_anywhere(label: &Label, person: &str, scope: &str) -> bool {
    goes_to(label, person, None, scope, false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(clauses: Vec<Clause>) -> Label {
        Label(commonfabric_core_kernel::Label {
            confidentiality: clauses,
            integrity: Vec::new(),
        })
    }

    #[test]
    fn account_data_goes_only_to_its_own_site_and_the_task_to_any() {
        let person = "did:key:ada";
        let shop = of(vec![account_clause(person, "https://shop.example")]);
        assert!(goes_to(
            &shop,
            person,
            Some("https://shop.example"),
            "s",
            true
        ));
        assert!(!goes_to(
            &shop,
            person,
            Some("https://bank.example"),
            "s",
            true
        ));
        let words = of(vec![vec![Atom::User(person.into()), task(person, "s")]]);
        assert!(goes_to(
            &words,
            person,
            Some("https://bank.example"),
            "s",
            false
        ));
        assert!(!goes_to(
            &words,
            person,
            Some("https://bank.example"),
            "t",
            true
        ));
        let page = with_caveats(
            &Label::default(),
            &[Some("https://news.example".into()), None],
        );
        assert!(goes_to(
            &page,
            person,
            Some("https://shop.example"),
            "s",
            false
        ));
        // A caveat beside the person's account data releases nothing of it.
        let mut mixed = account_clause(person, "https://bank.example");
        mixed.extend(caveats(Some("https://news.example")));
        let mixed = of(vec![mixed]);
        assert!(!goes_to(
            &mixed,
            person,
            Some("https://shop.example"),
            "s",
            true
        ));
        assert!(goes_to(
            &mixed,
            person,
            Some("https://bank.example"),
            "s",
            true
        ));
        let mail = of(vec![vec![Atom::User(person.into())]]);
        assert!(!goes_to(
            &mail,
            person,
            Some("https://shop.example"),
            "s",
            true
        ));
    }

    #[test]
    fn the_persons_state_goes_only_to_a_verified_audience_and_the_task_to_any() {
        let person = "did:key:ada";
        let site = "https://shop.example";
        for state in [
            account_clause(person, site),
            vec![Atom::User(person.into()), released(person, site)],
        ] {
            let mut tasked = state.clone();
            tasked.push(task(person, "s"));
            let state = of(vec![state]);
            assert!(holds_state(&state, person, "s"));
            assert!(goes_to(&state, person, Some(site), "s", true));
            assert!(!goes_to(&state, person, Some(site), "s", false));
            // Released to the task, it holds no state and goes anywhere.
            let tasked = of(vec![tasked]);
            assert!(!holds_state(&tasked, person, "s"));
            assert!(goes_anywhere(&tasked, person, "s"));
            assert!(holds_state(&tasked, person, "t"));
        }
        let address = of(vec![vec![address(person, site)]]);
        assert!(!holds_state(&address, person, "s"));
        assert!(goes_to(&address, person, Some(site), "s", false));
        assert!(!goes_anywhere(&address, person, "s"));
        let nowhere = of(vec![vec![super::address(person, "null")]]);
        assert!(!goes_anywhere(&nowhere, person, "s"));
    }

    #[test]
    fn a_session_keeps_an_operations_task_clauses_and_caveats_alone() {
        let person = "did:key:ada";
        let site = "https://shop.example";
        let words = vec![Atom::User(person.into()), task(person, "s")];
        let label = with_caveats(
            &of(vec![
                words.clone(),
                vec![Atom::User(person.into()), released(person, site)],
                vec![address(person, site)],
                vec![task(person, "s")],
            ]),
            &[Some(site.into())],
        );
        let kept = carried(&label, person);
        assert_eq!(
            kept,
            with_caveats(&of(vec![words]), &[Some(site.into())]),
            "no released value, address or task alone"
        );
        // A task clause of another scope is kept whole, as a reading run's
        // session keeps the stating scope's, released to its site (BD36).
        let stating = vec![
            Atom::User(person.into()),
            task(person, "t"),
            released(person, site),
        ];
        let label = of(vec![stating.clone(), vec![task(person, "t")]]);
        assert_eq!(carried(&label, person), of(vec![stating]));
        assert!(unscreened(&kept));
        assert!(!unscreened(&of(vec![vec![Atom::User(person.into())]])));
    }

    #[test]
    fn a_kept_record_is_the_join_of_its_entries_and_refuses_one_it_cannot_read() {
        let a = of(vec![vec![Atom::User("a".into())]]);
        let b = with_caveats(&Label::default(), &[Some("https://x.example".into())]);
        let joined = kept(&[encode(&a).unwrap(), encode(&b).unwrap()]).unwrap();
        assert_eq!(joined.0.confidentiality.len(), 3);
        assert_eq!(kept(&[vec![9, 9]]), None);
    }
}
