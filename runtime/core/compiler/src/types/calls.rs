//! Call targets, callback contexts and the write effect of a checked body.
use super::*;
use crate::bytes::{is_utf8, options as byte_options};
use crate::resolve::Body;
use commonfabric_core_ir::http::{MAX_RESPONSE_HEADERS, refused_response_header};
type Args<'a> = [&'a Expression<'a>];
impl<'a> Checker<'a, '_> {
    /// The arguments of a call. A spread argument stands for its list.
    fn args(&mut self, args: &'a [Argument<'a>]) -> Vec<&'a Expression<'a>> {
        args.iter()
            .map(|a| match a {
                Argument::SpreadElement(spread) => {
                    let place = (self.file.clone(), spread.argument.span().start);
                    self.spreads.insert(place);
                    &spread.argument
                }
                a => a.to_expression(),
            })
            .collect()
    }
    fn spread(&self, e: &Expression) -> bool {
        self.spreads.contains(&(self.file.clone(), e.span().start))
    }
    fn no_spread(&self, args: &Args<'a>) -> Result<()> {
        match args.iter().find(|e| self.spread(e)) {
            Some(e) => Err(self.error(
                e.span(),
                "only `Math.min`, `Math.max` and `push` take a list as `...list`. Pass each \
                 argument here",
            )),
            None => Ok(()),
        }
    }

    pub(super) fn checked_collection(&mut self, ty: Ty, s: Span) -> Result<Ty> {
        ty.check_collection_key(|key| {
            self.key_rows
                .entry(key.clone())
                .or_insert_with(|| (self.file.clone(), s));
            true
        })
        .map_err(|msg| self.error(s, msg))?;
        Ok(ty)
    }

    pub(super) fn construct(
        &mut self,
        n: &'a NewExpression<'a>,
        expected: Option<&Ty>,
    ) -> Result<Ty> {
        let s = n.span;
        if let Expression::StaticMemberExpression(m) = &n.callee
            && let T::Builtin(owner) = self.expr(&m.object, None)?
            && owner == "Temporal"
            && let Some(kind) = Temporal::named(&m.property.name)
        {
            let args = self.args(&n.arguments);
            self.no_spread(&args)?;
            return self.temporal(kind, ".new", None, &args, s);
        }
        let Expression::Identifier(id) = &n.callee else {
            return Err(self.bad(s, "unsupported constructor"));
        };
        if self.symbol(id).is_some() {
            return Err(self.bad(s, "unsupported constructor"));
        }
        if id.name == "RegExp"
            && n.type_arguments.is_none()
            && (1..=2).contains(&n.arguments.len())
            && n.arguments
                .iter()
                .all(|a| matches!(a, Argument::StringLiteral(_)))
        {
            let text = |index: usize| match n.arguments.get(index) {
                Some(Argument::StringLiteral(text)) => text.value.as_str(),
                _ => "",
            };
            let regex = matches::Regex::new(text(0), text(1)).map_err(|why| self.error(s, why))?;
            return Ok(T::Regex(regex.into()));
        }
        if !matches!(
            id.name.as_str(),
            "Map" | "Set" | "Error" | "TextEncoder" | "TextDecoder"
        ) {
            return Err(self.bad(s, &format!("unsupported constructor {}", id.name)));
        }
        let args = self.args(&n.arguments);
        self.no_spread(&args)?;
        if matches!(id.name.as_str(), "TextEncoder" | "TextDecoder") {
            if let Some(types) = &n.type_arguments {
                let message = format!("{} takes no type argument", id.name);
                return Err(self.error(types.span, &message));
            }
            match args.as_slice() {
                [] => {}
                [label, options @ ..] if id.name == "TextDecoder" && options.len() < 2 => {
                    if !is_utf8(label) {
                        return Err(self.error(label.span(), "TextDecoder reads \"utf-8\" only"));
                    }
                    byte_options("TextDecoder", options.first().copied())
                        .map_err(|message| self.error(s, &message))?;
                }
                _ => return Err(self.error(s, "wrong constructor arity")),
            }
            return Ok(T::Builtin(id.name.to_string()));
        }
        let types = self.arguments(n.type_arguments.as_deref())?;
        // Map entries are pairs, even when both positions are printable scalars.
        let entries = match (id.name.as_str(), types.as_slice()) {
            ("Map", [key, value]) => {
                Some(T::Tuple(vec![key.clone(), value.clone()].into()).array())
            }
            _ => None,
        };
        let item = match args.as_slice() {
            [] => None,
            [a] if id.name == "Error" => {
                self.checked(a, &T::String)?;
                return Ok(T::record([("message", T::String)]));
            }
            [a] => Some(
                self.expr(a, entries.as_ref())?
                    .item()
                    .ok_or_else(|| self.error(s, "expected iterable"))?,
            ),
            _ => return Err(self.error(s, "wrong constructor arity")),
        };
        let result = match (id.name.as_str(), types.as_slice(), expected, &item) {
            ("Map", [k, v], _, _) => T::Map(k.clone().into(), v.clone().into()),
            ("Set", [t], _, _) => T::Set(t.clone().into()),
            ("Map", [], Some(t @ T::Map(..)), _) | ("Set", [], Some(t @ T::Set(_)), _) => t.clone(),
            ("Set", [], _, Some(t)) => T::Set(t.clone().into()),
            ("Map", [], _, Some(T::Tuple(ts))) if ts.len() == 2 => {
                T::Map(ts[0].clone().into(), ts[1].clone().into())
            }
            _ => return Err(self.bad(s, "write Map<K,V> or Set<T> type arguments")),
        };
        let result = self.checked_collection(result, s)?;
        if let (Some(a), Some(b)) = (item, result.item()) {
            self.require(&a, &b, s)?
        }
        Ok(result)
    }
    pub(super) fn call(
        &mut self,
        call: &'a CallExpression<'a>,
        expected: Option<&Ty>,
        event_binding: bool,
    ) -> Result<Ty> {
        let s = call.span;
        let args = self.args(&call.arguments);
        // Recognize only complete calls on the global `Date`. No host
        // object enters the value language.
        if call.type_arguments.is_none()
            && !call.optional
            && let Expression::StaticMemberExpression(m) = call.callee.get_inner_expression()
            && !m.optional
        {
            let date = match (
                m.object.get_inner_expression(),
                m.property.name.as_str(),
                args.as_slice(),
            ) {
                (Expression::Identifier(id), "now", [])
                    if id.name == "Date" && self.symbol(id).is_none() =>
                {
                    let key = (self.file.clone(), s.start, s.end);
                    self.facts
                        .calls
                        .insert(key, (call, T::Builtin("Date.now".into()), vec![]));
                    return Ok(T::Number);
                }
                (Expression::Identifier(id), "parse", [iso])
                    if id.name == "Date" && self.symbol(id).is_none() =>
                {
                    Some(("parse", *iso, T::String, T::Number))
                }
                (Expression::NewExpression(n), "toISOString", [])
                    if n.type_arguments.is_none()
                        && matches!(&n.callee,Expression::Identifier(id) if id.name=="Date" && self.symbol(id).is_none())
                        && n.arguments.len() == 1 =>
                {
                    n.arguments[0]
                        .as_expression()
                        .map(|ms| ("toISOString", ms, T::Number, T::String))
                }
                _ => None,
            };
            if let Some((function, arg, input, result)) = date {
                self.no_spread(&args)?;
                self.checked(arg, &input)?;
                let key = (self.file.clone(), s.start, s.end);
                let target = T::Method(
                    T::Builtin("Date".into()).into(),
                    m.property.name.to_string(),
                );
                self.facts.dates.insert(
                    key.clone(),
                    DateUse {
                        function: function.into(),
                        arguments: vec![arg],
                        parameters: vec![input],
                        result: result.clone(),
                    },
                );
                self.facts.calls.insert(key, (call, target, vec![]));
                return Ok(result);
            }
        }
        let mut callee = match self.optional_method(call)? {
            Some(callee) => callee,
            None => self.expr(&call.callee, None)?,
        };
        let outer = std::mem::take(&mut self.attributes);
        let mut ts = Vec::new();
        let mut decorated_result = false;
        if let Some(a) = &call.type_arguments {
            for (i, node) in a.params.iter().enumerate() {
                let before = self.attributes.len();
                let ty = if i == 0 && matches!(&callee, T::Author(n) if n == "handler") {
                    match self.outer_annotation(node)? {
                        T::RequiresOwner(event) => {
                            self.facts
                                .owner_handlers
                                .insert((self.file.clone(), s.start));
                            (*event).clone()
                        }
                        T::AdmitsSender(event) => {
                            self.facts
                                .sender_handlers
                                .insert((self.file.clone(), s.start));
                            (*event).clone()
                        }
                        ty => ty,
                    }
                } else {
                    self.annotation(node)?
                };
                decorated_result |= i != 0 && self.attributes.len() != before;
                self.save(node.span(), &ty)?;
                ts.push(ty);
            }
        }
        let mut attributes = std::mem::replace(&mut self.attributes, outer);
        let takes_list = match &callee {
            T::Method(owner, name) => match &**owner {
                T::Builtin(owner) => owner == "Math" && matches!(name.as_str(), "min" | "max"),
                T::Array(_, Mode::Mutable) => name == "push",
                _ => false,
            },
            _ => false,
        };
        if !takes_list {
            self.no_spread(&args)?;
        }
        if let T::Optional(target) = &callee
            && let T::Method(obj, n) = &**target
        {
            self.facts.calls.insert(
                (self.file.clone(), s.start, s.end),
                (call, (**target).clone(), vec![]),
            );
            let result = self.method(obj, n, call, &args, s, expected)?;
            if n == "map" && !result.placed_list() {
                return Err(self.error(
                    s,
                    "`?.` before a list can only make elements of a page. Write \
                     `(s.topic?.items ?? []).map(…)` for other values",
                ));
            }
            return Ok(result.optional());
        }
        if let T::Generic(k) = callee {
            callee = self.generic(k, &ts, &args, s)?
        } else if !ts.is_empty() && !matches!(callee, T::Author(_)) {
            return Err(self.error(s, "unexpected type arguments"));
        }
        if matches!(&callee, T::Author(n) if n == "pattern") {
            match ts.len() {
                0 => {
                    let ([cb] | [cb, _]) = args.as_slice() else {
                        return Err(self.bad(s, "expected one pattern function"));
                    };
                    let outer = std::mem::take(&mut self.attributes);
                    ts.push(self.pattern_input(cb)?);
                    attributes = std::mem::replace(&mut self.attributes, outer);
                }
                2 => {}
                _ => return Err(self.bad(s, "write both pattern type arguments or type the first parameter as PatternState<Input>")),
            }
        }
        if matches!(&callee, T::Author(n) if n == "once" || n == "agent") {
            if attributes
                .iter()
                .any(|(n, _)| !matches!(n.as_str(), "PerSpace" | "PerUser" | "MaxConfidentiality"))
            {
                return Err(self.error(s, "LANG-136 requires PerSpace or PerUser"));
            }
            self.facts
                .issue_attributes
                .insert((self.file.clone(), s.start), attributes.clone());
        }
        if !attributes.is_empty() && matches!(&callee, T::Author(n) if n=="pattern" || n=="handler")
        {
            if !decorated_result
                && matches!(&callee,T::Author(n) if n=="pattern")
                && attributes.iter().any(|(n, _)| n == "AllowListingSkip")
            {
                self.facts
                    .listing_permissions
                    .insert((self.file.clone(), s.start));
                attributes.retain(|(n, _)| n != "AllowListingSkip");
            }
            if attributes.is_empty() {
            } else if !decorated_result
                && let [attr] = attributes.as_slice()
                && matches!(&callee,T::Author(n) if (n=="pattern" && attr.0=="Confidential") || (n=="handler" && attr.0=="uiContract"))
            {
                self.facts
                    .record_policies
                    .insert((self.file.clone(), s.start), attr.clone());
            } else {
                self.facts
                    .decorated_records
                    .insert((self.file.clone(), s.start), attributes[0].0.clone());
            }
        }
        if let T::Method(owner, method) = &callee
            && method == "bind"
            && matches!(owner.as_ref(), T::Pattern(..))
            && let Some(member) = call.callee.as_member_expression()
            && let Expression::Identifier(id) = member.object().get_inner_expression()
        {
            self.application(s.start, id, None);
            // An optional field can take the reference too.
            if let Some(T::Pattern(i, o)) = expected.map(T::without_absence) {
                self.facts
                    .bound_contracts
                    .insert((self.file.clone(), s.start), ((*i).clone(), (*o).clone()));
            }
        }
        self.facts.calls.insert(
            (self.file.clone(), s.start, s.end),
            (call, callee.clone(), ts.clone()),
        );
        let args = args.as_slice();
        match (callee, args) {
            (T::Author(n), [root]) if n == "createSpace" && ts.is_empty() => {
                let T::Pattern(input, output) = self.expr(root, None)? else {
                    return Err(self.error(s, "createSpace expects a root pattern"));
                };
                let Expression::Identifier(id) = root.get_inner_expression() else {
                    return Err(self.error(s, "name the root pattern"));
                };
                self.require(
                    &T::Record(Default::default()),
                    &self.creation(&input, s)?,
                    s,
                )?;
                self.application(s.start, id, None);
                self.facts
                    .instance_args
                    .insert((self.file.clone(), s.start), (*output).clone());
                self.write(s);
                Ok(T::Instance(output))
            }
            (T::Author(n), _) => {
                let result = self.author(&n, &ts, args, s)?;
                if let T::Pattern(_, output) = &result
                    && ts.len() == 1
                {
                    ts.push((**output).clone());
                    self.facts.calls.insert(
                        (self.file.clone(), s.start, s.end),
                        (call, T::Author(n), ts),
                    );
                }
                Ok(result)
            }
            (T::Builtin(n), [x]) => {
                let t = if n == "Boolean" {
                    self.condition(x)?
                } else {
                    self.expr(x, None)?
                };
                match n.as_str() {
                    _ if t.present() == T::Opaque => Err(self.error(s, UNKNOWN)),
                    "Boolean" => Ok(T::Bool),
                    "Number" | "BigInt" | "String"
                        if matches!(t.wide(), T::Number | T::Bool | T::String | T::Int) =>
                    {
                        Ok(match n.as_str() {
                            "Number" => T::Number,
                            "BigInt" => T::Int,
                            _ => T::String,
                        })
                    }
                    "String" if t.string_enum() => Ok(T::String),
                    "String" if matches!(t, T::Principal) => {
                        Err(self.error(s, "use cf-principal to display a principal"))
                    }
                    _ => Err(self.error(s, "invalid scalar conversion")),
                }
            }
            (T::Function(ps, r, effect), _)
                if ps
                    .get(args.len()..)
                    .is_some_and(|rest| rest.iter().all(|p| matches!(p, T::Optional(_)))) =>
            {
                if args.len() < ps.len() {
                    self.leaves_out_optional(call, args.len(), s)?;
                }
                for (p, x) in ps.iter().zip(args) {
                    self.checked(x, p)?;
                }
                // Lowering refuses a cycle of helpers and names it.
                let recursive = matches!(
                    call.callee.get_inner_expression(),
                    Expression::Identifier(id)
                        if self.symbol(id).is_some_and(|k| self.defining.contains(&k))
                );
                if !recursive {
                    self.called(effect, s);
                }
                Ok((*r).clone())
            }
            (T::Verb(t), _) => {
                match args {
                    [] if matches!(*t, T::Void | T::Undefined) => {}
                    [x] => {
                        self.checked(x, &t)?;
                    }
                    _ => return Err(self.error(s, "expected one event")),
                }
                if event_binding {
                    return Ok(T::Verb(t));
                }
                self.facts.writes.insert((self.file.clone(), s.start));
                self.write(s);
                Ok(T::Void)
            }
            (T::Handler(event, state), [x]) => {
                self.checked(x, &state)?;
                Ok(T::Verb(event))
            }
            (T::Pattern(input, output), [x]) => {
                let arguments = self.instance_arguments(x, &input, s)?;
                let given = self.checked(x, &arguments)?;
                let given = given.fields().into_iter().flat_map(|f| f.keys().cloned());
                let given = given.collect();
                self.facts.given.insert((self.file.clone(), s.start), given);
                match call.callee.get_inner_expression() {
                    Expression::Identifier(id) => self.application(s.start, id, None),
                    Expression::StaticMemberExpression(m) => {
                        if let Expression::Identifier(id) = m.object.get_inner_expression() {
                            self.application(s.start, id, Some(m.property.name.as_str()));
                        }
                    }
                    _ => {}
                }
                Ok(T::Instance(output))
            }
            (T::Method(obj, n), _) => self.method(&obj, &n, call, args, s, expected),
            (T::Function(ps, ..), _) => {
                let needed = ps
                    .iter()
                    .rposition(|p| !matches!(p, T::Optional(_)))
                    .map_or(0, |last| last + 1);
                let takes = match ps.len() {
                    all if all == needed => format!("{all}"),
                    all => format!("{needed} to {all}"),
                };
                let given = args.len();
                Err(self.error(
                    s,
                    &format!("wrong number of arguments: the function takes {takes}, not {given}"),
                ))
            }
            _ => Err(self.error(s, "the target of the call is not callable")),
        }
    }

    /// Reads the options of a pattern. Their values are part of the plan, so
    /// they are written out where the pattern is declared.
    fn pattern_options(&mut self, options: &'a Expression<'a>, pattern: Span) -> Result<()> {
        let stated = match options.get_inner_expression() {
            Expression::ObjectExpression(object) => match object.properties.as_slice() {
                [ObjectPropertyKind::ObjectProperty(option)] => {
                    !option.computed
                        && option.key.is_specific_static_name("runtimeUpdates")
                        && matches!(
                            option.value.get_inner_expression(),
                            Expression::StringLiteral(value) if value.value == "never-relax"
                        )
                }
                _ => false,
            },
            _ => false,
        };
        if !stated {
            return Err(self.error(
                options.span(),
                "the only option of a pattern is `{ runtimeUpdates: \"never-relax\" }`",
            ));
        }
        self.facts
            .never_relax
            .insert((self.file.clone(), pattern.start));
        Ok(())
    }

    /// Refuses a call that leaves out a parameter without `?` and without a
    /// default, also if its type admits `undefined`, as TypeScript does.
    fn leaves_out_optional(
        &self,
        call: &'a CallExpression<'a>,
        given: usize,
        s: Span,
    ) -> Result<()> {
        let unknown = || {
            self.bad(
                s,
                "pass all arguments when the parameter declaration is unknown",
            )
        };
        let Expression::Identifier(id) = call.callee.get_inner_expression() else {
            return Err(unknown());
        };
        let mut origin = self.origin(id);
        let mut names = 0;
        let parameters = loop {
            names += 1;
            let Some(Origin::Local(file, symbol)) = origin else {
                return Err(unknown());
            };
            let source = &self.sources[file.as_str()];
            match source.decls.get(&symbol) {
                Some(AstKind::Function(function)) => break &function.params,
                // The annotation of a variable declares the parameters instead.
                Some(AstKind::VariableDeclarator(v)) if v.type_annotation.is_none() => {
                    match v.init.as_ref().map(Expression::get_inner_expression) {
                        Some(Expression::ArrowFunctionExpression(function)) => {
                            break &function.params;
                        }
                        Some(Expression::FunctionExpression(function)) => break &function.params,
                        // Another name of the function.
                        Some(Expression::Identifier(id)) if names < 32 => {
                            origin = self.origin_in(&file, id);
                        }
                        _ => return Err(unknown()),
                    }
                }
                _ => return Err(unknown()),
            }
        };
        let mut left_out = parameters.items.iter().skip(given);
        if left_out.all(|p| p.optional || p.initializer.is_some()) {
            return Ok(());
        }
        let message = "the call leaves out an argument whose parameter has no `?` and no default. \
                       Write `?` after the name of the parameter, or pass `undefined`";
        Err(self.error(s, message))
    }

    fn pattern_input(&mut self, cb: &'a Expression<'a>) -> Result<Ty> {
        let missing = || {
            self.bad(
                cb.span(),
                "type the first pattern parameter as PatternState<Input>",
            )
        };
        let params = match cb.get_inner_expression() {
            Expression::ArrowFunctionExpression(f) => &f.params,
            Expression::FunctionExpression(f) => &f.params,
            Expression::Identifier(id) => {
                let Some(Origin::Local(file, symbol)) = self.origin(id) else {
                    return Err(missing());
                };
                return self.at(&file, |c| match c.source().decls.get(&symbol).copied() {
                    Some(AstKind::Function(f)) => c.pattern_parameter(&f.params),
                    Some(AstKind::VariableDeclarator(v)) => c.pattern_input(
                        v.init
                            .as_ref()
                            .ok_or_else(|| c.bad(id.span, "missing initializer"))?,
                    ),
                    _ => Err(c.bad(id.span, "expected a pattern function")),
                });
            }
            _ => return Err(missing()),
        };
        self.pattern_parameter(params)
    }

    fn pattern_parameter(&mut self, params: &'a FormalParameters<'a>) -> Result<Ty> {
        if let Some(p) = params.items.first()
            && let Some(a) = &p.type_annotation
            && let TSType::TSTypeReference(r) = &a.type_annotation
            && matches!(self.type_name(&r.type_name), Some(Origin::Author(n)) if n == "PatternState")
            && let Some(args) = r.type_arguments.as_ref()
            && let [input] = args.params.as_slice()
        {
            return self.annotation(input);
        }
        Err(self.bad(
            params.span,
            "type the first pattern parameter as PatternState<Input>",
        ))
    }

    pub(super) fn creation(&self, t: &Ty, s: Span) -> Result<Ty> {
        if let T::Union(arms) = t {
            return Ok(T::Union(
                arms.iter()
                    .map(|arm| self.creation(arm, s))
                    .collect::<Result<Vec<_>>>()?
                    .into(),
            ));
        }
        let mut fs = t
            .fields()
            .ok_or_else(|| self.error(s, "expected a record"))?
            .clone();
        for f in fs.values_mut() {
            if f.default {
                f.ty = f.ty.clone().optional()
            }
        }
        Ok(T::Record(fs.into()))
    }

    /// The arguments of a new instance. A list input takes a stored
    /// collection of the same row type, or the first rows as plain records,
    /// which can leave out columns with a default (LANG-59, DATA-32).
    fn instance_arguments(
        &mut self,
        argument: &'a Expression<'a>,
        input: &Ty,
        s: Span,
    ) -> Result<Ty> {
        let mut input = self.creation(input, s)?;
        let (Expression::ObjectExpression(object), T::Record(fields)) =
            (argument.get_inner_expression(), &mut input)
        else {
            return Ok(input);
        };
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                continue;
            };
            let name = self.property_key(&property.key)?;
            let Some(T::Array(item, _)) = fields.get(&name).map(|field| field.ty.present()) else {
                continue;
            };
            // Type arguments of `pattern` name the plain record of a row.
            if !matches!(&*item, T::Row(..) | T::Record(_)) {
                continue;
            }
            let stored = self.path(&property.value).is_some()
                && matches!(self.expr(&property.value, None)?.present(),
                    T::Array(item, _) if matches!(&*item, T::Row(..) | T::Ref(_)));
            if !stored {
                // The declarations of the columns stay with the collection.
                let mut row = self.creation(&item, s)?;
                if let T::Record(columns) = &mut row {
                    for field in Rc::make_mut(columns).values_mut() {
                        *field = Field::new(field.ty.clone());
                    }
                }
                if let Expression::ArrayExpression(list) = property.value.get_inner_expression() {
                    for row_value in list.elements.iter().filter_map(|e| e.as_expression()) {
                        self.check_creation(row_value, &row)?;
                    }
                }
                let rows = T::Array(row.into(), Mode::Readonly);
                let field = Rc::make_mut(fields).get_mut(&name).unwrap();
                field.ty = match field.ty {
                    T::Optional(_) => rows.optional(),
                    _ => rows,
                };
            }
        }
        Ok(input)
    }

    /// Checks the exact set of writable columns and locates errors on the row
    /// argument when a binding separates it from the field initializers.
    fn check_creation(&mut self, arg: &'a Expression<'a>, expected: &Ty) -> Result<()> {
        let actual = self.expr(arg, Some(expected))?;
        // Lowering needs the checked argument even when an assertion wraps
        // the expression whose span normally indexes the type.
        let span = arg.span();
        if span != arg.get_inner_expression().span() {
            self.facts
                .expressions
                .insert((self.file.clone(), span.start, span.end), actual.clone());
        }
        let (Some(fields), Some(given)) = (expected.fields(), actual.fields()) else {
            return self.require(&actual, expected, span);
        };
        if let Some(name) = given.keys().find(|k| !fields.contains_key(*k)) {
            return Err(self.error(span, &format!("unexpected row field `{name}`")));
        }
        for (name, field) in fields.iter() {
            let problem = match given.get(name) {
                Some(v) if !self.assignable(&v.ty, &field.ty)? => "incompatible type for",
                None if !matches!(field.ty, T::Optional(_)) => "missing required",
                _ => continue,
            };
            return Err(self.error(span, &format!("{problem} row field `{name}`")));
        }
        Ok(())
    }

    fn callback(
        &mut self,
        e: &'a Expression<'a>,
        params: &[Ty],
        result: Option<Ty>,
    ) -> Result<(Ty, Option<(Effect, Span)>)> {
        let (ty, write) = match e.without_parentheses() {
            Expression::ArrowFunctionExpression(f) => self.arrow(f, params, result.clone())?,
            Expression::FunctionExpression(f) => self.function_with_write(f, params)?,
            _ => (self.expr(e, None)?, None),
        };
        let T::Function(ps, r, w) = ty else {
            return Err(self.error(e.span(), "expected a callback"));
        };
        if ps.len() > params.len() {
            return Err(self.error(e.span(), "too many callback parameters"));
        }
        for (t, p) in params.iter().zip(ps.iter()) {
            self.require(t, p, e.span())?
        }
        if let Some(t) = result {
            self.require(&r, &t, e.span())?
        }
        let write = write.unwrap_or((w, e.span()));
        Ok(((*r).clone(), (w != Effect::PURE).then_some(write)))
    }
    fn effect_error(&self, span: Span, message: impl Into<String>) -> Diagnostic {
        self.source().error(&self.file, span, "EFFECT-21", message)
    }

    /// The type of `get` in `response?.headers.get(name)`, of `at` in
    /// `text.match(regexp)?.at(1)`, and of `map` in `s.topic?.items.map(item)`,
    /// where `topic` is an instance. No other method can be called in an
    /// optional chain.
    fn optional_method(&mut self, call: &'a CallExpression<'a>) -> Result<Option<Ty>> {
        let Some(m) = call.callee.as_member_expression() else {
            return Ok(None);
        };
        let name = m.static_property_name();
        let first = crate::frontend::chain_links(m)[0];
        if !matches!(name, Some("get" | "at" | "map")) || !first.optional() {
            return Ok(None);
        }
        let lists = name == Some("map");
        if lists && !self.expr(first.object(), None)?.shows_instance() {
            return Ok(None);
        }
        let callee = self.chain(m)?;
        let known = matches!(&callee, T::Optional(method)
        if matches!(&**method, T::Method(owner, _)
            if lists && matches!(**owner, T::Array(..))
                || !lists && matches!(**owner, T::Headers(_) | T::Match(_))));
        if !known {
            return Ok(None);
        }
        self.save(m.span(), &callee)?;
        Ok(Some(callee))
    }

    fn header_error(&self, span: Span, message: impl Into<String>) -> Diagnostic {
        Diagnostic {
            rule: "EFFECT-75".into(),
            ..self.effect_error(span, message)
        }
    }

    fn non_repeatable(&self, span: Span, name: &str) -> Diagnostic {
        self.effect_error(
            span,
            format!(
                "A derived `{name}()` request requires both `repeatable` and `allow_demand` \
             to be true (D14). Issue mutating requests from a handler."
            ),
        )
    }

    fn invalid_fetch_method(&self, span: Span) -> Diagnostic {
        self.effect_error(span, "Use a literal `fetch()` method. Use GET in a derived expression or POST, PUT, DELETE, or PATCH in a handler.")
    }

    /// The type of the headers that a request asks for.
    fn response_headers(&mut self, e: &Expression) -> Result<Ty> {
        let Expression::ArrayExpression(names) = e.get_inner_expression() else {
            return Err(self.header_error(
                e.span(),
                "List the response headers in the request, as in `responseHeaders: [\"Link\"]`.",
            ));
        };
        if names.elements.len() > MAX_RESPONSE_HEADERS {
            return Err(self.header_error(
                e.span(),
                format!("A request can ask for at most {MAX_RESPONSE_HEADERS} response headers."),
            ));
        }
        let mut fields = Fields::new();
        let mut seen = Set::new();
        for name in &names.elements {
            let Some(Expression::StringLiteral(name)) =
                name.as_expression().map(|e| e.get_inner_expression())
            else {
                return Err(self.header_error(
                    name.span(),
                    "Write each response header as a literal name, such as `\"Link\"`.",
                ));
            };
            let lower = name.value.to_ascii_lowercase();
            if let Some(reason) = refused_response_header(&lower) {
                return Err(self.header_error(
                    name.span,
                    format!(
                        "A pattern cannot read the response header `{}`. {reason}",
                        name.value
                    ),
                ));
            }
            if !seen.insert(lower) {
                return Err(self.header_error(
                    name.span,
                    format!(
                        "The response header `{}` is listed twice. Case does not matter in \
                         the name of a header.",
                        name.value
                    ),
                ));
            }
            fields.insert(name.value.to_string(), Field::new(T::String.optional()));
        }
        Ok(T::Headers(fields.into()))
    }

    pub(super) fn mutation_error(&self, member: Span, obj: &Ty, name: &str) -> Diagnostic {
        let hint = match name {
            "sort" => " Use `.toSorted()` for a sorted copy.",
            "reverse" => " Use `.toReversed()` for a reversed copy.",
            "splice" => " Use `.toSpliced()` for an edited copy.",
            _ if matches!(obj, T::Array(..)) => {
                " Build a new array with `[...items, value]` or `.slice()`."
            }
            _ => "",
        };
        // A chained call can start several lines before its method.
        let source = self.source().program.source_text;
        let mut span = member;
        if let Some(prefix) = source.get(member.start as usize..member.end as usize)
            && let Some(before) = prefix.strip_suffix(name)
        {
            span.start += (before.len() - usize::from(before.ends_with('.'))) as u32;
        }
        let reason = match obj {
            T::Array(_, Mode::Readonly) => {
                "This array is read-only. Only mutate writable arrays from a handler."
            }
            T::Array(_, Mode::Collection)
                if !self.table.members["Collection"].contains_key(name) =>
            {
                "Views and derived expressions cannot mutate values. Use collection operations in a handler to change stored rows."
            }
            T::Array(_, Mode::Mutable) => {
                "Views and derived expressions cannot mutate values. Change a local array in a function at module scope, or state in a handler."
            }
            _ => {
                "Views and derived expressions cannot mutate values. Move the mutation to a handler."
            }
        };
        self.effect_error(
            span,
            format!("`.{name}()` mutates in place. {reason}{hint}"),
        )
    }

    fn derived_write(&self, effect: Effect, site: Span) -> Diagnostic {
        let local = || {
            self.error(
                site,
                "The body of a pattern cannot change a local value. Move the loop or \
                 assignment to a function at module scope that returns the result.",
            )
        };
        let call = self
            .facts
            .calls
            .get(&(self.file.clone(), site.start, site.end));
        if effect.has(Effect::SERVER) && !effect.has(Effect::STATE) {
            return match call {
                Some((_, T::Author(name), _)) => self.error(
                    site,
                    &format!(
                        "{name} runs only on the server. Call it in a handler, and store what \
                         the view shows."
                    ),
                ),
                _ => self.error(
                    site,
                    "A view or derived value cannot call a function that uses htmlToMarkdown or \
                     parseMail, which run only on the server. Move the call to a handler, and \
                     store the result.",
                ),
            };
        }
        let Some((call, target, _)) = call else {
            if !effect.has(Effect::STATE) {
                return local();
            }
            return self.error(
                site,
                "A view or derived value cannot write state. Move the write to a handler.",
            );
        };
        match target {
            T::Method(obj, name) => {
                self.mutation_error(call.callee.get_inner_expression().span(), obj, name)
            }
            T::Author(n) if n == "fetch" => self.effect_error(
                site,
                "A view or derived expression can only use `fetch()` with GET. \
                 Issue mutating requests from a handler.",
            ),
            T::Verb(_) => self.effect_error(
                site,
                "A view or derived expression cannot invoke a verb. Call it from a handler.",
            ),
            _ if !effect.has(Effect::STATE) => local(),
            _ => self.error(
                site,
                "A view or derived value cannot call a function that writes state, or that \
                 changes an array inside one of its parameters. Move the call to a handler, or \
                 pass that array as a parameter of its own.",
            ),
        }
    }

    fn author(&mut self, n: &str, ts: &[Ty], args: &Args<'a>, s: Span) -> Result<Ty> {
        Ok(match (n, ts, args) {
            ("guest", [contract], [files]) => {
                let declaration = crate::frontend::GuestDeclaration::parse(&self.file, files)?;
                let sections = contract
                    .fields()
                    .ok_or_else(|| self.error(s, "expected a guest contract"))?;
                for (name, section) in sections {
                    if !matches!(
                        name.as_str(),
                        "inputs" | "presence" | "verbs" | "self" | "participants"
                    ) || section.ty.fields().is_none()
                    {
                        return Err(self.error(s, "invalid guest contract section"));
                    }
                }
                let declaration = Rc::new(declaration);
                self.facts
                    .declarations
                    .insert((self.file.clone(), s.start), declaration.clone());
                T::Guest(declaration, contract.clone().into())
            }
            ("open", [] | [_], [target]) => {
                let key = (self.file.clone(), s.start, s.end);
                let Some(opened) = self.facts.handler_returns.get_mut(&key) else {
                    return Err(self.error(s, "return open directly from a handler"));
                };
                *opened = true;
                let t = self.expr(target, None)?;
                if !matches!(t, T::Instance(_) | T::Row(..) | T::Ref(_) | T::Record(_)) {
                    return Err(self.error(s, "open expects a row or instance"));
                }
                t
            }
            ("handler", [event, state], [cb]) => {
                let body = match cb.without_parentheses() {
                    Expression::ArrowFunctionExpression(f) => Some(Body::arrow(f)),
                    Expression::FunctionExpression(f) => Body::function(f),
                    _ => None,
                };
                let returned: Vec<_> = body
                    .map_or_else(Vec::new, Body::return_values)
                    .into_iter()
                    .map(|value| {
                        let span = value.get_inner_expression().span();
                        (self.file.clone(), span.start, span.end)
                    })
                    .collect();
                let nested =
                    !returned.is_empty() && body.is_some_and(|body| body.last_returned().is_none());
                for key in &returned {
                    self.facts.handler_returns.insert(key.clone(), false);
                }
                self.stored(event, s, "event")?;
                let context = self.named(Origin::Author("HandlerContext".into()), &[], s)?;
                let fields = self.state(state, s)?;
                if let Some(first) = body.and_then(|body| body.params.items.first()) {
                    for id in first.pattern.get_binding_identifiers() {
                        let key = self.key(id)?;
                        self.events.insert(key);
                    }
                }
                self.result_unused = true;
                let result = self.callback(cb, &[event.clone(), fields, context], None);
                self.result_unused = false;
                let (result, _) = result?;
                let mut opened = false;
                let mut plain = None;
                for key in returned {
                    if self.facts.handler_returns.remove(&key) == Some(true) {
                        opened = true;
                    } else if !matches!(
                        self.facts.expressions.get(&key),
                        Some(T::Undefined | T::Void)
                    ) {
                        plain = Some(Span::new(key.1, key.2));
                    }
                }
                if opened {
                    let target = match &result {
                        T::Optional(target) => &**target,
                        target => target,
                    };
                    if matches!(target, T::Union(_)) {
                        plain = plain.or(Some(s));
                    }
                    if let Some(span) = plain {
                        return Err(self.error(span, OPENS_ONE_TYPE));
                    }
                }
                if opened {
                    self.facts
                        .opened_handlers
                        .insert((self.file.clone(), s.start));
                } else if !matches!(result, T::Void | T::Undefined) && !handler_result(&result) {
                    return Err(self.error(s, "handler results must be plain data"));
                }
                if let Some(body) = body
                    && (nested
                        || self
                            .facts
                            .several_ends
                            .contains(&(self.file.clone(), body.body.span.start)))
                    && !matches!(result, T::Void | T::Undefined)
                {
                    self.facts
                        .handler_results
                        .insert((self.file.clone(), s.start), result);
                }
                T::Handler(
                    event.clone().into(),
                    T::Record(
                        state
                            .fields()
                            .ok_or_else(|| self.error(s, "expected state fields"))?
                            .clone()
                            .into(),
                    )
                    .into(),
                )
            }
            ("pattern", [input] | [input, _], [cb] | [cb, _]) => {
                if let [_, options] = args {
                    self.pattern_options(options, s)?;
                }
                let ctx = self.named(Origin::Author("PatternContext".into()), &[], s)?;
                let state = self.state(input, s)?;
                if let Some(output) = ts.get(1) {
                    self.stored(output, s, "output")?;
                }
                let expected = ts
                    .get(1)
                    .map(|t| {
                        t.fields()
                            .cloned()
                            .map(|f| T::Record(f.into()))
                            .ok_or_else(|| self.error(s, "expected pattern output record"))
                    })
                    .transpose()?;
                let (out, write) = self.callback(cb, &[state, ctx], expected)?;
                if let Some((effect, site)) = write {
                    return Err(self.derived_write(effect, site));
                }
                if out.fields().is_none() {
                    return Err(self.error(s, "expected pattern output record"));
                }
                self.stored(&out, s, "output")?;
                T::Pattern(
                    input.clone().into(),
                    if let Some(written) = ts.get(1)
                        && let Some(title) = out.fields().and_then(|fields| fields.get("[TITLE]"))
                    {
                        let mut fields = written
                            .fields()
                            .ok_or_else(|| self.error(s, "expected output fields"))?
                            .clone();
                        fields.insert("[TITLE]".into(), title.clone());
                        T::Record(fields.into())
                    } else {
                        ts.get(1).cloned().unwrap_or(out)
                    }
                    .into(),
                )
            }
            (
                "isReady" | "isUnavailable" | "isPending" | "isSyncing" | "isRefused"
                | "isObsolete" | "hasError" | "hasIntegrity",
                _,
                [x],
            ) => {
                self.expr(x, None)?;
                T::Bool
            }
            ("onInsert", [], [rows, handler]) => {
                let source = self.expr(rows, None)?;
                let T::Verb(event) = self.expr(handler, None)? else {
                    return Err(self.error(s, "bind the member handler to state"));
                };
                let Some(row) = source.item() else {
                    return Err(self.error(s, "expected members()"));
                };
                self.require(&row, &event, s)?;
                self.require(&event, &row, s)?;
                T::Void
            }
            ("time", [], [period]) => {
                self.expr(period, None)?;
                T::Number
            }
            ("present", [], [field]) => {
                let value = self.expr(field, None)?.present();
                let mut row = T::record([
                    ("own", T::Bool),
                    ("principal", T::Principal),
                    ("value", value),
                ]);
                if let T::Record(fields) = &mut row {
                    for field in Rc::make_mut(fields).values_mut() {
                        field.readonly = true;
                    }
                }
                T::Array(row.into(), Mode::Readonly)
            }
            ("space", [], []) => T::Builtin("space".into()),
            ("myRole" | "members", [], [] | [_]) => {
                if let [reference] = args
                    && !matches!(
                        self.expr(reference, None)?,
                        T::Instance(_) | T::Ref(_) | T::Row(..)
                    )
                {
                    return Err(self.error(s, &format!("{n} expects a row or instance reference")));
                }
                let role = self.union(
                    ["sender", "reader", "writer", "owner"]
                        .into_iter()
                        .map(|r| T::Literal(r.into()))
                        .collect(),
                    s,
                )?;
                if n == "myRole" {
                    role
                } else {
                    let mut row = T::record([
                        ("role", role),
                        ("subject", T::Principal.optional()),
                        ("group", T::String.optional()),
                    ]);
                    if let T::Record(fields) = &mut row {
                        for field in Rc::make_mut(fields).values_mut() {
                            field.readonly = true;
                        }
                    }
                    T::Array(row.into(), Mode::Readonly)
                }
            }
            ("principalOf", [], [value, kind]) => {
                self.expr(value, None)?;
                if !matches!(kind.get_inner_expression(), Expression::StringLiteral(l) if matches!(l.value.as_str(), "authored-by" | "authored-for" | "represents-principal"))
                {
                    return Err(self.error(
                        s,
                        "principalOf expects the literal authored-by, authored-for or represents-principal",
                    ));
                }
                T::Principal.optional()
            }
            ("listWithSkip", [], [x]) => {
                let t = self.expr(x, None)?;
                if !matches!(t, T::Array(..)) {
                    return Err(self.error(s, "expected a listing"));
                }
                t
            }
            ("requireIntegrity", [_], [x]) => {
                self.checked(x, &T::String)?;
                T::String
            }
            ("anchorsOf", [], [x]) => {
                self.checked(x, &T::Text)?;
                T::Map(T::String.into(), T::Number.into())
            }
            ("sha256", [], [x]) => {
                self.checked(x, &T::Bytes)?;
                T::Bytes
            }
            ("htmlToMarkdown", [], [x]) => {
                self.checked(x, &T::String)?;
                self.change(Effect::SERVER, s);
                T::String
            }
            ("parseMail", [], [x]) => {
                self.checked(x, &T::Bytes)?;
                self.change(Effect::SERVER, s);
                self.named(Origin::Author("Mail".into()), &[], s)?
            }
            ("toVector", [], [x]) => {
                self.checked(x, &T::Array(T::Number.into(), Mode::Readonly))?;
                T::Vector(T::Literal("numbers".into()).into())
            }
            ("decode", [T::Temporal(kind)], [x]) => {
                self.checked(x, &T::String)?;
                let result = decoded(T::Temporal(*kind));
                self.facts.dates.insert(
                    (self.file.clone(), s.start, s.end),
                    DateUse {
                        function: format!("{}_decode", kind.name()),
                        arguments: vec![x],
                        parameters: vec![T::String],
                        result: result.clone(),
                    },
                );
                result
            }
            ("decode", [ty], [x]) => {
                self.checked(x, &T::Opaque)?;
                if matches!(ty, T::Optional(_) | T::Undefined) || !json_input(ty) {
                    return Err(self.error(s, &format!("decode {JSON_TYPES}")));
                }
                decoded(plain(ty, &mut |_| ()))
            }
            ("decode", [], [_]) => {
                return Err(self.error(s, "write the type of the item, as in decode<Order>(item)"));
            }
            ("unavailable", _, [x]) => {
                let reasons = Self::reasons();
                let obj = self.checked(x, &reasons)?;
                let reason = self.member(obj, "reason", s)?;
                self.reason(&reason, s)?
            }
            ("once", [] | [_], [verb, event, ..]) if args.len() <= 3 => {
                let T::Verb(input) = self.expr(verb, None)? else {
                    return Err(self.error(s, "LANG-136 requires a verb reference"));
                };
                self.checked(event, &(*input).clone().optional())?;
                if let Some(key) = args.get(2) {
                    self.expr(key, None)?;
                }
                T::record([
                    ("error", T::String.optional()),
                    ("pending", T::Bool),
                    ("result", ts.first().cloned().unwrap_or(T::Bool).optional()),
                ])
            }
            ("agent", [result], [request]) => {
                let ty = self.expr(request, None)?;
                let t = if let T::Optional(t) = &ty { &**t } else { &ty };
                let fields = t
                    .fields()
                    .ok_or_else(|| self.error(s, "expected a request record"))?;
                let prompt = &fields
                    .get("prompt")
                    .ok_or_else(|| self.error(s, "agent requires a prompt"))?
                    .ty;
                let strings = T::Array(T::String.into(), Mode::Readonly);
                if !self.assignable(prompt, &T::String)? {
                    self.require(prompt, &strings, s)?;
                }
                for (name, field) in fields {
                    match name.as_str() {
                        "profile" => self.require(&field.ty, &T::String, s)?,
                        "tools" => self.require(&field.ty, &strings, s)?,
                        "progress" => self.require(&field.ty, &T::Bool, s)?,
                        "inputs" if field.ty.fields().is_some() => (),
                        "key" | "ceiling" | "prompt" => (),
                        _ => return Err(self.error(s, "invalid agent request field")),
                    }
                }
                if !decodable(result) {
                    return Err(self.error(s, "expected a JSON result"));
                }
                T::record([
                    ("error", T::String.optional()),
                    ("pending", T::Bool),
                    (
                        "progress",
                        T::record([
                            ("message", T::String),
                            ("sequence", T::Number),
                            ("time", T::Number),
                        ])
                        .optional(),
                    ),
                    ("result", result.clone().optional()),
                    (
                        "stopClass",
                        self.union(
                            commonfabric_core_ir::agent::AgentFailure::ALL
                                .into_iter()
                                .map(|c| T::Literal(c.name().into()))
                                .collect(),
                            s,
                        )?
                        .optional(),
                    ),
                ])
            }
            ("generateObject" | "fetchJson", [_], [x])
            | ("generateText" | "fetchText" | "fetch" | "llmDialog", [], [x]) => {
                let Expression::ObjectExpression(options) = x.get_inner_expression() else {
                    return Err(self.error(s, "expected a literal request"));
                };
                let mut method = "GET";
                let mut demand = true;
                let mut headers = T::Headers(Fields::new().into());
                for p in &options.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = p else {
                        return Err(self.error(s, "name each request field"));
                    };
                    match p.key.static_name().as_deref() {
                        Some("method") if n == "fetch" => {
                            let Expression::StringLiteral(m) = p.value.get_inner_expression()
                            else {
                                return Err(self.invalid_fetch_method(s));
                            };
                            method = m.value.as_str();
                        }
                        Some("responseHeaders") if n == "fetch" => {
                            headers = self.response_headers(&p.value)?;
                        }
                        Some("repeatable" | "allow_demand") => {
                            demand &= matches!(p.value.get_inner_expression(),Expression::BooleanLiteral(b) if b.value)
                        }
                        _ => {}
                    }
                }
                let reads = self.session_reads;
                let request = self.expr(x, None)?;
                if matches!(n, "generateText" | "generateObject")
                    && (self.session_guard || self.session_reads != reads)
                {
                    return Err(Diagnostic::at(
                        &self.file,
                        self.source().program.source_text,
                        s.start as usize,
                        "CLIENT-56",
                        format!(
                            "`{n}()` has no tab-only mode. {}",
                            Diagnostic::SESSION_REQUEST
                        ),
                    ));
                }
                if n == "llmDialog" {
                    return Ok(T::record([
                        (
                            crate::table::DIALOG_FIELDS[0],
                            T::record([
                                ("role", T::String),
                                ("state", T::String),
                                ("text", T::String),
                            ])
                            .array(),
                        ),
                        ("pending", T::Bool),
                        (
                            "addMessage",
                            T::Verb(T::record([("text", T::String)]).into()),
                        ),
                        ("stop", T::Verb(T::record([]).into())),
                        ("clear", T::Verb(T::record([]).into())),
                    ]));
                }
                let key = if n.starts_with("fetch") {
                    "url"
                } else {
                    "prompt"
                };
                let source = self.member(request.clone(), key, s)?;
                let wanted = if method == "GET" {
                    T::String.optional()
                } else {
                    T::String
                };
                self.require(&source, &wanted, s)?;
                if let Some(context) = request.fields().and_then(|fields| fields.get("context"))
                    && !decodable(&context.ty)
                {
                    return Err(self.error(s, "context requires plain JSON data"));
                }
                if method != "GET" {
                    if !matches!(method, "POST" | "PUT" | "DELETE" | "PATCH") {
                        return Err(self.invalid_fetch_method(s));
                    }
                    self.write(s);
                    return Ok(T::Void);
                }
                if !demand {
                    return Err(self.non_repeatable(s, n));
                }
                let data = if n == "fetch" {
                    T::record([
                        ("headers", headers),
                        ("ok", T::Bool),
                        ("status", T::Number),
                        ("text", T::String),
                    ])
                } else {
                    let data = ts.first().cloned().unwrap_or(T::String);
                    self.stored(&data, s, "model response")?;
                    data
                };
                if n != "fetch"
                    && ((n == "generateObject" && !matches!(data, T::Record(_) | T::Row(..)))
                        || !decodable(&data)
                        || matches!(data, T::Optional(_)))
                {
                    return Err(
                        self.error(s, "EFFECT-41 requires plain JSON data without references")
                    );
                }
                T::record([
                    ("error", T::String.optional()),
                    ("pending", T::Bool),
                    ("result", data.optional()),
                ])
            }
            ("embed", _, [x]) => {
                if let Expression::ObjectExpression(options) = x.get_inner_expression() {
                    for option in &options.properties {
                        if let ObjectPropertyKind::ObjectProperty(p) = option
                            && matches!(
                                p.key.static_name().as_deref(),
                                Some("repeatable" | "allow_demand")
                            )
                            && !matches!(p.value.get_inner_expression(), Expression::BooleanLiteral(b) if b.value)
                        {
                            return Err(self.non_repeatable(s, n));
                        }
                    }
                }
                let t = self.expr(x, None)?;
                self.require(
                    &t,
                    &T::record([("sink", T::String), ("text", T::String)]),
                    s,
                )?;
                let mut sink = self.member(t, "sink", s)?;
                if let Expression::ObjectExpression(o) = x.get_inner_expression() {
                    for p in &o.properties {
                        if let ObjectPropertyKind::ObjectProperty(p) = p
                            && p.key.static_name().as_deref() == Some("sink")
                            && let Expression::StringLiteral(l) = &p.value
                        {
                            sink = T::Literal(literal(l));
                        }
                    }
                }
                T::record([
                    ("pending", T::Bool),
                    ("result", T::Vector(sink.into()).optional()),
                    ("error", T::String.optional()),
                ])
            }
            ("searchText", _, [rows, q, options]) => {
                let row = self
                    .expr(rows, None)?
                    .item()
                    .ok_or_else(|| self.error(s, "expected search rows"))?;
                self.checked(q, &T::String)?;
                let opts = self.named(
                    Origin::Author("TextSearchOptions".into()),
                    std::slice::from_ref(&row),
                    s,
                )?;
                self.checked(options, &opts)?;
                self.named(Origin::Author("TextSearchResult".into()), &[row], s)?
                    .array()
            }
            ("nearest", _, [rows, key, target, ..]) if args.len() <= 4 => {
                let row = self
                    .expr(rows, None)?
                    .item()
                    .ok_or_else(|| self.error(s, "expected vector rows"))?;
                let (vector, _) = self.callback(key, std::slice::from_ref(&row), None)?;
                if !matches!(vector.present(), T::Vector(_)) {
                    return Err(self.error(s, "expected vector key"));
                }
                self.checked(target, &vector.optional())?;
                if let Some(options) = args.get(3) {
                    self.checked(
                        options,
                        &T::record([(
                            "metric",
                            T::Union(
                                vec![T::Literal("cosine".into()), T::Literal("euclidean".into())]
                                    .into(),
                            )
                            .optional(),
                        )]),
                    )?;
                }
                T::record([("row", row), ("distance", T::Number)]).array()
            }
            _ => return Err(self.bad(s, &format!("write the arguments and type arguments of {n}"))),
        })
    }
    fn method(
        &mut self,
        obj: &Ty,
        n: &str,
        call: &'a CallExpression<'a>,
        args: &Args<'a>,
        s: Span,
        expected: Option<&Ty>,
    ) -> Result<Ty> {
        if matches!(obj, T::Builtin(name) if name == "space") {
            match (n, args) {
                ("take", [subject]) | ("give", [subject, _]) => {
                    if !matches!(subject.get_inner_expression(), Expression::StringLiteral(l) if l.value == "everyone")
                    {
                        self.checked(subject, &T::Principal)?;
                    }
                    if let [_, role] = args
                        && matches!(subject.get_inner_expression(), Expression::StringLiteral(l) if l.value == "everyone")
                        && matches!(role.get_inner_expression(), Expression::StringLiteral(l) if l.value == "owner")
                    {
                        return Err(self.error(s, "everyone cannot be an owner"));
                    }
                    if let [_, role] = args
                        && !matches!(role.get_inner_expression(), Expression::StringLiteral(l) if matches!(l.value.as_str(), "reader" | "writer" | "owner"))
                    {
                        return Err(self.error(s, "give expects a literal role"));
                    }
                }
                ("delete" | "leave", []) => {}
                _ => return Err(self.error(s, "expected give, take, delete or leave on the space")),
            }
            self.facts.writes.insert((self.file.clone(), s.start));
            self.write(s);
            return Ok(T::Void);
        }
        let owner = match obj {
            T::Array(_, Mode::Collection) if self.table.members["Collection"].contains_key(n) => {
                "Collection"
            }
            T::Text if self.table.members["Text"].contains_key(n) => "Text",
            T::Writable(_) => "Writable",
            T::Pattern(..) => "PatternRef",
            _ => obj.owner(),
        };
        // `Object.assign({ ... }, patch)` changes a record that nothing else holds.
        let fresh = owner == "Object"
            && args.first().is_some_and(|x| {
                matches!(x.get_inner_expression(), Expression::ObjectExpression(_))
            });
        let writes =
            self.table.writes(owner, n) && !fresh && !matches!(obj, T::Map(..) | T::Set(_));
        if writes {
            self.facts.writes.insert((self.file.clone(), s.start));
        }
        if n == "map"
            && let [callback] = args
            && let Some(first) = self.first_of_each_group(call, callback)
        {
            let place = (self.file.clone(), first);
            // A change of the rows can take the last row of a group away. A
            // later round of a loop can find one that the first did not.
            let map = (self.file.clone(), s.start);
            if self.flow.effect.is_none() {
                self.first_rows.insert(place);
                self.facts.group_maps.insert(map);
            } else {
                self.first_rows.remove(&place);
                self.facts.group_maps.remove(&map);
            }
        }
        let result = match (obj, n, args) {
            (T::Text, "applyChanges", [changes]) => {
                self.checked(changes, &T::Array(T::text_change().into(), Mode::Readonly))?;
                T::Void
            }
            (T::Text, "anchor", [_] | [_, _]) | (T::Text, "range", [_, _] | [_, _, _]) => {
                for x in args {
                    self.checked(x, &T::Number)?;
                }
                if n == "anchor" {
                    T::record([("offset", T::Number)])
                } else {
                    T::record([("from", T::Number), ("to", T::Number)])
                }
            }
            (T::Writable(t), "get", []) => (**t).clone(),
            (T::String | T::Text | T::Literal(_), "match" | "matchAll" | "search", [regex]) => {
                let ty = self.expr(regex, None)?;
                self.matched(n, &ty, regex.span())?
            }
            (T::Regex(_), "exec", [text]) => {
                self.checked(text, &T::String)?;
                self.matched(n, obj, s)?
            }
            (T::Match(groups), "at", [index]) => {
                let ty = self.expr(index, None)?;
                self.match_text(groups, &ty, index.span())?
            }
            (T::String | T::Text | T::Literal(_), "split" | "replaceAll", [pattern, ..]) => {
                let result = self.standard(obj, n, args, s, expected)?;
                match self.checked_type(pattern) {
                    Some(T::Regex(regex)) if n == "split" && !regex.certain() => {
                        T::String.optional().array()
                    }
                    Some(T::Regex(regex)) if n == "replaceAll" && !regex.global => {
                        return Err(self.error(
                            pattern.span(),
                            "`replaceAll` needs a regular expression with the flag g, such as /a/g",
                        ));
                    }
                    _ => result,
                }
            }
            (T::Temporal(kind), _, _) => {
                let receiver = call.callee.as_member_expression().map(|m| m.object());
                self.temporal(*kind, n, receiver, args, s)?
            }
            (T::Constructor(kind), _, _) => {
                self.temporal(*kind, &format!(".{n}"), None, args, s)?
            }
            (T::Headers(fields), "get", [name]) => {
                let ty = self.expr(name, None)?;
                let field = match &ty {
                    T::Literal(name) => fields.get(&String::from_utf16_lossy(&name.to_utf16())),
                    _ => None,
                };
                let Some(field) = field else {
                    let names: Vec<_> = fields.keys().map(|name| format!("\"{name}\"")).collect();
                    return Err(self.header_error(
                        name.span(),
                        format!(
                            "`headers.get` takes a literal name from the `responseHeaders` of \
                             the request, written the same way. This request lists {}.",
                            if names.is_empty() {
                                "none".into()
                            } else {
                                names.join(", ")
                            }
                        ),
                    ));
                };
                field.ty.clone()
            }
            (T::Writable(t), "set", [x]) => {
                self.checked(x, t)?;
                T::Void
            }
            (T::Pattern(i, o), "bind", [x]) => {
                let mut fs = i
                    .fields()
                    .ok_or_else(|| self.error(s, "expected inputs"))?
                    .clone();
                let mut partial = fs.clone();
                for f in partial.values_mut() {
                    f.ty = f.ty.clone().optional()
                }
                let bound = self.checked(x, &T::Record(partial.into()))?;
                for k in bound
                    .fields()
                    .ok_or_else(|| self.error(s, "expected binding record"))?
                    .keys()
                {
                    fs.remove(k);
                }
                T::Pattern(T::Record(fs.into()).into(), o.clone())
            }
            (T::Array(row, _), _, _) if owner == "Collection" => {
                if n != "push" && args.len() != if n == "remove" { 1 } else { 2 } {
                    return Err(self.error(s, "wrong collection method arity"));
                }
                for (i, x) in args.iter().enumerate() {
                    if n == "push"
                        || (i == 0
                            && n.starts_with("insert")
                            && matches!(x, Expression::ObjectExpression(_)))
                    {
                        let mut t = self.creation(row, s)?;
                        if let T::Record(fs) = &mut t {
                            Rc::make_mut(fs).retain(|_, f| !(f.default && f.readonly));
                        }
                        if n == "push" {
                            self.check_creation(x, &t)?;
                        } else {
                            self.checked(x, &t)?;
                        }
                    } else {
                        self.checked(x, row)?;
                    }
                }
                if n == "push" { T::Number } else { T::Void }
            }
            _ => self.standard(obj, n, args, s, expected)?,
        };
        if writes {
            let effect = match (obj, call.callee.as_member_expression()) {
                (T::Array(_, Mode::Mutable), Some(m)) => self.changed_array(m.object()),
                _ => Effect::STATE,
            };
            self.change(effect, s)
        }
        Ok(result)
    }
    // Signature tokens describe a positional argument, with '?' for an optional
    // suffix and '*' for a repeated one. The receiver supplies item and key types.
    fn standard(
        &mut self,
        obj: &Ty,
        n: &str,
        args: &Args<'a>,
        s: Span,
        expected: Option<&Ty>,
    ) -> Result<Ty> {
        let op = self
            .table
            .standard
            .get(obj.owner())
            .and_then(|m| m.get(n))
            .ok_or_else(|| self.error(s, "invalid member arguments"))?;
        let (params, result) = op
            .signature
            .split_once(':')
            .ok_or_else(|| self.bad(s, "invalid signature"))?;
        let mut item = match obj {
            T::Map(_, v) => Some((**v).clone()),
            _ => obj.item(),
        };
        let mut compared = item.as_ref();
        while let Some(T::Array(ty, _) | T::Optional(ty) | T::Nullable(ty)) = compared {
            compared = Some(ty);
        }
        if let Some(T::Temporal(kind)) = compared
            && matches!(obj, T::Array(..))
            && (matches!(n, "includes" | "indexOf" | "lastIndexOf" | "join")
                || matches!(n, "sort" | "toSorted") && args.is_empty())
        {
            return Err(self.error(s, &kind.in_array(n)));
        }
        obj.check_collection_key(|_| true)
            .map_err(|msg| self.error(s, msg))?;
        let key = match obj {
            T::Map(k, _) | T::Set(k) => (**k).clone(),
            _ => T::Number,
        };
        let mut mapped = None;
        let mut receiver = None;
        let mut tokens = params.chars().peekable();
        let mut pos = 0;
        while let Some(token) = tokens.next() {
            let suffix = tokens.next_if(|x| matches!(x, '?' | '*'));
            if pos >= args.len() && suffix.is_none() {
                return Err(self.error(s, "missing argument"));
            }
            while let Some(x) = args.get(pos) {
                let element = || {
                    item.clone()
                        .ok_or_else(|| self.bad(s, "unresolved element"))
                };
                match token {
                    'v' => {
                        if obj.owner() == "Object" && n == "assign" && pos == 1 {
                            let target = receiver
                                .as_ref()
                                .and_then(T::fields)
                                .ok_or_else(|| self.error(s, "expected a record target"))?;
                            let mut fields = target.clone();
                            fields.retain(|_, f| !f.readonly);
                            let entries = match x.get_inner_expression() {
                                Expression::ObjectExpression(o) => &o.properties[..],
                                _ => &[],
                            };
                            let given: Set<_> = entries
                                .iter()
                                .filter_map(|entry| match entry {
                                    ObjectPropertyKind::ObjectProperty(p) => p.key.static_name(),
                                    ObjectPropertyKind::SpreadProperty(_) => None,
                                })
                                .collect();
                            for (name, field) in &mut fields {
                                // An entry that the literal gives is assigned.
                                if !given.contains(name.as_str()) {
                                    field.ty = field.ty.clone().optional();
                                }
                            }
                            let patch = self.checked(x, &T::Record(fields.clone().into()))?;
                            if patch
                                .fields()
                                .is_none_or(|f| f.keys().any(|k| !fields.contains_key(k)))
                            {
                                return Err(self.error(
                                    x.span(),
                                    "patch contains an unknown or readonly field",
                                ));
                            }
                            pos += 1;
                            break;
                        }
                        let t = self.expr(x, None)?;
                        if obj.owner() == "JSON"
                            && n == "stringify"
                            && let T::Temporal(kind) = t.present()
                        {
                            return Err(self.error(s, &kind.text()));
                        }
                        if obj.owner() == "JSON" && n == "stringify" && !json_value(&t) {
                            return Err(self.error(
                                s,
                                "JSON.stringify requires plain data without rows or references. Copy the fields that you need into a record, such as ({ id: order.id }), and write bytes as text with toBase64(). Use cf-principal to display a principal",
                            ));
                        }
                        if obj.owner() == "JSON"
                            && n == "stringify"
                            && matches!(t, T::Optional(_) | T::Undefined)
                        {
                            return Err(self.error(
                                s,
                                "JSON.stringify has no text for an absent value. Narrow the value or use ?? before the call",
                            ));
                        }
                        if n == "from" {
                            item = Some(
                                t.item()
                                    .ok_or_else(|| self.error(s, "expected an iterable"))?,
                            )
                        }
                        if obj.owner() == "Object" && pos == 0 {
                            let fields =
                                t.fields().ok_or_else(|| self.error(s, "expected record"))?;
                            if matches!(n, "values" | "entries") {
                                // An absent field contributes nothing.
                                let mut values = fields.values().map(|f| f.ty.without_absence());
                                if let Some(first) = values.next() {
                                    let mut ty = first;
                                    for v in values {
                                        ty = self.join(ty, v, s)?
                                    }
                                    item = Some(ty);
                                }
                            }
                            receiver = Some(t);
                        }
                    }
                    'o' => {
                        byte_options(n, Some(*x)).map_err(|message| self.error(s, &message))?;
                    }
                    'N' => {
                        let ty = self.expr(x, None)?;
                        if ty.wide() != T::Number
                            && !matches!(ty, T::Optional(inner) if inner.wide() == T::Number)
                        {
                            return Err(
                                self.error(x.span(), "expected number or number | undefined")
                            );
                        }
                    }
                    'r' => {
                        let ty = self.expr(x, None)?;
                        if !ty.string_enum() && !matches!(ty.wide(), T::String | T::Regex(_)) {
                            return Err(
                                self.error(x.span(), "expected string or regular expression")
                            );
                        }
                    }
                    'c' => {
                        let v = element()?;
                        let t = self.expr(x, None)?;
                        self.require(&t.item().unwrap_or(t), &v, x.span())?
                    }
                    'f' => {
                        let value = element()?;
                        let mut ps = vec![value.clone(), T::Number, obj.clone()];
                        let target = match n {
                            "from" => {
                                ps.truncate(2);
                                None
                            }
                            "toSorted" | "sort" => {
                                ps = vec![value.clone(), value];
                                Some(T::Number)
                            }
                            "reduce" | "reduceRight" => {
                                let acc = if let Some(init) = args.get(1) {
                                    self.expr(init, None)?.wide()
                                } else {
                                    value
                                };
                                ps.insert(0, acc.clone());
                                Some(acc)
                            }
                            "some" | "every" | "find" | "findLast" | "findIndex"
                            | "findLastIndex" | "filter" => Some(T::Bool),
                            // The result is a new array, so no other reader
                            // sees it at the callback's own narrower type.
                            "map" => match expected.map(T::present) {
                                Some(T::Array(item, _)) => Some((*item).clone()),
                                _ => None,
                            },
                            _ => None,
                        };
                        let prior = self.for_each;
                        if n == "forEach"
                            && let Expression::ArrowFunctionExpression(a) = x
                        {
                            self.for_each = Some(a.body.span);
                        }
                        let prior_reducer = self.inline_reducer;
                        if matches!(n, "reduce" | "reduceRight")
                            && let Expression::ArrowFunctionExpression(a) = x.without_parentheses()
                        {
                            self.inline_reducer = Some(&a.body);
                        }
                        self.result_unused = n == "forEach";
                        let callback = self.callback(x, &ps, target);
                        self.result_unused = false;
                        self.inline_reducer = prior_reducer;
                        self.for_each = prior;
                        let (t, write) = callback?;
                        if let Some((effect, site)) = write {
                            if effect.has(Effect::STATE) {
                                self.facts
                                    .writes
                                    .insert((self.file.clone(), x.span().start));
                            }
                            if matches!(
                                x.without_parentheses(),
                                Expression::ArrowFunctionExpression(_)
                                    | Expression::FunctionExpression(_)
                            ) {
                                self.change(effect, site);
                                self.forget_changed(x.span());
                            } else {
                                self.called(effect, site);
                            }
                        }
                        mapped = Some(t);
                    }
                    _ => {
                        let ty = match token {
                            't' => element()?,
                            'k' => key.clone(),
                            'n' if n == "toFixed" => T::Number.optional(),
                            'n' => T::Number,
                            'i' => T::Int,
                            's' => T::String,
                            'b' => T::Bytes,
                            'q' => T::Bool,
                            _ => return Err(self.bad(s, "invalid argument signature")),
                        };
                        if self.spread(x) {
                            let list = self.expr(x, Some(&ty.clone().array()))?;
                            let item = list
                                .item()
                                .ok_or_else(|| self.error(x.span(), "expected iterable"))?;
                            self.require(&item, &ty, x.span())?;
                        } else {
                            self.checked(x, &ty)?;
                        }
                    }
                }
                pos += 1;
                if suffix != Some('*') {
                    break;
                }
            }
        }
        if pos != args.len() {
            return Err(self.error(s, "extra argument"));
        }
        let elem = || {
            item.clone()
                .ok_or_else(|| self.bad(s, "write an element type"))
        };
        Ok(match result {
            "void" => T::Void,
            "string" => T::String,
            "string?" => T::String.optional(),
            "number" => T::Number,
            "number?" => T::Number.optional(),
            "boolean" => T::Bool,
            "bigint" => T::Int,
            "bytes" => T::Bytes,
            "item?" => elem()?.optional(),
            "strings" => T::String.array(),
            "array" | "values" => elem()?.array(),
            "keys" => key.array(),
            "entries" => T::Tuple(
                vec![
                    if obj.owner() == "Object" {
                        T::String
                    } else {
                        key
                    },
                    elem()?,
                ]
                .into(),
            )
            .array(),
            "self" => receiver.unwrap_or_else(|| obj.clone()),
            "mapped" => mapped.unwrap_or(elem()?).array(),
            "flatMapped" => {
                let m = mapped.ok_or_else(|| self.bad(s, "write the callback result"))?;
                m.item().unwrap_or(m).array()
            }
            "flat" => {
                let mut t = elem()?;
                let depth = match args {
                    [] => 1,
                    [Expression::NumericLiteral(x)] if x.value <= 128.0 => x.value as usize,
                    _ => return Err(self.bad(s, "write a constant depth")),
                };
                for _ in 0..depth {
                    if let T::Array(x, _) = t {
                        t = (*x).clone()
                    } else {
                        break;
                    }
                }
                t.array()
            }
            "acc" => mapped.ok_or_else(|| self.bad(s, "write the accumulator type"))?,
            "decoded" => {
                let decoded = expected
                    .cloned()
                    .ok_or_else(|| self.bad(s, "write the decoded type"))?;
                if !json_input(&decoded) {
                    return Err(self.error(s, &format!("JSON.parse {JSON_TYPES}")));
                }
                decoded
            }
            _ => return Err(self.bad(s, "unsupported operation result")),
        })
    }
    fn generic(&mut self, k: Key, ts: &[Ty], args: &Args<'a>, s: Span) -> Result<Ty> {
        let Some(AstKind::Function(f)) = self.sources[k.0.as_str()].decls.get(&k.1).copied() else {
            return Err(self.bad(s, "expected a generic function"));
        };
        let Some(params) = &f.type_parameters else {
            return Err(self.bad(s, "expected type parameters"));
        };
        let mut types = ts.to_vec();
        if types.is_empty() {
            let mut inferred = Map::new();
            // Infer non-callback arguments first so an unannotated arrow can
            // use a match from any position in the same call.
            for callbacks in [false, true] {
                for (p, x) in f.params.items.iter().zip(args) {
                    let Some(a) = &p.type_annotation else {
                        return Err(self.bad(s, "write parameter types"));
                    };
                    let arrow = matches!(x, Expression::ArrowFunctionExpression(_));
                    if callbacks != arrow {
                        continue;
                    }
                    let actual = if let (
                        Expression::ArrowFunctionExpression(cb),
                        TSType::TSFunctionType(sig),
                    ) = (x, &a.type_annotation)
                    {
                        let context = self.at(&k.0, |c| {
                            let prior = c.params.clone();
                            c.params.extend(inferred.clone());
                            let ps = c.parameters(&sig.params, &[]);
                            c.params = prior;
                            ps
                        })?;
                        self.arrow(cb, &context, None)?.0
                    } else {
                        self.expr(x, None)?.wide()
                    };
                    self.at(&k.0, |c| {
                        c.infer(&a.type_annotation, &actual, &mut inferred)
                    })?;
                }
            }
            for p in &params.params {
                let id = p
                    .name
                    .symbol_id
                    .get()
                    .ok_or_else(|| self.bad(s, "missing type parameter"))?;
                types.push(
                    inferred
                        .remove(&(k.0.clone(), id))
                        .ok_or_else(|| self.bad(s, "write explicit type arguments"))?,
                )
            }
        }
        self.instantiate(&k, f, params, types, s)
    }

    pub(super) fn instantiate(
        &mut self,
        k: &Key,
        f: &'a Function<'a>,
        params: &'a TSTypeParameterDeclaration<'a>,
        types: Vec<Ty>,
        s: Span,
    ) -> Result<Ty> {
        self.at(&k.0, |c| {
            if let Some(Generic { uses, .. }) = c.facts.generic.get(k) {
                c.budget.charge(&c.file, uses.len())?;
                if let Some(known) = uses.iter().find(|use_| use_.arguments == types) {
                    return Ok(known.signature.clone());
                }
            }
            c.budget.charge(&c.file, c.values.len() + c.params.len())?;
            let prior = c.params.clone();
            let values = c.values.clone();
            c.substitute(Some(params), &types, s)?;
            c.active.insert(k.clone());
            let selected = c.facts.take(&k.0, f.span);
            let ty = c.once(|c| c.function(f))?;
            c.params = prior;
            c.values = values;
            // Only a local alias can capture these parameters. Recursive
            // rows first expanded here still need their module declarations.
            c.budget.charge(&c.file, c.aliases.len())?;
            let decls = &c.sources[k.0.as_str()].decls;
            c.aliases.retain(|key, _| {
                if key.0 == k.0 && f.span.contains_inclusive(decls[&key.1].span()) {
                    c.alias_attributes.remove(key);
                    return false;
                }
                true
            });
            let work = c.facts.record(k, f.span, selected, types, ty.clone());
            c.budget.charge(&c.file, work)?;
            Ok(ty)
        })
    }
    fn infer(&mut self, p: &'a TSType<'a>, t: &Ty, out: &mut Map<Key, Ty>) -> Result<()> {
        self.step(|c| {
            match p {
                TSType::TSTypeReference(r) => {
                    if let TSTypeName::IdentifierReference(i) = &r.type_name
                        && let Some(k) = c.symbol(i)
                        && out.insert(k, t.clone()).is_some_and(|prev| prev != *t)
                    {
                        return Err(c.bad(p.span(), "conflicting matches; write type arguments"));
                    }
                }
                TSType::TSArrayType(a) => {
                    if let T::Array(x, _) = t {
                        c.infer(&a.element_type, x, out)?
                    }
                }
                TSType::TSTypeLiteral(l) => {
                    for prop in &l.members {
                        if let TSSignature::TSPropertySignature(f) = prop
                            && let Some(a) = &f.type_annotation
                            && let Some(v) = t
                                .fields()
                                .and_then(|fs| fs.get(f.key.static_name()?.as_ref()))
                        {
                            c.infer(&a.type_annotation, &v.ty, out)?
                        }
                    }
                }
                TSType::TSFunctionType(f) => {
                    if let T::Function(ps, r, _) = t {
                        for (p, t) in f.params.items.iter().zip(ps.iter()) {
                            if let Some(a) = &p.type_annotation {
                                c.infer(&a.type_annotation, t, out)?
                            }
                        }
                        c.infer(&f.return_type.type_annotation, r, out)?
                    }
                }
                _ => {}
            }
            Ok(())
        })
    }
}

