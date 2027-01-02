//! Whole-plan admission and handles for checked plans.

use std::{error::Error, fmt};

use commonfabric_core_ir::plan::*;

/// A stored schema can describe a handler-only gesture for comparison.
/// New plans must supply the complete UI contract.
pub(crate) fn predecessor_writer(atom: &PolicyAtom) -> Option<HandlerId> {
    if atom.kind == atom_kind::REVIEWED_HANDLER
        && atom.guards.is_empty()
        && atom.evidence.is_empty()
        && let [AtomParameter::Int { value }] = atom.parameters.as_slice()
    {
        return Some(HandlerId(u32::try_from(*value).ok()?));
    }
    None
}

commonfabric_core_oplib::select_build! {
    browser {
        // Decoding and hash checks run outside section verification.
        #[cfg(all(not(test), target_arch = "wasm32"))]
        macro_rules! reason {
            (HashMismatch) => {};
            (Encoding, $args:tt) => {};
            ($name:ident) => {
                pub(super) const $name: Failure = Failure;
            };
            ($name:ident, ($($field:ty),+)) => {
                pub(super) fn $name($(_: $field),+) -> Failure { Failure }
            };
        }

        #[cfg(target_arch = "wasm32")]
        type TypePairs = commonfabric_core_kernel::index::Index<(TypeId, TypeId), bool>;
        #[cfg(not(target_arch = "wasm32"))]
        type TypePairs = std::collections::BTreeMap<(TypeId, TypeId), bool>;
    }
    full {
        type TypePairs = std::collections::BTreeMap<(TypeId, TypeId), bool>;
    }
}

mod body;
mod derivations;
mod editors;
pub use editors::TextEditor;
mod effects;
mod facts;
mod flows;
mod imports;
pub(crate) use imports::StoredTypes;
mod member_query;
pub use member_query::{MemberColumn, MemberQuery, MemberResult, StoredRow, Translation};
mod lookup;
mod profile;
mod query;
#[cfg(not(target_arch = "wasm32"))]
mod repeatable;
pub use lookup::{
    Equality, Filter, Lookup, Operand, ReferenceLookup, Test, declared_lookup, member_lookup,
    plain_columns, plain_type, reference_lookup, row_lookup,
};
pub use query::{numeric_window_sort, reads_only_length, row_field_sort, sorted_window_key};
mod schema;
mod sections;
pub(crate) use sections::is_svg_number;
pub use sections::{
    computed_drawing_attribute, drawing_attribute, drawing_element, safe_property, safe_url,
    url_parameter,
};
mod viewer;
pub use viewer::{drawn_properties, emptied_property, viewer_property};

pub use commonfabric_core_ir::plan::BOOTSTRAP_EXECUTION_PROFILE;
use derivations::VerifiedLabels;
pub use profile::BootstrapLibraryOp;
use schema::Schema;

type Check<T = ()> = Result<T, Failure>;
type Admission<T> = Result<T, PlanRejection>;

macro_rules! rejections {
    ($($variant:ident $(($($field:ty),+))?,)*) => {
        commonfabric_core_oplib::select_build! {
            browser {
                /// The browser distinguishes limits and digest failures. Other
                /// section failures share the invalid plan reply.
                #[derive(Clone, Copy, Debug, Eq, PartialEq)]
                pub enum PlanRejection {
                    $($variant,)*
                }

                // The rule coverage tests and native callers observe each
                // rejection. Browser admission only distinguishes resource
                // limits and hash mismatches from an invalid plan. A unit
                // failure keeps checked references in one Wasm register.
                #[cfg(any(test, not(target_arch = "wasm32")))]
                use self::{diagnostics as reasons, PlanRejection as Failure};

                #[cfg(all(not(test), target_arch = "wasm32"))]
                use compact::{Failure, self as reasons};

                #[cfg(all(not(test), target_arch = "wasm32"))]
                #[allow(non_snake_case, non_upper_case_globals)]
                mod compact {
                    use super::*;

                    #[derive(Clone, Copy, Debug)]
                    pub(super) struct Failure;

                    impl From<Failure> for PlanRejection {
                        fn from(_: Failure) -> Self {
                            Self::Encoding
                        }
                    }

                    $(reason!($variant $(, ($($field),+))?);)*
                }

                // Accept the same typed arguments as the full constructors so
                // both builds check the same rules in the same order.
                // Only the public checks use these constructors when the
                // internal verifier has a zero-sized failure.
                #[allow(non_snake_case, dead_code)]
                pub(crate) mod diagnostics {
                    use super::*;
                    pub(crate) use PlanRejection::*;

                    $($(
                        pub(crate) fn $variant($(_: $field),+) -> PlanRejection {
                            PlanRejection::$variant
                        }
                    )?)*
                }
            }
            full {
                /// The rule that prevented admission of a compiled-row plan.
                #[derive(Clone, Copy, Debug, Eq, PartialEq)]
                pub enum PlanRejection {
                    $($variant $(($($field),+))?,)*
                }

                pub(crate) use PlanRejection as diagnostics;
                use self::{diagnostics as reasons, PlanRejection as Failure};
            }
        }

        #[cfg(test)]
        impl PlanRejection {
            const RULES: &'static [&'static str] = &[$(stringify!($variant)),*];

            fn rule(self) -> &'static str {
                match self {
                    $(Self::$variant { .. } => stringify!($variant),)*
                }
            }
        }
    };
}

