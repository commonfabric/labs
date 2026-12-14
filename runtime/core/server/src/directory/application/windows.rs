//! Projects only the selected application and provider windows. Captured
//! collections stay in the authenticated host world, including their order,
//! membership labels and per-user columns.

use super::*;
use crate::http::{PlanAssets, root_view};
use commonfabric_core_exec::{
    Datum, Reference, Value, VerifiedPlan,
    client::{BrowserSubscription, projected, views},
    eval::{Evaluator, OutputRow},
};
use commonfabric_core_kernel::Clearance;

#[derive(Default)]
pub(super) struct Windows {
    assets: BTreeMap<PlanHash, std::sync::Arc<PlanAssets>>,
    pub mounts: Vec<views::Mount>,
    pub plans: BTreeMap<PlanHash, Vec<u8>>,
    pub dependencies: std::collections::BTreeSet<[u8; 32]>,
    pub providers: BTreeMap<[u8; 32], PlanHash>,
}

impl Windows {
    fn assets(&mut self, live: &Live, hash: PlanHash) -> Option<std::sync::Arc<PlanAssets>> {
        if let Some(assets) = self.assets.get(&hash) {
            return Some(assets.clone());
        }
        let assets = PlanAssets::from_store(live.core.store(), hash).ok()?;
        for key in assets.entries.keys() {
            self.assets.insert(*key, assets.clone());
        }
        Some(assets)
    }
    #[allow(clippy::too_many_arguments)]
    pub fn collect(
        &mut self,
        live: &Live,
        peer: &Peer,
        eval: &Evaluator,
        request: &BrowserSubscription,
        display: &Clearance,
        image: &views::Image,
        labels: &mut LabelDictionary,
        parent: u32,
        depth: usize,
    ) -> Option<()> {
        let host = eval.plan();
        if !host
            .templates
            .values()
            .any(|t| !projected::sites(&t.root).is_empty())
        {
            return Some(());
        }
        if depth >= 12 {
            return None;
        }
        let owners = projected::owners(eval, request, display.clone(), image, labels).ok()?;
        for (template, row) in owners {
            let def = &host.templates[&template];
            for (slot, node) in projected::sites(&def.root).into_iter().enumerate() {
                let (hash, instance, view, world, assets) = match node {
                    TemplateNode::MemberView {
                        member,
                        interface,
                        view,
                    } => {
                        let value = row.field(def.holes[member].field).ok()?;
                        if *value.value == Value::Undefined {
                            continue;
                        }
                        let id = projected::member(value)?;
                        let mut installed = live.instance_plan(peer, *id.as_bytes(), None)?;
                        let hash = installed.hash;
                        let contract = host.interface.requires.get(interface)?;
                        let query = contract.queries.get(&ExportQueryId(view.0))?;
                        let assets = self.assets(live, hash)?;
                        let provider = assets.entries.get(&hash)?.installed.verified();
                        if !inputs::accepts(host, contract, &provider)
                            || !query.parameters.is_empty()
                        {
                            return None;
                        }
                        if query.name.current.index_key() != b"[UI]" {
                            return None;
                        }
                        let view = root_view(&provider)?;
                        installed.ui = Some(Ui::load(
                            live.core.store(),
                            &installed.plan,
                            *id.as_bytes(),
                        )?);
                        let projection = live.composed(
                            peer,
                            *id.as_bytes(),
                            &installed,
                            true,
                            std::mem::take(labels),
                            depth + 1,
                        )?;
                        self.dependencies.insert(*id.as_bytes());
                        self.dependencies.extend(projection.dependencies);
                        *labels = projection.labels;
                        (hash, id, view, projection.world, assets)
                    }
                    TemplateNode::Application { sub_plan, bindings } => {
                        let site = &host.sub_plans[sub_plan];
                        let SubPlanTarget::Plan { hash } = site.target else {
                            return None;
                        };
                        let assets = self.assets(live, host.hash())?;
                        let child = assets.entries.get(&hash)?.installed.verified();
                        let mut captures = site.bindings.clone();
                        captures.extend(bindings.clone());
                        let world = application(eval, &child, &row, &captures, labels)?;
                        let view = root_view(&child)?;
                        (
                            hash,
                            Id::from_bytes(request.instance.as_slice().try_into().ok()?),
                            view,
                            world,
                            assets,
                        )
                    }
                    _ => return None,
                };
                let verified = assets.entries.get(&hash)?.installed.verified();
                let bindings = Default::default();
                let authority = Default::default();
                let mut child = Evaluator::new(
                    &verified,
                    &world,
                    eval.session,
                    eval.identity,
                    &bindings,
                    &authority,
                );
                let sub = BrowserSubscription {
                    id: request.id,
                    space: request.space.clone(),
                    instance: instance.as_bytes().to_vec(),
                    plan: hash,
                    view,
                    params: vec![],
                    window: Default::default(),
                };
                let member = matches!(node, TemplateNode::MemberView { .. });
                let arrays;
                if member {
                    arrays = crate::exec_core::Provider::arrays(&child, &assets, instance, labels)
                        .ok()?;
                    child.query_bindings = Some(&arrays);
                }
                let image = match window(&child, &sub, display, labels) {
                    Ok(image) => image,
                    Err(commonfabric_core_exec::Refusal::Refused) if member => continue,
                    Err(_) => return None,
                };
                if member {
                    let id = instance;
                    self.providers.insert(*id.as_bytes(), hash);
                    for h in assets.delivery_hashes([hash]).ok()? {
                        let asset = &assets.entries[&h];
                        if let std::collections::btree_map::Entry::Vacant(entry) =
                            self.plans.entry(h)
                        {
                            entry.insert(
                                encode_executable(asset.installed.verified().executable()).ok()?,
                            );
                        }
                    }
                }
                if self.mounts.len() >= 65536 {
                    return None;
                }
                self.mounts.push(views::Mount {
                    parent,
                    template,
                    row: row.id,
                    slot: slot as u32,
                    instance,
                    plan: hash,
                    view,
                    changes: views::diff(&Default::default(), &image),
                });
                self.collect(
                    live,
                    peer,
                    &child,
                    &sub,
                    display,
                    &image,
                    labels,
                    self.mounts.len() as u32,
                    depth + 1,
                )?;
            }
        }
        Some(())
    }
}

