//! Static module declarations from 04-label-representation.md §4.3.6.
//! Authoring tokens are lexical bindings. Lookalike data has no authority.

use super::*;
use commonfabric_core_ir::bundle::SourceManifest;
use serde_json::{Value, json};

const TRANSFORMED: &str = "https://commonfabric.org/cfc/atom/TransformedBy";
const BUILTIN: &str = "https://commonfabric.org/cfc/atom/Builtin";
const SEAL: &str = "cfc-custody-seal";

#[derive(Clone, Copy, PartialEq)]
pub(super) enum DeclarationKind {
    Rule,
    Set,
}

type Expr<'a> = &'a Expression<'a>;

/// Accepts exactly the requested static keys, once each, in any order.
fn fields<'a, const N: usize>(expr: Expr<'a>, names: [&str; N]) -> Option<[Expr<'a>; N]> {
    let Expression::ObjectExpression(obj) = expr.without_parentheses() else {
        return None;
    };
    if obj.properties.len() != N {
        return None;
    }
    let mut result = [None; N];
    for property in &obj.properties {
        let ObjectPropertyKind::ObjectProperty(p) = property else {
            return None;
        };
        if p.computed || p.method || p.shorthand || p.kind != PropertyKind::Init {
            return None;
        }
        let name = p.key.static_name()?;
        let index = names.iter().position(|&n| n == name)?;
        if result[index]
            .replace(p.value.without_parentheses())
            .is_some()
        {
            return None;
        }
    }
    Some(result.map(Option::unwrap))
}

fn string(expr: Expr<'_>) -> Option<String> {
    let Expression::StringLiteral(s) = expr.without_parentheses() else {
        return None;
    };
    String::from_utf16(&literal(s).to_utf16())
        .ok()
        .filter(|s| !s.is_empty())
}

fn single<'a>(expr: Expr<'a>) -> Option<Expr<'a>> {
    let Expression::ArrayExpression(a) = expr.without_parentheses() else {
        return None;
    };
    let [element] = a.elements.as_slice() else {
        return None;
    };
    element.as_expression()
}

fn call<'a>(expr: Expr<'a>) -> Option<&'a CallExpression<'a>> {
    let Expression::CallExpression(c) = expr.without_parentheses() else {
        return None;
    };
    (!c.optional && c.type_arguments.is_none()).then_some(c)
}