rejections! {
    Encoding(CodecError),
    HashMismatch,
    UnsupportedExecutionProfile(ProfileHash),
    SizeLimit,
    BlockDepth,
    TypeDepth,
    RecursiveValueType,
    NonCanonicalFloat,
    StoredCollection(TypeId),
    UnknownType(TypeId),
    UnknownRelation(RelationId),
    UnknownField(FieldId),
    UnknownPolicy(PolicyId),
    UnknownInput(InputId),
    UnknownFunction(FunctionId),
    UnknownQuery(QueryId),
    UnknownView(ViewId),
    UnknownHandler(HandlerId),
    UnknownEffect(EffectId),
    UnknownTemplate(TemplateId),
    UnknownSubPlan(SubPlanUseId),
    UnknownPlan(PlanHash),
    UnknownInterface(InterfaceId),
    UnknownVerb(VerbId),
    UnknownConstant(ConstantId),
    UnknownIndex(SearchIndexId),
    UnknownParameter(ParameterId),
    UnknownHole(HoleId),
    InvalidFieldLayout,
    InvalidNestedPath,
    InvalidRelationShape,
    InvalidReferenceKind,
    InvalidReferenceOrigin,
    InvalidInputKind,
    InvalidAvailability,
    InvalidConstant,
    InvalidRegExp(ConstantId, commonfabric_core_oplib::Fault),
    InvalidPolicy,
    UnderivableFlow,
    InvalidLabelTarget,
    InvalidLabelParameter(ParameterId),
    InvalidBinding,
    InvalidEventBinding,
    // The template and the node of the reviewed control.
    UndisclosedArgument(TemplateId, u32),
    DuplicateReviewedTemplate,
    InvalidBoundHandler(HandlerId),
    EventLookups,
    EventSessionReads,
    EventPrediction,
    InvalidTemplate,
    InvalidRule,
    InvalidParameter,
    QueryDependencyOrder,
    QueryEdgeType,
    QueryOperatorType,
    QueryIdentity,
    QueryOrder,
    QueryIncremental,
    QueryRowSetMode,
    QueryViewerDependency,
    UndeclaredQueryInput,
    ViewType,
    InvalidFunctionKind,
    FunctionSignature,
    UndefinedValue(ValueId),
    UnknownLocal(LocalId),
    UninitializedLocal(LocalId),
    OperandType,
    ResultType,
    BranchSignature,
    LoopSignature,
    InvalidExit,
    NonExhaustiveSwitch,
    UnprovenProjection,
    InvalidNumericOperation,
    UnknownLibraryOperation(LibraryOpId),
    LibraryArity(LibraryOpId),
    UndeclaredCall(FunctionId),
    PureEffects,
    UndeclaredRead,
    UndeclaredWrite,
    UndeclaredReferenceWrite,
    UndeclaredCreation,
    UndeclaredRemoval,
    UndeclaredSend,
    UndeclaredEffect,
    UndeclaredContext,
}

impl From<CodecError> for PlanRejection {
    fn from(value: CodecError) -> Self {
        match value {
            CodecError::LimitExceeded => Self::SizeLimit,
            CodecError::InvalidFloat => Self::NonCanonicalFloat,
            other => diagnostics::Encoding(other),
        }
    }
}

impl fmt::Display for PlanRejection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Compiled-row plan rejected ({self:?})")
    }
}

impl Error for PlanRejection {}

/// A checked executable plan and its verified label derivations.
#[derive(Debug)]
pub struct VerifiedPlan<'a> {
    schema: PlanSchema<'a>,
    checks: Checks<'a>,
}

/// The content identity and declarations needed for migration. Only
/// VerifiedPlan carries the checks required to execute code.
#[derive(Debug)]
pub struct PlanSchema<'a> {
    plan: &'a ExecutablePlan,
    hash: PlanHash,
}

