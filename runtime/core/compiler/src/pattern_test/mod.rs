//! Compiles closed test modules without evaluating any TypeScript.

use crate::{
    CompileRequest, Diagnostic, LockMode, Stage,
    ast_lib::ast::*,
    frontend, limits,
    resolve::{Body, Graph},
    spans::{GetSpan, Span},
    types::{Fields, Ty},
};
pub use commonfabric_core_ir::pattern_test::TestPlan;
use commonfabric_core_ir::{pattern_test::*, plan::Number};
#[cfg(not(feature = "oxc-0-158"))]
use compat_oxc_allocator::Allocator;
#[cfg(feature = "oxc-0-158")]
use oxc_allocator::Allocator;
use std::{collections::BTreeMap as Map, path::Path};
mod expression;
mod steps;

type Result<T> = std::result::Result<T, Diagnostic>;
const MODULE: &str = "@commonfabric/pattern-language/test";
const CONTROL_FUNCTION: &str = stringify!(control);

pub(crate) fn is_test(file: &str) -> bool {
    file.ends_with(".test.ts") || file.ends_with(".test.tsx")
}

/// Compiles an explicit closed bundle. Only pattern sources enter the save artifacts.
pub fn compile_test_bundle(
    request: &CompileRequest,
) -> std::result::Result<TestPlan, Vec<Diagnostic>> {
    compile_bundle(request, request.limits)
}

/// Local test files can import several complete, independently deployed
/// patterns. Keep each import within its normal save limit and share the
/// hard work ceiling across the file.
pub fn compile_test_sources(
    entry: String,
    modules: Map<String, String>,
) -> std::result::Result<TestPlan, Vec<Diagnostic>> {
    let limits = crate::Limits::default();
    compile_bundle(
        &CompileRequest {
            entry,
            modules,
            limits: crate::Limits {
                work_budget: limits::MAX_WORK,
                ..limits
            },
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
        },
        limits,
    )
}

fn compile_bundle(
    request: &CompileRequest,
    pattern_limits: crate::Limits,
) -> std::result::Result<TestPlan, Vec<Diagnostic>> {
    let mut budget = limits::validate(request)?;
    let file = &request.entry;
    if !is_test(file) {
        return Err(Diagnostic::error(file, "LIFE-78", "expected .test.ts or .test.tsx").into());
    }
    crate::parser_stack(file, || {
        let text = &request.modules[file];
        let arena = Allocator::default();
        let (_, src) = frontend::parse(file, text, &mut budget, &arena)?;
        let mut module = Module {
            file,
            text,
            references: Map::new(),
            functions: Map::new(),
            patterns: Map::new(),
            imports: Map::new(),
        };
        for st in &src.program.body {
            if let Statement::ImportDeclaration(d) = st {
                module.import(d, request, pattern_limits, &mut budget)?;
            }
        }
        let mut tests = vec![];
        for st in &src.program.body {
            if matches!(st, Statement::ImportDeclaration(_)) {
                continue;
            }
            let fail = || module.error(st.span(), "expected an exported test constant");
            let Statement::ExportNamedDeclaration(e) = st else {
                return Err(fail().into());
            };
            let Some(Declaration::VariableDeclaration(v)) = &e.declaration else {
                return Err(fail().into());
            };
            if v.kind != VariableDeclarationKind::Const {
                return Err(fail().into());
            }
            for d in &v.declarations {
                if let Some(annotation) = &d.type_annotation {
                    return Err(module
                        .error(annotation.span, "omit the test binding's type annotation")
                        .into());
                }
                if d.id.get_binding_identifier().is_none() {
                    return Err(fail().into());
                }
                tests.push(module.test(d.init.as_ref().ok_or_else(fail)?)?);
            }
        }
        if tests.is_empty() {
            return Err(module
                .error(Span::default(), "export at least one test")
                .into());
        }
        Ok(TestPlan {
            file: file.clone(),
            patterns: module.patterns,
            tests,
        })
    })?
}

