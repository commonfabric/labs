//! Whole-plan admission and handles for checked plans.

use std::{collections::BTreeMap, error::Error, fmt};

use commonfabric_core_ir::plan::*;

mod body;
mod effects;
mod imports;
mod query;
mod schema;
mod sections;

use schema::Schema;

type Check<T = ()> = Result<T, PlanRejection>;

#[cfg(test)]
macro_rules! discard_type {
    ($ty:ty) => {
        _
    };
}

macro_rules! rejections {
    ($($variant:ident $(($($field:ty),+))?,)*) => {
        /// The rule that prevented admission of a compiled-row plan.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum PlanRejection {
            $($variant $(($($field),+))?,)*
        }

        #[cfg(test)]
        impl PlanRejection {
            const RULES: &'static [&'static str] = &[$(stringify!($variant)),*];

            fn rule(self) -> &'static str {
                match self {
                    $(Self::$variant $(( $(discard_type!($field)),+ ))? => stringify!($variant),)*
                }
            }
        }
    };
}

rejections! {
    Encoding(CodecError),
    HashMismatch,
    SizeLimit,
    BlockDepth,
    TypeDepth,
    RecursiveValueType,
    NonCanonicalFloat,
    StoredNull(TypeId),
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
    InvalidLabelTarget,
    InvalidLabelParameter(ParameterId),
    InvalidBinding,
    InvalidEventBinding,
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
            CodecError::FunctionLocalType(ty) => Self::StoredNull(ty),
            CodecError::LimitExceeded => Self::SizeLimit,
            CodecError::InvalidFloat => Self::NonCanonicalFloat,
            other => Self::Encoding(other),
        }
    }
}

impl fmt::Display for PlanRejection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Compiled-row plan rejected ({self:?})")
    }
}

impl Error for PlanRejection {}

/// A checked executable plan. All labels use the dynamic reference rule.
#[derive(Debug)]
pub struct VerifiedPlan<'a> {
    plan: &'a ExecutablePlan,
    hash: PlanHash,
}

impl<'a> VerifiedPlan<'a> {
    /// Returns the checked executable sections.
    pub fn executable(&self) -> &'a ExecutablePlan {
        self.plan
    }

    /// Returns the hash of the canonical executable sections.
    pub fn hash(&self) -> PlanHash {
        self.hash
    }

    /// Returns the verified classification of a function's labels.
    pub fn function_labels(&self, function: FunctionId) -> Option<LabelExpr> {
        self.plan.functions.get(function.0 as usize)?;
        Some(LabelExpr::Dynamic)
    }

    /// Returns the verified classification of a declared label site.
    pub fn site_label(&self, site: &LabelTarget) -> Option<LabelExpr> {
        let declared = match site {
            LabelTarget::FunctionResult { function } => {
                return self.function_labels(*function);
            }
            LabelTarget::EffectRequest { effect } => self.plan.effects.contains_key(effect),
            _ => self.plan.labels.contains_key(site),
        };
        declared.then_some(LabelExpr::Dynamic)
    }

    /// Returns the verified classification of a view's labels.
    pub fn view_label(&self, view: ViewId) -> Option<LabelExpr> {
        self.plan
            .views
            .contains_key(&view)
            .then_some(LabelExpr::Dynamic)
    }
}

/// An owned executable plan admitted against a supplied content hash.
#[derive(Debug)]
pub struct InstalledPlan {
    plan: ExecutablePlan,
    hash: PlanHash,
}

impl InstalledPlan {
    /// Decodes the canonical executable frame, checks its hash, and verifies the plan.
    pub fn install(bytes: &[u8], expected: PlanHash) -> Check<Self> {
        Self::install_with_imports(bytes, expected, &[])
    }

    /// Admits canonical bytes against an expected hash and installed imports.
    pub fn install_with_imports(
        bytes: &[u8],
        expected: PlanHash,
        imports: &[&InstalledPlan],
    ) -> Check<Self> {
        Self::admit(decode_executable(bytes)?, expected, imports)
    }

    /// Admits an in-memory executable against its expected hash.
    pub fn from_executable(plan: ExecutablePlan, expected: PlanHash) -> Check<Self> {
        Self::admit(plan, expected, &[])
    }

    fn admit(plan: ExecutablePlan, expected: PlanHash, imports: &[&InstalledPlan]) -> Check<Self> {
        let hash = executable_hash(&plan)?;
        if hash != expected {
            return Err(PlanRejection::HashMismatch);
        }
        check_plan(&plan, imports)?;
        Ok(Self { plan, hash })
    }

    /// Borrows the checked executable and its verified classifications.
    pub fn verified(&self) -> VerifiedPlan<'_> {
        VerifiedPlan {
            plan: &self.plan,
            hash: self.hash,
        }
    }
}

/// Checks canonical bounds, types, references, and declared observations.
pub fn verify_plan(plan: &ExecutablePlan) -> Check<VerifiedPlan<'_>> {
    verify_plan_with_imports(plan, &[])
}

/// Verifies a plan whose named sub-plans resolve against installed imports.
pub fn verify_plan_with_imports<'a>(
    plan: &'a ExecutablePlan,
    imports: &[&InstalledPlan],
) -> Check<VerifiedPlan<'a>> {
    let hash = executable_hash(plan)?;
    check_plan(plan, imports)?;
    Ok(VerifiedPlan { plan, hash })
}

fn check_plan(plan: &ExecutablePlan, imports: &[&InstalledPlan]) -> Check {
    let schema = Schema::new(plan, imports)?;
    schema.constants()?;
    schema.relations_and_inputs()?;
    schema.declarations()?;
    schema.function_bodies()?;
    schema.queries_and_views()?;
    schema.bindings_and_templates()?;
    schema.policies_and_labels()
}

fn require(condition: bool, rejection: PlanRejection) -> Check {
    if condition { Ok(()) } else { Err(rejection) }
}

fn lookup<K: Ord, V>(map: &BTreeMap<K, V>, id: K, rejection: PlanRejection) -> Check<&V> {
    map.get(&id).ok_or(rejection)
}

#[cfg(test)]
mod tests;
