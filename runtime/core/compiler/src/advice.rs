//! What a write would reveal and how the author can change it. Both the
//! source explanation and the plan use the kernel's decision.

use commonfabric_core_ir::plan::UiContract;

/// A write can reveal a read through its value, its target, or the decision to write.
pub(crate) enum ReadRole {
    Value,
    Destination,
    Branch,
}

pub(crate) fn write(place: &str, source: Option<(&str, ReadRole)>, membership: bool) -> String {
    if membership {
        return format!(
            "Everybody who reads `{place}` would learn whether this row exists. \
             Declare its readers on `{place}` with `AllowListingSkip`, or use `PerUser`."
        );
    }
    match source {
        Some((source, ReadRole::Branch)) => format!(
            "Whether `{place}` changes depends on `{source}`. Write without testing `{source}` or \
             give the destination the same readers as the source."
        ),
        Some((source, ReadRole::Value)) => format!(
            "`{place}` receives a value from `{source}`. Give `{place}` the same readers \
             as the source."
        ),
        Some((source, ReadRole::Destination)) => format!(
            "`{source}` selects which `{place}` changes. Choose the destination without reading \
             `{source}` or give it the same readers as `{source}`."
        ),
        None => format!(
            "Check who may read `{place}`. Limit those readers to people who can read every \
             input to the write, including the choice of what to change."
        ),
    }
}

pub(crate) fn removal(list: &str, field: Option<&str>, actions: &[UiContract]) -> String {
    let choices = actions
        .iter()
        .map(|c| format!("`{}` on `{}`", c.action, c.trusted_pattern))
        .collect::<Vec<_>>()
        .join(" or ");
    let target = match field {
        Some(field) => format!("its field `{field}`"),
        None => format!("the list `{list}`"),
    };
    format!(
        "Removing a row of `{list}` writes {target}. \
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selecting_the_row_can_reveal_a_read_even_for_a_constant_value() {
        let advice = write("score", Some(("index", ReadRole::Destination)), false);
        assert!(advice.contains("`index` selects which `score` changes"));
        assert!(advice.contains("without reading `index`"));
    }

    #[test]
    fn a_write_without_a_named_input_points_to_the_readers_of_the_destination() {
        let advice = write("score", None, false);
        assert!(advice.contains("Check who may read `score`"));
        assert!(advice.contains("Limit those readers"));
    }
}
