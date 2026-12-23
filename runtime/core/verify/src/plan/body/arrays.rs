//! Array identities and interprocedural invalidation of reference origins.

use super::{super::schema::visit_types, *};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum ArrayIdentity {
    Allocation(usize),
    Parameter(usize),
}

/// The arrays of the function under check.
pub(super) struct ArrayWrites {
    function: usize,
    inserted: Vec<u128>,
    /// By element type. Entries of earlier functions count as empty, so that
    /// each function pays only for the types that it uses.
    elements: Vec<ElementWrites>,
}

#[derive(Clone, Default)]
struct ElementWrites {
    function: usize,
    changed: bool,
    allocations: Vec<usize>,
}

impl ArrayWrites {
    pub(super) fn new(types: usize) -> Self {
        Self {
            function: 0,
            inserted: Vec::new(),
            elements: vec![ElementWrites::default(); types],
        }
    }

    /// Discards the arrays of the previous function.
    pub(super) fn next_function(&mut self) {
        self.function += 1;
        self.inserted.clear();
    }

    fn element(&mut self, ty: TypeId) -> &mut ElementWrites {
        let element = &mut self.elements[ty.0 as usize];
        if element.function != self.function {
            element.function = self.function;
            element.changed = false;
            element.allocations.clear();
        }
        element
    }

    pub(super) fn allocate(&mut self, element: TypeId) -> ArrayIdentity {
        let id = self.inserted.len();
        self.inserted.push(0);
        self.element(element).allocations.push(id);
        ArrayIdentity::Allocation(id)
    }

    /// Invalidates existing arrays that can alias the write target.
    fn invalidate(&mut self, element: TypeId, identity: Option<ArrayIdentity>) {
        self.element(element).changed = true;
        match identity {
            Some(ArrayIdentity::Allocation(id)) => self.inserted[id] |= UNBOUND,
            Some(ArrayIdentity::Parameter(_)) => {
                // A direct parameter predates every allocation in this body.
            }
            None => {
                // Each allocation needs this update only once.
                for id in std::mem::take(&mut self.element(element).allocations) {
                    self.inserted[id] |= UNBOUND;
                }
            }
        }
    }
}

/// Written array element types by formal parameter position.
type ArrayEffects = PlanSet<(usize, TypeId)>;

