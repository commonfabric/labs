//! Splits scoped singletons from collections and retains the type checker's
//! resolved policy atoms, including separate read floors and write ceilings.
use super::*;

pub(super) struct Row {
    path: String,
    scope: Scope,
    fields: Fields,
    collection: Option<(String, Field)>,
}

fn attribute<'a>(field: &'a Field, name: &str) -> Option<&'a Ty> {
    field.attributes.iter().find(|(n, _)| n == name)?.1.as_ref()
}

fn policy_error(message: &str) -> Error {
    Error::error("", "PLAN-50", message)
}

pub(super) fn declare_policies(path: &str, f: &Field, d: &mut Declarations) -> Result<()> {
    let mut seen = Set::new();
    for (n, _) in &f.attributes {
        if !seen.insert(n) {
            return Err(policy_error("duplicate field wrapper"));
        }
        match n.as_str() {
            "Confidential" | "MaxConfidentiality" => d.policies.push(format!("{path}:{n}")),
            "Default" | "PerSpace" | "PerUser" | "PerSession" => {}
            _ => {
                return Err(policy_error(&format!(
                    "unsupported policy or wrapper {n} on {path}"
                )));
            }
        }
    }
    Ok(())
}

pub(super) fn inventory(
    root: &str,
    state: &Fields,
    d: &mut Declarations,
) -> std::result::Result<Vec<Row>, String> {
    let mut rows = Map::new();
    for (name, f) in state {
        let path = format!("{root}.{name}");
        let mut scope = None;
        for (n, _) in &f.attributes {
            let s = match n.as_str() {
                "PerSpace" => Scope::PerSpace,
                "PerUser" => Scope::PerUser,
                "PerSession" => Scope::PerSession,
                _ => continue,
            };
            if scope.replace(s).is_some() {
                return Err(format!("multiple scopes on {name}"));
            }
        }
        let scope = scope.unwrap_or(Scope::PerSpace);
        declare_policies(&path, f, d).map_err(|e| e.message)?;
        d.exports.push(format!("input:{path}"));
        if let Ty::Array(element, _) = &f.ty
            && let Some(fields) = element.fields()
        {
            for (key, field) in fields {
                if field
                    .attributes
                    .iter()
                    .any(|(n, _)| n.starts_with("Per") || n == "WriteAuthorizedBy")
                {
                    return Err(format!("unsupported nested scope or writer on {key}"));
                }
                declare_policies(&format!("{path}.{key}"), field, d).map_err(|e| e.message)?;
            }
            rows.insert(
                path.clone(),
                Row {
                    path,
                    scope,
                    fields: fields.clone(),
                    collection: Some((name.clone(), f.clone())),
                },
            );
        } else {
            d.exports.push(format!("state:{path}"));
            let key = format!("{root}/{scope:?}");
            rows.entry(key.clone())
                .or_insert_with(|| Row {
                    path: key,
                    scope,
                    fields: Map::new(),
                    collection: None,
                })
                .fields
                .insert(name.clone(), f.clone());
        }
    }
    for row in rows.values() {
        d.relations
            .push((row.path.clone(), row.fields.keys().cloned().collect()))
    }
    Ok(rows.into_values().collect())
}

fn atom(t: &Ty) -> Option<PolicyAtom> {
    let fields = t.fields()?;
    if fields.len() != 2 {
        return None;
    }
    let Ty::Literal(name) = &fields.get("type")?.ty else {
        return None;
    };
    let kind = match name.strip_prefix("https://commonfabric.org/cfc/atom/")? {
        "User" => atom_kind::USER,
        "Service" => atom_kind::SERVICE,
        "DisplayableToUser" => atom_kind::DISPLAYABLE_TO_USER,
        _ => return None,
    };
    let arg = match &fields.get("subject")?.ty {
        Ty::Literal(s) if !s.is_empty() => AtomParameter::Principal {
            value: s.as_str().into(),
        },
        Ty::CurrentPrincipal => AtomParameter::Context {
            value: ContextValue::Principal,
        },
        _ => return None,
    };
    Some(PolicyAtom {
        kind,
        parameters: vec![arg],
        guards: Default::default(),
        evidence: Default::default(),
    })
}

impl Lower<'_, '_> {
    pub(super) fn policy(&mut self, path: &str, f: &Field, role: &str) -> Result<Option<PolicyId>> {
        let Some(value) = attribute(f, role) else {
            return Ok(None);
        };
        let id = PolicyId(self.lock.policies.active[&format!("{path}:{role}")]);
        let fail = || {
            Error::error(
                &self.graph.request.entry,
                "PLAN-50",
                format!("unresolved {role} policy on {path}"),
            )
        };
        let Ty::Tuple(items) = value else {
            return Err(fail());
        };
        let mut clauses = PlanKeys::new();
        for t in items.iter() {
            clauses.insert(PolicyClause {
                alternatives: [atom(t).ok_or_else(fail)?].into(),
            });
        }
        if role == "MaxConfidentiality"
            && let Some(floor) = self
                .lock
                .policies
                .active
                .get(&format!("{path}:Confidential"))
        {
            clauses.extend(
                self.plan.policies[&PolicyId(*floor)]
                    .confidentiality
                    .clauses
                    .iter()
                    .cloned(),
            );
        }
        let policy = PolicyDef {
            confidentiality: Confidentiality { clauses },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        };

        self.plan.policies.insert(id, policy);
        Ok(Some(id))
    }