fn window(
    eval: &Evaluator,
    sub: &BrowserSubscription,
    display: &Clearance,
    labels: &mut LabelDictionary,
) -> Result<views::Image, commonfabric_core_exec::Refusal> {
    let plan = eval.plan();
    let mut image = views::Image::new();
    let mut counters = Default::default();
    views::walk(plan, sub, |id, nested| {
        let mut out = eval.read_view(id, &[], None, labels, 16_777_216, &mut counters)?;
        let slot = if let Some(w) = nested {
            out = eval.template_window(
                plan.views[&id].query,
                w,
                &[],
                &out,
                labels,
                16_777_216,
                &mut counters,
            )?;
            views::window_id(plan, w)?
        } else {
            0
        };
        let packed = views::pack_window(eval, display, id, &out, labels)?;
        image.insert((id, slot), packed);
        Ok(out.rows)
    })?;
    let check = Evaluator::new(
        plan,
        eval.world,
        eval.session,
        eval.identity,
        eval.bindings,
        eval.writer_authority,
    );
    views::check_window(check, sub, display.clone(), &image, labels)?;
    Ok(image)
}

fn application(
    eval: &Evaluator,
    child: &VerifiedPlan,
    row: &OutputRow,
    captures: &BTreeMap<InputId, commonfabric_core_ir::plan::Binding>,
    labels: &mut LabelDictionary,
) -> Option<World> {
    use commonfabric_core_ir::plan::Binding as Capture;
    let mut world = eval.world.clone();
    world.inputs.clear();
    world.query_parameters.clear();
    let mut relations = std::collections::BTreeSet::new();
    for (&id, binding) in captures {
        let value = match *binding {
            Capture::Column { field } => row.field(field).ok()?.clone(),
            Capture::Input { input } => eval.input(input, labels).ok()?,
            Capture::Constant { constant } => eval.constant(constant, labels).ok()?,
            Capture::Collection { relation } => {
                relations.insert(relation);
                continue;
            }
            Capture::Verb { handler, .. } => {
                // The browser resolves the endpoint from the verified site.
                // A query can forward the handle but never choose its state.
                let endpoint = projected::endpoint(row.id, handler, id);
                Datum::new(
                    Value::Reference(Reference::Handle(endpoint)),
                    row.record.label.clone(),
                )
            }
            _ => return None,
        };
        if let Value::Reference(Reference::Row(key)) = &*value.value {
            relations.insert(key.relation);
        }
        for (&q, query) in &child.queries {
            for param in &query.parameters {
                if matches!(param.source,ParameterSource::Input{input} if input==id) {
                    world.query_parameters.insert((q, param.id), value.clone());
                }
            }
        }
    }
    world.rows.retain(|key, _| {
        relations.contains(&key.relation) && child.relations.contains_key(&key.relation)
    });
    Some(world)
}
