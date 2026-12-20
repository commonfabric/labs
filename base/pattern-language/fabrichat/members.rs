//! Seeds the picker through the store's ordered interface collection.

use commonfabric_core_ir::{
    identity::{Cause, Id, Partition, mint},
    plan::*,
};
use commonfabric_core_store::{
    binding::Store,
    instances::{InterfaceCell, InterfaceRow, Labeled},
    schema::{Value, key::Kind},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let (entries_in, rest) = args.as_chunks::<4>();
    if !rest.is_empty() {
        return Err("Expected groups of four arguments per member".into());
    }
    let mut db = Store::open("space.db")?;
    db.prepare_instances()?;
    let root = decode_executable(&std::fs::read("instance.plan")?)?;
    let (&interface, contract) = root.interface.requires.iter().next().unwrap();
    let (&title, column) = contract.outputs.iter().next().unwrap();
    assert_eq!(column.name.current.index_key(), b"title");
    let identity = db.space_identity()?;
    let mut entries = vec![];
    let mut ids = vec![];
    for pair in entries_in {
        let plan = decode_executable(&std::fs::read(&pair[0])?)?;
        assert!(plan.interface.provides.contains_key(&interface));
        let hash = executable_hash(&plan)?;
        // The stock loader publishes each card under its occurrence ID. The
        // stored instance reference and the ordered projection use that ID.
        let mut site = root.header.lineage.0;
        site[..4].copy_from_slice(&pair[2].parse::<u32>()?.to_le_bytes());
        let state = mint(
            &identity,
            &Cause::State {
                owner: db.configured_instance(root.header.lineage)?,
                site: SiteId(site),
                partition: Partition::Space,
            },
        );
        let instance = mint(
            &identity,
            &Cause::Occurrence {
                collection: state,
                ingress: 0,
                ordinal: pair[3].parse()?,
            },
        );
        ids.push(*instance.as_bytes());
        entries.push(InterfaceRow {
            instance: *instance.as_bytes(),
            plan: hash.0,
            existence: 0,
            allow_skip: false,
            fields: [(
                title.0,
                InterfaceCell::Value(Labeled {
                    label: 0,
                    value: Value::text(&Text::from(pair[1].as_str())),
                }),
            )]
            .into(),
        });
    }
    assert_eq!(entries.len(), 3);
    db.write(|writer| {
        for row in &entries {
            writer.put_interface(
                Id::from_bytes([8; 32]),
                Id::from_bytes(row.instance),
                row,
                &[(FieldId(title.0), Kind::Text)].into(),
                &[],
            )?;
        }
        Ok(())
    })?;
    println!("{}", serde_json::to_string(&ids)?);
    Ok(())
}
