//! Differential checks for change propagation and probe counts.

use super::*;

fn id(value: u8) -> Id {
    Id::from_bytes([value; 32])
}

fn row<T>(value: u8, payload: T) -> Element<T> {
    Element {
        id: id(value),
        value: payload,
    }
}

#[test]
fn filter_map_and_union_keep_identity_and_branch_occurrence() {
    let change = Change {
        before: Some(row(1, (false, 2, 4))),
        after: Some(row(1, (true, 3, 8))),
    };
    let filtered = filter(&change, |_, &(keep, number, label)| {
        Ok(keep.then_some((keep, number, label)))
    })
    .unwrap();
    let mapped = map(&filtered, |_, &(_, number, label)| Ok((number * 2, label))).unwrap();
    assert_eq!(
        mapped,
        Change {
            before: None,
            after: Some(row(1, (6, 8)))
        }
    );
    let space = SpaceIdentity::new(&[42; 32]);
    let mut union = Union::default();
    let changes = union
        .update(&space, 3, [(5, vec![mapped.clone()]), (2, vec![mapped])])
        .unwrap();
    assert_eq!(changes[0].after.as_ref().unwrap().branch, 2);
    assert_eq!(changes[1].after.as_ref().unwrap().branch, 5);
    assert_eq!(changes[0].after.as_ref().unwrap().element, row(1, (6, 8)));
    let duplicate = changes[1].after.as_ref().unwrap().element.id;
    assert_ne!(duplicate, id(1));
    let changes = union
        .update(
            &space,
            3,
            [(
                2,
                vec![Change {
                    before: Some(row(1, (6, 8))),
                    after: None,
                }],
            )],
        )
        .unwrap();
    assert!(
        changes
            .iter()
            .any(|c| c.after.is_none() && c.before.as_ref().unwrap().element.id == duplicate)
    );
    let promoted = changes.iter().find_map(|c| c.after.as_ref()).unwrap();
    assert_eq!(promoted.branch, 5);
    assert_eq!(promoted.element, row(1, (6, 8)));
}

#[test]
fn flat_map_keeps_sub_key_across_reordering_and_field_label_changes() {
    let before = row(1, (vec![3, 4], 0));
    let after = row(1, (vec![4, 5], 2));
    let space = SpaceIdentity::new(&[42; 32]);
    let site = SiteId([2; 32]);
    let change = Change {
        before: Some(before),
        after: Some(after),
    };
    let expand = |_: Image, (values, label): &(Vec<u8>, u8)| {
        Ok(values
            .iter()
            .enumerate()
            .map(|(position, &value)| (value, position, *label))
            .collect())
    };
    let result = flat_map(&change, &space, site, expand, |value: &(u8, usize, u8)| {
        Ok(IdentityKey::Integer(value.0.into()))
    })
    .unwrap();
    let from = |key| sub_key(&space, site, id(1), IdentityKey::Integer(key));
    let result = result
        .into_iter()
        .map(|change| {
            (
                change.before.as_ref().or(change.after.as_ref()).unwrap().id,
                change,
            )
        })
        .collect::<BTreeMap<_, _>>();
    assert_eq!(result.len(), 3);
    assert_eq!(result[&from(3)].after, None);
    assert_eq!(result[&from(4)].before.as_ref().unwrap().value, (4, 1, 0));
    assert_eq!(result[&from(4)].after.as_ref().unwrap().value, (4, 0, 2));
    assert_eq!(result[&from(5)].before, None);
    let duplicate = Change {
        before: None,
        after: Some(row(1, (vec![4, 4], 0))),
    };
    assert_eq!(
        flat_map(
            &duplicate,
            &space,
            site,
            expand,
            |value: &(u8, usize, u8)| Ok(IdentityKey::Integer(value.0.into()))
        ),
        Err(Refusal::InvalidInput)
    );
}

type Item = (u8, u8);
type Side = BTreeMap<u8, Vec<Element<Item>>>;

#[derive(Default)]
struct Probe {
    left: [Side; 2],
    right: [Side; 2],
    calls: usize,
    matched: usize,
}

