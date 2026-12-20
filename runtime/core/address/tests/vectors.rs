//! Runs the shared address corpus, including the ADDR-20 refusals in each mode.

use commonfabric_core_address::{
    Address, Authority, Entity, encode_link_component, parse_lenient, parse_strict,
};
use serde_json::{Value, json};

const VECTORS: &str = include_str!("../../abi/vectors/addresses.json");

fn parts(address: &Address) -> Value {
    let entity = address.entity().map(|entity| match entity {
        Entity::Row(bytes) => json!({"kind": "row", "id": hex::encode(bytes)}),
        Entity::Name(name) => json!({"kind": "name", "name": name}),
        Entity::SpaceInstance => json!({"kind": "spaceInstance"}),
        Entity::Root => json!({"kind": "root"}),
    });
    json!({
        "authority": {"host": address.authority().host(), "port": address.authority().port()},
        "space": address.space(),
        "entity": entity,
        "tokens": address.tokens(),
    })
}

#[test]
fn shared_address_vectors() {
    let vectors: Vec<Value> = serde_json::from_str(VECTORS).unwrap();
    assert!(!vectors.is_empty());
    for vector in vectors {
        let label = format!("{} {} {}", vector["test"], vector["mode"], vector["case"]);
        let input = vector["input"].as_str().unwrap();
        let result = match vector["mode"].as_str().unwrap() {
            "strict" => parse_strict(input),
            "lenient" => {
                let base = parse_strict(vector["base"].as_str().unwrap()).unwrap();
                parse_lenient(input, Some(&base))
            }
            mode => panic!("unknown mode {mode}"),
        };
        if let Some(refusal) = vector.get("refusal") {
            assert_eq!(result.expect_err(&label).to_string(), *refusal, "{label}");
        } else {
            let address = result.expect(&label);
            assert_eq!(parts(&address), vector["parts"], "{label}");
            let canonical = address.to_canonical_string();
            assert_eq!(canonical, vector["canonical"], "{label}");
            assert_eq!(parse_strict(&canonical), Ok(address.clone()), "{label}");
            assert_eq!(
                encode_link_component(&address),
                vector["component"],
                "{label}"
            );
        }
    }
}

#[test]
fn only_absolute_input_can_omit_the_base() {
    assert_eq!(
        parse_lenient("CF://HOST:443", None),
        parse_strict("cf://host")
    );
    assert!(parse_lenient("add", None).is_err());
}

#[test]
fn writer_checks_the_shape_of_decoded_parts() {
    let deployment = Authority::new("HOST", Some(443)).unwrap();
    let build = |space, entity, tokens| Address::new(deployment.clone(), space, entity, tokens);
    assert_eq!(build(None, None, vec![]).unwrap().to_string(), "cf://host");
    assert!(build(None, Some(Entity::Root), vec![]).is_err());
    assert!(build(None, None, vec!["field".into()]).is_err());
    let space = Some("did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL".into());
    assert!(build(space.clone(), Some(Entity::Name("~root".into())), vec![]).is_err());
    let address = build(space, Some(Entity::Root), vec!["a/b".into()]).unwrap();
    assert_eq!(parse_strict(&address.to_string()).unwrap(), address);
}
