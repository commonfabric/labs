//! Lexical call targets and closure environments over the checked module graph.

use crate::{
    Analysis, CompileRequest, Diagnostic,
    ast_lib::{AstKind, ast::*},
    frontend::Origin,
    limits::Budget,
    spans::{GetSpan, Span},
    types::{Facts, Key, Source, Ty},
};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) type Result<T> = std::result::Result<T, Diagnostic>;

/// A lexical binding and its constant projections, before alias substitution.
pub(crate) type Path = (Key, Vec<String>);

/// Both narrowing and checked bodies recognize the same constant field paths.
pub(crate) fn path(
    mut e: &Expression,
    resolve: impl FnOnce(&IdentifierReference) -> Option<Key>,
) -> Option<Path> {
    let mut names = vec![];
    while let Some(m) = e.as_member_expression() {
        let n = m.static_property_name()?;
        #[cfg(feature = "oxc-0-158")]
        let n = n.as_str()?;
        names.push(n.to_string());
        e = m.object();
    }
    let Expression::Identifier(id) = e else {
        return None;
    };
    names.reverse();
    Some((resolve(id)?, names))
}

pub(crate) struct Graph<'a, 'b> {
    pub request: &'b CompileRequest,
    pub sources: &'b BTreeMap<&'a str, Source<'a>>,
    pub facts: Facts<'a>,
    pub exports: &'b BTreeMap<String, crate::frontend::Exports>,
    pub analysis: &'b Analysis,
    pub budget: &'b mut Budget,
}

#[derive(Clone, Copy)]
pub(crate) struct Body<'a> {
    pub params: &'a FormalParameters<'a>,
    pub body: &'a FunctionBody<'a>,
    pub expression: bool,
}

impl<'a> Body<'a> {
    pub(crate) fn function(f: &'a Function<'a>) -> Option<Self> {
        Some(Self {
            params: &f.params,
            body: f.body.as_deref()?,
            expression: false,
        })
    }

    pub fn arrow(f: &'a ArrowFunctionExpression<'a>) -> Self {
        Self {
            params: &f.params,
            body: &f.body,
            expression: f.expression,
        }
    }

    pub fn returned(self) -> Option<&'a Expression<'a>> {
        match self.body.statements.last()? {
            Statement::ExpressionStatement(st) if self.expression => Some(&st.expression),
            Statement::ReturnStatement(st) => st.argument.as_ref(),
            _ => None,
        }
    }
}

impl<'a> Graph<'a, '_> {
    pub fn error(
        &self,
        file: &str,
        span: Span,
        rule: &str,
        message: impl Into<String>,
    ) -> Diagnostic {
        Diagnostic::at(
            file,
            self.sources[file].program.source_text,
            span.start as usize,
            rule,
            message,
        )
    }

    pub fn symbol(&self, file: &str, id: &IdentifierReference) -> Option<Key> {
        self.sources[file].symbol(file, id)
    }

    pub fn target(&self, file: &str, id: &IdentifierReference) -> Option<Key> {
        let key = self.symbol(file, id)?;
        match self.sources[file].origins.get(&key.1) {
            Some(Origin::Local(module, s)) => Some((module.clone(), *s)),
            _ => Some(key),
        }
    }

    pub fn author(&self, file: &str, span: Span, name: &str) -> bool {
        self.analysis[file]
            .references
            .iter()
            .any(|r| r.start == span.start && r.end == span.end && r.export == name)
    }

    pub fn initializer(&self, key: &Key) -> Option<&'a Expression<'a>> {
        let src = &self.sources[key.0.as_str()];
        if src.constant.contains(&key.1)
            && let AstKind::VariableDeclarator(v) = src.decls.get(&key.1)?
        {
            return v.init.as_ref().map(Expression::get_inner_expression);
        }
        None
    }

    pub fn helper(&self, key: &Key) -> Option<Body<'a>> {
        if let Some(AstKind::Function(f)) = self.sources[key.0.as_str()].decls.get(&key.1) {
            return Body::function(f);
        }
        match self.initializer(key)? {
            Expression::ArrowFunctionExpression(f) => Some(Body::arrow(f)),
            Expression::FunctionExpression(f) => Body::function(f),
            _ => None,
        }
    }

    /// Finds captured bindings by symbol, including those reached through
    /// nested helper calls. The caller selects only values in its environment.
    pub fn captures(&mut self, key: &Key, span: Span) -> Result<BTreeSet<Key>> {
        let mut seen = BTreeSet::new();
        let mut free = BTreeSet::new();
        let mut todo = vec![(key.clone(), span)];
        while let Some((key, span)) = todo.pop() {
            if !seen.insert(key.clone()) {
                continue;
            }
            let src = &self.sources[key.0.as_str()];
            for &s in src.refs.range(span.start..span.end).map(|(_, s)| s) {
                self.budget.charge(&key.0, key.0.len() + 1)?;
                let k = (key.0.clone(), s);
                if let Some(f) = self.helper(&k) {
                    todo.push((k.clone(), f.body.span))
                }
                free.insert(k);
            }
        }
        Ok(free)
    }

    /// Resolves a callback in its defining module, including a named re-export.
    pub fn resolved_callback(
        &self,
        file: &str,
        call: &'a CallExpression<'a>,
    ) -> Result<(String, Body<'a>)> {
        if let [arg] = call.arguments.as_slice()
            && let Some(Expression::Identifier(id)) =
                arg.as_expression().map(Expression::get_inner_expression)
            && let Some(key) = self.target(file, id)
            && let Some(body) = self.helper(&key)
        {
            return Ok((key.0, body));
        }
        Ok((file.into(), self.callback(file, call)?))
    }

    pub fn callback(&self, file: &str, call: &'a CallExpression<'a>) -> Result<Body<'a>> {
        if let [arg] = call.arguments.as_slice()
            && let Some(e) = arg.as_expression()
        {
            match e.get_inner_expression() {
                Expression::ArrowFunctionExpression(f) => return Ok(Body::arrow(f)),
                Expression::FunctionExpression(f) => {
                    if let Some(body) = Body::function(f) {
                        return Ok(body);
                    }
                }
                _ => {}
            }
        }
        Err(self.error(file, call.span, "PLAN-4", "use a single function callback"))
    }

    pub fn declaration(&self, file: &str, call: &CallExpression) -> String {
        self.sources[file]
            .decls
            .values()
            .find_map(|d| {
                if let AstKind::VariableDeclarator(v) = d
                    && v.init.as_ref()?.get_inner_expression().span() == call.span
                {
                    Some(v.id.get_binding_identifier()?.name.to_string())
                } else {
                    None
                }
            })
            .unwrap_or_else(|| "default".into())
    }

    pub fn checked(&self, file: &str, span: Span) -> Result<&Ty> {
        self.facts
            .expressions
            .get(&(file.into(), span.start, span.end))
            .ok_or_else(|| self.error(file, span, "PLAN-14", "missing checked expression type"))
    }

    pub fn operation(&self, file: &str, call: &CallExpression) -> Result<&Ty> {
        self.facts
            .calls
            .get(&(file.into(), call.span.start, call.span.end))
            .map(|(_, t, _)| t)
            .ok_or_else(|| self.error(file, call.span, "PLAN-4", "unresolved call target"))
    }

    pub fn writes(&self, file: &str, call: &CallExpression) -> bool {
        self.facts.writes.contains(&(file.into(), call.span.start))
    }
}