/// Reads a test's local sources and shared system modules in patterns.
pub fn compile_test_file(path: impl AsRef<Path>) -> std::result::Result<TestPlan, Vec<Diagnostic>> {
    let path = path.as_ref();
    let entry = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_owned();
    let local = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .canonicalize()
        .map_err(|e| Diagnostic::error(&entry, "PLAN-3", e.to_string()))?;
    let workspace = local.ancestors().find(|p| p.ends_with("patterns"));
    let root = workspace.unwrap_or(&local);
    let shared = workspace.map(|p| {
        [
            p.join("system/cfc/trusted-surfaces"),
            p.join("system/fabrifile"),
        ]
    });
    let allowed = |path: &Path| {
        path.starts_with(&local)
            || shared
                .as_ref()
                .is_some_and(|dirs| dirs.iter().any(|dir| path.starts_with(dir)))
    };
    let prefix = local.strip_prefix(root).unwrap();
    let bundle_path = |path: &Path| {
        path.to_string_lossy()
            .replace(std::path::MAIN_SEPARATOR, "/")
    };
    let mut entry = bundle_path(&prefix.join(entry));
    let relative = |mut error: Diagnostic| {
        // The CLI resolves diagnostics relative to the test file.
        if let Ok(name) = Path::new(&error.file).strip_prefix(prefix) {
            error.file = bundle_path(name);
        } else if !error.file.is_empty() {
            error.file = format!(
                "{}{}",
                "../".repeat(prefix.components().count()),
                error.file
            );
        }
        error
    };
    let mut modules = frontend::collect_test_modules(&entry, |name| {
        let path = root.join(name);
        if !allowed(&path) {
            return Err(std::io::Error::other("outside test bundle"));
        }
        if !path.is_file() {
            return Ok(None);
        }
        let path = path.canonicalize()?;
        if !allowed(&path) {
            return Err(std::io::Error::other("outside test bundle"));
        }
        std::fs::read_to_string(path).map(Some)
    })
    .map_err(relative)?;
    frontend::collect_guest_files(root, &entry, &mut modules, allowed).map_err(relative)?;
    // Keep the source identity and deterministic lineage of standalone tests.
    let standalone = !prefix.as_os_str().is_empty()
        && modules
            .keys()
            .all(|name| Path::new(name).starts_with(prefix));
    let modules = if standalone {
        entry = bundle_path(Path::new(&entry).strip_prefix(prefix).unwrap());
        modules
            .into_iter()
            .map(|(key, value)| {
                (
                    bundle_path(Path::new(&key).strip_prefix(prefix).unwrap()),
                    value,
                )
            })
            .collect()
    } else {
        modules
    };
    compile_test_sources(entry, modules).map_err(|errors| {
        if standalone {
            errors
        } else {
            errors.into_iter().map(relative).collect()
        }
    })
}

#[derive(Default)]
pub(crate) struct Interface {
    inputs: Map<String, Shape>,
    outputs: Map<String, Shape>,
    rows: Map<usize, Shape>,
    exports: Vec<String>,
    types: Vec<String>,
}
impl Interface {
    pub(crate) fn capture(
        &mut self,
        state: &Fields,
        output: &Fields,
        selected: &str,
        graph: &Graph,
    ) -> Result<()> {
        let mut shapes = Shapes {
            pattern: &graph.request.entry,
            indices: Map::new(),
            rows: &mut self.rows,
        };
        self.inputs = state
            .iter()
            .map(|(name, f)| {
                // A test supplies the initial value. The host constructs
                // the writable reference to its stored column.
                let ty = match &f.ty {
                    Ty::Writable(value) => shapes.lower(value),
                    other => shapes.lower(other),
                };
                let optional = f.default
                    || f.attributes
                        .iter()
                        .any(|(a, _)| a == "Default" || a == "Wish");
                (
                    name.clone(),
                    if optional {
                        Shape::Optional(Box::new(ty))
                    } else {
                        ty
                    },
                )
            })
            .collect();
        self.outputs = output
            .iter()
            .map(|(k, f)| (k.clone(), shapes.lower(&f.ty)))
            .collect();
        let file = &graph.request.entry;
        for (name, origin) in &graph.exports[file].names {
            self.types.push(name.clone());
            if let frontend::Origin::Local(module, id) = origin
                && let Some(Expression::CallExpression(c)) =
                    graph.initializer(&(module.clone(), *id))
                && selected
                    == format!(
                        "{}#{}",
                        if module == file { "entry" } else { module },
                        graph.declaration(module, c)
                    )
            {
                self.exports.push(name.clone());
            }
        }
        if selected == "entry#default" {
            self.exports.push("default".into());
        }
        Ok(())
    }
}

struct Shapes<'a> {
    pattern: &'a str,
    indices: Map<crate::types::Key, usize>,
    rows: &'a mut Map<usize, Shape>,
}