type RegexSearch = dyn Fn(
        &[u16],
        &mut commonfabric_core_oplib::Fuel,
    ) -> Result<Option<usize>, commonfabric_core_oplib::collections::Error>
    + Send
    + Sync;
struct CompiledRegex {
    search: Box<RegexSearch>,
    groups: usize,
}

type CompiledRegexes = PlanTable<ConstantId, CompiledRegex>;

type PersonInputs = PlanTable<(HandlerId, FieldId), bool>;

struct Artifacts {
    parameter_reads: Vec<u64>,
    person_inputs: PersonInputs,
    endorsed: PlanKeys<FunctionId>,
    regexes: CompiledRegexes,
    labels: VerifiedLabels,
    editors: editors::Editors,
    listed_attributes: bool,
    /// Computed when it is first asked for.
    #[cfg(not(target_arch = "wasm32"))]
    repeatable: std::sync::OnceLock<Vec<bool>>,
}

enum Checks<'a> {
    Owned(Artifacts),
    Borrowed(&'a Artifacts),
}

impl Checks<'_> {
    fn get(&self) -> &Artifacts {
        match self {
            Self::Owned(checks) => checks,
            Self::Borrowed(checks) => checks,
        }
    }
}

impl fmt::Debug for Checks<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_list()
            .entries(self.get().regexes.keys())
            .finish()
    }
}

impl<'a> std::ops::Deref for VerifiedPlan<'a> {
    type Target = PlanSchema<'a>;

    fn deref(&self) -> &Self::Target {
        &self.schema
    }
}

impl std::ops::Deref for PlanSchema<'_> {
    type Target = ExecutablePlan;

    fn deref(&self) -> &Self::Target {
        self.plan
    }
}

impl<'a> PlanSchema<'a> {
    /// Checks a retained predecessor against its durable identity. All schema,
    /// binding and flow checks run. The checks of its pages are left out, so
    /// that a stricter one does not keep a space from replacing the plan
    /// (LIFE-98). No execution artifacts escape this path.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn stored(plan: &'a ExecutablePlan, expected: PlanHash) -> Admission<Self> {
        with_imports(plan, |imports| {
            Self::stored_with_imports(plan, expected, imports)
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn stored_with_imports(
        plan: &'a ExecutablePlan,
        expected: PlanHash,
        imports: &[&InstalledPlan],
    ) -> Admission<Self> {
        Self::stored_schema(plan, expected, installed_schemas(imports))
    }

    /// Checks the retained import closure in dependency order. No imported
    /// predecessor becomes executable as a side effect of a schema check.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn stored_bundle(
        plan: &'a ExecutablePlan,
        expected: PlanHash,
        dependencies: &[(PlanHash, ExecutablePlan)],
    ) -> Admission<Self> {
        let mut checked = Vec::with_capacity(dependencies.len());
        for (hash, import) in dependencies {
            let schema = PlanSchema::stored_schema(import, *hash, checked.clone())?;
            checked.push((schema.hash, schema.plan));
        }
        Self::stored_schema(plan, expected, checked)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn stored_schema(
        plan: &'a ExecutablePlan,
        expected: PlanHash,
        imports: Vec<(PlanHash, &ExecutablePlan)>,
    ) -> Admission<Self> {
        let hash = executable_hash(plan)?;
        if hash != expected {
            return Err(PlanRejection::HashMismatch);
        }
        #[cfg(feature = "measure")]
        if UNDECLARED.lock().expect("refused plans").contains(&hash) {
            return Err(PlanRejection::SizeLimit);
        }
        let budget = schema::Budget::default();
        check_stored(plan, imports, &budget).map_err(|failure| budget.rejection(failure))?;
        Ok(Self { plan, hash })
    }

    pub fn hash(&self) -> PlanHash {
        self.hash
    }

    /// Returns the checked executable sections.
    pub fn executable(&self) -> &'a ExecutablePlan {
        self.plan
    }
}

impl<'a> VerifiedPlan<'a> {
    /// Checks a new plan for listed elements and attributes, a stored file
    /// for every `src`, and response handlers without state or effects
    /// (EFFECT-88). Stored plans must still verify when a space opens.
    /// The renderer checks elements, attributes and file sources even then.
    pub fn admit_new(&self) -> Admission<()> {
        if !self.checks.get().listed_attributes {
            return Err(PlanRejection::InvalidTemplate);
        }
        // The server runs these handlers without the session that made the request,
        // so they would have more access than it.
        for effect in self.plan.effects.values() {
            let receiver = &self.plan.handlers[&effect.receiver];
            if !receiver.state.is_empty() || receiver.effects != EffectSummary::default() {
                return Err(PlanRejection::InvalidBinding);
            }
        }
        Ok(())
    }

