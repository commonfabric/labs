use super::*;
use commonfabric_core_ir::plan::{PolicyId, decode_executable};

const LINES: &str = r#"
import { pattern, UI, type Confidential, type PatternState } from '@commonfabric/pattern-language';
type Reader<Name> = readonly [{ type: "https://commonfabric.org/cfc/atom/User"; subject: Name }];
interface Line {
    kept: string;
    text: Confidential<string, Reader<"did:key:first">>;
    note: Confidential<string, Reader<"did:key:second">>;
}
type State = { lines: Line[] };
export const Page = pattern((s: PatternState<State>) => ({
    [UI]: <p>{s.lines.map(line => line.text + line.note + line.kept).join()}</p>,
}));
"#;

/// The plan of `LINES`, its list, and the list's fields and rules in the order of
/// the source.
struct Lines {
    plan: ExecutablePlan,
    list: RelationId,
    fields: [FieldId; 3],
    rules: [PolicyId; 2],
}

impl Lines {
    fn new() -> Self {
        let (_, compiled) = crate::directory::remote::tests::compile(LINES);
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        let mut lists = compiled.updated_lock.fields.iter();
        let (&list, names) = lists
            .find(|(_, names)| names.active.contains_key("kept"))
            .unwrap();
        let list = RelationId(list);
        let fields = ["kept", "text", "note"].map(|name| FieldId(names.active[name]));
        let floors = &plan.relations[&list].fields;
        let rules = [fields[1], fields[2]].map(|field| floors[&field].floor.unwrap());
        Self {
            list,
            fields,
            rules,
            plan,
        }
    }

    /// A version with this rule for each field. It does not have the others.
    fn version(&self, floors: &[(usize, Option<usize>)]) -> ExecutablePlan {
        let mut plan = self.plan.clone();
        let def = plan.relations.get_mut(&self.list).unwrap();
        def.fields.retain(|id, field| {
            let place = self.fields.iter().position(|field| field == id).unwrap();
            let floor = floors.iter().find(|(field, _)| *field == place);
            if let Some((_, rule)) = floor {
                field.floor = rule.map(|rule| self.rules[rule]);
            }
            floor.is_some()
        });
        plan
    }

    fn without_list(&self) -> ExecutablePlan {
        let mut plan = self.plan.clone();
        plan.relations.remove(&self.list);
        plan
    }

    /// The rules that `versions` add to those of `reads`, by field.
    fn found(
        &self,
        reads: &ExecutablePlan,
        versions: &[Option<&ExecutablePlan>],
    ) -> BTreeMap<Option<usize>, Option<Vec<usize>>> {
        let mut search = Search::new(reads, self.list).unwrap();
        for version in versions {
            if !search.missing.is_empty() {
                search.visit(*version);
            }
        }
        let place = |field| self.fields.iter().position(|id| *id == field).unwrap();
        let rule = |def: PolicyDef| {
            let is = |id: &PolicyId| self.plan.policies[id] == def;
            self.rules.iter().position(is).unwrap()
        };
        let rules = search.finish(reads).into_iter();
        let rules = rules.map(|(part, rules)| {
            let rules = rules.map(|rules| rules.into_iter().map(rule).collect());
            (part.map(place), rules)
        });
        rules.collect()
    }
}

#[test]
fn a_deleted_field_keeps_the_rule_of_the_last_version_that_had_it() {
    let lines = Lines::new();
    let public = lines.version(&[(0, None), (1, None)]);
    let private = lines.version(&[(0, None), (1, Some(0))]);
    let other = lines.version(&[(0, None), (1, Some(1))]);
    let deleted = lines.version(&[(0, None)]);
    let gone = lines.without_list();
    let found = |versions: &[&ExecutablePlan]| {
        let versions: Vec<_> = versions.iter().map(|plan| Some(*plan)).collect();
        lines.found(&public, &versions)
    };
    let text = |rule| BTreeMap::from([(Some(1), Some(vec![rule]))]);

    assert_eq!(found(&[&private]), text(0));
    for latest in [&deleted, &gone] {
        assert_eq!(found(&[latest, &private, &public]), text(0));
        assert_eq!(found(&[latest, latest, &other, &private]), text(1));
        assert_eq!(found(&[latest, &public, &private]), BTreeMap::new());
        assert_eq!(found(&[latest]), BTreeMap::new());
    }
}

#[test]
fn a_deleted_field_is_also_under_the_rule_of_the_list_that_is_left() {
    let lines = Lines::new();
    let public = lines.version(&[(0, None), (1, None)]);
    let private = lines.version(&[(0, None), (1, Some(0))]);
    let mut deleted = lines.version(&[(0, None)]);
    let list = deleted.relations.get_mut(&lines.list).unwrap();
    list.policies.existence = Some(lines.rules[1]);

    let found = lines.found(&public, &[Some(&deleted), Some(&private)]);
    let expected = [
        (None, Some(vec![1])),
        (Some(0), Some(vec![1])),
        (Some(1), Some(vec![1, 0])),
    ];
    assert_eq!(found, expected.into());
}

#[test]
fn a_version_that_cannot_be_read_leaves_unknown_only_what_later_ones_lack() {
    let lines = Lines::new();
    let public = lines.version(&[(0, None), (1, None)]);
    let private = lines.version(&[(0, None), (1, Some(0))]);
    let deleted = lines.version(&[(0, None)]);

    let found = lines.found(&public, &[Some(&deleted), None, Some(&private)]);
    assert_eq!(found, [(Some(1), None)].into());
    let found = lines.found(&public, &[None, Some(&private)]);
    let unknown = [None, Some(0), Some(1)].map(|part| (part, None));
    assert_eq!(found, unknown.into());
}
