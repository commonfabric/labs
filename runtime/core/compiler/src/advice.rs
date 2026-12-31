//! What a write would reveal and how the author can change it. Both the
//! source explanation and the plan use the kernel's decision.

use commonfabric_core_ir::plan::UiContract;

/// A route through a branch can reveal a fact even when the value is public.
pub(crate) fn write(place: &str, source: Option<(&str, bool)>, membership: bool) -> String {
    if membership {
        format!(
            "Everybody who reads `{place}` would learn whether this row exists. \
             Declare its readers on `{place}` with `AllowListingSkip`, or use `PerUser`."
        )
    } else if let Some((source, true)) = source {
        format!(
            "Whether `{place}` changes depends on `{source}`. Write without testing `{source}` or \
             give the destination the same readers as the source."
        )
    } else if let Some((source, false)) = source {
        format!(
            "`{place}` receives a value from `{source}`. Give `{place}` the same readers \
             as the source."
        )
    } else {
        "Give the destination the same readers as the source.".into()
    }
}

pub(crate) fn removal(list: &str, field: &str, actions: &[UiContract]) -> String {
    let choices = actions
        .iter()
        .map(|c| format!("`{}` on `{}`", c.action, c.trusted_pattern))
        .collect::<Vec<_>>()
        .join(" or ");
    format!(
        "Removing a row of `{list}` writes its field `{field}`. \
         Use the handler for the declared press of {choices}."
    )
}

pub(crate) fn total(list: &str) -> String {
    format!(
        "This total needs every row of `{list}`. A person who may not read one \
         of them sees \"Not shown to you\" here."
    )
}

pub(crate) fn shared(field: &str) -> String {
    format!(
        "`{field}` holds one value for everybody, and only the person who wrote it \
         last can read it. Use `PerUser` for a value of each person, or a list \
         with these readers and `AllowListingSkip`."
    )
}

pub(crate) fn unsupported(name: &str, field: &str) -> String {
    format!("`{name}` has no effect on `{field}` here. Write it on the field of the row type.")
}

pub(crate) fn invalid(plan: &str, reason: impl std::fmt::Debug) -> String {
    format!("The compiler produced a plan that it cannot check for `{plan}` ({reason:?}).")
}
