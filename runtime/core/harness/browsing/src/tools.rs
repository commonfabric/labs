//! The tools of each browsing role (rule 2) and their closed input schemas.
//! A session reaches a subagent's tools only as a handle.

use harness_records::{ReferencePosition, RunsIn, ToolDescriptor, ToolEffect, ToolName};
use serde_json::{Value, json};

use crate::Role;

/// The kind of the referent a session's handle names.
pub const SESSION_KIND: &str = "browser-session";
/// The kind of a value released to a site, which a referent names.
pub const RELEASED_KIND: &str = "released-value";
/// The kind of a node reference, which names one element of one session's
/// page (BD24).
pub const NODE_KIND: &str = "browser-node";
/// The kind of a URL reference, which names an address its holder never
/// sees (BD24).
pub const URL_KIND: &str = "browser-url";
/// The kind of a need's text that a reading run's main agent holds by
/// reference, because a page had a part in it (BD36).
pub const NEED_KIND: &str = "need-text";

/// The tools a role may be offered.
pub fn of(role: Role) -> &'static [&'static str] {
    match role {
        Role::Job => &["start_browsing"],
        Role::Run => &[
            "browser_sessions",
            "browser_act",
            "ask_agent",
            "release_search",
            "state_need",
        ],
        Role::Research => &["browse", "browser_passage"],
        Role::LoggedIn | Role::Reader | Role::Checker => &["page", "browser_passage"],
        Role::Consent => &[],
        Role::Reading => &["browser_sessions", "browser_act", "ask_agent"],
    }
}

fn session() -> Value {
    json!({"type":"string"})
}

fn name() -> Value {
    json!({"type":"string","minLength":1,"maxLength":64})
}

/// Words an agent writes for another to judge or act on, which say
/// something. Text a page receives may be empty, as a fill that clears a
/// field is.
fn words(max: u64) -> Value {
    json!({"type":"string","minLength":1,"maxLength":max})
}

/// The descriptor of `tool` as `role` offers it. A reading run's main agent
/// holds its one session by reference, and asks logged-in agents alone.
pub fn descriptor_of(role: Role, tool: &ToolName) -> Option<ToolDescriptor> {
    let mut descriptor = descriptor(tool)?;
    if role == Role::Reader && tool.as_str() == "page" {
        let actions = &mut descriptor.input_schema["properties"]["action"]["enum"];
        if let Some(actions) = actions.as_array_mut() {
            actions.retain(|a| a != "scroll");
        }
    }
    if role == Role::Reading {
        descriptor.references.push(ReferencePosition {
            pointer: "/session".into(),
            kind: Some(SESSION_KIND.into()),
        });
        let schema = &mut descriptor.input_schema;
        schema["properties"]["session"] = json!({"type":"string"});
        if tool.as_str() == "ask_agent" {
            *schema = json!({"type":"object","additionalProperties":false,
                             "required":["session","question","schema"],
                             "properties":{"session":{"type":"string"},
                                           "need":{"type":"string"},
                                           "question":words(2000),
                                           "schema":{"type":"object"}}});
            descriptor.references.push(ReferencePosition {
                pointer: "/need".into(),
                kind: Some(NEED_KIND.into()),
            });
        }
    }
    Some(descriptor)
}

