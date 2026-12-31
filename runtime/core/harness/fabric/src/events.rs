//! TOOL-18 dispatch and recovery. A journal entry precedes any transmission.
//! Only a busy response or a missing record within the retry window can
//! cause the same verb request to be sent again.

use std::time::Duration;

use commonfabric_core_client::{Condition, LabeledOutcome, Save, SourceBundle};
use commonfabric_core_protocol::describe::Type;
use tokio::time::sleep;

use super::*;
use crate::views::{arguments, bindings, instance, refer};

pub(super) fn plain(disposition: Disposition, label: &Label) -> ToolOutcome {
    let mut out = ToolOutcome::of(disposition);
    out.label = Some(label.clone());
    out
}

pub(super) fn failed(class: Class, correctable: bool, label: &Label) -> ToolOutcome {
    plain(Disposition::Failed { class, correctable }, label)
}

pub(super) fn pending(on: PendingOn, label: &Label) -> ToolOutcome {
    plain(Disposition::Pending { on }, label)
}

fn resource(kind: &str, locator: String, removal: &str) -> Resource {
    Resource {
        kind: kind.into(),
        locator,
        retention: "Until removed".into(),
        removal: removal.into(),
    }
}

pub(super) fn outcome(
    reply: LabeledOutcome,
    bound: &Label,
    save: bool,
    ty: Option<&Type>,
) -> Result<ToolOutcome> {
    let raw = reply.json;
    let label = reply
        .result_label
        .or(reply.detail_label)
        .map(Label)
        .unwrap_or_else(|| bound.clone());
    let mut out = plain(Disposition::Ok, &label);
    let mut view = ModelView::default();
    match raw["status"].as_str() {
        Some("committed") if save => {
            view.fields = Some(
                json!({"diagnostics":raw["diagnostics"],"lineage":raw["lineage"],"lock":raw["lock"],"revision":raw["revision"]}),
            );
            out.resources.push(resource(
                "lineage",
                raw["lineage"].as_str().ok_or("Missing lineage")?.into(),
                "Forget the lineage in its space.",
            ));
        }
        Some("committed") => {
            if let Some(address) = raw["instance"].as_str() {
                refer(
                    &mut out,
                    "/instance".into(),
                    address.into(),
                    "instance",
                    &label,
                )?;
                out.resources.push(resource(
                    "instance",
                    address.into(),
                    "Use fabric_remove with its handle.",
                ));
                view.fields = Some(json!({"instance":null}));
            } else {
                let minted = raw["minted"].as_array().ok_or("Missing minted list")?;
                for (i, id) in minted.iter().enumerate() {
                    refer(
                        &mut out,
                        format!("/minted/{i}"),
                        id.as_str().ok_or("Invalid row")?.into(),
                        "row",
                        &label,
                    )?;
                }
                let mut result = raw["result"].clone();
                views::redact(
                    &mut result,
                    "/result",
                    reply.result_references,
                    ty,
                    None,
                    &label,
                    &mut out,
                )?;
                view.fields =
                    Some(json!({"result":result,"minted":vec![Value::Null;minted.len()]}));
            }
        }
        Some("withheld") => view.text.push(Span::Text(
            "The action was taken. Its result is unavailable.".into(),
        )),
        // The text is the same whether the event was applied or refused (CALL-16).
        Some("undisclosed") => view.text.push(Span::Text(
            "The action was received. Its outcome is not shown to you, because it depends on \
             data outside your access. Do not send it again."
                .into(),
        )),
        Some("refused" | "rejected") => {
            let class = Class::new(raw["class"].as_str().ok_or("Missing refusal class")?)?;
            out.disposition = if raw["status"] == "rejected" && !save {
                Disposition::Failed {
                    correctable: matches!(class.as_str(), "invalid" | "not-found"),
                    class,
                }
            } else {
                Disposition::Refused { class }
            };
            view.fields = if save {
                raw.get("diagnostics")
            } else {
                raw.get("detail")
            }
            .cloned();
        }
        // The server's answer is one that this client does not know.
        Some("uncertain") => out = failed(Class::unknown_effect(), false, &label),
        Some("fault") => out = failed(Class::fault(), false, &label),
        Some("plan-changed") => out = failed(Class::plan_changed(), false, &label),
        _ => return Err("Unrecognized server outcome".into()),
    }
    view.field_referents = out.view.take().unwrap_or_default().field_referents;
    out.view = Some(view);
    out.raw = Some(Content::Inline(raw));
    Ok(out)
}

