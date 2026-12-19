//! The owner directory, overview, and selectable item shelf.

use crate::tables::*;
use commonfabric_core_ir::plan::{ExecutablePlan, Scope::*, TypeDef::*};

pub fn plan() -> ExecutablePlan {
    let mut b = builder(55);
    table(
        &mut b,
        0,
        "home",
        PerSpace,
        &[
            ("owner", String),
            ("defaultAppUrl", String),
            ("showSummaries", Bool),
        ],
        &[],
    );
    table(
        &mut b,
        1,
        "favorites",
        PerSpace,
        &[
            ("item", Int),
            ("title", String),
            ("discoveryTags", String),
            ("userTags", String),
        ],
        &[&[0]],
    );
    table(
        &mut b,
        2,
        "managed",
        PerSpace,
        &[("space", Int), ("name", String)],
        &[&[0]],
    );
    table(
        &mut b,
        3,
        "shared",
        PerSpace,
        &[("space", Int), ("title", String), ("membership", String)],
        &[&[2, 0]],
    );
    table(
        &mut b,
        4,
        "selection",
        PerSession,
        &[("tab", String), ("selected", Int)],
        &[],
    );
    private(&mut b, &[0, 1, 2, 3, 4], Some("ada"));
    insert(&mut b, 0, "create");
    insert(&mut b, 1, "addFavorite");
    b.finish()
}

pub fn directory() -> ExecutablePlan {
    let mut b = builder(56);
    table(
        &mut b,
        0,
        "directory",
        PerSpace,
        &[("space", Int), ("title", String), ("summary", String)],
        &[&[0]],
    );
    b.finish()
}

pub fn overview() -> ExecutablePlan {
    let mut b = builder(57);
    table(
        &mut b,
        0,
        "HomeOverview",
        PerSpace,
        &[
            ("recent", String),
            ("managedCount", Int),
            ("joinedCount", Int),
        ],
        &[],
    );
    b.finish()
}

pub fn shelf() -> ExecutablePlan {
    let mut b = builder(58);
    table(
        &mut b,
        0,
        "HomeItemShelf",
        PerSpace,
        &[
            ("item", String),
            ("summary", String),
            ("showSummaries", Bool),
        ],
        &[],
    );
    use commonfabric_core_ir::plan::{FieldId, InputDef, InputId, InputKind, RefKind, RelationId};
    let row_type = b.plan.relations[&RelationId(0)].row_type;
    let field = FieldId(2);
    let ty = b.ty(Reference {
        kind: RefKind::Writable { row_type, field },
    });
    b.plan.inputs.insert(
        InputId(0),
        InputDef {
            wish: None,
            scope: None,
            ty,
            kind: InputKind::Reference {
                reads: [field].into(),
                writes: [field].into(),
            },
            default: None,
            requires_integrity: None,
        },
    );
    b.finish()
}
