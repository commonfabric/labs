//! Describes the active program and shows its associated compiler input.

use crate::{App, Failure, Result, Store, store::hash};
use axum::{
    Json,
    extract::{Path, Query, State},
    response::Html,
};
use serde::Deserialize;
use serde_json::{Value, json};

struct Source {
    title: String,
    text: Option<String>,
    file: String,
    display: Value,
    digest: String,
}

macro_rules! embedded {
    ($name:literal,$plan:expr) => {
        (
            include_str!(concat!(env!("OUT_DIR"), "/", $name, ".ts")),
            include_str!(concat!(env!("OUT_DIR"), "/", $name, ".display.json")),
            $plan,
        )
    };
}

fn active(db: &Store, name: &str) -> Result<Source> {
    let program = db
        .programs
        .get(name)
        .ok_or_else(|| Failure::new(404, "Unknown pattern"))?;
    let digest = program.digest.clone();
    let builtin = match name {
        "lunch_poll" => Some(embedded!("lunch_poll", crate::LUNCH_POLL_PLAN)),
        "fabrichat" => Some(embedded!("fabrichat", crate::FABRICHAT_PLAN)),
        "topics" => Some(embedded!("topics", crate::TOPICS_PLAN)),
        "home" => Some(embedded!("home", crate::HOME_PLAN)),
        _ => None,
    };
    let (display, text, file) = if let Some(artifact) = db.pattern_artifact(name)? {
        (
            artifact.display.unwrap_or(Value::Null),
            artifact.source,
            format!("{name}.ts"),
        )
    } else if let Some((source, metadata, compiled)) = builtin
        && hash(compiled.as_bytes()) == digest
    {
        (
            serde_json::from_str(metadata)?,
            Some(source.to_owned()),
            format!("row-patterns/playable/{name}.ts"),
        )
    } else {
        (Value::Null, None, format!("{name}.ts"))
    };
    let title = display["title"].as_str().unwrap_or(name).to_owned();
    Ok(Source {
        title,
        text,
        file,
        display,
        digest,
    })
}

#[derive(Deserialize)]
pub(crate) struct Descriptor {
    workload: String,
}

pub(crate) async fn catalog(State(app): State<App>) -> Result<Json<Value>> {
    app.with_store(|db| {
        let mut patterns = Vec::new();
        for id in db.programs.keys() {
            let source = active(db, id)?;
            patterns.push(json!({"id":id,"title":source.title}));
        }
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
        let source = active(db,&id)?;
        let mut verbs = Vec::new();
        // The plan defines the accepted verb names. Its display metadata
        // supplies the scalar form hints checked by the source compiler.
        if let Some(events) = db.programs[&id].plan["events"].as_object() {
            for name in events.keys() {
                let Some(fields) = source.display["verbs"][name]["args"].as_object() else { continue; };
                let args = fields.iter().map(|(name,field)| json!({"name":name,"type":field["type"],"required":field["required"]})).collect::<Vec<_>>();
                verbs.push(json!({"name":name,"args":args}));
            }
        }
        Ok(Json(json!({"id":id,"title":source.title,"digest":source.digest,"verbs":verbs})))
    }).await
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

pub(crate) async fn show(State(app): State<App>, Path(name): Path<String>) -> Result<Html<String>> {
    let requested = name.clone();
    let Source {
        title,
        text,
        file,
        digest,
        ..
    } = app.with_store(move |db| active(db, &requested)).await?;
    let text =
        text.ok_or_else(|| Failure::new(409, "Source for the active plan is unavailable"))?;
    let title = escape(&title);
    Ok(Html(format!(
        r#"<!doctype html>
<html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>{title} · Pattern source</title><link rel="stylesheet" href="../style.css"></head>
<body><main class="pattern-file"><nav><a href="../#{name}">Open {title}</a> · <a href="../plans/{name}.json">Compiled row plan</a></nav>
<h1>{title} pattern source</h1><p><code>{file}</code></p>
<details><summary>Plan SHA-256</summary><code>{digest}</code></details>
<pre tabindex="0" aria-label="TypeScript pattern source"><code>{}</code></pre></main></body></html>"#,
        escape(&text)
    )))
}
