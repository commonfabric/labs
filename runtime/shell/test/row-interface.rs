//! Checks sender admission and private inbox decisions in the executable that the shell uses.

use commonfabric_core_ir::plan::{ExportName, PlanKeys, RelationId, decode_hashed_executable};

fn main() {
    let mut args = std::env::args().skip(1);
    let bytes = std::fs::read(args.next().unwrap()).unwrap();
    let (plan, _) = decode_hashed_executable(&bytes).unwrap();
    let api = &plan.interface;
    let name = |n: &ExportName| String::from_utf16(&n.current.to_utf16()).unwrap();
    let handler = |verb: &str| {
        api.verbs
            .values()
            .find(|v| name(&v.name) == verb)
            .unwrap_or_else(|| panic!("Home has no `{verb}` verb"))
            .handler
    };
    let offer = handler("offer");
    let mut senders = PlanKeys::from([offer]);
    if api.outputs.values().any(|v| name(&v.name) == "asks") {
        senders.extend([handler("ask"), handler("withdraw")]);
    }
    assert_eq!(api.sender_handlers, senders);
    assert!(!api.outputs.values().any(|v| name(&v.name) == "verbRoles"));
    let mut relation = || {
        let id = RelationId(args.next().unwrap().parse().unwrap());
        &plan.relations[&id].policies
    };
    let offers = relation();
    let choices = relation();
    let blocked = relation();
    let spaces = relation();
    let owner = &plan.policies[&spaces.declared_floor.unwrap()].confidentiality;
    assert!(offers.declared_floor.is_none());
    assert_eq!(
        &plan.policies[&offers.write_ceiling.unwrap()].confidentiality,
        owner
    );
    for private in [choices, blocked] {
        let floor = private
            .declared_floor
            .expect("owner-private inbox decisions");
        assert_eq!(&plan.policies[&floor].confidentiality, owner);
        assert_eq!(private.existence, Some(floor));
    }
    assert!(api.owner_handlers.contains(&handler("acceptOffer")));
    println!("{}", offer.0);
}