    /// Whether the function uses the entry slot, including passing it to another block.
    pub fn reads_parameter(&self, function: FunctionId, parameter: ParameterId) -> bool {
        self.checks.get().parameter_reads[function.0 as usize] & (1 << parameter.0) != 0
    }

    /// Resolves the handlers a session may submit to (CORE-108).
    pub fn session_handler(&self, id: HandlerId) -> Option<&'a HandlerDef> {
        self.plan
            .handlers
            .get(&id)
            .filter(|h| h.bound || h.exported_verb.is_some())
    }

    /// LABEL-111 replacement setters read only the event argument and
    /// write one statically bound state field. A later step replaces the
    /// entire effect of the preceding step, independently of stored values.
    pub fn speculative_setter(&self, id: HandlerId) -> bool {
        let Some(definition) = self.session_handler(id) else {
            return false;
        };
        if self.plan.interface.reviewed_writers.contains(&id)
            || self.plan.interface.opened_handlers.contains(&id)
        {
            return false;
        }
        let function = &self.plan.functions[definition.function.0 as usize];
        let mut writes = 0;
        for inst in &function.body.instructions {
            match inst.operation {
                Operation::RowSet { row, .. }
                    if definition.state.contains_key(&ParameterId(row.0)) =>
                {
                    writes += 1
                }
                Operation::FieldSet { reference, .. }
                    if definition.state.contains_key(&ParameterId(reference.0)) =>
                {
                    writes += 1
                }
                // Parameter zero is the immutable event argument.
                Operation::RowGet {
                    row: ValueId(0), ..
                }
                | Operation::Constant { .. }
                | Operation::RecordGet { .. }
                | Operation::RecordNew { .. }
                | Operation::OptionalSome { .. }
                | Operation::OptionalNone => (),
                _ => return false,
            }
        }
        writes == 1
    }

    /// Returns whether every binding supplies this field from a text control.
    /// Indirect calls cannot establish that origin. The host knows whether an
    /// event came from a binding or from a call by the verb's export.
    pub fn person_input(&self, id: HandlerId, field: FieldId) -> bool {
        self.session_handler(id).is_some_and(|h| {
            h.bound && self.checks.get().person_inputs.get(&(id, field)) == Some(&true)
        })
    }

    /// Resolves a verified operation only after independent installation endorsement.
    pub fn endorsed_operation(&self, id: FunctionId) -> Option<&Transformation> {
        if !self.checks.get().endorsed.contains(&id) {
            return None;
        }
        self.plan.interface.transformations.get(&id)
    }

    /// Returns the compiled search for a regexp constant, yielding a UTF-16 match offset.
    pub fn regexp(&self, id: ConstantId) -> Option<&RegexSearch> {
        self.checks
            .get()
            .regexes
            .get(&id)
            .map(|regex| regex.search.as_ref())
    }

    /// Returns the common writable text slot for a hole in this plan.
    pub fn text_editor(&self, template: TemplateId, hole: HoleId) -> Option<TextEditor> {
        self.checks.get().editors.get((template, hole))
    }

    /// Returns the verified result derivation, relative to the incoming branch label.
    pub fn function_labels(&self, function: FunctionId) -> Option<LabelExpr> {
        self.site_label(&LabelTarget::FunctionResult { function })
    }

    /// Borrows a proved function result without cloning the expression tree.
    pub fn static_result(&self, function: FunctionId) -> Option<&LabelExpr> {
        let site = LabelTarget::FunctionResult { function };
        self.site_expression(&site)
            .filter(|expr| **expr != LabelExpr::Dynamic)
    }

    /// Returns the checked declaration. Stored labels and live authority still
    /// participate in the runtime checks of LABEL-69.
    pub fn site_label(&self, site: &LabelTarget) -> Option<LabelExpr> {
        self.site_expression(site).cloned()
    }

    fn site_expression(&self, site: &LabelTarget) -> Option<&LabelExpr> {
        let expression = self.plan.labels.get(site).or_else(|| match site {
            LabelTarget::FunctionResult { function } => {
                Some(&self.plan.functions.get(function.0 as usize)?.result_label)
            }
            LabelTarget::EffectRequest { effect } => {
                Some(&self.plan.effects.get(effect)?.request_label)
            }
            _ => None,
        })?;
        Some(if self.checks.get().labels.sites.contains(site) {
            expression
        } else {
            &LabelExpr::Dynamic
        })
    }

