//! Describes the active program and shows its associated compiler input.

use crate::{App, Failure, Program, Result, Store};
use axum::{
    Json,
    extract::{Path, Query, State},
    response::Html,
};
use serde::Deserialize;
use serde_json::{Value, json};

fn active<'a>(db: &'a Store, id: &str) -> Result<&'a Program> {
    db.programs
        .get(id)
        .ok_or_else(|| Failure::new(404, "Unknown pattern"))
}

fn title<'a>(id: &'a str, program: &'a Program) -> &'a str {
    program.display["title"].as_str().unwrap_or(id)
}

#[derive(Deserialize)]
pub(crate) struct Descriptor {
    workload: String,
}

pub(crate) async fn catalog(State(app): State<App>) -> Result<Json<Value>> {
    app.with_store(|db| {
        let patterns = db
            .programs
            .iter()
            .map(|(id, program)| json!({"id":id,"title":title(id, program)}))
            .collect::<Vec<_>>();
        Ok(Json(json!({"patterns":patterns})))
    })
    .await
}

pub(crate) async fn descriptor(
    State(app): State<App>,
    Query(query): Query<Descriptor>,
) -> Result<Json<Value>> {
    app.with_store(move |db| {
        let id = query.workload;
        Ok(Json(describe(&id, active(db, &id)?)?))
    })
    .await
}

pub(crate) fn describe(id: &str, program: &Program) -> Result<Value> {
    if !program.supports_display() {
        return Err(Failure::new(
            409,
            "This screen requires a newer presentation. An operator must run a stopped workload upgrade with its current authored artifact.",
        ));
    }
    let mut verbs = Vec::new();
    // Verb names are drawn from the verified plan.
    let names = program.plan["events"]
        .as_object()
        .into_iter()
        .chain(
            program
                .session_plan
                .as_ref()
                .and_then(|stage| stage.source["events"].as_object()),
        )
        .flat_map(|events| events.keys());
    for name in names.collect::<std::collections::BTreeSet<_>>() {
        let Some(fields) = program.display["verbs"][name]["args"].as_object() else {
            continue;
        };
        let args = fields
                .iter()
                .map(|(name, field)| {
                    json!({"name":name,"type":field["type"],"required":field["required"]})
                })
                .collect::<Vec<_>>();
        let mut verb = json!({"name":name,"args":args});
        if program.is_attachment_composer(name) {
            verb["acceptsAttachments"] = json!(true);
        }
        verbs.push(verb);
    }
    let mut template = program.display["template"].clone();
    program.bridge_retained_file_controls(&mut template);
    crate::template::bridge_retained_chat_projection(&mut template);
    let mut descriptor = json!({
        "id":id,"title":title(id,program),"digest":program.digest,
        "verbs":verbs,"template":template
    });
    if let Some(plan) = &program.session_plan {
        descriptor["sessionPlan"] = plan.source.clone();
        if !program.session_inputs.is_empty() {
            descriptor["sessionInputs"] = json!(program.session_inputs);
        }
        if !program.session_transfers.is_empty() {
            descriptor["sessionTransfers"] = json!(program.session_transfers);
        }
    }
    if let Some(binding) = program.file_controls() {
        descriptor["fileControls"] = binding;
    }
    if let Some(field) = program.activity_paging_field() {
        descriptor["activityPaging"] = json!(field);
    }
    if let Some(binding) = program.item_reference_view() {
        descriptor["itemReferenceView"] = binding;
    }
    if program.supports_public_search() {
        descriptor["publicSearch"] = json!(true);
        if crate::template::uses_operation(&descriptor["template"], &["windowState"]) {
            descriptor["authoredPublicWindow"] = json!(true);
        }
        descriptor["publicWindow"] = program.display["publicSearchLookup"].clone();
        if crate::template::uses_operation(&descriptor["template"], &["searchState"]) {
            descriptor["authoredSearchState"] = json!(true);
        }
    }
    if crate::template::uses_item_projection(&descriptor["template"], "discussion", "$projection") {
        descriptor["authoredItemContext"] = json!(true);
    }
    if crate::template::uses_operation(&descriptor["template"], &["itemLocal"]) {
        descriptor["authoredArchiveChildren"] = json!(true);
    }
    if crate::template::uses_operation(&descriptor["template"], &["itemPreview"]) {
        descriptor["authoredItemPreview"] = json!(true);
    }
    if crate::template::uses_operation(&descriptor["template"], &["itemChildren"]) {
        descriptor["authoredItemChildren"] = json!(true);
        descriptor["itemChildPaging"] = json!(true);
    }
    if let Some(format) = program.item_key {
        descriptor["itemRoute"] = json!(format);
        if crate::template::uses_operation(
            &descriptor["template"],
            &["itemState", "itemValue", "itemChildren"],
        ) && let Some(projection) = program.item_projection()
        {
            descriptor["authoredItemView"] = projection;
        }
    }
    if crate::template::uses_operation(&descriptor["template"], &["groupedChoices"]) {
        descriptor["authoredGroupedChoices"] = json!(true);
    }
    if crate::template::uses_operation(&descriptor["template"], &["scopeLabel"]) {
        descriptor["authoredScopeLabel"] = json!(true);
    }
    if let Some(relation) = &program.related_collection {
        descriptor["relatedCollection"] = json!(relation);
        if crate::template::uses_element_binding(&descriptor["template"], "data-related-panel") {
            descriptor["authoredRelatedPanel"] = json!(true);
        }
    }
    if let Some(style) = &program.presentation_style {
        descriptor["presentationStyle"] = json!(style);
    }
    Ok(descriptor)
}