/// The descriptor of `tool`.
pub fn descriptor(tool: &ToolName) -> Option<ToolDescriptor> {
    let text = |max: u64| json!({"type":"string","maxLength":max});
    // The main agent names an element, an address it never saw, and a value
    // it may not read by the handles of their references.
    let positions: &[(&str, &str)] = match tool.as_str() {
        "browser_act" => &[
            ("/value", RELEASED_KIND),
            ("/node", NODE_KIND),
            ("/url_ref", URL_KIND),
        ],
        "browser_sessions" => &[("/url_ref", URL_KIND)],
        "ask_agent" => &[("/values", RELEASED_KIND)],
        _ => &[],
    };
    let mut references: Vec<ReferencePosition> = positions
        .iter()
        .map(|(pointer, kind)| ReferencePosition {
            pointer: (*pointer).into(),
            kind: Some((*kind).into()),
        })
        .collect();
    let (title, effect, schema) = match tool.as_str() {
        "start_browsing" => (
            "Start a browsing run for a task of the person's that the web would help with",
            ToolEffect::External,
            json!({"type":"object","additionalProperties":false,
                   "properties":{
                       "task":words(4000),
                       "request":{"const":true},
                       "needs":{"type":"array","maxItems":8,"items":{
                           "type":"object","additionalProperties":false,
                           "required":["what","level","schema","why","to"],
                           "properties":{
                               "what":words(500),"level":words(200),"schema":{"type":"object"},
                               "why":words(500),"value":{},
                               "at":{"type":"object","additionalProperties":false,"required":["site"],
                                     "properties":{"site":text(256)}},
                               "to":{"anyOf":[{"const":"task"},
                                              {"type":"object","additionalProperties":false,
                                               "required":["site"],"properties":{"site":text(256)}}]}}}}}}),
        ),
        "browser_sessions" => (
            "Open, list, locate, close or sign in a browser session, or ask the person to act in one",
            ToolEffect::External,
            json!({"type":"object","additionalProperties":false,"required":["action"],
                   "properties":{
                       "action":{"enum":["open","list","locate","close","sign-in","handoff"]},
                       "kind":{"enum":["read-only","locked-down"]},
                       "url":text(8192),
                       "url_ref":{"type":"string"},
                       "session":name(),
                       "from":{"enum":["own-profile","owner"]},
                       "reason":{"enum":["one-time-code","challenge","choice"]},
                       "load_state":{"enum":["domcontentloaded","load","networkidle"]},
                       "purpose":words(500)}}),
        ),
        "browser_act" => (
            "Act, blind, on an element of a locked-down session toward a stated goal",
            ToolEffect::External,
            json!({"type":"object","additionalProperties":false,
                   "required":["session","action","goal"],
                   "properties":{
                       "session":name(),
                       "action":{"enum":["click","check","select","press","fill","type","open"]},
                       "node":{"type":"string"},
                       "text":text(4096),
                       "key":{"enum":["Enter","Tab","Escape","Backspace","Delete","ArrowUp",
                                      "ArrowDown","ArrowLeft","ArrowRight","Home","End",
                                      "PageUp","PageDown"]},
                       "url":text(8192),
                       "url_ref":{"type":"string"},
                       "value":{"type":"string"},
                       "card":{"type":"string","minLength":4,"maxLength":4},
                       "goal":words(500)}}),
        ),
        "state_need" => (
            "State what the task needs of the person's: what, at what precision, in what form, for what, and to where",
            ToolEffect::External,
            json!({"type":"object","additionalProperties":false,
                   "required":["what","level","schema","why","to"],
                   "properties":{
                       "what":words(500),"level":words(200),"schema":{"type":"object"},"why":words(500),
                       "to":{"anyOf":[{"const":"task"},
                                      {"type":"object","additionalProperties":false,"required":["site"],
                                       "properties":{"site":text(256)}}]},
                       "at":{"type":"object","additionalProperties":false,"required":["site"],
                             "properties":{"site":text(256)}}}}),
        ),
        "release_search" => (
            "Search the person's data for what may go to a locked-down session's site, as values to enter by reference",
            ToolEffect::External,
            json!({"type":"object","additionalProperties":false,"required":["session","query"],
                   "properties":{"session":name(),"query":words(500)}}),
        ),
        "ask_agent" => (
            "Ask a subagent a question about sessions and receive a typed answer",
            ToolEffect::External,
            json!({"type":"object","additionalProperties":false,
                   "required":["role","sessions","question","schema"],
                   "properties":{
                       "role":{"enum":["research","logged-in"]},
                       "sessions":{"type":"array","items":name(),"minItems":1,"maxItems":8},
                       "question":words(2000),
                       "schema":{"type":"object"},
                       "values":{"type":"array","items":{"type":"string"},"maxItems":8}}}),
        ),
        "browse" | "page" => {
            references.push(ReferencePosition {
                pointer: "/session".into(),
                kind: Some(SESSION_KIND.into()),
            });
            let actions: &[&str] = if tool.as_str() == "browse" {
                &[
                    "open",
                    "back",
                    "forward",
                    "reload",
                    "scroll",
                    "snapshot",
                    "get",
                    "screenshot",
                    "wait",
                    "click",
                    "check",
                    "press",
                    "fill",
                    "type",
                    "select",
                    "evaluate",
                    "describe",
                    "console",
                    "errors",
                ]
            } else {
                &[
                    "snapshot",
                    "get",
                    "screenshot",
                    "scroll",
                    "wait",
                    "describe",
                ]
            };
            (
                if tool.as_str() == "browse" {
                    "Operate a read-only browser session"
                } else {
                    "Read the page of the browser session you were handed"
                },
                ToolEffect::ByInput,
                json!({"type":"object","additionalProperties":false,
                       "required":["session","action"],
                       "properties":{
                           "session":session(),
                           "action":{"enum":actions},
                           "url":text(8192),
                           "node":text(128),
                           "direction":{"enum":["up","down","left","right"]},
                           "get":{"enum":["title","url","text"]},
                           "target":text(256),
                           "load_state":{"enum":["domcontentloaded","load","networkidle"]},
                           "x":{"type":"integer","minimum":0,"maximum":100000},
                           "y":{"type":"integer","minimum":0,"maximum":100000},
                           "key":{"type":"string","maxLength":16},
                           "text":text(4096),
                           "script":text(16384)}}),
            )
        }
        "browser_passage" => (
            "Select up to 500 characters of observed text and cite the returned [[passage-…]] in the answer",
            ToolEffect::Read,
            json!({"type":"object","additionalProperties":false,"required":["text"],
                   "properties":{"text":{"type":"string","minLength":1,"maxLength":500}}}),
        ),
        _ => return None,
    };
    Some(ToolDescriptor {
        name: tool.clone(),
        title: title.into(),
        description: guidance(tool.as_str()).unwrap_or(title).into(),
        input_schema: schema,
        effect,
        references,
        concurrent: false,
        repeatable_for_ms: None,
        runs_in: RunsIn::Service,
        owes: Vec::new(),
        view_bytes: None,
    })
}

