//! Ordered, source-addressable operations over the checker's resolved symbols.
//! Each invocation binds actuals before entering the helper. Branches keep
//! their continuations explicit so consumers can choose their own join.

use std::{collections::BTreeMap as Map, rc::Rc};

use serde::Serialize;

use crate::{
    Diagnostic,
    ast_lib::ast::*,
    places::Projection,
    resolve::{self, Body, Graph},
    spans::{GetSpan, Span},
    types::{Key, Ty, finite},
};

/// How many paths through a handler the explanation follows at once.
pub(crate) const MAX_PATHS: usize = 16;

/// Half-open byte range in the original module, before helper expansion.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct SourceRange {
    pub file: String,
    pub start: u32,
    pub end: u32,
}

impl SourceRange {
    pub(crate) fn new(file: &str, span: Span) -> Self {
        Self {
            file: file.into(),
            start: span.start,
            end: span.end,
        }
    }
}

/// A distinct call occurrence. The definition can be in a re-exported module.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Call {
    pub summary: usize,
    pub at: SourceRange,
    pub definition: SourceRange,
    pub arguments: Vec<SourceRange>,
}

/// The call indices run from the outermost call to the innermost.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Origin {
    pub at: SourceRange,
    pub calls: Vec<usize>,
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub enum Input {
    Projection(String),
    /// A scan may visit no rows. The order can affect the selected slot.
    Membership,
    Order,
    /// What the passes of a loop before the one on this path read.
    EarlierPasses,
    State(String),
    Event(Option<String>),
    Context(Option<String>),
}

#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Read {
    pub origin: Origin,
    pub input: Input,
}

/// A normal return can complete a batch containing earlier writes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Exit {
    End,
    Return(SourceRange),
    Fault(SourceRange),
}

/// The first construct or precision bound that prevents a complete account.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Residual {
    pub at: SourceRange,
    pub reason: &'static str,
}

pub(crate) enum Failure {
    Residual(Residual),
    Limit(Diagnostic),
}

impl From<Diagnostic> for Failure {
    fn from(error: Diagnostic) -> Self {
        Self::Limit(error)
    }
}

pub(crate) type Result<T> = std::result::Result<T, Failure>;

pub(crate) fn unsupported(file: &str, span: Span, reason: &'static str) -> Failure {
    Failure::Residual(Residual {
        at: SourceRange::new(file, span),
        reason,
    })
}

mod expressions;
mod statements;

pub(crate) type Place = Projection<Rc<str>>;
pub(crate) type Block = Vec<Step>;

/// The stack preserves source evaluation order. An expression pushes one
/// result and a statement leaves the stack at its original height.
pub(crate) struct Step {
    pub span: Span,
    pub op: Op,
}

pub(crate) enum Op {
    State,
    StateField(Rc<str>),
    Event(Option<Rc<str>>),
    Context(Option<Rc<str>>),
    Constant(Option<f64>),
    Bool(bool),
    Null,
    Absent,
    Load(Key),
    Bind(Key),
    Discard,
    Copy,
    Get(Place),
    Index(Place),
    /// The preceding operand selects a relation for a row mutation.
    CollectionTarget,
    Aggregate(Vec<Place>),
    Combine(&'static str),
    Scalar(usize),
    Present,
    Membership,
    SelectItem {
        find: bool,
    },
    CanFault,
    Branch {
        yes: Block,
        no: Block,
        select: bool,
    },
    Loop {
        test: Block,
        body: Block,
        update: Block,
        first: bool,
    },
    Each {
        key: Key,
        body: Block,
    },
    /// Runs `body` above the value that the cases of a `switch` test. A `break`
    /// ends it, and it takes that value from the stack.
    Switch {
        body: Block,
    },
    Break,
    Continue,
    Return,
    Fault,
    Write {
        field: Rc<str>,
        state: bool,
    },
    Method {
        name: Rc<str>,
        count: usize,
        effect: bool,
    },
    Invoke {
        summary: Rc<Summary>,
        arguments: Vec<Span>,
    },
}

/// Whether the method moves, replaces or removes elements of its array.
pub(crate) fn changes_array(method: &str) -> bool {
    matches!(
        method,
        "pop" | "shift" | "unshift" | "splice" | "reverse" | "fill" | "sort"
    )
}

/// A helper's symbols and operations are shared. Actual values, incoming
/// control, exits and mutations belong to the invocation.
pub(crate) struct Summary {
    pub id: usize,
    pub file: String,
    pub span: Span,
    pub params: Vec<Key>,
    pub captures: Vec<Key>,
    pub block: Block,
}

/// The checker interns a fresh function signature for each instantiation.
/// Keep its parameter vector alive to compare identities in constant time
/// even when the expanded type is exponentially larger than the source.
struct Instance {
    signature: Rc<Vec<Ty>>,
    summary: Rc<Summary>,
}

struct Builder<'g, 'a, 'b> {
    graph: &'g mut Graph<'a, 'b>,
    cache: Map<Key, Vec<Instance>>,
    active: Vec<Key>,
    next: usize,
    state: Option<Key>,
}