/// Refuses a handler that opens a row and returns something else elsewhere.
pub(crate) const OPENS_ONE_TYPE: &str = "This handler returns `open(...)`. Every value that it \
     returns has to be a call of `open`, with rows of one list or instances of one type.";
/// The end of a message about a type that JSON text cannot hold.
const JSON_TYPES: &str = "reads booleans, numbers, strings, and arrays and records of them. Declare a type of these for the result";

/// The result of `decode` for a value of a type.
fn decoded(value: Ty) -> Ty {
    T::Union(
        vec![
            T::record([("status", T::Literal("fulfilled".into())), ("value", value)]),
            T::record([
                ("reason", T::String),
                ("status", T::Literal("rejected".into())),
            ]),
        ]
        .into(),
    )
}

/// Returns the type of a value that has copies of a row's fields, and no row.
/// A decoded value is one, and so is a list that another instance offers.
/// `each` can change a field of a record.
pub(crate) fn plain(t: &Ty, each: &mut dyn FnMut(&mut Field)) -> Ty {
    match t {
        T::Record(fields) | T::Row(_, fields) => {
            let mut fields = Fields::clone(fields);
            for field in fields.values_mut() {
                field.ty = plain(&field.ty, each);
                each(field);
            }
            T::Record(fields.into())
        }
        T::Tuple(items) => T::Tuple(
            items
                .iter()
                .map(|t| plain(t, each))
                .collect::<Vec<_>>()
                .into(),
        ),
        T::Union(items) => T::Union(
            items
                .iter()
                .map(|t| plain(t, each))
                .collect::<Vec<_>>()
                .into(),
        ),
        T::Array(t, mode) => T::Array(plain(t, each).into(), *mode),
        T::Optional(t) => plain(t, each).optional(),
        T::Nullable(t) => T::Nullable(plain(t, each).into()),
        t => t.clone(),
    }
}