/// The fixed guidance a tool's description gives the agent that may call
/// it: the starter's (BD33), and the criterion a stated need meets (BD31).
fn guidance(tool: &str) -> Option<&'static str> {
    Some(match tool {
        "start_browsing" => {
            "Start a browsing run: an agent that uses web sites for the person, in browser \
             sessions they can inspect, and that can sign in and act there with their consent. \
             Where the answer may already be in the person's data, look there first. Start a run \
             where the web would help with what the person asked, whether or not they asked for \
             the web in words, and not where the task does not need it. The test is whether a \
             reasonable person who gave this task would be surprised that it went to the web. A \
             search that mainly restates their request, and does not identify them, passes it: \
             it is what they would have typed into a search engine themselves. A mention of \
             something of theirs is no reason against browsing. Write a task text that says \
             what the run is to do and holds nothing of the person's that the task does not \
             need, and give what it needs of theirs that you found as needs, each with its \
             value, at the coarsest precision and in the narrowest form that serve it, or with \
             the site whose signed-in session shows it. If you have read anything but the \
             person's words, give request: true in place of a task text. The run's answer is \
             its answer to the person: pass it on whole, with every [[passage-…]] in it as it \
             is."
        }
        "state_need" => {
            "State what the task needs of the person's that their words name and do not \
             contain: what it is, the precision the task needs, the form of the value as a \
             schema, what the task uses it for, and where it goes, the task (every site the task \
             visits) or one locked-down session's site; or the site whose signed-in session \
             shows it, as at. A need is right to state when a reasonable person who gave this \
             task would expect this data to be used for it, at this precision and at this \
             destination, and would not be surprised to learn that it was. State the coarsest \
             precision and the narrowest schema that serve the task, and state needs before \
             you open sessions or ask agents. The outcome is a value or none, and none does \
             not say why: do not say that the person has no such data."
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_browsing_takes_a_need_read_at_a_site_without_a_value() {
        let descriptor =
            descriptor_of(Role::Job, &ToolName::new("start_browsing").unwrap()).unwrap();
        let need = &descriptor.input_schema["properties"]["needs"]["items"];
        assert!(need["properties"]["at"].is_object());
        assert!(
            !need["required"]
                .as_array()
                .unwrap()
                .contains(&json!("value"))
        );
    }

    #[test]
    fn the_starter_and_a_stating_agent_read_the_fixed_guidance_the_design_gives_them() {
        let described = |role, tool| {
            descriptor_of(role, &ToolName::new(tool).unwrap())
                .unwrap()
                .description
        };
        let starter = described(Role::Job, "start_browsing");
        for words in [
            "look there first",
            "whether or not they asked for the web in words",
            "not where the task does not need it",
            "would be surprised that it went to the web",
        ] {
            assert!(starter.contains(words), "{words}");
        }
        let stating = described(Role::Run, "state_need");
        for words in [
            "would not be surprised to learn that it was",
            "the coarsest precision and the narrowest schema",
        ] {
            assert!(stating.contains(words), "{words}");
        }
        assert_eq!(
            described(Role::Run, "browser_act"),
            descriptor(&ToolName::new("browser_act").unwrap())
                .unwrap()
                .title
        );
    }

    #[test]
    fn the_words_an_agent_writes_for_another_say_something() {
        let at = |role, tool, pointer: &str| {
            let descriptor = descriptor_of(role, &ToolName::new(tool).unwrap()).unwrap();
            descriptor.input_schema.pointer(pointer).unwrap()["minLength"].clone()
        };
        let need = "/properties/needs/items/properties";
        for (role, tool, pointer) in [
            (Role::Job, "start_browsing", "/properties/task".to_owned()),
            (Role::Job, "start_browsing", format!("{need}/what")),
            (Role::Job, "start_browsing", format!("{need}/level")),
            (Role::Job, "start_browsing", format!("{need}/why")),
            (Role::Run, "state_need", "/properties/what".into()),
            (Role::Run, "state_need", "/properties/level".into()),
            (Role::Run, "state_need", "/properties/why".into()),
            (Role::Run, "browser_act", "/properties/goal".into()),
            (Role::Run, "ask_agent", "/properties/question".into()),
            (Role::Reading, "ask_agent", "/properties/question".into()),
            (Role::Run, "release_search", "/properties/query".into()),
            (Role::Run, "browser_sessions", "/properties/purpose".into()),
        ] {
            assert_eq!(at(role, tool, &pointer), json!(1), "{tool} {pointer}");
        }
        // A fill that clears a field enters no text.
        assert_eq!(
            at(Role::Run, "browser_act", "/properties/text"),
            Value::Null
        );
    }

    #[test]
    fn every_tool_of_every_role_has_a_schema_the_loop_can_check_and_so_offers() {
        for role in [
            Role::Job,
            Role::Run,
            Role::Research,
            Role::LoggedIn,
            Role::Reader,
            Role::Checker,
            Role::Consent,
            Role::Reading,
        ] {
            for tool in of(role) {
                let descriptor = descriptor_of(role, &ToolName::new(*tool).unwrap()).unwrap();
                assert_eq!(
                    harness_loop::unsupported(&descriptor.input_schema),
                    None,
                    "{tool}"
                );
            }
        }
    }
}
