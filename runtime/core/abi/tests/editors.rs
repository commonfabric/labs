//! DATA-82. The browser host asks the core for the place of each painted
//! editor before it opens it.
#![cfg(feature = "tooling")]

#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[path = "../../exec/tests/client/list.rs"]
#[expect(dead_code, reason = "This test sends no change of the list.")]
mod list;

use commonfabric_core_abi::{Core, encode_first};
use commonfabric_core_exec::client::{release::*, *};
use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::verify_plan_with_imports;
use fixture::*;

const HEADER: &[u8] = b"CRAB\x01";

/// Splits `N` bytes from the front of a reply.
fn take<const N: usize>(bytes: &mut &[u8]) -> [u8; N] {
    let (head, rest) = bytes.split_first_chunk().unwrap();
    *bytes = rest;
    *head
}

fn number(bytes: &mut &[u8]) -> u32 {
    u32::from_le_bytes(take(bytes))
}

fn blob(bytes: &mut &[u8]) -> Vec<u8> {
    let len = number(bytes) as usize;
    bytes.split_off(..len).unwrap().to_vec()
}

fn call(content: &[&[u8]]) -> Vec<u8> {
    [&[HEADER][..], content].concat().concat()
}

/// A painted place, as the host reads it from the reply.
#[derive(Debug, PartialEq)]
struct Place {
    subscription: u32,
    space: Vec<u8>,
    instance: Vec<u8>,
    steps: usize,
    plan: [u8; 32],
    view: u32,
    template: u32,
    row: Option<[u8; 32]>,
}

/// Asks for the place of the painted templates with the numbers `ids`.
fn locate(core: &mut Core, ids: std::ops::Range<u32>) -> Vec<Option<Place>> {
    let count = ids.len() as u32;
    let mut request = call(&[&(u64::MAX - 2).to_le_bytes(), &count.to_le_bytes()]);
    for id in ids {
        request.push(0);
        request.extend(id.to_le_bytes());
    }
    let reply = core.submit(&request);
    let mut read = &reply[HEADER.len()..];
    assert_eq!(take::<1>(&mut read), [0], "the call succeeds");
    assert_eq!(number(&mut read), count);
    let places = (0..count)
        .map(|_| {
            (take::<1>(&mut read) == [1]).then(|| Place {
                subscription: number(&mut read),
                space: blob(&mut read),
                instance: blob(&mut read),
                steps: {
                    let steps = number(&mut read);
                    for _ in 0..steps {
                        take::<40>(&mut read);
                    }
                    steps as usize
                },
                plan: take(&mut read),
                view: number(&mut read),
                template: number(&mut read),
                row: (take::<1>(&mut read) == [1]).then(|| take(&mut read)),
            })
        })
        .collect();
    assert!(read.is_empty());
    places
}

fn painted(plan: &ExecutablePlan, first: &First) -> Core {
    let imports = list::imports(first);
    let verified = verify_plan_with_imports(plan, &imports.iter().collect::<Vec<_>>()).unwrap();
    let release = Release {
        plan: &verified,
        policy: &first.policy,
        session: &first.session,
    };
    let checked = release.first(first, &[], &[], true).unwrap();
    let mut core = Core::default();
    core.deliver(&encode_first(&checked).unwrap());
    core.tick(&call(&[&1f64.to_le_bytes()]));
    core
}

#[test]
fn a_painted_row_has_a_place_and_an_unknown_one_has_none() {
    let mut plan = fixture();
    scan_template(&mut plan, REL, ROW);
    let first = baseline(&plan);
    let mut core = painted(&plan, &first);
    let places = locate(&mut core, 0..64);
    let known: Vec<_> = places.iter().flatten().collect();
    let expected = Place {
        subscription: 1,
        space: vec![1],
        instance: vec![2],
        steps: 0,
        plan: executable_hash(&plan).unwrap().0,
        view: VIEW.0,
        template: 0,
        row: Some([1; 32]),
    };
    assert_eq!(known, [&expected]);
    assert_eq!(places.last(), Some(&None));
}

#[test]
fn each_application_in_a_list_has_a_place() {
    let (plan, first) = list::list();
    let mut core = painted(&plan, &first);
    // The core numbers the instances that slots show from here on.
    let places = locate(&mut core, 1 << 31..(1 << 31) + 8);
    let shown: Vec<_> = places.iter().flatten().collect();
    let [first, inner, second, other] = shown[..] else {
        panic!("{shown:?}")
    };
    assert_eq!(first.instance, second.instance);
    assert_eq!(first.instance, vec![2]);
    assert_ne!(inner.instance, other.instance);
    assert_eq!(
        [first.steps, inner.steps, second.steps, other.steps],
        [1, 0, 1, 0]
    );
}
