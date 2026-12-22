//! The record a host-side web fetch keeps of a picture, and the evidence a
//! stored copy of the picture receives.

use commonfabric_core_kernel::{
    ExternalIngest, IntegrityAtom, PictureRecord, picture_record, stored_picture_evidence,
};

fn record(run: &str, final_url: &str, digest: &str) -> PictureRecord {
    picture_record(
        run,
        "https://a.example/go",
        final_url,
        "2026-12-20T10:00:00Z",
        digest,
        None,
    )
    .unwrap()
}

fn provenance(final_url: &str) -> Option<(String, bool)> {
    let record = picture_record("run", "https://a.example", final_url, "t", "d", None)?;
    match &record.evidence[1] {
        IntegrityAtom::NetworkProvenance { host, tls, .. } => Some((host.clone(), *tls)),
        other => panic!("expected network provenance, found {other:?}"),
    }
}

#[test]
fn a_record_holds_the_url_fetch_and_the_final_host() {
    let record = record("run-1", "https://B.Example:443/pic.png?x#y", "sha256:aa");
    assert_eq!(record.run, "run-1");
    assert_eq!(record.value_digest, "sha256:aa");
    assert_eq!(
        record.evidence,
        vec![
            IntegrityAtom::ExternalIngest(ExternalIngest::UrlFetch {
                url: "https://a.example/go".into(),
                final_url: "https://B.Example:443/pic.png?x#y".into(),
                received_at: "2026-12-20T10:00:00Z".into(),
                value_digest: "sha256:aa".into(),
            }),
            IntegrityAtom::NetworkProvenance {
                host: "b.example".into(),
                tls: true,
                code_hash: None,
            },
        ]
    );
}

#[test]
fn the_host_keeps_a_port_other_than_the_default_and_drops_user_information() {
    let host = |address: &str| provenance(address).unwrap();
    assert_eq!(host("http://a.example:80/"), ("a.example".into(), false));
    assert_eq!(
        host("http://a.example:0443/"),
        ("a.example:443".into(), false)
    );
    assert_eq!(
        host("https://a.example:8443"),
        ("a.example:8443".into(), true)
    );
    assert_eq!(host("http://u@a.example:"), ("a.example".into(), false));
    assert_eq!(host("http://[::1]:8080/x"), ("[::1]:8080".into(), false));
    assert_eq!(host("HTTPS://[::1]/"), ("[::1]".into(), true));
    for refused in [
        "ftp://a.example/",
        "https:///path",
        "https://a.example:99999/",
        "https://a.example:x/",
    ] {
        assert!(provenance(refused).is_none(), "{refused}");
    }
}

#[test]
fn a_code_hash_is_carried_only_where_one_is_recorded() {
    let with = picture_record(
        "r",
        "http://a.example",
        "http://a.example",
        "t",
        "d",
        Some("c"),
    )
    .unwrap();
    assert_eq!(
        with.evidence[1],
        IntegrityAtom::NetworkProvenance {
            host: "a.example".into(),
            tls: false,
            code_hash: Some("c".into()),
        }
    );
}

#[test]
fn a_stored_picture_receives_only_its_own_runs_matching_fetches() {
    let records = [
        record("run-1", "https://b.example/1", "sha256:aa"),
        record("run-1", "https://c.example/2", "sha256:aa"),
        record("run-1", "https://d.example/3", "sha256:bb"),
        record("run-2", "https://e.example/4", "sha256:aa"),
    ];
    let evidence = stored_picture_evidence(&records, "run-1", "sha256:aa");
    assert_eq!(evidence.len(), 4);
    assert_eq!(evidence[..2], records[0].evidence[..]);
    assert_eq!(evidence[2..], records[1].evidence[..]);
    assert!(stored_picture_evidence(&records, "run-1", "sha256:cc").is_empty());
    assert!(stored_picture_evidence(&records, "run-3", "sha256:aa").is_empty());
    assert_eq!(
        stored_picture_evidence(&records, "run-2", "sha256:aa"),
        records[3].evidence
    );
}