    /// Returns the verified classification of a view's labels.
    pub fn view_label(&self, view: ViewId) -> Option<LabelExpr> {
        let definition = self.plan.views.get(&view)?;
        Some(if self.checks.get().labels.views.contains(&view) {
            definition.label.clone()
        } else {
            LabelExpr::Dynamic
        })
    }
}

/// An owned plan that passed the checks for a stored predecessor, which leave
/// out some that a running plan must pass. It has no way to run, so it can
/// stand for a plan that this build refuses.
#[cfg(not(target_arch = "wasm32"))]
pub struct StoredPlan {
    plan: ExecutablePlan,
    hash: PlanHash,
}

#[cfg(not(target_arch = "wasm32"))]
impl StoredPlan {
    /// Decodes a stored frame and checks its hash and declarations.
    pub fn read(bytes: &[u8], expected: PlanHash, imports: &[&StoredPlan]) -> Admission<Self> {
        let (plan, hash) = decode_hashed_executable(bytes).map_err(|error| error.rule)?;
        let imports = imports.iter().map(|p| (p.hash, &p.plan)).collect();
        PlanSchema::stored_schema(&plan, expected, imports)?;
        Ok(Self { plan, hash })
    }

    pub fn schema(&self) -> PlanSchema<'_> {
        PlanSchema {
            plan: &self.plan,
            hash: self.hash,
        }
    }
}

/// An owned executable plan admitted against a supplied content hash.
#[derive(Debug)]
pub struct InstalledPlan {
    plan: ExecutablePlan,
    hash: PlanHash,
    checks: Checks<'static>,
}

impl InstalledPlan {
    /// Decodes the canonical executable frame, checks its hash, and verifies the plan.
    pub fn install(bytes: &[u8], expected: PlanHash) -> Admission<Self> {
        Self::install_with_imports(bytes, expected, &[])
    }

    /// Admits canonical bytes against an expected hash and installed imports.
    pub fn install_with_imports(
        bytes: &[u8],
        expected: PlanHash,
        imports: &[&InstalledPlan],
    ) -> Admission<Self> {
        let (plan, hash) = decode_hashed_executable(bytes).map_err(|error| error.rule)?;
        Self::admit(plan, hash, expected, imports)
    }

    /// Admits an in-memory executable against its expected hash.
    pub fn from_executable(plan: ExecutablePlan, expected: PlanHash) -> Admission<Self> {
        let hash = executable_hash(&plan)?;
        Self::admit(plan, hash, expected, &[])
    }

    fn admit(
        plan: ExecutablePlan,
        hash: PlanHash,
        expected: PlanHash,
        imports: &[&InstalledPlan],
    ) -> Admission<Self> {
        if hash != expected {
            return Err(PlanRejection::HashMismatch);
        }
        let checks = Checks::Owned(check_plan(&plan, hash, imports)?);
        Ok(Self { plan, hash, checks })
    }

    /// Whether this host endorsed an operation of the plan. Another host that
    /// installs the same plan may not.
    pub fn endorses_operations(&self) -> bool {
        !self.checks.get().endorsed.is_empty()
    }

    /// The functions that a policy of the plan names, without those of handlers.
    /// What caused a handler to run is among the labels that its evidence would
    /// cover, and evidence may not release that (CFC §5.3.5).
    fn approved(&self) -> impl Iterator<Item = (FunctionId, &Transformation)> {
        let named = self.plan.interface.transformations.iter();
        named.map(|(&id, op)| (id, op)).filter(|(id, _)| {
            let mut handlers = self.plan.handlers.values();
            handlers.all(|handler| handler.function != *id)
        })
    }

    /// Whether the plan has functions that [`Self::endorse_compiled`] would
    /// endorse, and no endorsement.
    pub fn lacks_endorsement(&self) -> bool {
        !self.endorses_operations() && self.approved().next().is_some()
    }

    /// Endorses each function that a policy of the plan names and that is not
    /// the function of a handler. Call this only for a plan that a trusted
    /// compiler is known to have made from its source (PLAN-96). Another plan
    /// can name a module that its code does not come from.
    pub fn endorse_compiled(&mut self) -> Admission<()> {
        let measurements = self
            .approved()
            .map(|(id, op)| transformation_binding(&self.plan, id, &op.module, &op.symbol))
            .collect::<Result<Vec<_>, _>>()?;
        self.endorse_operations(self.hash, &measurements)
    }