pub(crate) fn navigation(
    shell: &str,
    programs: &std::collections::BTreeMap<String, Program>,
) -> String {
    use std::fmt::Write;
    let mut links = String::new();
    for (id, program) in programs {
        let renderer = match program.display["template"].as_array() {
            Some(nodes)
                if nodes
                    .first()
                    .is_some_and(|node| node["presentation"].is_string()) =>
            {
                " data-renderer=\"presentation\""
            }
            Some(_) => " data-renderer=\"template\"",
            None => "",
        };
        let default = if program.startup_default {
            " data-start-page"
        } else {
            ""
        };
        let item = program.item_key.map_or_else(String::new, |format| {
            format!(" data-item-route=\"{}\"", format.name())
        });
        let description = escape(&program.startup_description).replace('"', "&quot;");
        let item_path = program
            .numeric_item_path
            .as_ref()
            .map_or_else(String::new, |path| {
                format!(r#" data-numeric-item-path="{path}""#)
            });
        // The description is attribute text. The title is element text.
        write!(
            &mut links,
            r##"<a href="#{id}" data-workload="{id}"{renderer}{default}{item}{item_path} data-description="{description}">{}</a>"##,
            escape(title(id, program))
        )
        .expect("write HTML string");
    }
    shell.replacen("<!-- startup patterns -->", &links, 1)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub(crate) async fn show(State(app): State<App>, Path(name): Path<String>) -> Result<Html<String>> {
    let requested = name.clone();
    let (title, text, file, digest, modules, session) = app
        .with_store(move |db| {
            let source = active(db, &requested)?;
            let text = source
                .source
                .clone()
                .ok_or_else(|| Failure::new(409, "Source for the active plan is unavailable"))?;
            Ok((
                title(&requested, source).to_owned(),
                text,
                source
                    .source_file
                    .clone()
                    .unwrap_or_else(|| format!("{requested} (installed source)")),
                source.digest.clone(),
                source.display["sourceModules"].clone(),
                source.session_plan.is_some(),
            ))
        })
        .await?;
    let title = escape(&title);
    let file = escape(&file);
    let session_link = if session {
        format!(
            r#" · <a href="../plans/{name}.json?stage=session&amp;digest={digest}">Compiled tab plan</a>"#
        )
    } else {
        String::new()
    };
    use std::fmt::Write;
    let mut links = String::new();
    let mut bundle = String::new();
    for (name, source) in modules.as_object().into_iter().flatten() {
        if let Some(source) = source.as_str() {
            // Verified module names use a safe ASCII stem and a supported source suffix.
            write!(&mut links, r##"<li><a href="#{name}">{name}</a></li>"##)
                .expect("write module link");
            write!(&mut bundle, "<section id=\"{name}\"><h2>{name}</h2><pre tabindex=\"0\" data-source-module><code>{}</code></pre></section>",
                escape(source).replace('\r', "&#13;"))
                .expect("write HTML string");
        }
    }
    if !links.is_empty() {
        links = format!(r#"<nav aria-label="Imported modules"><ul>{links}</ul></nav>"#);
    }
    Ok(Html(format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title} · Pattern source</title><link rel="stylesheet" href="../style.css"></head>
<body><main class="pattern-file"><nav><a href="../#{name}">Open {title}</a> · <a href="../plans/{name}.json">Compiled row plan</a>{session_link}</nav>
<h1>{title} pattern source</h1><p><code>{file}</code></p>
<details><summary>Plan SHA-256</summary><code>{digest}</code></details>{links}
<pre tabindex="0" aria-label="TypeScript pattern source"><code>{}</code></pre>{bundle}</main></body></html>"#,
        escape(&text).replace('\r', "&#13;")
    )))
}