#[derive(Clone, Copy)]
pub(super) enum ArrayAnalysis<'a> {
    Collect(&'a RefCell<ArrayMutations>),
    Verify(&'a [ArrayEffects]),
}

struct CallSite {
    caller: FunctionId,
    arguments: Vec<Option<ArrayIdentity>>,
}

pub(super) struct ArrayMutations {
    direct: Vec<(FunctionId, Option<ArrayIdentity>, TypeId)>,
    callers: Vec<Vec<CallSite>>,
}

impl ArrayMutations {
    pub(super) fn new(functions: usize) -> Self {
        Self {
            direct: Vec::new(),
            callers: (0..functions).map(|_| Vec::new()).collect(),
        }
    }

    /// Propagates each mutation through the arguments at actual invocations.
    pub(super) fn resolve(self, schema: &Schema<'_>) -> Check<Vec<ArrayEffects>> {
        let mut summaries = ArraySummaries {
            effects: vec![PlanSet::new(); self.callers.len()],
            pending: Vec::new(),
            reachable: TypePairs::new(),
        };
        for (function, identity, element) in self.direct {
            summaries.record(schema, function, identity, element)?;
        }
        while let Some((callee, parameter, element)) = summaries.pending.pop() {
            let callers = &self.callers[callee.0 as usize];
            schema.charge(callers.len())?;
            let (parameters, _) = schema.signature(schema.function(callee)?.signature)?;
            let direct = direct_array(schema, parameters[parameter], element)?;
            for site in callers {
                let identity = site.arguments[parameter].filter(|_| direct);
                summaries.record(schema, site.caller, identity, element)?;
            }
        }
        Ok(summaries.effects)
    }
}

struct ArraySummaries {
    effects: Vec<ArrayEffects>,
    pending: Vec<(FunctionId, usize, TypeId)>,
    // Recursive walks discover pairs in arbitrary order. Inserting into
    // a flat table here would allow quadratic work under a linear charge.
    reachable: TypePairs,
}

impl ArraySummaries {
    /// Attributes a write to any formal argument that can supply its target.
    fn record(
        &mut self,
        schema: &Schema<'_>,
        function: FunctionId,
        identity: Option<ArrayIdentity>,
        element: TypeId,
    ) -> Check {
        let effects = &mut self.effects[function.0 as usize];
        let mut add = |parameter| {
            if effects.insert((parameter, element)) {
                self.pending.push((function, parameter, element));
            }
        };
        match identity {
            Some(ArrayIdentity::Allocation(_)) => {}
            Some(ArrayIdentity::Parameter(parameter)) => add(parameter),
            None => {
                // A projection or join can obscure which parameter supplied the array.
                let (parameters, _) = schema.signature(schema.function(function)?.signature)?;
                schema.charge(parameters.len())?;
                for (parameter, &ty) in parameters.iter().enumerate() {
                    if reaches_array(schema, ty, element, &mut self.reachable)? {
                        add(parameter);
                    }
                }
            }
        }
        Ok(())
    }
}

/// Finds an array with the written element type within an argument's type.
fn reaches_array(
    schema: &Schema<'_>,
    ty: TypeId,
    element: TypeId,
    reachable: &mut TypePairs,
) -> Check<bool> {
    schema.charge(1)?;
    if !schema.contains_reference(ty)? {
        return Ok(false);
    }
    if let Some(&found) = reachable.get(&(ty, element)) {
        return Ok(found);
    }
    let definition = schema.ty(ty)?;
    let mut found = matches!(definition, TypeDef::Array { element: actual } if *actual == element);
    visit_types(definition, |child| {
        if !found {
            found = reaches_array(schema, child, element, reachable)?;
        } else {
            schema.charge(1)?;
        }
        Ok(())
    })?;
    reachable.insert((ty, element), found);
    Ok(found)
}

/// Checks whether the effect targets the argument itself.
fn direct_array(schema: &Schema<'_>, ty: TypeId, element: TypeId) -> Check<bool> {
    Ok(matches!(schema.ty(ty)?, TypeDef::Array { element: actual } if *actual == element))
}

impl InstructionCheck<'_, '_, '_> {
    pub(super) fn array_origins(&self, value: &Value, element: TypeId) -> u128 {
        let mut writes = self.body.array_writes.borrow_mut();
        let inserted = match value.provenance.array {
            Some(ArrayIdentity::Allocation(id)) => writes.inserted[id],
            _ if writes.element(element).changed => UNBOUND,
            _ => 0,
        };
        value.provenance.origins | inserted
    }

    /// Records direct writes and updates the origins visible through existing aliases.
    pub(super) fn array_write(&self, array: &Value, element: TypeId, inserted: u128) -> Check {
        let schema = self.schema();
        if !schema.contains_reference(element)? {
            return Ok(());
        }
        if let ArrayAnalysis::Collect(mutations) = self.body.array_analysis
            && !matches!(array.provenance.array, Some(ArrayIdentity::Allocation(_)))
        {
            schema.charge(1)?;
            mutations
                .borrow_mut()
                .direct
                .push((self.body.id, array.provenance.array, element));
        }
        if inserted == 0 {
            return Ok(());
        }
        let mut writes = self.body.array_writes.borrow_mut();
        if let Some(ArrayIdentity::Allocation(id)) = array.provenance.array {
            if inserted & !(array.provenance.origins | writes.inserted[id]) != 0 {
                writes.inserted[id] |= inserted;
                writes.element(element).changed = true;
            }
        } else {
            writes.invalidate(element, array.provenance.array);
        }
        Ok(())
    }

    /// Collects an invocation or applies its resolved effects to the current aliases.
    pub(super) fn array_call(&self, function: FunctionId, values: &[Value]) -> Check {
        let schema = self.schema();
        match self.body.array_analysis {
            ArrayAnalysis::Collect(mutations) => {
                schema.charge(1 + values.len())?;
                mutations.borrow_mut().callers[function.0 as usize].push(CallSite {
                    caller: self.body.id,
                    arguments: values.iter().map(|value| value.provenance.array).collect(),
                });
            }
            ArrayAnalysis::Verify(effects) => {
                let effects = &effects[function.0 as usize];
                schema.charge(effects.len())?;
                let mut writes = self.body.array_writes.borrow_mut();
                for &(parameter, element) in effects {
                    let value = values[parameter];
                    let direct = direct_array(schema, value.ty, element)?;
                    let identity = value.provenance.array.filter(|_| direct);
                    writes.invalidate(element, identity);
                }
            }
        }
        Ok(())
    }
}