fn save(input: &Value, id: Id) -> Result<Save> {
    let lock = input["lock"].as_str().map(|s| s.as_bytes().to_vec());
    let condition = match (input["revision"].as_u64(), lock.is_some()) {
        (Some(v), true) => Condition::Revision(v),
        (None, false) => Condition::First,
        _ => return Err(client::usage("Supply the lock and revision together").into()),
    };
    Ok(Save {
        bundle: SourceBundle {
            entry: input["entry"]
                .as_str()
                .ok_or_else(|| client::usage("Missing entry"))?
                .into(),
            modules: serde_json::from_value(input["modules"].clone())?,
            lock,
        },
        condition,
        check: false,
        update_lock: input["lock"].is_string(),
        edits: vec![],
        event_id: id,
    })
}

fn lost(error: &(dyn std::error::Error + 'static)) -> bool {
    if authority_error(error) {
        return false;
    }
    error.is::<std::io::Error>()
        || error.is::<tokio::time::error::Elapsed>()
        || matches!(
            error.downcast_ref(),
            Some(ClientError::Timeout | ClientError::Unreachable(_))
        )
}

/// Said where a verb needs a person's approval, which that person's home
/// records.
const PRIVATE_HOME: &str = "This verb needs the person's approval, which their home records. Only \
    they can read it, so the profile's `ceiling` has to name them";

impl Engine {
    fn outcome(&self, reply: LabeledOutcome, save: bool, ty: Option<&Type>) -> Result<ToolOutcome> {
        let mut out = outcome(reply, &self.ceiling, save, ty)?;
        readers::govern(&mut out, &self.governed);
        Ok(out)
    }

    /// Selects the session that sends the call `name` makes to a verb of the
    /// space, or sends the journaled event `id` again. A call that asked a
    /// person went to that person's home, so its target is in the journal.
    async fn aim_at(&mut self, call: Call<'_>, name: &str, id: Id) -> Result<()> {
        let target = match name {
            "fabric_save" | "fabric_instantiate" => return self.aim_at_space(None).await,
            "fabric_name" => return self.aim_at_space(Some(instance(call, "entity")?)).await,
            "fabric_bind" | "fabric_remove" => {
                return self.aim_at_space(Some(instance(call, "instance")?)).await;
            }
            _ => self.client.journaled_target(id)?,
        };
        self.aim(call, &target.ok_or("Missing journaled call")?)
            .await
    }

    pub async fn changed(&mut self, call: Call<'_>) -> Result<ToolOutcome> {
        let mut out = failed(Class::plan_changed(), false, &self.governed);
        self.invalidate(call, &mut out).await?;
        Ok(out)
    }

    async fn invalidate(&mut self, call: Call<'_>, out: &mut ToolOutcome) -> Result<()> {
        if call.tool.as_str() == "fabric_call" {
            self.others.remove(&instance(call, "instance")?.to_string());
        } else {
            let governed = self.space_label(&self.target.clone()).await?;
            out.described = self
                .catalog
                .refresh(
                    &mut self.client,
                    &self.target,
                    &self.scope,
                    &governed,
                    false,
                )
                .await?;
        }
        Ok(())
    }

    pub async fn execute(&mut self, call: Call<'_>, phase: Phase) -> Result<Option<ToolOutcome>> {
        let name = call.tool.as_str();
        let id = Digest::of(call.context.call.as_str().as_bytes()).to_bytes();
        let entry = self.client.journaled(id)?;
        let created = entry.as_ref().map(|(created, _, _)| *created);
        if created.is_none() && phase != Phase::Invoke {
            return Ok(None);
        }
        if !self.catalog.tools.contains_key(name) {
            return Err(client::usage("Unknown tool").into());
        }
        let mut proposal = None;
        let read = self.with_references(call.context.conversation.clone(), call.references);
        let limits = &readers::stated(&read);
        self.client.submit_through(None)?;
        if entry.is_some() {
            // The call was sent before. A second time, it goes as it went.
            self.aim_at(call, name, id).await?;
        }
        let result = if let Some((_, verb, args)) = entry {
            if verb == "propose" && args["proposalId"] == hex::encode(id) {
                proposal = Some(args);
            }
            None
        } else if matches!(
            name,
            "fabric_save" | "fabric_instantiate" | "fabric_name" | "fabric_bind" | "fabric_remove"
        ) && !read.0.fits_unlabeled_action()
        {
            // These operations carry the verified reader bound alone.
            return Ok(Some(failed(Class::label(), false, &read)));
        } else if name == "fabric_save" {
            let base = space(&self.target)?;
            self.aim_at(call, name, id).await?;
            Some(
                self.client
                    .send_save(&base, save(call.input, id)?)
                    .await
                    .map(|json| LabeledOutcome {
                        json,
                        ..Default::default()
                    }),
            )
        } else if name == "fabric_describe" {
            let address = instance(call, "instance")?;
            let d = self.client.describe_labeled(&address).await?;
            let governed = self.space_label(&address).await?;
            let mut out = plain(
                Disposition::Ok,
                &views::join(&catalog::description(&d)?, &governed),
            );
            let fields = json!({"exports":catalog::other_tools(&d,&self.scope)});
            out.view = Some(ModelView {
                fields: Some(fields.clone()),
                ..Default::default()
            });
            out.raw = Some(Content::Inline(fields));
            self.others.insert(address.to_string(), d);
            return Ok(Some(out));
        } else if name == "fabric_read" {
            return self.generic_read(call).await.map(Some);
        } else if matches!(
            name,
            "fabric_instantiate"
                | "fabric_name"
                | "fabric_bind"
                | "fabric_remove"
                | "fabric_instances"
        ) {
            let base = space(&self.target)?;
            let verb = &name["fabric_".len()..];
            let mut args = call.input.clone();
            if verb == "instances" {
                let d = self.client.describe_labeled(&base).await?;
                let e = d
                    .exports
                    .iter()
                    .find(|e| e.name == "instances")
                    .ok_or("Missing instances")?;
                let args = arguments(call, e, false)?;
                return self.read(&base, e, args, true, call, false).await.map(Some);
            }
            if verb != "instantiate" {
                let field = if verb == "name" { "entity" } else { "instance" };
                let address = instance(call, field)?;
                if address.authority() != base.authority() || address.space() != base.space() {
                    return Err(client::usage("Instance outside the target space").into());
                }
                let Some(Entity::Row(row)) = address.entity() else {
                    return Err("Missing instance".into());
                };
                args[field] = json!(hex::encode(row));
            }
            if matches!(verb, "instantiate" | "bind") {
                bindings(call, verb, &mut args)?;
            }
            self.aim_at(call, name, id).await?;
            Some(
                self.client
                    .call_pinned(
                        &export(&base, verb)?,
                        args,
                        id,
                        self.catalog.space_plan,
                        limits,
                    )
                    .await,
            )
        } else {
            let generic = name == "fabric_call";
            let (address, plan, e, origin) = if generic {
                let address = instance(call, "instance")?;
                let previous = self
                    .others
                    .get(&address.to_string())
                    .ok_or_else(|| client::usage("Describe the instance before calling a verb"))?;
                let fresh = self.client.describe_labeled(&address).await?;
                if previous.plan_hash != fresh.plan_hash || previous.origins != fresh.origins {
                    return self.changed(call).await.map(Some);
                }
                let e = fresh
                    .exports
                    .iter()
                    .find(|e| {
                        e.kind == ExportKind::Verb
                            && e.name == call.input["verb"]
                            && catalog::allowed(e, &fresh, &self.scope)
                    })
                    .ok_or_else(|| client::usage("Unknown verb"))?
                    .clone();
                let origin = fresh.origin(&e.name);
                (address, fresh.plan_hash.0, e, origin)
            } else {
                let Some(e) = self.catalog.exports.get(name).cloned() else {
                    return Ok(Some(failed(Class::plan_changed(), false, &self.governed)));
                };
                let resolved = self.client.resolve(&self.target).await?;
                if resolved["address"] != self.catalog.address.to_string()
                    || resolved["target"]["plan_hash"] != hex::encode(self.catalog.plan)
                {
                    return self.changed(call).await.map(Some);
                }
                let origin = if let Some(origins) = &self.catalog.origins {
                    let fresh = self.client.describe_labeled(&self.catalog.address).await?;
                    if fresh.plan_hash.0 != self.catalog.plan
                        || fresh.origins.as_ref() != Some(origins)
                    {
                        return self.changed(call).await.map(Some);
                    }
                    fresh.origin(&e.name)
                } else {
                    None
                };
                (self.catalog.address.clone(), self.catalog.plan, e, origin)
            };
            let (address, plan) = match origin {
                Some(owner) => (
                    client::at(&address, Entity::Row(owner.instance), vec![])?,
                    owner.plan_hash.0,
                ),
                None => (address, plan),
            };
            let args = arguments(
                call,
                &e,
                generic || e.event.as_ref().is_some_and(catalog::indexed),
            )?;
            if e.kind != ExportKind::Verb {
                return self
                    .read(&address, &e, args, false, call, false)
                    .await
                    .map(Some);
            }
            if e.needs_person {
                let (inbox, plan) = match self.inbox().await {
                    Err(error) if self.bound.is_empty() && readers::not_found(&*error) => {
                        return Err(client::usage(PRIVATE_HOME).into());
                    }
                    inbox => inbox?,
                };
                let offer = json!({"target":address.to_string(),"verb":e.name,"args":args.to_string(),
                    "delegate":self.signer,"summary":e.description.unwrap_or_else(||e.name.clone()),"proposalId":hex::encode(id)});
                proposal = Some(offer.clone());
                self.aim(call, &inbox).await?;
                Some(
                    self.client
                        .call_pinned(&export(&inbox, "propose")?, offer, id, plan, limits)
                        .await,
                )
            } else {
                self.aim(call, &address).await?;
                Some(
                    self.client
                        .call_pinned(&export(&address, &e.name)?, args, id, plan, limits)
                        .await,
                )
            }
        };
        let until = if phase == Phase::Settle {
            u64::MAX
        } else {
            call.context.deadline.0
        };
        let result_type = if name == "fabric_call" {
            call.input["instance"]
                .as_str()
                .and_then(|address| self.others.get(address))
                .and_then(|d| {
                    d.exports
                        .iter()
                        .find(|e| e.kind == ExportKind::Verb && e.name == call.input["verb"])
                })
        } else {
            self.catalog.exports.get(name)
        }
        .and_then(|e| e.result.clone());
        let save = name == "fabric_save";
        let mut out = if phase == Phase::Recover {
            let Some(created) = created else {
                return Ok(None);
            };
            let Some(out) = self
                .recover(id, created, save, result_type.as_ref())
                .await?
            else {
                return Ok(None);
            };
            out
        } else {
            self.finish(id, result, until, save, result_type.as_ref())
                .await?
        };
        if out.disposition == Disposition::Ok
            && let Some(offer) = proposal
        {
            if phase == Phase::Invoke {
                return Ok(Some(pending(PendingOn::Person, &self.governed)));
            }
            out = self.decision(&offer, phase == Phase::Settle).await?;
        }
        if matches!(&out.disposition,Disposition::Failed{class,..} if *class==Class::plan_changed())
            || (name == "fabric_save" && out.disposition == Disposition::Ok)
        {
            self.invalidate(call, &mut out).await?;
        }
        Ok(Some(out))
    }

    /// Cancellation and resume may inspect a call. Only the loop can
    /// authorize another invocation after a missing record (AGENT-47).
    async fn recover(
        &mut self,
        id: Id,
        created: u64,
        save: bool,
        ty: Option<&Type>,
    ) -> Result<Option<ToolOutcome>> {
        let reply = self.client.probe_labeled(id).await?;
        let trimmed = reply
            .as_ref()
            .and_then(|r| r.json["trimmed_before_ms"].as_u64())
            .is_some_and(|t| created < t);
        if let Some(reply) = reply {
            match reply.json["status"].as_str() {
                Some("admitted") => return Ok(Some(pending(PendingOn::Provider, &self.governed))),
                Some("busy" | "not-recorded") => {}
                _ => return self.outcome(reply, save, ty).map(Some),
            }
        }
        Ok(
            (trimmed || client::now() >= created.saturating_add(self.client.retry_window_ms))
                .then(|| failed(Class::unknown_effect(), false, &self.governed)),
        )
    }

    async fn finish(
        &mut self,
        id: Id,
        mut response: Option<Result<LabeledOutcome>>,
        until: u64,
        save: bool,
        ty: Option<&Type>,
    ) -> Result<ToolOutcome> {
        let mut replay = save;
        loop {
            if replay
                && response.is_none()
                && let Some((created, _, _)) = self.client.journaled(id)?
                && client::now() >= created.saturating_add(self.client.retry_window_ms)
            {
                return Ok(failed(Class::unknown_effect(), false, &self.governed));
            }
            let reply = match response.take() {
                Some(r) => r,
                None if replay => self.client.replay_labeled(id).await,
                None => self.client.outcome_labeled(id).await,
            };
            let reply = match reply {
                Ok(reply) => reply,
                Err(e) if matches!(e.downcast_ref(), Some(ClientError::JournalAlreadyUsed(_))) => {
                    continue;
                }
                Err(e) if lost(&*e) && self.client.journaled(id)?.is_some() => {
                    self.client.reconnect().await?;
                    replay = save;
                    if client::now() >= until {
                        return Ok(pending(PendingOn::Provider, &self.governed));
                    }
                    continue;
                }
                Err(e) => return Err(e),
            };
            let raw = &reply.json;
            let delay = match raw["status"].as_str() {
                Some("busy") => {
                    replay = true;
                    raw["retry_after_ms"]
                        .as_u64()
                        .ok_or("Missing retry delay")?
                        .max(1)
                }
                Some("admitted") => {
                    replay = false;
                    50
                }
                Some("not-recorded") => {
                    replay = true;
                    0
                }
                _ => return self.outcome(reply, save, ty),
            };
            let next = client::now().saturating_add(delay);
            if replay {
                let (created, _, _) = self.client.journaled(id)?.ok_or("Missing request")?;
                if next >= created.saturating_add(self.client.retry_window_ms)
                    || raw["trimmed_before_ms"]
                        .as_u64()
                        .is_some_and(|t| created < t)
                {
                    return Ok(failed(Class::unknown_effect(), false, &self.governed));
                }
            }
            if next >= until {
                return Ok(pending(PendingOn::Provider, &self.governed));
            }
            if delay > 0 {
                sleep(Duration::from_millis(delay)).await;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_protocol::outcome::Value as Data;

    #[test]
    fn t_tool_5_hidden_prices_have_identical_views_and_labels() {
        let mut bound = Label::default();
        bound
            .0
            .confidentiality
            .push(vec![Atom::User("staff".into())]);
        for status in ["withheld", "undisclosed"] {
            let posted = |price| {
                outcome(
                    LabeledOutcome {
                        json: json!({"status":status,"result":price,"minted":[]}),
                        ..Default::default()
                    },
                    &bound,
                    false,
                    None,
                )
                .unwrap()
            };
            let a = posted(100);
            let b = posted(200);
            assert_eq!(a.disposition, Disposition::Ok);
            assert_eq!(a.label, Some(bound.clone()));
            assert_eq!(a.view, b.view);
            assert!(a.view.unwrap().fields.is_none());
        }
    }

    #[test]
    fn instantiate_labels_the_handle_with_the_server_observation() {
        let owner = SigningKey::from_seed(&[1; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
        let address = client::at(&space, Entity::Row([3; 32]), vec![]).unwrap();
        let mut label = Label::default();
        label
            .0
            .confidentiality
            .push(vec![Atom::User(owner.did().to_string())]);
        let reply = LabeledOutcome {
            json: json!({"status":"committed", "instance":address.to_string()}),
            result_label: Some(label.0.clone()),
            ..Default::default()
        };
        let out = outcome(reply, &Label::default(), false, None).unwrap();
        assert_eq!(out.referents[0].label, Some(label));
    }

    #[test]
    fn t_tool_16_the_server_labels_the_result_and_only_typed_references_mint_handles() {
        let owner = SigningKey::from_seed(&[1; 32]);
        let space = parse_lenient(&format!("cf://example.com/{}", owner.did()), None).unwrap();
        let row = client::at(&space, Entity::Row([3; 32]), vec![])
            .unwrap()
            .to_string();
        let value = Data::Array(vec![
            Some(Data::Ref([3; 32])),
            Some(Data::text(&row.as_str().into())),
        ]);
        let mut ceiling = Label::default();
        ceiling
            .0
            .confidentiality
            .push(vec![Atom::User(owner.did().to_string())]);
        let reply = LabeledOutcome {
            json: json!({"status":"committed","result":[row,row],"minted":[]}),
            result_references: client::reference_paths(&value),
            result_label: Some(Default::default()),
            ..Default::default()
        };
        let out = outcome(reply, &ceiling, false, None).unwrap();
        assert_eq!(out.label, Some(Label::default()));
        assert_eq!(out.referents.len(), 1);
        assert_eq!(out.view.unwrap().field_referents[0].pointer, "/result/0");
        let refused = LabeledOutcome {
            json: json!({"status":"refused","class":"policy","detail":"denied"}),
            detail_label: Some(Default::default()),
            ..Default::default()
        };
        assert_eq!(
            outcome(refused, &ceiling, false, None).unwrap().label,
            Some(Label::default())
        );
        for json in [
            json!({"status":"refused","class":"unknown","number":200}),
            json!({"status":"uncertain","number":200}),
        ] {
            let reply = LabeledOutcome {
                json,
                ..Default::default()
            };
            let out = outcome(reply, &ceiling, false, None).unwrap();
            assert_eq!(out.label.as_ref(), Some(&ceiling));
        }
        assert!(outcome(LabeledOutcome::default(), &ceiling, false, None).is_err());
    }

    fn answered(json: Value, save: bool) -> Result<ToolOutcome> {
        let reply = LabeledOutcome {
            json,
            ..Default::default()
        };
        outcome(reply, &Label::default(), save, None)
    }

    #[test]
    fn t_conn_19_an_unknown_kind_of_outcome_is_an_unknown_effect() {
        for (status, class) in [
            ("uncertain", Class::unknown_effect()),
            ("fault", Class::fault()),
        ] {
            let out = answered(json!({"status":status}), false).unwrap();
            assert!(
                matches!(&out.disposition, Disposition::Failed { class: found, .. } if *found == class),
                "{:?}",
                out.disposition
            );
        }
    }

    #[test]
    fn pending_and_refused_operations_keep_the_caveat_of_their_inputs() {
        let mut read = Label::default();
        read.0.confidentiality.push(vec![
            Atom::caveat(commonfabric_core_kernel::PROMPT_RISK, [42; 32]).unwrap(),
        ]);
        let joined = views::join(&read, &Label::default());
        assert_eq!(joined, read);
        assert_eq!(views::join(&joined, &read), read);
        assert!(!joined.0.fits_unlabeled_action());
        for outcome in [
            pending(PendingOn::Provider, &joined),
            failed(Class::label(), false, &joined),
        ] {
            assert_eq!(outcome.label.as_ref(), Some(&read));
            assert!(outcome.view.is_none());
        }
        let refused = outcome(
            LabeledOutcome {
                json: json!({"status":"refused","class":"policy"}),
                detail_label: Some(joined.0),
                ..Default::default()
            },
            &Label::default(),
            false,
            None,
        )
        .unwrap();
        assert!(matches!(refused.disposition, Disposition::Refused { .. }));
        assert_eq!(refused.label, Some(read));
    }

    #[test]
    fn a_saved_lineage_is_a_resource_that_can_be_forgotten() {
        let saved = json!({"status":"committed","lineage":"0404","lock":"{}","revision":2,"diagnostics":[]});
        let out = answered(saved, true).unwrap();
        assert_eq!(out.disposition, Disposition::Ok);
        assert_eq!(out.resources[0].kind, "lineage");
        assert_eq!(out.resources[0].locator, "0404");
        assert_eq!(out.view.unwrap().fields.unwrap()["revision"], 2);
        assert!(answered(json!({"status":"committed"}), true).is_err());
    }

    #[test]
    fn minted_rows_reach_the_model_as_handles() {
        let rows = [crate::tests::row(10, 3), crate::tests::row(10, 4)].map(|r| r.to_string());
        let out = answered(
            json!({"status":"committed","result":"done","minted":rows}),
            false,
        )
        .unwrap();
        let minted: Vec<_> = out.referents.iter().map(|r| r.identity.as_str()).collect();
        assert_eq!(minted, rows.each_ref().map(String::as_str));
        let view = out.view.unwrap();
        assert_eq!(view.field_referents[1].pointer, "/minted/1");
        assert_eq!(
            view.fields,
            Some(json!({"result":"done","minted":[null,null]}))
        );
    }

    #[test]
    fn a_rejected_call_says_whether_other_arguments_could_succeed() {
        let rejected =
            |class: &str| json!({"status":"rejected","class":class,"detail":"No such bread"});
        for (class, expected) in [("invalid", true), ("not-found", true), ("policy", false)] {
            let out = answered(rejected(class), false).unwrap();
            let Disposition::Failed { correctable, .. } = out.disposition else {
                panic!("{class}: {:?}", out.disposition)
            };
            assert_eq!(correctable, expected, "{class}");
            let fields = out.view.unwrap().fields;
            assert_eq!(fields, Some(json!("No such bread")));
        }
        let save = answered(rejected("invalid"), true).unwrap();
        assert!(matches!(save.disposition, Disposition::Refused { .. }));
        assert!(answered(json!({"status":"rejected"}), false).is_err());
        for (status, expected) in [
            ("fault", Class::fault()),
            ("plan-changed", Class::plan_changed()),
        ] {
            let out = answered(json!({"status":status}), false).unwrap();
            assert!(
                matches!(out.disposition, Disposition::Failed { class, .. } if class == expected)
            );
        }
    }

    #[test]
    fn an_update_names_both_the_lock_and_the_revision_it_replaces() {
        let input = |lock: Value, revision: Value| {
            let modules = json!({"/main.tsx":"export {}"});
            json!({"entry":"/main.tsx","modules":modules,"lock":lock,"revision":revision})
        };
        let first = save(&input(Value::Null, Value::Null), [1; 32]).unwrap();
        assert!(matches!(first.condition, Condition::First));
        assert!(!first.update_lock);
        let update = save(&input(json!("{}"), json!(3)), [1; 32]).unwrap();
        assert!(matches!(update.condition, Condition::Revision(3)));
        assert!(update.update_lock);
        assert_eq!(update.bundle.lock.as_deref(), Some(&b"{}"[..]));
        assert!(save(&input(json!("{}"), Value::Null), [1; 32]).is_err());
        assert!(save(&input(Value::Null, json!(3)), [1; 32]).is_err());
        assert!(save(&json!({"modules":{}}), [1; 32]).is_err());
    }

    #[test]
    fn t_tool_18_only_a_lost_connection_leaves_a_call_in_doubt() {
        let ended = std::io::Error::from(std::io::ErrorKind::ConnectionReset);
        assert!(lost(&ended));
        assert!(lost(&ClientError::Timeout));
        assert!(lost(&ClientError::Unreachable("restart".into())));
        assert!(!lost(&ClientError::Unreachable("expired".into())));
        assert!(!lost(&ClientError::NotFound("bread".into())));
    }
}