    /// Applies trusted host measurements for this exact executable. Each measurement
    /// covers one slot, its body, defining module and export. The host decides from
    /// what it knows about the origin of the plan, which the plan cannot state itself.
    pub fn endorse_operations(
        &mut self,
        expected: PlanHash,
        measurements: &[[u8; 32]],
    ) -> Admission<()> {
        let Checks::Owned(checks) = &mut self.checks else {
            unreachable!()
        };
        checks.endorsed = PlanKeys::new();
        if expected != self.hash {
            return Err(PlanRejection::HashMismatch);
        }
        let mut endorsed = PlanKeys::new();
        for (&id, op) in &self.plan.interface.transformations {
            let measured = transformation_binding(&self.plan, id, &op.module, &op.symbol)?;
            if commonfabric_core_kernel::decisions::exchange::verify_endorsed_transformation(
                measurements,
                &measured,
                &op.binding,
            ) {
                endorsed.insert(id);
            }
        }
        checks.endorsed = endorsed;
        Ok(())
    }

    /// Borrows the checked executable and its verified classifications.
    pub fn verified(&self) -> VerifiedPlan<'_> {
        VerifiedPlan {
            schema: PlanSchema {
                plan: &self.plan,
                hash: self.hash,
            },
            checks: Checks::Borrowed(self.checks.get()),
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
type Imports = std::collections::BTreeMap<PlanHash, InstalledPlan>;

#[cfg(not(target_arch = "wasm32"))]
thread_local! {
    static IMPORTS: std::cell::RefCell<Imports> =
        const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// Supplies checked imports to synchronous verification during a writer turn.
/// The previous import set is restored even when the turn unwinds.
#[cfg(not(target_arch = "wasm32"))]
pub fn with_plan_imports<T>(imports: &mut Imports, turn: impl FnOnce() -> T) -> T {
    struct Restore<'a>(&'a mut Imports);
    impl Drop for Restore<'_> {
        fn drop(&mut self) {
            IMPORTS.with_borrow_mut(|active| std::mem::swap(active, self.0));
        }
    }
    IMPORTS.with_borrow_mut(|active| std::mem::swap(active, imports));
    let _restore = Restore(imports);
    turn()
}

/// Checks canonical bounds, types, references, and declared observations.
pub fn verify_plan(plan: &ExecutablePlan) -> Admission<VerifiedPlan<'_>> {
    with_imports(plan, |imports| verify_plan_with_imports(plan, imports))
}

fn with_imports<T>(_plan: &ExecutablePlan, run: impl FnOnce(&[&InstalledPlan]) -> T) -> T {
    #[cfg(not(target_arch = "wasm32"))]
    let plan = _plan;
    #[cfg(not(target_arch = "wasm32"))]
    if !plan.sub_plans.is_empty() {
        return IMPORTS.with_borrow(|installed| {
            let targets = plan
                .sub_plans
                .values()
                .filter_map(|item| match item.target {
                    SubPlanTarget::Plan { hash } => Some(hash),
                    SubPlanTarget::Reference { .. } => None,
                })
                .collect::<std::collections::BTreeSet<_>>();
            let imports = targets
                .iter()
                .filter_map(|hash| installed.get(hash))
                .collect::<Vec<_>>();
            run(&imports)
        });
    }
    run(&[])
}

/// Verifies a plan whose named sub-plans resolve against installed imports.
pub fn verify_plan_with_imports<'a>(
    plan: &'a ExecutablePlan,
    imports: &[&InstalledPlan],
) -> Admission<VerifiedPlan<'a>> {
    let hash = executable_hash(plan)?;
    let checks = Checks::Owned(check_plan(plan, hash, imports)?);
    Ok(VerifiedPlan {
        schema: PlanSchema { plan, hash },
        checks,
    })
}

/// Plans that a test has this build refuse, as a build with a stricter rule
/// would. A stored plan still supplies its declarations to an upgrade.
#[cfg(feature = "measure")]
pub static REFUSED: std::sync::Mutex<std::collections::BTreeSet<PlanHash>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

/// Plans whose declarations a test has this build refuse as well.
#[cfg(feature = "measure")]
pub static UNDECLARED: std::sync::Mutex<std::collections::BTreeSet<PlanHash>> =
    std::sync::Mutex::new(std::collections::BTreeSet::new());

fn check_plan(
    plan: &ExecutablePlan,
    #[cfg_attr(not(feature = "measure"), expect(unused_variables))] hash: PlanHash,
    imports: &[&InstalledPlan],
) -> Admission<Artifacts> {
    #[cfg(feature = "measure")]
    if REFUSED.lock().expect("refused plans").contains(&hash) {
        return Err(PlanRejection::SizeLimit);
    }
    let budget = schema::Budget::default();
    check_sections(plan, installed_schemas(imports), &budget)
        .map_err(|failure| budget.rejection(failure))
}

