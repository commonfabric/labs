//! Checks the types of bindings across separately interned plan schemas.

use super::{reasons::*, *};

impl<'a> Schema<'a> {
    pub fn imported(&self, hash: PlanHash) -> Check<&'a ExecutablePlan> {
        self.imports.get(&hash).copied().ok_or(UnknownPlan(hash))
    }

    pub fn import_type(&self, local: TypeId, imported: &ExecutablePlan, remote: TypeId) -> Check {
        require(
            self.matches_import(local, imported, remote)?,
            InvalidBinding,
        )
    }

    /// Returns false for incompatible shapes so the caller can try the
    /// next candidate. Invalid IDs and exhausted budgets stop the search.
    pub fn matches_import(
        &self,
        local: TypeId,
        imported: &ExecutablePlan,
        remote: TypeId,
    ) -> Check<bool> {
        let mut pairs = vec![(local, remote)];
        // Share the ordered type-pair cache representation with array reachability.
        let mut seen = TypePairs::new();
        while let Some((local, remote)) = pairs.pop() {
            self.charge(1)?;
            if seen.insert((local, remote), true).is_some() {
                continue;
            }
            let local = self.ty(local)?;
            let remote = imported
                .types
                .get(remote.0 as usize)
                .ok_or(UnknownType(remote))?;
            if !shape(local, remote, &mut pairs) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn instance_interface(&self, target: &SubPlanTarget, id: InterfaceId) -> Check {
        let expected = self.interface(id)?;
        match *target {
            SubPlanTarget::Reference { interface } => {
                require(interface == id, InvalidReferenceKind)
            }
            SubPlanTarget::Plan { hash } => {
                let remote = self.imported(hash)?;
                let provided = remote
                    .interface
                    .provides
                    .get(&id)
                    .ok_or(UnknownInterface(id))?;
                for (ours, theirs) in [
                    (&expected.inputs, &provided.inputs),
                    (&expected.outputs, &provided.outputs),
                ] {
                    for (field, expected) in ours {
                        let provided = theirs.get(field).ok_or(UnknownField(FieldId(field.0)))?;
                        require(expected.ty.optional == provided.ty.optional, InvalidBinding)?;
                        self.import_type(expected.ty.ty, remote, provided.ty.ty)?;
                    }
                }
                for (&id, expected) in &expected.queries {
                    let provided = provided
                        .queries
                        .get(&id)
                        .ok_or(UnknownQuery(QueryId(id.0)))?;
                    require(
                        expected.parameters.len() == provided.parameters.len(),
                        InvalidBinding,
                    )?;
                    for (expected, provided) in expected.parameters.iter().zip(&provided.parameters)
                    {
                        require(
                            expected.id == provided.id && expected.source == provided.source,
                            InvalidBinding,
                        )?;
                        self.import_type(expected.ty, remote, provided.ty)?;
                    }
                    self.import_type(expected.row_type, remote, provided.row_type)?;
                }
                for (&id, expected) in &expected.verbs {
                    let provided = provided.verbs.get(&id).ok_or(UnknownVerb(id))?;
                    self.import_type(
                        expected.argument_row_type,
                        remote,
                        provided.argument_row_type,
                    )?;
                    self.import_type(expected.result, remote, provided.result)?;
                }
                require(!expected.allow_skip || provided.allow_skip, QueryRowSetMode)
            }
        }
    }
}

fn shape(local: &TypeDef, remote: &TypeDef, pairs: &mut Vec<(TypeId, TypeId)>) -> bool {
    match (local, remote) {
        (TypeDef::Array { element: l }, TypeDef::Array { element: r })
        | (TypeDef::Set { element: l }, TypeDef::Set { element: r })
        | (TypeDef::Optional { value: l }, TypeDef::Optional { value: r })
        | (TypeDef::Available { value: l }, TypeDef::Available { value: r }) => {
            pairs.push((*l, *r))
        }
        (TypeDef::Map { key: lk, value: lv }, TypeDef::Map { key: rk, value: rv }) => {
            pairs.extend([(*lk, *rk), (*lv, *rv)])
        }
        (
            TypeDef::Signature {
                parameters: l,
                result: lr,
            },
            TypeDef::Signature {
                parameters: r,
                result: rr,
            },
        ) => {
            if l.len() != r.len() {
                return false;
            }
            pairs.extend(l.iter().copied().zip(r.iter().copied()));
            pairs.push((*lr, *rr));
        }
        (TypeDef::Union { cases: l }, TypeDef::Union { cases: r }) => {
            if !l.keys().eq(r.keys()) {
                return false;
            }
            pairs.extend(l.values().copied().zip(r.values().copied()));
        }
        (TypeDef::Record { fields: l }, TypeDef::Record { fields: r }) => {
            return fields(l, r, pairs);
        }
        (TypeDef::Row { fields: l }, TypeDef::Row { fields: r }) => {
            return fields(l, r, pairs);
        }
        (TypeDef::Reference { kind: l }, TypeDef::Reference { kind: r }) => {
            return reference(l, r, pairs);
        }
        // Effect-vector provenance is local to the sink that produced it.
        (
            TypeDef::Vector {
                source: VectorSource::Effect { .. },
            },
            _,
        ) => return false,
        _ => return local == remote,
    }
    true
}

fn fields<K: Ord>(
    local: &PlanTable<K, FieldType>,
    remote: &PlanTable<K, FieldType>,
    pairs: &mut Vec<(TypeId, TypeId)>,
) -> bool {
    if !local.keys().eq(remote.keys()) {
        return false;
    }
    for (l, r) in local.values().zip(remote.values()) {
        if l.optional != r.optional {
            return false;
        }
        pairs.push((l.ty, r.ty));
    }
    true
}

fn reference(local: &RefKind, remote: &RefKind, pairs: &mut Vec<(TypeId, TypeId)>) -> bool {
    match (local, remote) {
        (RefKind::RowRef { row_type: l }, RefKind::RowRef { row_type: r })
        | (RefKind::Collection { row_type: l }, RefKind::Collection { row_type: r })
        | (RefKind::Output { row_type: l }, RefKind::Output { row_type: r })
        | (RefKind::Query { signature: l }, RefKind::Query { signature: r })
        | (RefKind::Verb { signature: l }, RefKind::Verb { signature: r }) => pairs.push((*l, *r)),
        (
            RefKind::FieldRef {
                row_type: l,
                field: lf,
            },
            RefKind::FieldRef {
                row_type: r,
                field: rf,
            },
        )
        | (
            RefKind::Writable {
                row_type: l,
                field: lf,
            },
            RefKind::Writable {
                row_type: r,
                field: rf,
            },
        ) if lf == rf => pairs.push((*l, *r)),
        (
            RefKind::PerRowRef {
                interface: li,
                owner: l,
            },
            RefKind::PerRowRef {
                interface: ri,
                owner: r,
            },
        ) if li == ri => pairs.push((*l, *r)),
        _ => return local == remote,
    }
    true
}
