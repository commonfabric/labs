//! Verification of calls against the operation library's executable profile.

use commonfabric_core_oplib::profile::{self, Regex, Shape};

pub use commonfabric_core_oplib::profile::BootstrapLibraryOp;

use super::{PlanRejection::*, *};

/// SHA-256 of the versioned profile name `commonfabric.compiled-row.bootstrap.v1`.
pub const BOOTSTRAP_EXECUTION_PROFILE: ProfileHash = ProfileHash([
    0xda, 0xf0, 0x7a, 0xfa, 0x2a, 0x35, 0x4e, 0x67, 0xbf, 0xcd, 0xc6, 0x48, 0x70, 0x3a, 0x7c, 0x00,
    0x0d, 0x24, 0xe0, 0xa5, 0xac, 0xef, 0x4d, 0xa9, 0x9a, 0x78, 0x3c, 0xc0, 0xab, 0x9e, 0x49, 0xef,
]);

pub(super) fn library_call(
    schema: &Schema<'_>,
    id: LibraryOpId,
    arguments: impl ExactSizeIterator<Item = Check<TypeId>>,
    regex: Option<ConstantId>,
    regexes: &CompiledRegexes,
    result: Option<TypeId>,
) -> Check {
    let operation = profile::operation(id.0).ok_or(UnknownLibraryOperation(id))?;
    let parameters = operation
        .arguments(arguments.len())
        .ok_or(LibraryArity(id))?;
    let groups = match (operation.regex, regex) {
        (Regex::None, None) => 0,
        (mode, Some(regex)) if mode != Regex::None => {
            let Constant::Regex { global, .. } = schema.constant(regex)? else {
                return Err(InvalidConstant);
            };
            require(
                mode == Regex::Any || (mode == Regex::Global) == *global,
                InvalidConstant,
            )?;
            regexes[&regex].groups
        }
        _ => return Err(InvalidConstant),
    };
    let mut signature = Signature {
        schema,
        element: None,
        record: None,
        groups,
    };
    for (ty, shape) in arguments.zip(parameters) {
        require(signature.matches(ty?, shape)?, OperandType)?;
    }
    require(
        signature.matches(result.ok_or(ResultType)?, operation.result)?,
        ResultType,
    )
}

#[derive(Clone, Copy)]
struct Signature<'s, 'p> {
    schema: &'s Schema<'p>,
    element: Option<TypeId>,
    record: Option<TypeId>,
    groups: usize,
}

impl Signature<'_, '_> {
    fn matches(&mut self, id: TypeId, shape: Shape) -> Check<bool> {
        self.schema.charge(1)?;
        let ty = self.schema.ty(id)?;
        Ok(match (shape, ty) {
            (Shape::Bool, TypeDef::Bool)
            | (Shape::Int, TypeDef::Int)
            | (Shape::Number, TypeDef::Number)
            | (Shape::String, TypeDef::String)
            | (
                Shape::Null,
                TypeDef::FunctionLocal {
                    ty: FunctionType::Null,
                },
            ) => true,
            (Shape::Variable, _) => bind(&mut self.element, id) && self.schema.library_data(id)?,
            (Shape::NonArrayVariable, ty) => {
                !matches!(ty, TypeDef::Array { .. })
                    && bind(&mut self.element, id)
                    && self.schema.library_data(id)?
            }
            (Shape::ScalarVariable, _) => is_scalar(ty) && bind(&mut self.element, id),
            (Shape::RecordVariable, TypeDef::Record { .. }) => {
                bind(&mut self.record, id) && self.schema.library_data(id)?
            }
            (Shape::RecordOf(item), TypeDef::Record { fields }) => {
                if !bind(&mut self.record, id) {
                    return Ok(false);
                }
                for field in fields.values() {
                    if !self.matches(field.ty, *item)? {
                        return Ok(false);
                    }
                }
                true
            }
            (Shape::RecordRest, TypeDef::Record { fields }) => {
                if let Some(original) = self.record
                    && let TypeDef::Record { fields: original } = self.schema.ty(original)?
                {
                    self.schema.charge(fields.len())?;
                    fields.len() == original.len()
                        && fields
                            .iter()
                            .zip(original)
                            .all(|((id, field), (key, source))| {
                                id == key && field.optional && field.ty == source.ty
                            })
                } else {
                    false
                }
            }
            (Shape::Array(item), TypeDef::Array { element }) => self.matches(*element, *item)?,
            (Shape::Optional(inner), TypeDef::Optional { value }) => {
                self.matches(*value, *inner)?
            }
            (Shape::Nullable(inner), TypeDef::Union { cases }) if cases.len() == 2 => {
                match (cases.get(&0), cases.get(&1)) {
                    (Some(&null), Some(&payload)) => {
                        self.matches(null, Shape::Null)? && self.matches(payload, *inner)?
                    }
                    _ => false,
                }
            }
            (Shape::Record(shapes), TypeDef::Record { fields }) => {
                self.fields(fields, shapes.iter().copied())?
            }
            (Shape::ArrayPair(left, right), TypeDef::Array { element }) => {
                let mut homogeneous = *self;
                if homogeneous.matches(*element, *left)? && homogeneous.matches(*element, *right)? {
                    *self = homogeneous;
                    true
                } else if let TypeDef::Union { cases } = self.schema.ty(*element)?
                    && cases.len() == 2
                    && let (Some(&key), Some(&value)) = (cases.get(&0), cases.get(&1))
                {
                    key != value && self.matches(key, *left)? && self.matches(value, *right)?
                } else {
                    false
                }
            }
            (Shape::Either(left, right), _) => {
                let mut candidate = *self;
                if candidate.matches(id, *left)? {
                    *self = candidate;
                    true
                } else {
                    self.matches(id, *right)?
                }
            }
            _ => false,
        })
    }

    fn fields(
        &mut self,
        fields: &BTreeMap<u32, FieldType>,
        shapes: impl ExactSizeIterator<Item = Shape>,
    ) -> Check<bool> {
        if fields.len() != shapes.len() {
            return Ok(false);
        }
        for (index, ((&id, field), shape)) in fields.iter().zip(shapes).enumerate() {
            if id != index as u32 {
                return Ok(false);
            }
            let valid = match shape {
                Shape::RegExpGroups => field.optional && self.regexp_groups(field.ty)?,
                _ => !field.optional && self.matches(field.ty, shape)?,
            };
            if !valid {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn regexp_groups(&mut self, ty: TypeId) -> Check<bool> {
        let TypeDef::Record { fields } = self.schema.ty(ty)? else {
            return Ok(false);
        };
        if fields.len() != self.groups {
            return Ok(false);
        }
        for (index, (&id, field)) in fields.iter().enumerate() {
            if id != index as u32
                || field.optional
                || !self.matches(field.ty, Shape::Optional(&Shape::String))?
            {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn bind(variable: &mut Option<TypeId>, ty: TypeId) -> bool {
    *variable.get_or_insert(ty) == ty
}

pub(super) fn is_scalar(ty: &TypeDef) -> bool {
    matches!(
        ty,
        TypeDef::Bool | TypeDef::Int | TypeDef::Number | TypeDef::String | TypeDef::Unit
    )
}