fn installed_schemas<'a>(imports: &[&'a InstalledPlan]) -> Vec<(PlanHash, &'a ExecutablePlan)> {
    imports.iter().map(|p| (p.hash, &p.plan)).collect()
}

/// Counts the plans checked in isolated measurements.
#[cfg(feature = "measure")]
pub static CHECKS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn open_schema<'a>(
    plan: &'a ExecutablePlan,
    imports: Vec<(PlanHash, &'a ExecutablePlan)>,
    budget: &'a schema::Budget,
    predecessor: bool,
) -> Check<Schema<'a>> {
    #[cfg(feature = "measure")]
    CHECKS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    require(
        plan.header.execution_profile.is_supported(),
        reasons::UnsupportedExecutionProfile(plan.header.execution_profile),
    )?;
    Schema::new(plan, imports, budget, predecessor)
}

/// Checks what a stored plan supplies to an upgrade.
#[cfg(not(target_arch = "wasm32"))]
fn check_stored(
    plan: &ExecutablePlan,
    imports: Vec<(PlanHash, &ExecutablePlan)>,
    budget: &schema::Budget,
) -> Check {
    let mut schema = open_schema(plan, imports, budget, true)?;
    let regexes = schema.constants()?;
    schema.relations_and_inputs()?;
    schema.declarations()?;
    schema.function_bodies(&regexes)?;
    schema.viewer_reads()?;
    schema.queries_and_views()?;
    schema.bindings()?;
    schema.policies_and_labels()?;
    // The comparison of labels relies on the flows of the stored plan.
    schema.static_flows().map(drop)
}

/// Checks the schema and its dependent sections against one shared work budget.
fn check_sections(
    plan: &ExecutablePlan,
    imports: Vec<(PlanHash, &ExecutablePlan)>,
    budget: &schema::Budget,
) -> Check<Artifacts> {
    let mut schema = open_schema(plan, imports, budget, false)?;
    let regexes = schema.constants()?;
    schema.relations_and_inputs()?;
    schema.declarations()?;
    schema.function_bodies(&regexes)?;
    schema.viewer_reads()?;
    schema.queries_and_views()?;
    let person_inputs = schema.display_columns()?;
    let bound = schema.bindings()?;
    let editors = schema.templates(bound)?;
    schema.policies_and_labels()?;
    let labels = schema.static_flows()?;
    Ok(Artifacts {
        parameter_reads: schema
            .parameter_reads
            .into_iter()
            .map(std::cell::Cell::into_inner)
            .collect(),
        endorsed: Default::default(),
        regexes,
        labels,
        editors,
        person_inputs,
        listed_attributes: schema.listed_attributes.get(),
        #[cfg(not(target_arch = "wasm32"))]
        repeatable: Default::default(),
    })
}

/// Type families for fixed instruction signatures, query keys and template
/// properties. A zero mask leaves structural types to their own checks.
mod kind {
    use super::TypeDef;

    pub const BOOL: u16 = 1;
    pub const INT: u16 = 1 << 1;
    pub const NUMBER: u16 = 1 << 2;
    pub const DECIMAL: u16 = 1 << 3;
    pub const STRING: u16 = 1 << 4;
    pub const PRINCIPAL: u16 = 1 << 5;
    pub const OPAQUE: u16 = 1 << 6;
    pub const UNIT: u16 = 1 << 7;
    pub const REASON: u16 = 1 << 8;
    pub const VECTOR: u16 = 1 << 9;
    pub const OPTIONAL: u16 = 1 << 10;
    pub const UNION: u16 = 1 << 11;
    pub const ARRAY_OR_BYTES: u16 = 1 << 12;
    pub const DATE: u16 = 1 << 13;
    pub const TIME: u16 = 1 << 14;
    const ENUM: u16 = 1 << 15;
    const DATE_TIME_ENUM: u16 = DATE | TIME | ENUM;

    pub const INDEX: u16 = INT | NUMBER;
    pub const NUMERIC: u16 = INDEX | DECIMAL;
    pub const ORDERED: u16 = BOOL | NUMERIC | STRING | DATE_TIME_ENUM | OPAQUE;
    pub const DRAWN: u16 = BOOL | INDEX | STRING | DATE_TIME_ENUM;
    pub const NATIVE: u16 = UNIT | BOOL | INDEX | STRING | PRINCIPAL | DATE_TIME_ENUM | REASON;

