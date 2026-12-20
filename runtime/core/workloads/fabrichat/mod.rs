//! Room storage and the two row-owned sub-patterns in the FabriChat survey.

use crate::tables::*;
use commonfabric_core_ir::plan::{ExecutablePlan, Scope::*, TypeDef::*};

pub fn plan() -> ExecutablePlan {
    let mut b = builder(51);
    table(
        &mut b,
        0,
        "messages",
        PerSpace,
        &[
            ("sentAt", Int),
            ("author", String),
            ("body", String),
            ("main", Bool),
            ("root", Int),
            ("quote", Int),
            ("replies", Int),
            ("rich", Int),
        ],
        &[&[3, 0], &[4, 0]],
    );
    table(
        &mut b,
        1,
        "titles",
        PerSpace,
        &[("root", Int), ("text", String)],
        &[],
    );
    table(
        &mut b,
        2,
        "reactions",
        PerSpace,
        &[("message", Int), ("profile", String), ("emoji", String)],
        &[&[0]],
    );
    table(
        &mut b,
        3,
        "reader",
        PerUser,
        &[("draft", String), ("quote", Int), ("activeThread", Int)],
        &[],
    );
    table(
        &mut b,
        4,
        "session",
        PerSession,
        &[("windowCount", Int), ("showComposer", Bool)],
        &[],
    );
    insert(&mut b, 0, "send");
    window(&mut b, 5, 3, 0, true);
    window(&mut b, 6, 4, 0, true);
    private(&mut b, &[3], None);
    b.finish()
}
pub fn message_row() -> ExecutablePlan {
    let mut b = builder(52);
    table(
        &mut b,
        0,
        "FabriChatMessageRow",
        PerUser,
        &[
            ("expanded", Bool),
            ("reactionPicker", Bool),
            ("editDraft", String),
        ],
        &[],
    );
    private(&mut b, &[0], None);
    b.finish()
}
pub fn thread_composer() -> ExecutablePlan {
    let mut b = builder(53);
    table(
        &mut b,
        0,
        "FabriChatThreadComposer",
        PerUser,
        &[("draft", String)],
        &[],
    );
    private(&mut b, &[0], None);
    b.finish()
}
pub fn rich_body() -> ExecutablePlan {
    let mut b = builder(54);
    table(&mut b, 0, "rich", PerSpace, &[("text", String)], &[]);
    b.finish()
}