impl<'a> Checker<'a, '_> {
    fn policy_error(&self, at: Span, message: &str) -> Diagnostic {
        Diagnostic::at(
            &self.file,
            self.source().program.source_text,
            at.start as usize,
            "LANG-27",
            message,
        )
    }

    /// A re-export points back to the original declaration in the linked graph.
    pub(super) fn policy_reference(&mut self, r: &'a TSTypeReference<'a>) -> Result<Ty> {
        if let Some([TSType::TSTypeQuery(q)]) =
            r.type_arguments.as_ref().map(|a| a.params.as_slice())
            && q.type_arguments.is_none()
            && let TSTypeQueryExprName::IdentifierReference(id) = &q.expr_name
            && let Some(Origin::Local(file, symbol)) = self.origin(id)
        {
            let key = (file, symbol);
            if self.exchange.get(&key) == Some(&DeclarationKind::Set) {
                let name = &self.sources[key.0.as_str()].value_exports[&key.1][0];
                self.budget
                    .charge(&self.file, key.0.len() + name.len() + 32)?;
                let reference = crate::PolicyReference {
                    module: key.0.clone(),
                    symbol: name.clone(),
                    policy_digest: self.analysis[&key.0].exchange.policies[name].policy_digest,
                };
                self.analysis
                    .get_mut(&self.file)
                    .unwrap()
                    .exchange
                    .references
                    .insert(r.span.start, reference);
                return Ok(T::Policy(key));
            }
        }
        Err(self.policy_error(
            r.span,
            "expected `PolicyOf<typeof rules>` naming an exported rule set",
        ))
    }

    fn token(&self, expr: Expr<'a>, name: &str) -> bool {
        matches!(expr.without_parentheses(), Expression::Identifier(id)
            if self.symbol(id).is_some_and(|(_, s)| !self.source().type_only.contains(&s))
                && matches!(self.origin(id), Some(Origin::Author(n)) if n == name))
    }

    fn member_token(&self, expr: Expr<'a>, name: &str, field: &str) -> bool {
        matches!(expr.without_parentheses(), Expression::StaticMemberExpression(m)
            if !m.optional && m.property.name == field && self.token(&m.object, name))
    }

    /// An identity names one function or handler in this module under its own name.
    fn local_function(&self, name: &str) -> bool {
        let Some(Origin::Local(file, id)) = self.exports[&self.file].names.get(name) else {
            return false;
        };
        if file != &self.file || !self.unique_export(*id, name) {
            return false;
        }
        match self.source().decls.get(id) {
            Some(AstKind::Function(f)) => {
                f.body.is_some() && f.id.as_ref().is_some_and(|n| n.name == name)
            }
            Some(AstKind::VariableDeclarator(v))
                if self.source().constant.contains(id)
                    && v.id
                        .get_binding_identifier()
                        .is_some_and(|n| n.name == name) =>
            {
                match v.init.as_ref().map(Expression::without_parentheses) {
                    Some(
                        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_),
                    ) => true,
                    Some(Expression::CallExpression(c)) => self.token(&c.callee, "handler"),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn unique_export(&self, symbol: SymbolId, name: &str) -> bool {
        matches!(self.source().value_exports.get(&symbol).map(Vec::as_slice), Some([n]) if n == name)
    }

    /// Every witness retains its own identity and the complete nested precondition.
    fn transformed(&self, expr: Expr<'a>, depth: usize) -> Option<Value> {
        let (ty, identity, input) = if let Some([ty, identity, input]) =
            fields(expr, ["type", "identity", "inputWitness"])
        {
            (ty, identity, Some(input))
        } else {
            let [ty, identity] = fields(expr, ["type", "identity"])?;
            (ty, identity, None)
        };
        if string(ty)? != TRANSFORMED {
            return None;
        }
        let identity = if let Some([kind, module, symbol]) =
            fields(identity, ["kind", "moduleIdentity", "symbol"])
        {
            let name = string(symbol)?;
            if string(kind)? != "verified"
                || !self.member_token(module, "THIS_POLICY", "moduleIdentity")
                || !self.local_function(&name)
            {
                return None;
            }
            json!({"kind":"verified","moduleIdentity":{"thisPolicyField":"moduleIdentity"},"symbol":name})
        } else {
            let [kind, id] = fields(identity, ["kind", "builtinId"])?;
            if depth == 0 || string(kind)? != "builtin" || string(id)? != SEAL || input.is_some() {
                return None;
            }
            json!({"kind":"builtin","builtinId":SEAL})
        };
        let mut atom = json!({"type":TRANSFORMED,"identity":identity});
        if let Some(input) = input {
            if depth >= 3 {
                return None;
            }
            atom["inputWitness"] = self.transformed(input, depth + 1)?;
        }
        Some(atom)
    }

    fn variable_name(&self, expr: Expr<'a>) -> Option<String> {
        let c = call(expr)?;
        let [arg] = c.arguments.as_slice() else {
            return None;
        };
        self.token(&c.callee, "v").then_some(())?;
        string(arg.as_expression()?)
    }

    fn rule(&self, name: &str, expr: Expr<'a>) -> Option<Value> {
        let [applies, pre, post] = fields(expr, ["appliesTo", "pre", "post"])?;
        if !self.token(applies, "THIS_POLICY") {
            return None;
        }
        let [integrity] = fields(pre, ["integrity"])?;
        let guard = single(integrity)?;
        let (evidence, alternatives) = if let Some(role) = call(guard) {
            let [who, space, reader] = role.arguments.as_slice() else {
                return None;
            };
            if !self.member_token(&role.callee, "cfcPattern", "hasRole")
                || !self.member_token(space.as_expression()?, "THIS_POLICY", "subject")
                || string(reader.as_expression()?)? != "reader"
            {
                return None;
            }
            let variable = self.variable_name(who.as_expression()?)?;
            let [added] = fields(post, ["addAlternatives"])?;
            let user = call(single(added)?)?;
            let [subject] = user.arguments.as_slice() else {
                return None;
            };
            if !self.member_token(&user.callee, "cfcPattern", "user")
                || self.variable_name(subject.as_expression()?)? != variable
            {
                return None;
            }
            (
                json!({"type":"https://commonfabric.org/cfc/atom/HasRole","principal":{"var":variable},
                "space":{"thisPolicyField":"subject"},"role":"reader"}),
                vec![
                    json!({"type":"https://commonfabric.org/cfc/atom/User","subject":{"var":variable}}),
                ],
            )
        } else {
            let evidence = self.transformed(guard, 0)?;
            let alternatives = if let Some([drop]) = fields(post, ["dropClause"]) {
                if !matches!(drop, Expression::BooleanLiteral(b) if b.value) {
                    return None;
                }
                vec![]
            } else {
                let [added] = fields(post, ["addAlternatives"])?;
                let [ty, name] = fields(single(added)?, ["type", "name"])?;
                if string(ty)? != BUILTIN || string(name)? != SEAL {
                    return None;
                }
                vec![json!({"type":BUILTIN,"name":SEAL})]
            };
            (evidence, alternatives)
        };
        Some(json!({"name":name,
            "preCondition":{"confidentiality":[{"thisPolicy":true}],"integrity":[evidence]},
            "postCondition":{"confidentiality":alternatives,"integrity":[]}}))
    }

    /// Hashes only the defining source closure, independent of consumers and their locks.
    fn module_identity(&mut self) -> Result<String> {
        let mut modules = Map::new();
        for path in crate::lock::reachable(self.analysis, &self.file) {
            if path != AUTHORING_MODULE {
                let text = self.sources[path].program.source_text;
                self.budget.charge(&self.file, path.len() + text.len())?;
                modules.insert(path.to_owned(), text);
            }
        }
        let hash = SourceManifest::from_files(&self.file, &modules, None)
            .and_then(|m| m.hash())
            .map_err(|_| self.policy_error(Span::default(), "invalid policy module identity"))?;
        let hex: String = hash.0.iter().map(|b| format!("{b:02x}")).collect();
        Ok(format!("sha256:{hex}"))
    }

    /// Collects all local declarations before resolving ownership and imported references.
    pub(super) fn exchange_declarations(&mut self) -> Result<()> {
        let mut rules = Map::new();
        let mut sets = vec![];
        for (&symbol, node) in &self.sources[self.file.as_str()].decls {
            let AstKind::VariableDeclarator(v) = node else {
                continue;
            };
            let Some(Expression::CallExpression(c)) =
                v.init.as_ref().map(Expression::without_parentheses)
            else {
                continue;
            };
            let set = self.token(&c.callee, "exchangeRules");
            if !set && !self.token(&c.callee, "exchangeRule") {
                continue;
            }
            let name = v.id.get_binding_identifier().unwrap().name.as_str();
            if v.kind != VariableDeclarationKind::Const
                || !self.unique_export(symbol, name)
                || v.type_annotation.is_some()
                || c.optional
                || c.type_arguments.is_some()
            {
                return Err(self.policy_error(
                    v.span,
                    "use a uniquely exported module constant for each exchange declaration",
                ));
            }
            let arg = match c.arguments.as_slice() {
                [arg] => arg.as_expression(),
                _ => None,
            }
            .ok_or_else(|| self.policy_error(c.span, "expected one static argument"))?;
            self.exchange.insert(
                (self.file.clone(), symbol),
                if set {
                    DeclarationKind::Set
                } else {
                    DeclarationKind::Rule
                },
            );
            if set {
                sets.push((name, arg));
            } else {
                let rule = self.rule(name, arg).ok_or_else(|| {
                    self.policy_error(
                        arg.span(),
                        "invalid or unsupported exchange rule, evidence, or input witness",
                    )
                })?;
                if rule["preCondition"]["integrity"][0]["type"] == TRANSFORMED {
                    // The change that lets a server create this evidence
                    // removes the notice. A release before it, servers and
                    // browsers have to accept the evidence from each other.
                    let mut notice = self.policy_error(
                        arg.span(),
                        "No server gives `TransformedBy` evidence yet, so this rule never applies.",
                    );
                    notice.severity = crate::Severity::Notice;
                    self.facts.notices.push(notice);
                }
                rules.insert(symbol, (v.span, rule));
            }
        }
        if sets.is_empty() && rules.is_empty() {
            return Ok(());
        }
        let identity = self.module_identity()?;
        for (name, arg) in sets {
            let Expression::ArrayExpression(array) = arg.without_parentheses() else {
                return Err(self.policy_error(arg.span(), "expected a static array of local rules"));
            };
            if array.elements.is_empty() {
                return Err(self.policy_error(array.span, "empty exchange rule set"));
            }
            let mut selected = vec![];
            for element in &array.elements {
                let Some(Expression::Identifier(id)) = element.as_expression() else {
                    return Err(
                        self.policy_error(element.span(), "expected a direct rule identifier")
                    );
                };
                let (span, rule) = self
                    .symbol(id)
                    .and_then(|(_, symbol)| rules.remove(&symbol))
                    .ok_or_else(|| {
                        self.policy_error(id.span, "each rule needs exactly one local owner")
                    })?;
                if span.start > id.span.start {
                    return Err(self.policy_error(id.span, "declare each rule before its rule set"));
                }
                selected.push(rule);
            }
            let manifest = json!({"formatVersion":1,"moduleIdentity":identity,"symbol":name,
                "template":{"templateVersion":1,"exchangeRules":selected,
                    "dependencies":{"authorityOnly":[],"dataBearing":[]},"integrityRequirements":{}}});
            let policy_digest = portable(&manifest)
                .and_then(|m| m.digest())
                .ok_or_else(|| self.policy_error(arg.span(), "invalid exchange manifest"))?;
            self.analysis
                .get_mut(&self.file)
                .unwrap()
                .exchange
                .policies
                .insert(
                    name.to_owned(),
                    crate::PolicyManifest {
                        manifest,
                        policy_digest,
                    },
                );
        }
        if let Some((span, _)) = rules.values().next() {
            return Err(self.policy_error(*span, "each rule needs exactly one local owner"));
        }
        Ok(())
    }
}

/// Projects the checked declaration onto the closed wire grammar.
pub(crate) fn portable(manifest: &Value) -> Option<commonfabric_core_ir::plan::ModulePolicy> {
    use commonfabric_core_ir::plan::{ExchangeGuard, ExchangeRule, ModulePolicy, WitnessStep};
    let hash = manifest["moduleIdentity"]
        .as_str()?
        .strip_prefix("sha256:")?;
    if hash.len() != 64 || !hash.is_ascii() {
        return None;
    }
    let mut module = [0; 32];
    for (index, byte) in module.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hash[index * 2..index * 2 + 2], 16).ok()?;
    }
    let mut rules = Vec::new();
    for rule in manifest["template"]["exchangeRules"].as_array()? {
        let mut atom = &rule["preCondition"]["integrity"][0];
        let guard = if let Some(variable) = atom["principal"]["var"].as_str() {
            ExchangeGuard::Reader {
                variable: variable.into(),
            }
        } else {
            let mut chain = vec![];
            loop {
                let identity = &atom["identity"];
                chain.push(match identity["kind"].as_str()? {
                    "verified" => WitnessStep::Export {
                        symbol: identity["symbol"].as_str()?.into(),
                    },
                    "builtin" if identity["builtinId"] == SEAL => WitnessStep::CustodySeal,
                    _ => return None,
                });
                let Some(next) = atom.get("inputWitness") else {
                    break;
                };
                atom = next;
            }
            ExchangeGuard::Transformation {
                chain,
                to_seal: !rule["postCondition"]["confidentiality"]
                    .as_array()?
                    .is_empty(),
            }
        };
        rules.push(ExchangeRule {
            name: rule["name"].as_str()?.into(),
            guard,
        });
    }
    Some(ModulePolicy {
        module,
        symbol: manifest["symbol"].as_str()?.into(),
        rules,
    })
}