    pub fn accepts(ty: &TypeDef, mask: u16) -> bool {
        let bit = match ty {
            TypeDef::Bool => BOOL,
            TypeDef::Int => INT,
            TypeDef::Number => NUMBER,
            TypeDef::Decimal { .. } => DECIMAL,
            TypeDef::String => STRING,
            TypeDef::Principal => PRINCIPAL,
            TypeDef::Opaque => OPAQUE,
            TypeDef::Unit => UNIT,
            TypeDef::UnavailableReason => REASON,
            TypeDef::Vector { .. } => VECTOR,
            TypeDef::Optional { .. } => OPTIONAL,
            TypeDef::Union { .. } => UNION,
            TypeDef::Array { .. } | TypeDef::Bytes => ARRAY_OR_BYTES,
            TypeDef::Time => TIME,
            TypeDef::Date => DATE,
            TypeDef::Enum { .. } => ENUM,
            _ => 0,
        };
        bit & mask != 0
    }
}

/// Fields of the positional records shared by search instructions and queries.
#[derive(Clone, Copy)]
enum SearchField {
    Scalar(u16),
    Hit,
    Matches,
}

impl Schema<'_> {
    fn search_record(&self, row: TypeId, shape: &[SearchField], hit: Option<TypeId>) -> Check {
        use SearchField::*;
        let invalid = if hit.is_some() {
            reasons::QueryOperatorType
        } else {
            reasons::ResultType
        };
        let TypeDef::Record { fields } = self.ty(row)? else {
            return Err(invalid);
        };
        require(fields.len() == shape.len(), invalid)?;
        for (index, rule) in shape.iter().enumerate() {
            let field = fields.get(&(index as u32)).ok_or(invalid)?;
            require(
                !field.optional && field.requires_integrity.is_none(),
                invalid,
            )?;
            match *rule {
                Scalar(mask) => {
                    let ty = self
                        .ty(field.ty)
                        .map_err(|error| if hit.is_some() { invalid } else { error })?;
                    require(kind::accepts(ty, mask), invalid)?;
                }
                Hit => require(Some(field.ty) == hit, invalid)?,
                Matches => {
                    let TypeDef::Array { element } = self.ty(field.ty)? else {
                        return Err(invalid);
                    };
                    self.search_record(*element, &[Scalar(kind::NUMBER); 3], None)?;
                }
            }
        }
        Ok(())
    }
}

enum CaseContext {
    Switch,
    Region,
}

/// Checks the tag domain and coverage of a switch or template region.
/// Only regions can select a branch directly with a boolean.
fn check_cases<'a>(
    selector: &TypeDef,
    mut tags: impl ExactSizeIterator<Item = &'a u32>,
    has_default: bool,
    kind: CaseContext,
) -> Check {
    let (invalid, incomplete) = match kind {
        CaseContext::Switch => (reasons::OperandType, reasons::NonExhaustiveSwitch),
        CaseContext::Region => (reasons::InvalidTemplate, reasons::InvalidTemplate),
    };
    let len = tags.len();
    let (count, valid) = match selector {
        TypeDef::Enum { cases } => (cases.len(), tags.all(|key| cases.contains_key(key))),
        TypeDef::Union { cases } => (cases.len(), tags.all(|key| cases.contains_key(key))),
        TypeDef::Bool if matches!(kind, CaseContext::Region) => (2, tags.all(|key| *key < 2)),
        TypeDef::Optional { .. } | TypeDef::Available { .. } => (2, tags.all(|key| *key < 2)),
        _ => return Err(invalid),
    };
    require(valid && (has_default || len == count), incomplete)
}

fn require<E>(condition: bool, rejection: E) -> Result<(), E> {
    if condition { Ok(()) } else { Err(rejection) }
}

fn lookup<K: Ord, V>(map: &PlanTable<K, V>, id: K, rejection: Failure) -> Check<&V> {
    map.get(&id).ok_or(rejection)
}

#[test]
fn boolean_regions_and_switches_have_distinct_tag_domains() {
    let cases =
        |tags: &[u32], default, kind| check_cases(&TypeDef::Bool, tags.iter(), default, kind);
    assert_eq!(cases(&[0, 1], false, CaseContext::Region), Ok(()));
    assert_eq!(
        cases(&[0], false, CaseContext::Region),
        Err(reasons::InvalidTemplate)
    );
    assert_eq!(cases(&[1], true, CaseContext::Region), Ok(()));
    assert_eq!(
        cases(&[2], true, CaseContext::Region),
        Err(reasons::InvalidTemplate)
    );
    assert_eq!(
        cases(&[0, 1], false, CaseContext::Switch),
        Err(reasons::OperandType)
    );
}

#[cfg(test)]
mod tests;