// Decoding can construct a row. Stringifying one would expose its reference.
fn json_value(t: &Ty) -> bool {
    match t {
        // An absent field is left out. A `null` is written.
        T::Undefined | T::Null | T::Opaque => true,
        T::Record(fields) => fields
            .values()
            .all(|f| f.attributes.is_empty() && json_value(&f.ty)),
        T::Tuple(items) | T::Union(items) => items.iter().all(json_value),
        T::Optional(t) | T::Nullable(t) | T::Array(t, Mode::Mutable | Mode::Readonly) => {
            json_value(t)
        }
        _ => t.printable() && !matches!(t, T::Int | T::IntLiteral(_) | T::Text),
    }
}

/// Accepts each type whose values JSON can write, so a parsed value cannot
/// stand for a principal, a reference or a value with its own policy.
fn json_input(t: &Ty) -> bool {
    match t {
        T::Record(fields) | T::Row(_, fields) => fields
            .values()
            .all(|f| f.attributes.is_empty() && json_input(&f.ty)),
        T::Tuple(items) | T::Union(items) => items.iter().all(json_input),
        T::Null | T::Opaque => true,
        T::Optional(t) | T::Nullable(t) | T::Array(t, Mode::Mutable | Mode::Readonly) => {
            json_input(t)
        }
        _ => decodable(t) && !matches!(t, T::Array(..)),
    }
}

/// Accepts plain data. Unlike a model's answer, it can be one of several
/// records with a literal tag.
fn handler_result(t: &Ty) -> bool {
    match t {
        T::Union(items) => items.iter().all(handler_result),
        T::Record(fields) | T::Row(_, fields) => fields
            .values()
            .all(|f| f.attributes.is_empty() && handler_result(&f.ty)),
        T::Optional(t) | T::Nullable(t) | T::Array(t, _) => handler_result(t),
        _ => decodable(t),
    }
}

fn decodable(t: &Ty) -> bool {
    match t {
        T::Bool | T::Number | T::String | T::Literal(_) | T::Numeric(_) | T::Boolean(_) => true,
        T::Union(items) => t.printable() && items.iter().all(decodable),
        T::Record(fields) | T::Row(_, fields) => fields
            .values()
            .all(|f| f.attributes.is_empty() && decodable(&f.ty)),
        T::Optional(t) | T::Nullable(t) | T::Array(t, _) => decodable(t),
        _ => false,
    }
}