    pub(super) fn scalar(&mut self, t: &Ty) -> Result<TypeId> {
        Ok(self.ty(match t {
            Ty::Number | Ty::Numeric(_) => TypeDef::Number,
            Ty::Bool | Ty::Boolean(_) => TypeDef::Bool,
            Ty::String | Ty::Literal(_) => TypeDef::String,
            Ty::Int => TypeDef::Int,
            Ty::Principal => TypeDef::Principal,
            _ => {
                return Err(Error::error(
                    &self.graph.request.entry,
                    "PLAN-14",
                    "use a scalar field or a collection of named rows",
                ));
            }
        }))
    }

    pub(super) fn schema(&mut self, root: &str, rows: Vec<Row>) -> Result<()> {
        for row in rows {
            let relation = RelationId(self.lock.relations.active[&row.path]);
            let mut fields = Map::new();
            let mut policies = RelationPolicies::default();
            for (name, f) in &row.fields {
                let parent = if row.collection.is_some() {
                    &row.path
                } else {
                    root
                };
                let path = format!("{parent}.{name}");
                let field = FieldId(self.lock.fields[&relation.0].active[name]);
                let ty = self.scalar(if let Ty::Writable(t) = &f.ty {
                    t
                } else {
                    &f.ty
                })?;
                let default = match attribute(f, "Default") {
                    Some(Ty::Numeric(n)) => Some(Literal::Number {
                        value: Number::new(
                            n.parse()
                                .map_err(|_| policy_error("invalid numeric default"))?,
                        ),
                    }),
                    Some(Ty::Literal(s)) => Some(Literal::String {
                        value: s.as_str().into(),
                    }),
                    Some(Ty::Boolean(value)) => Some(Literal::Bool { value: *value }),
                    Some(_) => return Err(policy_error("unsupported default")),
                    None => None,
                }
                .map(|literal| self.constant(ty, literal));
                let floor = self.policy(&path, f, "Confidential")?;
                let write_ceiling = self.policy(&path, f, "MaxConfidentiality")?;
                fields.insert(
                    field,
                    FieldDef {
                        ty: field_type(ty),
                        nested_path: None,
                        storage: StorageClass::Column,
                        default,
                        floor,
                        write_ceiling,
                    },
                );
            }
            let row_type = self.ty(TypeDef::Row {
                fields: fields.iter().map(|(&id, d)| (id, d.ty.clone())).collect(),
            });
            if let Some((name, f)) = row.collection {
                let input = InputId(self.lock.exports.active[&format!("input:{}", row.path)]);
                policies.declared_floor = self.policy(&row.path, &f, "Confidential")?;
                policies.existence = policies.declared_floor;
                policies.write_ceiling = self
                    .policy(&row.path, &f, "MaxConfidentiality")?
                    .or(policies.declared_floor);

                let (ty, kind, default) = if let Some(Ty::Tuple(items)) = attribute(&f, "Default")
                    && items.is_empty()
                {
                    let element = self.ty(TypeDef::Reference {
                        kind: RefKind::RowRef { row_type },
                    });
                    let ty = self.ty(TypeDef::Array { element });
                    (
                        ty,
                        InputKind::Value,
                        Some(self.constant(ty, Literal::Array { elements: vec![] })),
                    )
                } else {
                    if attribute(&f, "Default").is_some() {
                        return Err(policy_error("use an empty collection default"));
                    }
                    (
                        self.ty(TypeDef::Reference {
                            kind: RefKind::Collection { row_type },
                        }),
                        InputKind::Reference {
                            reads: Set::new(),
                            writes: Set::new(),
                        },
                        None,
                    )
                };
                self.plan.inputs.insert(
                    input,
                    InputDef {
                        ty,
                        kind,
                        default,
                        requires_integrity: None,
                    },
                );
                self.state.insert(
                    name,
                    Slot {
                        explicit_ref: false,
                        input,
                        writable: None,
                        relation,
                        field: None,
                    },
                );
            } else {
                for name in row.fields.keys() {
                    let path = format!("{root}.{name}");
                    let input = InputId(self.lock.exports.active[&format!("input:{path}")]);
                    let writable = InputId(self.lock.exports.active[&format!("state:{path}")]);
                    let field = FieldId(self.lock.fields[&relation.0].active[name]);
                    let def = &fields[&field];
                    self.plan.inputs.insert(
                        input,
                        InputDef {
                            ty: def.ty.ty,
                            kind: InputKind::Value,
                            default: def.default,
                            requires_integrity: None,
                        },
                    );
                    let ty = self.ty(TypeDef::Reference {
                        kind: RefKind::Writable { row_type, field },
                    });
                    // The executor materializes a writable reference from this
                    // internal binding. Each handler declares its actual uses.
                    self.plan.inputs.insert(
                        writable,
                        InputDef {
                            ty,
                            kind: InputKind::Reference {
                                reads: [field].into(),
                                writes: [field].into(),
                            },
                            default: None,
                            requires_integrity: None,
                        },
                    );
                    self.state.insert(
                        name.clone(),
                        Slot {
                            explicit_ref: matches!(row.fields[name].ty, Ty::Writable(_)),
                            input,
                            writable: Some(writable),
                            relation,
                            field: Some(field),
                        },
                    );
                }
            }
            self.plan.relations.insert(
                relation,
                RelationDef {
                    row_type,
                    kind: RowKind::Record,
                    scope: row.scope,
                    fields,
                    owner_column: None,
                    policies,
                    allow_skip: false,
                    indexes: Map::new(),
                    source: RelationSource::Stored,
                },
            );
        }
        Ok(())
    }
}
