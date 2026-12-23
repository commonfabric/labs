//! Changes to the encoding, header, types, relations, inputs, constants and
//! policies of a plan.

use commonfabric_core_ir::plan::*;
use commonfabric_core_oplib::validate_regexp;
use commonfabric_core_verify::{MAX_STRING_UNITS, PlanRejection};

use super::{Mutant, Mutation, declarations::PRIVATE};
use crate::schema::{COUNT, DETAIL, ITEMS, SIGNED, SUBJECT};

const ZERO: ConstantId = ConstantId(0);

pub const MUTATIONS: &[Mutation] = &[
    ("another format version", |m| {
        m.plan.header.format_version += 1;
        Some(PlanRejection::Encoding(CodecError::UnsupportedFormat))
    }),
    ("another execution profile", |m| {
        let profile = ProfileHash([9; 32]);
        m.plan.header.execution_profile = profile;
        Some(PlanRejection::UnsupportedExecutionProfile(profile))
    }),
    ("a change after hashing", |m| {
        let hash = executable_hash(&m.plan).expect("the base plan encodes");
        m.plan.header.lineage.0[0] ^= 1;
        let bytes = encode_executable(&m.plan).expect("the changed plan encodes");
        m.encoded = Some((bytes, hash));
        Some(PlanRejection::HashMismatch)
    }),
    ("a second encoding of NaN", |m| {
        let value = Number::new(f64::NAN);
        let ty = m.types.number;
        m.plan.constants.push(Constant::Value {
            ty,
            value: Literal::Number { value },
        });
        let hash = executable_hash(&m.plan).expect("the plan encodes");
        let mut bytes = encode_executable(&m.plan).expect("the plan encodes");
        let canonical = value.bits().to_be_bytes();
        let at = bytes
            .windows(canonical.len())
            .position(|window| window == canonical)
            .expect("the encoded constant");
        bytes[at + canonical.len() - 1] ^= 1;
        m.encoded = Some((bytes, hash));
        Some(PlanRejection::NonCanonicalFloat)
    }),
    ("a string past the size limit", |m| {
        let value = Text::from_utf16(&vec![u16::from(b'a'); MAX_STRING_UNITS + 1]);
        let ty = m.types.text;
        m.plan.constants.push(Constant::Value {
            ty,
            value: Literal::String { value },
        });
        Some(PlanRejection::SizeLimit)
    }),
    ("a type with a missing element", |m| {
        let missing = TypeId(m.plan.types.len() as u32 + 1);
        m.add_type(TypeDef::Array { element: missing });
        Some(PlanRejection::UnknownType(missing))
    }),
    ("a type that contains itself", |m| {
        let element = TypeId(m.plan.types.len() as u32);
        m.add_type(TypeDef::Array { element });
        Some(PlanRejection::RecursiveValueType)
    }),
    ("a type nested past the depth limit", |m| {
        let mut element = m.types.int;
        for _ in 0..50 {
            element = m.add_type(TypeDef::Array { element });
        }
        Some(PlanRejection::TypeDepth)
    }),
    ("an available value that is itself available", |m| {
        let value = m.types.available;
        m.add_type(TypeDef::Available { value });
        Some(PlanRejection::InvalidAvailability)
    }),
    ("a set of arrays", |m| {
        let element = m.types.ints;
        m.add_type(TypeDef::Set { element });
        Some(PlanRejection::OperandType)
    }),
    ("a reference to a missing interface", |m| {
        let interface = InterfaceId(99);
        m.add_type(TypeDef::Reference {
            kind: RefKind::Instance { interface },
        });
        Some(PlanRejection::UnknownInterface(interface))
    }),
    ("a handle to a missing field", |m| {
        let (row_type, field) = (m.types.item, FieldId(99));
        m.add_type(TypeDef::Reference {
            kind: RefKind::FieldRef { row_type, field },
        });
        Some(PlanRejection::UnknownField(field))
    }),
    ("a stored field unlike its row's", |m| {
        let relation = m.key(|plan| &plan.relations);
        let field = m.key(|plan| &plan.relations[&relation].fields);
        let fields = &mut m.plan.relations.get_mut(&relation)?.fields;
        fields.get_mut(&field)?.ty.optional ^= true;
        Some(PlanRejection::InvalidFieldLayout)
    }),
    ("a nested field with a missing member", |m| {
        let items = m.plan.relations.get_mut(&ITEMS)?;
        items.fields.get_mut(&COUNT)?.nested_path = Some(NestedPath {
            root: DETAIL,
            members: vec![NestedMember::RecordField { slot: 99 }],
        });
        Some(PlanRejection::InvalidNestedPath)
    }),
    ("a statement without an owner", |m| {
        m.plan.relations.get_mut(&SIGNED)?.owner_column = None;
        Some(PlanRejection::InvalidRelationShape)
    }),
    ("a statement owned by its subject", |m| {
        m.plan.relations.get_mut(&SIGNED)?.owner_column = Some(SUBJECT);
        Some(PlanRejection::InvalidRelationShape)
    }),
    ("a relation with a missing policy", |m| {
        let policy = PolicyId(99);
        let relation = m.key(|plan| &plan.relations);
        m.plan.relations.get_mut(&relation)?.policies.existence = Some(policy);
        Some(PlanRejection::UnknownPolicy(policy))
    }),
    ("an input of a function's null", |m| {
        let ty = m.types.null;
        add_input(m, ty, None);
        Some(PlanRejection::StoredNull(ty))
    }),
    ("an input that holds a map or a set", |m| {
        let ty = *m.choices.pick(&[m.types.map, m.types.set]);
        add_input(m, ty, None);
        Some(PlanRejection::StoredCollection(ty))
    }),
    ("a missing default", |m| {
        let constant = ConstantId(m.plan.constants.len() as u32);
        let ty = m.types.int;
        add_input(m, ty, Some(constant));
        Some(PlanRejection::UnknownConstant(constant))
    }),
    ("a default of another type", |m| {
        let ty = m.types.bool;
        add_input(m, ty, Some(ZERO));
        Some(PlanRejection::InvalidConstant)
    }),
    ("a reference stored as a value", |m| {
        let input = m.key(|plan| &plan.inputs);
        let def = m.plan.inputs.get_mut(&input)?;
        let InputKind::Reference { .. } = def.kind else {
            return None;
        };
        def.kind = InputKind::Value;
        Some(PlanRejection::InvalidInputKind)
    }),
    ("a handle that covers another field", |m| {
        let input = m.key(|plan| &plan.inputs);
        let def = m.plan.inputs.get_mut(&input)?;
        let handle = matches!(
            m.plan.types[def.ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::Writable { .. } | RefKind::FieldRef { .. }
            }
        );
        let InputKind::Reference { reads, .. } = &mut def.kind else {
            return None;
        };
        handle.then(|| reads.insert(DETAIL))?;
        Some(PlanRejection::InvalidReferenceKind)
    }),
    ("an integer constant used as a reference", |m| {
        let ty = m.types.item_ref;
        m.plan.constants.push(Constant::Value {
            ty,
            value: Literal::Int { value: 1 },
        });
        Some(PlanRejection::InvalidReferenceOrigin)
    }),
    ("a regular expression outside the subset", |m| {
        let changed = *m
            .choices
            .pick(&["(?=a)", r"(a)\1", "a{99999999}", r"\p{Bogus}"]);
        let index = m.plan.constants.len() - 1;
        let constant = &mut m.plan.constants[index];
        let Constant::Regex { source, .. } = constant else {
            return None;
        };
        *source = changed.into();
        let (source, flags) = constant.regexp()?;
        let fault = validate_regexp(&source.to_utf16(), &flags).err()?;
        Some(PlanRejection::InvalidRegExp(
            ConstantId(index as u32),
            fault,
        ))
    }),
    ("a policy with an empty conjunction", |m| {
        let policy = m.key(|plan| &plan.policies);
        m.plan.policies.get_mut(&policy)?.integrity = IntegrityExpr::All { terms: vec![] };
        Some(PlanRejection::InvalidPolicy)
    }),
    ("a policy with an unknown atom", |m| {
        let policy = m.plan.policies.get_mut(&PRIVATE)?;
        let mut clause = policy.confidentiality.clauses.pop_first()?;
        let mut atom = clause.alternatives.pop_first()?;
        atom.kind = u32::MAX;
        clause.alternatives.insert(atom);
        policy.confidentiality.clauses.insert(clause);
        Some(PlanRejection::InvalidPolicy)
    }),
];

fn add_input(m: &mut Mutant<'_>, ty: TypeId, default: Option<ConstantId>) {
    m.plan.inputs.insert(
        InputId(99),
        InputDef {
            ty,
            kind: InputKind::Value,
            default,
            requires_integrity: None,
            wish: None,
            scope: None,
        },
    );
}