impl Shapes<'_> {
    fn lower(&mut self, t: &Ty) -> Shape {
        let mut boxed = |t: &Ty| Box::new(self.lower(t));
        match t {
            Ty::String => Shape::String,
            Ty::Literal(t) => Shape::Literal(String::from_utf16_lossy(&t.to_utf16())),
            Ty::Number | Ty::Numeric(_) => Shape::Number,
            Ty::Bool | Ty::Boolean(_) => Shape::Bool,
            Ty::Int | Ty::IntLiteral(_) => Shape::Int,
            Ty::Undefined | Ty::Void => Shape::Undefined,
            Ty::Principal => Shape::Principal,
            Ty::Blob => Shape::Blob,
            Ty::Instance(_) => Shape::Instance,
            Ty::Verb(e) => Shape::Verb(boxed(e)),
            Ty::Optional(t) => Shape::Optional(boxed(t)),
            Ty::Array(e, _) => Shape::Array(boxed(e)),
            Ty::Record(fs) | Ty::Row(_, fs) => {
                let record = Shape::Record(
                    fs.iter()
                        .map(|(k, f)| (k.clone(), self.lower(&f.ty)))
                        .collect(),
                );
                // A recursive occurrence registers its nominal key before the
                // enclosing interface finishes lowering.
                if let Ty::Row(key, _) = t
                    && let Some(&index) = self.indices.get(key)
                {
                    self.rows.entry(index).or_insert_with(|| record.clone());
                }
                record
            }
            Ty::Ref(key) => {
                let next = self.indices.len();
                Shape::RowRef {
                    pattern: self.pattern.into(),
                    index: *self.indices.entry(key.clone()).or_insert(next),
                }
            }
            Ty::Function(args, r, _) if args.len() == 1 => Shape::Query(boxed(&args[0]), boxed(r)),
            Ty::Union(ts) => Shape::Union(ts.iter().map(|t| self.lower(t)).collect()),
            _ => Shape::Opaque,
        }
    }
}