impl<'a> Builder<'_, 'a, '_> {
    fn charge(&mut self, work: usize) -> Result<()> {
        Ok(self.graph.budget.charge(&self.graph.request.entry, work)?)
    }

    fn binding(&mut self, file: &str, p: &BindingPattern) -> Result<Key> {
        self.charge(32 + file.len())?;
        let BindingPattern::BindingIdentifier(id) = p else {
            return Err(unsupported(file, p.span(), "binding pattern"));
        };
        let id = id
            .symbol_id
            .get()
            .ok_or_else(|| unsupported(file, p.span(), "binding pattern"))?;
        Ok((file.into(), id))
    }

    fn helper(
        &mut self,
        key: Key,
        signature: Rc<Vec<Ty>>,
        file: &str,
        span: Span,
    ) -> Result<Rc<Summary>> {
        if self.active.len() >= 8 || self.active.contains(&key) {
            return Err(unsupported(file, span, "helper depth or recursion"));
        }
        if let Some(uses) = self.cache.get(&key) {
            self.graph.budget.charge(file, uses.len())?;
            if let Some(hit) = uses.iter().find(|s| Rc::ptr_eq(&s.signature, &signature)) {
                return Ok(hit.summary.clone());
            }
        }
        let body = self
            .graph
            .helper(&key)
            .ok_or_else(|| unsupported(file, span, "helper body"))?;
        if body.params.rest.is_some() {
            return Err(unsupported(file, span, "rest parameter"));
        }
        self.charge(128 + 3 * key.0.len())?;
        let mut params = vec![];
        for p in &body.params.items {
            if p.initializer.is_some() || p.optional {
                return Err(unsupported(&key.0, p.span(), "default parameter"));
            }
            params.push(self.binding(&key.0, &p.pattern)?);
        }
        let captures = self.graph.captures(&key, body.body.span)?;
        self.charge(captures.len() * 32)?;
        self.active.push(key.clone());
        let mut block = vec![];
        if body.expression {
            let e = body
                .returned()
                .ok_or_else(|| unsupported(file, span, "helper return"))?;
            self.expr(&key.0, e, &mut block)?;
            block.push(Step {
                span: e.span(),
                op: Op::Return,
            });
        } else {
            for st in &body.body.statements {
                self.statement(&key.0, st, &mut block)?;
            }
        }
        self.active.pop();
        let summary = Rc::new(Summary {
            id: self.next,
            file: key.0.clone(),
            span: body.body.span,
            params,
            captures: captures.into_iter().collect(),
            block,
        });
        self.next += 1;
        self.cache.entry(key).or_default().push(Instance {
            signature,
            summary: summary.clone(),
        });
        Ok(summary)
    }
}

pub(crate) fn operations<'a>(
    graph: &mut Graph<'a, '_>,
    file: &str,
    body: Body<'a>,
) -> Result<Block> {
    let mut b = Builder {
        graph,
        cache: Map::new(),
        active: vec![],
        next: 0,
        state: None,
    };
    let mut out = vec![];
    for (i, p) in body.params.items.iter().enumerate() {
        if p.initializer.is_some() || p.optional || i > 2 {
            return Err(unsupported(file, p.span(), "handler parameter"));
        }
        if let BindingPattern::ObjectPattern(obj) = &p.pattern {
            if obj.rest.is_some() {
                return Err(unsupported(file, obj.span, "rest parameter"));
            }
            for prop in &obj.properties {
                let span = prop.span;
                b.charge(96 + span.size() as usize)?;
                let name: Rc<str> = prop
                    .key
                    .static_name()
                    .filter(|_| !prop.computed)
                    .ok_or_else(|| unsupported(file, span, "binding key"))?
                    .as_ref()
                    .into();
                if i == 1 {
                    out.push(Step {
                        span,
                        op: Op::StateField(name),
                    });
                } else {
                    out.push(Step {
                        span,
                        op: if i == 0 {
                            Op::Event(Some(name))
                        } else {
                            Op::Context(Some(name))
                        },
                    });
                }
                out.push(Step {
                    span,
                    op: Op::Bind(b.binding(file, &prop.value)?),
                });
            }
        } else {
            let span = p.span();
            out.push(Step {
                span,
                op: match i {
                    0 => Op::Event(None),
                    1 => Op::State,
                    _ => Op::Context(None),
                },
            });
            let key = b.binding(file, &p.pattern)?;
            if i == 1 {
                b.charge(file.len())?;
                b.state = Some(key.clone());
            }
            out.push(Step {
                span,
                op: Op::Bind(key),
            });
        }
    }
    for st in &body.body.statements {
        b.statement(file, st, &mut out)?;
    }
    Ok(out)
}