impl JoinIndex for Probe {
    type Left = Item;
    type Right = Item;

    fn matching_right(&mut self, image: Image, left: &Item) -> Result<Vec<Element<Item>>, Refusal> {
        self.calls += 1;
        let matches = self.right[usize::from(image == Image::After)]
            .get(&left.0)
            .cloned()
            .unwrap_or_default();
        self.matched += matches.len();
        Ok(matches)
    }

    fn matching_left(&mut self, image: Image, right: &Item) -> Result<Vec<Element<Item>>, Refusal> {
        self.calls += 1;
        let matches = self.left[usize::from(image == Image::After)]
            .get(&right.0)
            .cloned()
            .unwrap_or_default();
        self.matched += matches.len();
        Ok(matches)
    }
}

#[test]
fn inner_join_probes_both_images_and_projects_pairs_once() {
    let old_left = row(1, (1, 1));
    let new_left = row(1, (2, 2));
    let old_right = row(2, (1, 0));
    let new_right = row(2, (2, 1));
    let unchanged = row(3, (2, 4));
    let mut index = Probe {
        left: [
            BTreeMap::from([(1, vec![old_left.clone()]), (2, vec![unchanged.clone()])]),
            BTreeMap::from([(2, vec![new_left.clone(), unchanged.clone()])]),
        ],
        right: [
            BTreeMap::from([(1, vec![old_right.clone()])]),
            BTreeMap::from([(2, vec![new_right.clone()])]),
        ],
        ..Default::default()
    };
    for key in 3..=200 {
        for side in index.left.iter_mut().chain(&mut index.right) {
            side.insert(key, vec![row(key, (key, 0))]);
        }
    }
    let space = SpaceIdentity::new(&[42; 32]);
    let site = SiteId([2; 32]);
    let mut projections = 0;
    let output = inner_join(
        &[Change {
            before: Some(old_left),
            after: Some(new_left),
        }],
        &[Change {
            before: Some(old_right),
            after: Some(new_right),
        }],
        &mut index,
        &space,
        site,
        |_, left, right| {
            projections += 1;
            Ok(left.1 | right.1)
        },
    )
    .unwrap();
    assert_eq!((index.calls, index.matched, projections), (4, 5, 3));
    let pair = join_key(&space, site, id(1), id(2));
    assert!(output.contains(&Change {
        before: Some(Element { id: pair, value: 1 }),
        after: Some(Element { id: pair, value: 3 }),
    }));
    assert!(output.contains(&Change {
        before: None,
        after: Some(Element {
            id: join_key(&space, site, unchanged.id, id(2)),
            value: 5
        }),
    }));
}

struct PointIndex;

impl LookupIndex for PointIndex {
    type Source = (Id, u8);
    type Target = (Option<u8>, u8);

    fn referencing(&mut self, image: Image, target: Id) -> Result<Vec<Id>, Refusal> {
        assert_eq!(target, id(9));
        Ok(match image {
            Image::Before => vec![id(1)],
            Image::After => vec![id(1), id(2)],
        })
    }

    fn source(&mut self, image: Image, source: Id) -> Result<Option<Self::Source>, Refusal> {
        Ok((source == id(1) || image == Image::After).then_some((id(9), 2)))
    }

    fn target(&mut self, image: Image, source: &Self::Source) -> Result<Self::Target, Refusal> {
        assert_eq!(source.0, id(9));
        Ok(match image {
            Image::Before => (Some(7), 1),
            Image::After => (None, 4),
        })
    }
}

#[test]
fn lookup_revisits_changed_references_and_preserves_labeled_absence() {
    let output = lookup(
        &[id(2)],
        &[id(9)],
        &mut PointIndex,
        |_, source, (value, label)| Ok((value, source.1 | label)),
    )
    .unwrap();
    assert_eq!(
        output,
        vec![
            Change {
                before: Some(row(1, (Some(7), 3))),
                after: Some(row(1, (None, 6)))
            },
            Change {
                before: None,
                after: Some(row(2, (None, 6)))
            },
        ]
    );
}
