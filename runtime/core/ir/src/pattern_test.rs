//! Native test instructions. Only the imported pattern artifacts have a wire encoding.

use crate::{identity::SiteId, plan::*};
use std::collections::BTreeMap as Map;

#[derive(Debug)]
pub struct TestPlan {
    pub file: String,
    pub patterns: Map<String, Pattern>,
    pub tests: Vec<Test>,
}

/// The initial save, with its active lock names and author-visible shapes.
#[derive(Debug)]
pub struct Pattern {
    pub entry: String,
    pub modules: Map<String, Vec<u8>>,
    pub lock: Vec<u8>,
    pub sites: Map<u32, SiteId>,
    pub names: Map<ScopeName, Map<String, u32>>,
    pub plans: Vec<Artifact>,
    pub inputs: Shape,
    pub outputs: Map<String, Shape>,
    pub rows: Map<usize, Shape>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ScopeName {
    Relation,
    Field(u32),
    Site,
    Handler,
    View,
    Template,
    Export,
    Policy,
}

#[derive(Debug)]
pub struct Artifact {
    pub root: String,
    pub bytes: Vec<u8>,
    pub debug: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    String,
    Number,
    Bool,
    Int,
    Principal,
    Blob,
    Undefined,
    Null,
    Literal(String),
    Optional(Box<Self>),
    Array(Box<Self>),
    Record(Map<String, Self>),
    RowRef { pattern: String, index: usize },
    Verb(Box<Self>),
    Query(Box<Self>, Box<Self>),
    Union(Vec<Self>),
    Instance,
    Opaque,
}

#[derive(Debug)]
pub struct Test {
    pub name: String,
    pub principals: Vec<(String, Role)>,
    pub instances: Vec<(String, Expr)>,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Owner,
    Writer,
    Reader,
    Sender,
    Stranger,
}

#[derive(Debug)]
pub struct Step {
    pub line: usize,
    pub column: usize,
    pub source: String,
    pub action: Action,
}

#[derive(Debug)]
pub enum Action {
    Wait(i64),
    Mock(String, Result<Reply, String>),
    Send(usize, Export, Expr, Outcome, Option<UiContract>),
    See(usize, Export, Option<Expr>, Expect),
    Activate(usize, Control, Activation),
}

#[derive(Debug)]
pub enum Outcome {
    Commit,
    Returns(Expect),
    Refused(String),
}

#[derive(Debug)]
pub enum Activation {
    Fill(Expr),
    /// A press at a place in the control, each coordinate from 0 to 1. Without
    /// one, as the keyboard does it.
    Press(Option<[f64; 2]>),
    Lacks,
}

#[derive(Debug)]
pub struct Control {
    pub instance: usize,
    pub role: String,
    pub name: String,
}

/// What a test sink answers. Only an HTTP answer has a status and headers.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub body: String,
    pub status: u16,
    /// Headers by their lowercase names.
    pub headers: Map<String, String>,
}

#[derive(Debug)]
pub struct Export {
    pub instance: usize,
    pub name: String,
}

#[derive(Debug)]
pub enum Expect {
    Value(Expr),
    Including(Expr),
    Predicate(String, Expr),
}

/// A closed expression with lexical slots for predicate and iteration arguments.
#[derive(Debug)]
pub enum Expr {
    Undefined,
    Null,
    Bool(bool),
    Number(Number),
    String(String),
    MockFile(String, String),
    Array(Vec<Self>),
    Record(Map<String, Self>),
    Read(Export, Option<Box<Self>>),
    Instance(usize),
    Slot(usize),
    Field(Box<Self>, String),
    Index(Box<Self>, Box<Self>),
    Binary(String, Box<Self>, Box<Self>),
    Unary(String, Box<Self>),
    If(Box<Self>, Box<Self>, Box<Self>),
    Iterate(String, Box<Self>, Box<Self>),
}