struct Module<'a> {
    file: &'a str,
    text: &'a str,
    references: Map<(String, String), Vec<String>>,
    functions: Map<String, String>,
    patterns: Map<String, Pattern>,
    imports: Map<String, String>,
}
impl Module<'_> {
    fn error(&self, span: Span, msg: impl Into<String>) -> Diagnostic {
        Diagnostic::at(self.file, self.text, span.start as usize, "LIFE-78", msg)
    }
    fn source(&self, span: Span) -> String {
        self.text[span.start as usize..span.end as usize].into()
    }
    fn import(
        &mut self,
        d: &ImportDeclaration,
        request: &CompileRequest,
        pattern_limits: crate::Limits,
        budget: &mut limits::Budget,
    ) -> std::result::Result<(), Vec<Diagnostic>> {
        use ImportDeclarationSpecifier::*;
        let spec = d.source.value.to_string();
        let fail = || {
            Diagnostic::at(
                self.file,
                self.text,
                d.span.start as usize,
                "LIFE-78",
                "import only patterns, their types, and named pattern-language/test functions",
            )
        };
        let Some(names) = d.specifiers.as_ref().filter(|s| !s.is_empty()) else {
            return Err(fail().into());
        };
        let mut interface = Interface::default();
        let path = if spec != MODULE {
            if !spec.starts_with('.') {
                return Err(fail().into());
            }
            let path = frontend::resolve(self.file, self.text, &spec, d.source.span.start, |p| {
                Ok(request.modules.contains_key(p))
            })?;
            if is_test(&path) {
                return Err(fail().into());
            }
            let mut modules =
                crate::collect_modules(&path, |p| Ok(request.modules.get(p).cloned()))?;
            if modules.keys().any(|name| is_test(name)) {
                return Err(fail().into());
            }
            let guests = frontend::guest_declarations(&path, &modules)?;
            modules.extend(
                request
                    .modules
                    .iter()
                    .filter(|(name, _)| {
                        !limits::valid_path(name) && guests.iter().any(|guest| guest.includes(name))
                    })
                    .map(|(k, v)| (k.clone(), v.clone())),
            );
            let req = CompileRequest {
                entry: path.clone(),
                modules,
                limits: pattern_limits,
                lock: None,
                edits: Default::default(),
                lock_mode: LockMode::InitWithLineage(commonfabric_core_ir::bundle::content_hash(
                    path.as_bytes(),
                )),
            };
            // Validation charged all source bytes to the file once. Count
            // each import's own bytes toward its independent limit, then
            // debit only the work of analysis from the remaining file budget.
            let mut local = limits::validate(&req)?;
            local.0 = local.0.min(budget.0);
            let before = local.0;
            let compiled =
                frontend::analyze_with(&req, &mut local, Stage::Emit, Some(&mut interface))?
                    .executable
                    .ok_or_else(fail)?;
            budget.charge(&path, before - local.0)?;
            // A named row and a record have the same structural fields, but
            // only an exported reference can supply a row's identity.
            use commonfabric_core_ir::plan::{RefKind, TypeDef, decode_executable};
            let plan = decode_executable(&compiled.plan_bytes).map_err(|_| fail())?;
            for verb in plan.interface.verbs.values() {
                let name = String::from_utf16_lossy(&verb.name.current.to_utf16());
                let Some(Shape::Verb(event)) = interface.outputs.get(&name) else {
                    continue;
                };
                if let (Shape::Record(names), TypeDef::Row { fields }) =
                    (&**event, &plan.types[verb.argument_row_type.0 as usize])
                {
                    for (field, ty) in names.keys().zip(fields.values()) {
                        if matches!(
                            plan.types[ty.ty.0 as usize],
                            TypeDef::Reference {
                                kind: RefKind::RowRef { .. }
                            }
                        ) {
                            self.references
                                .entry((path.clone(), name.clone()))
                                .or_default()
                                .push(field.clone());
                        }
                    }
                }
            }
            let lock = &compiled.updated_lock;
            use ScopeName::*;
            let mut tables = Map::from([
                (Relation, lock.relations.active.clone()),
                (Site, lock.derived_sites.active.clone()),
                (Handler, lock.handlers.active.clone()),
                (View, lock.views.active.clone()),
                (Template, lock.templates.active.clone()),
                (Export, lock.exports.active.clone()),
                (Policy, lock.policies.active.clone()),
            ]);
            tables.extend(
                lock.fields
                    .iter()
                    .map(|(&k, v)| (Field(k), v.active.clone())),
            );
            let sites = lock
                .derived_sites
                .active
                .iter()
                .map(|(k, &id)| Ok((id, lock.site_id(k).map_err(|_| fail())?)))
                .collect::<Result<_>>()?;
            let mut plans: Vec<_> = compiled
                .links
                .into_iter()
                .map(|l| Artifact {
                    root: l.root,
                    bytes: l.plan_bytes,
                    debug: l.debug_frame,
                })
                .collect();
            plans.push(Artifact {
                root: compiled.root,
                bytes: compiled.plan_bytes,
                debug: compiled.debug_frame,
            });
            self.patterns.insert(
                path.clone(),
                Pattern {
                    entry: path.clone(),
                    modules: req
                        .modules
                        .into_iter()
                        .map(commonfabric_core_ir::bundle::file_bytes)
                        .collect::<std::result::Result<_, _>>()
                        .map_err(|_| fail())?,
                    lock: lock.to_json().map_err(|_| fail())?.into_bytes(),
                    names: tables,
                    sites,
                    plans,
                    inputs: Shape::Record(interface.inputs),
                    outputs: interface.outputs,
                    rows: interface.rows,
                },
            );
            path
        } else {
            String::new()
        };
        for name in names {
            let (local, export, ty) = match name {
                ImportSpecifier(i) => (
                    i.local.name.to_string(),
                    i.imported.name().to_string(),
                    i.import_kind.is_type(),
                ),
                ImportDefaultSpecifier(i) => (i.local.name.to_string(), "default".into(), false),
                _ => return Err(fail().into()),
            };
            if ty || d.import_kind.is_type() {
                if !interface.types.contains(&export) {
                    return Err(fail().into());
                }
            } else if spec == MODULE && export == "controlTest" {
                self.functions.insert(local, "test".into());
            } else if spec == MODULE
                && matches!(
                    export.as_str(),
                    "test"
                        | "button"
                        | "field"
                        | CONTROL_FUNCTION
                        | "wait"
                        | "mock"
                        | "mockFile"
                        | "including"
                )
            {
                self.functions.insert(local, export);
            } else if interface.exports.contains(&export) {
                self.imports.insert(local, path.clone());
            } else {
                return Err(self
                    .error(
                        name.span(),
                        format!("unknown pattern or test function `{export}`"),
                    )
                    .into());
            }
        }
        Ok(())
    }
    fn function(&self, e: &Expression) -> Option<&str> {
        self.functions.get(id(e)?).map(String::as_str)
    }
    fn args<'a>(&self, c: &'a CallExpression<'a>, n: usize) -> Result<Vec<&'a Expression<'a>>> {
        if c.arguments.len() != n || c.optional || c.type_arguments.is_some() {
            return Err(self.error(c.span, format!("expected {n} arguments")));
        }
        c.arguments
            .iter()
            .map(|a| {
                a.as_expression()
                    .ok_or_else(|| self.error(a.span(), "expected argument"))
            })
            .collect()
    }
    fn string(&self, e: &Expression) -> Result<String> {
        if let Expression::StringLiteral(s) = e {
            return Ok(s.value.to_string());
        }
        Err(self.error(e.span(), "expected a string literal"))
    }
    fn call<'a>(&self, e: &'a Expression<'a>) -> Result<&'a CallExpression<'a>> {
        if let Expression::CallExpression(c) = e {
            return Ok(c);
        }
        Err(self.error(e.span(), "expected a call"))
    }
}

fn id<'a>(e: &'a Expression) -> Option<&'a str> {
    if let Expression::Identifier(i) = e {
        Some(i.name.as_str())
    } else {
        None
    }
}

struct Context<'a> {
    module: &'a Module<'a>,
    actors: Map<String, usize>,
    instances: Map<String, usize>,
    test: Test,
}
