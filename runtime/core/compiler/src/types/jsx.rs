//! Resolves pattern elements by declaration and controls by the row registry.
use super::*;
impl<'a> Checker<'a, '_> {
    pub(super) fn children(&mut self, children: &'a [JSXChild<'a>]) -> Result<()> {
        for child in children {
            match child {
                JSXChild::Text(_) => {}
                JSXChild::Element(x) => {
                    self.jsx(x)?;
                }
                JSXChild::Fragment(f) => self.step(|c| c.children(&f.children))?,
                JSXChild::ExpressionContainer(e) => {
                    let Some(x) = e.expression.as_expression() else {
                        continue;
                    };
                    self.place = Some(x.span());
                    let value = self.expr(x, None)?;
                    self.showable(x, &value)?;
                }
                JSXChild::Spread(x) => {
                    return Err(self.bad(x.span, "use an array expression as a child"));
                }
            }
        }
        Ok(())
    }

    /// Refuses a value for which a page would show nothing, and says what to
    /// write instead.
    pub(super) fn showable(&mut self, x: &'a Expression<'a>, value: &Ty) -> Result<()> {
        // It stands for a list without rows.
        if empty_list(x) {
            return Ok(());
        }
        let value = value.present();
        let mut inner = &value;
        while let T::Array(item, _) | T::Optional(item) | T::Nullable(item) | T::Available(item) =
            inner
        {
            inner = item;
        }
        if *inner == T::Opaque {
            return Err(self.error(x.span(), UNKNOWN));
        }
        if let T::Temporal(kind) = inner {
            return Err(self.error(x.span(), &kind.text()));
        }
        let inside = x.get_inner_expression();
        let mapped = matches!(inside, Expression::CallExpression(call)
            if call.callee.as_member_expression().and_then(|m| m.static_property_name())
                == Some("map"));
        if let T::Array(item, _) = &value
            && item.shows_instance()
            && mapped
        {
            let span = inside.span();
            let place = (self.file.clone(), span.start, span.end);
            self.facts.shown.insert(place);
            return Ok(());
        }
        if let Some(message) = unshown(&value, inner) {
            return Err(self.error(x.span(), message));
        }
        if matches!(inner, T::Principal | T::CurrentPrincipal) {
            return Err(self.error(x.span(), "use cf-principal to display a principal"));
        }
        Ok(())
    }

    /// Records static application targets by symbol, including namespace exports.
    pub(super) fn application(
        &mut self,
        start: u32,
        id: &IdentifierReference,
        member: Option<&str>,
    ) {
        let Some((file, symbol)) = self.symbol(id) else {
            return;
        };
        let mut origin = self
            .source()
            .origins
            .get(&symbol)
            .cloned()
            .unwrap_or(Origin::Local(file, symbol));
        if let Some(name) = member {
            let Origin::Namespace(path) = origin else {
                return;
            };
            let Some(target) = self.lookup(&path, name) else {
                return;
            };
            origin = target;
        }
        if let Origin::Local(module, symbol) = origin {
            self.facts
                .applications
                .insert((self.file.clone(), start), (module, symbol));
        }
    }

    fn component(&mut self, m: &'a JSXMemberExpression<'a>) -> Result<Ty> {
        self.step(|c| {
            let obj = match &m.object {
                JSXMemberExpressionObject::IdentifierReference(id) => c.identifier(id)?,
                JSXMemberExpressionObject::MemberExpression(x) => c.component(x)?,
                JSXMemberExpressionObject::ThisExpression(_) => {
                    return Err(c.bad(m.span, "expected a pattern reference"));
                }
            };
            c.member(obj, m.property.name.as_str(), m.span)
        })
    }
    pub(super) fn jsx(&mut self, x: &'a JSXElement<'a>) -> Result<Ty> {
        self.step(|c| c.element(x))
    }
    /// Named event interfaces and inline records lower to the same payload.
    /// Every field, including an optional one, requests data from the host.
    fn event_data(&mut self, sent: &Ty, read: &Ty, span: Span) -> Result<()> {
        let (Some(fields), Some(requested)) = (sent.fields(), read.fields()) else {
            return self.require(sent, read, span);
        };
        for (name, field) in requested {
            let Some(source) = fields.get(name) else {
                return Err(self.error(span, &format!("the event sends no {name}")));
            };
            let sometimes = matches!(source.ty, T::Optional(_));
            if sometimes && !matches!(field.ty, T::Optional(_)) {
                let message = format!("the event {}", not_always(name));
                return Err(self.error(span, &message));
            }
            if source.ty == T::Dropped {
                self.require(&source.ty, &field.ty, span)?;
                continue;
            }
            self.event_data(&source.ty.present(), &field.ty.present(), span)?;
        }
        Ok(())
    }

    /// Checks an arrow that takes the event, such as `(e) => send({ text: e.value })`.
    /// The host supplies each value that the arrow takes from the event, and the
    /// core computes the others from the row. Nothing computes with both, so an
    /// argument holds a value of the event unchanged (CLIENT-30).
    fn event_arrow(
        &mut self,
        arrow: &'a ArrowFunctionExpression<'a>,
        tag: &str,
        open: &JSXOpeningElement,
        sent: &Ty,
    ) -> Result<()> {
        let [parameter] = arrow.params.items.as_slice() else {
            return Err(self.error(arrow.span, "take only the event in this arrow"));
        };
        let fields = sent.fields().filter(|fields| !fields.is_empty());
        let Some(fields) = fields else {
            let named = self.sending_events(tag, open);
            return Err(self.error(
                parameter.span,
                &format!("This event sends no data, so use a parameterless event arrow. {named}"),
            ));
        };
        if arrow.params.rest.is_some() || parameter.initializer.is_some() || parameter.optional {
            return Err(self.error(parameter.span, "name the event without a default"));
        }
        if let Some(written) = &parameter.type_annotation {
            let read = self.annotation(&written.type_annotation)?;
            for name in read.fields().into_iter().flat_map(|fields| fields.keys()) {
                if !fields.contains_key(name) {
                    return Err(self.not_sent(name, sent, parameter.span));
                }
            }
        }
        let mut names = Map::new();
        self.event_names(&parameter.pattern, vec![], &mut names)?;
        let call = arrow
            .expression
            .then(|| crate::resolve::Body::arrow(arrow).returned())
            .flatten()
            .map(Expression::get_inner_expression);
        let Some(Expression::CallExpression(call)) = call else {
            return Err(self.error(arrow.body.span, "write one handler call in the event arrow"));
        };
        let uses = |c: &Self, span: Span| {
            let refs = &c.source().refs;
            let inside = refs.range(span.start..span.end);
            inside
                .filter(|(_, symbol)| names.contains_key(symbol))
                .count()
        };
        let mut arguments = vec![];
        for argument in &call.arguments {
            match argument {
                Argument::ObjectExpression(record) => {
                    for property in &record.properties {
                        if let ObjectPropertyKind::ObjectProperty(property) = property {
                            arguments.push(&property.value);
                        }
                    }
                }
                _ => arguments.extend(argument.as_expression()),
            }
        }
        let mut unchanged = 0;
        let mut sometimes = None;
        for value in arguments {
            let Some(path) = self.event_path(value, &names) else {
                continue;
            };
            let whole = || {
                self.error(
                    value.span(),
                    "Name each field that the handler takes, such as `{ text: e.value }`.",
                )
            };
            let [name, inner @ ..] = path.as_slice() else {
                return Err(whole());
            };
            let Some(field) = fields.get(name) else {
                return Err(self.not_sent(name, sent, value.span()));
            };
            // The host sends one level of names. It reads those in `detail` as
            // it reads the event's own, and sends `detail` itself only for the
            // sake of the one value in it.
            let several = field.ty.fields().is_some_and(|fields| fields.len() > 1);
            let host = match inner {
                [] if name == "detail" && several => return Err(whole()),
                [] => name,
                [inner] if name == "detail" && has_field(&field.ty, inner) => inner,
                _ => return Err(self.event_unchanged(value.span())),
            };
            if matches!(field.ty, T::Optional(_)) {
                sometimes = Some(name.clone());
            }
            let span = value.span();
            let place = (self.file.clone(), span.start, span.end);
            self.facts.event_values.insert(place, host.clone());
            unchanged += 1;
        }
        if uses(self, arrow.body.span) != unchanged {
            return Err(self.event_unchanged(call.span));
        }
        let (ty, _) = self
            .arrow(arrow, std::slice::from_ref(sent), None)
            .map_err(|mut error| {
                if let Some(name) = sometimes
                    && error.message.contains("Optional")
                {
                    error.message += &format!(". The event {}.", not_always(&name));
                }
                error
            })?;
        if matches!(&ty, T::Function(_, _, effect) if effect.has(Effect::SERVER)) {
            return Err(self.error(arrow.span, SERVER_ONLY));
        }
        Ok(())
    }

    /// The names that an event arrow gives to the event and to its fields, each
    /// with its place in the event.
    fn event_names(
        &self,
        pattern: &BindingPattern,
        path: Vec<String>,
        names: &mut Map<SymbolId, Vec<String>>,
    ) -> Result<()> {
        match pattern {
            BindingPattern::BindingIdentifier(id) => {
                names.insert(self.key(id)?.1, path);
                Ok(())
            }
            BindingPattern::ObjectPattern(object) if object.rest.is_none() => {
                for property in &object.properties {
                    let name = property.key.static_name().filter(|_| !property.computed);
                    let Some(name) = name else {
                        return Err(self.error(property.span, "name the field of the event"));
                    };
                    let mut path = path.clone();
                    path.push(name.into_owned());
                    self.event_names(&property.value, path, names)?;
                }
                Ok(())
            }
            _ => Err(self.error(
                pattern.span(),
                "name the event, or its fields without a default",
            )),
        }
    }

    /// The place in the event that `e` reads and nothing else.
    fn event_path(
        &self,
        e: &Expression,
        names: &Map<SymbolId, Vec<String>>,
    ) -> Option<Vec<String>> {
        match e.get_inner_expression() {
            Expression::Identifier(id) => names.get(&self.symbol(id)?.1).cloned(),
            Expression::StaticMemberExpression(member) if !member.optional => {
                let mut path = self.event_path(&member.object, names)?;
                path.push(member.property.name.to_string());
                Some(path)
            }
            _ => None,
        }
    }

    fn event_unchanged(&self, span: Span) -> Diagnostic {
        self.error(
            span,
            "An event arrow passes a value of the event unchanged, such as `{ text: e.value }`. \
             Compute with it in the handler.",
        )
    }

    fn not_sent(&self, name: &str, sent: &Ty, span: Span) -> Diagnostic {
        let fields = sent.fields().into_iter().flat_map(|fields| fields.keys());
        let fields: Vec<_> = fields.map(|field| format!("`e.{field}`")).collect();
        let fields = fields.join(", ");
        self.error(
            span,
            &format!("the event sends no {name}. An event arrow can use {fields}."),
        )
    }

    /// Names events that send data, of this element where it has any.
    fn sending_events(&self, tag: &str, open: &JSXOpeningElement) -> String {
        let component = self.table.components.get(tag);
        let attributes = component.into_iter().flat_map(|c| c.attributes.keys());
        let own: Vec<_> = attributes
            .filter(|name| {
                let sent = sent_data(tag, name, open);
                sent.fields().is_some_and(|fields| !fields.is_empty())
            })
            .map(|name| format!("`{name}`"))
            .collect();
        if own.is_empty() {
            "For example, `onChange` of an `<input>`, `oncf-send` of a `<cf-message-input>` and \
             `oncf-files` of a `<cf-file>` send data."
                .into()
        } else {
            format!("On `<{tag}>`, {} sends data.", own.join(" and "))
        }
    }

    // An event choice selects a binding, so its leaves need not take
    // the same payload. Each leaf is checked in its own narrowed scope.
    fn event_choices(
        &mut self,
        expr: &'a Expression<'a>,
        tag: &str,
        attribute: &str,
        open: &JSXOpeningElement,
    ) -> Result<usize> {
        self.step(|c| {
            let expr = expr.get_inner_expression();
            if let Expression::ConditionalExpression(branch) = expr {
                c.condition(&branch.test)?;
                let saved = c.flow.facts.clone();
                c.narrow(&branch.test, true)?;
                let yes = c.event_choices(&branch.consequent, tag, attribute, open)?;
                let yes_facts = std::mem::replace(&mut c.flow.facts, saved);
                c.narrow(&branch.test, false)?;
                let no = c.event_choices(&branch.alternate, tag, attribute, open)?;
                meet(&mut c.flow.facts, &yes_facts);
                return Ok(yes + no);
            }
            if let Expression::ArrowFunctionExpression(arrow) = expr
                && !arrow.params.items.is_empty()
            {
                let sent = sent_data(tag, attribute, open);
                c.event_arrow(arrow, tag, open, &sent)?;
                return Ok(1);
            }
            let ty = if let Expression::CallExpression(call) = expr {
                c.call(call, None, true)?
            } else {
                c.expr(expr, None)?
            };
            if let Expression::StaticMemberExpression(member) = expr
                && c.expr(&member.object, None)?
                    .fields()
                    .and_then(|fs| fs.get(member.property.name.as_str()))
                    .is_some_and(|field| {
                        field.attributes.iter().any(|(name, _)| name == "Presence")
                    })
            {
                let sent = sent_data(tag, attribute, open);
                // Presence lowers a scalar to "value" and a record to its
                // fields. Optional row references come from handlers only.
                let ty = ty.present();
                let expected = if let Some(fields) = ty.fields() {
                    let mut payload = fields.clone();
                    payload.retain(|_, field| {
                        !matches!(&field.ty, T::Optional(inner)
                            if matches!(inner.as_ref(), T::Row(..) | T::Ref(_)))
                    });
                    T::Record(payload.into())
                } else {
                    T::record([("value", ty)])
                };
                c.event_data(&sent, &expected, expr.span())?;
                return Ok(1);
            }
            if matches!(attribute, "oncf-files" | "oncf-selection-change")
                && !matches!(ty.present(), T::Undefined)
            {
                let T::Verb(event) = ty.present() else {
                    return Err(c.error(expr.span(), "bind a handler for this event"));
                };
                let expected = sent_data(tag, attribute, open);
                c.require(&expected, &event, expr.span())?;
                c.require(&event, &expected, expr.span())?;
                return Ok(1);
            }
            if let T::Verb(event) = ty.present()
                && !matches!(event.present(), T::Void | T::Undefined)
            {
                c.event_data(
                    &sent_data(tag, attribute, open),
                    &event.present(),
                    expr.span(),
                )?;
            }
            // The view computes what such a function sends with the event.
            if matches!(ty.present(), T::Function(_, _, effect) if effect.has(Effect::SERVER)) {
                return Err(c.error(expr.span(), SERVER_ONLY));
            }
            if !matches!(
                ty.present(),
                T::Function(..) | T::Verb(_) | T::Writable(_) | T::Undefined
            ) {
                return Err(c.error(expr.span(), "expected an event binding or `undefined`"));
            }
            Ok(1)
        })
    }

    fn element(&mut self, x: &'a JSXElement<'a>) -> Result<Ty> {
        let c = self;
        let open = &x.opening_element;
        let mut tag = "";
        let target = match &open.name {
            JSXElementName::Identifier(n) => {
                tag = n.name.as_str();
                c.source()
                    .refs
                    .get(&n.span.start)
                    .and_then(|s| c.values.get(&(c.file.clone(), *s)))
                    .filter(|t| matches!(t, T::Instance(_)))
                    .cloned()
            }
            JSXElementName::IdentifierReference(id) => Some(c.identifier(id)?),
            JSXElementName::MemberExpression(m) => Some(c.component(m)?),
            JSXElementName::NamespacedName(_) | JSXElementName::ThisExpression(_) => {
                return Err(c.bad(open.span, "unsupported element name"));
            }
        };
        let path = match &open.name {
            JSXElementName::IdentifierReference(id) => c.symbol(id).map(|k| (k, None)),
            JSXElementName::MemberExpression(m) => match &m.object {
                JSXMemberExpressionObject::IdentifierReference(id) => {
                    c.symbol(id).map(|k| (k, Some(m.property.name.to_string())))
                }
                _ => None,
            },
            _ => None,
        };
        let narrowed = path
            .as_ref()
            .and_then(|(key, field)| {
                c.flow
                    .facts
                    .get(&(key.clone(), field.iter().cloned().collect()))
            })
            .cloned();
        let target = narrowed.or(target);
        let mut props = Fields::new();
        let mut special = Map::new();
        if tag.eq_ignore_ascii_case("cf-iframe") {
            return Err(c.error(open.span, "declare a guest<Contract> instead of cf-iframe"));
        }
        if tag == "cf-link-preview" {
            return Err(c.error(
                open.span,
                "use <a href> instead of cf-link-preview, which draws nothing",
            ));
        }
        if let Some(T::Guest(files, contract)) = &target {
            c.guest_attributes(x, contract)?;
            c.facts.guests.insert(
                (c.file.clone(), open.span.start),
                (files.clone(), contract.clone()),
            );
            return Ok(T::View);
        }
        if let Some(t) = target {
            if matches!(t, T::Instance(_)) {
                if !open.attributes.is_empty() || !x.children.is_empty() {
                    return Err(c.error(open.span, "mount an instance without props"));
                }
            } else if let T::Pattern(input, _) = t {
                match &open.name {
                    JSXElementName::IdentifierReference(id) => {
                        c.application(open.span.start, id, None)
                    }
                    JSXElementName::MemberExpression(m) => {
                        if let JSXMemberExpressionObject::IdentifierReference(id) = &m.object {
                            c.application(open.span.start, id, Some(m.property.name.as_str()));
                        }
                    }
                    _ => {}
                }
                if !x.children.is_empty() {
                    return Err(c.error(open.span, "pass child inputs as attributes"));
                }
                if let Some(path) = path {
                    c.facts
                        .slots
                        .insert((c.file.clone(), open.span.start), path);
                }
                if let T::Record(fields) = c.creation(&input, open.span)? {
                    props = (*fields).clone()
                }
            } else {
                return Err(c.error(open.span, "expected a pattern reference"));
            }
        } else {
            if let Some(component) = c.table.components.get(tag) {
                for (&name, &raw) in &component.attributes {
                    let text = raw.trim_start_matches('?');
                    if let Some(t) = attribute_type(tag, text) {
                        let field = if raw.starts_with('?') {
                            t.optional()
                        } else {
                            t
                        };
                        props.insert(name.into(), Field::new(field));
                    } else {
                        special.insert(name, text);
                    }
                }
            } else if !c.table.native.contains(&tag) {
                return Err(c.error(open.span, "unregistered component"));
            }
            for n in [
                "class",
                "className",
                "title",
                "id",
                "aria-label",
                "role",
                "slot",
            ] {
                props.insert(n.into(), Field::new(T::String.optional()));
            }
            if matches!(tag, "button" | "cf-textarea") {
                for key in ["data-pending-group", "data-pending-text"] {
                    props.insert(key.into(), Field::new(T::String.optional()));
                }
            }
            if tag == "button" {
                for key in ["data-pending-pressed", "data-pending-rest"] {
                    props.insert(key.into(), Field::new(T::String.optional()));
                }
            }
            if tag == "span" {
                props.insert(
                    "data-pending-output".into(),
                    Field::new(T::String.optional()),
                );
            }
            props.insert("aria-pressed".into(), Field::new(T::Bool.optional()));
            for n in [
                "onClick",
                "onPointerMove",
                "onInput",
                "onSubmit",
                "onChange",
            ] {
                special.insert(n, "event");
            }
            if matches!(tag, "input" | "button" | "textarea" | "select" | "option") {
                props.insert("disabled".into(), Field::new(T::Bool.optional()));
                for n in ["type", "name", "value", "placeholder"] {
                    props.insert(n.into(), Field::new(T::String.optional()));
                }
            }
            if !tag.contains('-') {
                special.insert("onPointerDown", "event");
                special.insert("onPointerUp", "event");
                for attr in &open.attributes {
                    let JSXAttributeItem::Attribute(a) = attr else {
                        continue;
                    };
                    let JSXAttributeName::Identifier(id) = &a.name else {
                        continue;
                    };
                    let name = id.name.as_str();
                    let literal = literal_attribute(a);
                    if name == "aria-hidden"
                        && focusable(tag)
                        && literal.as_deref() != Some("false")
                    {
                        return Err(c.error(
                            a.span,
                            &format!("`aria-hidden` cannot hide `{tag}`, which can take focus"),
                        ));
                    }
                    if drawing(tag) && name == "role" {
                        let Some(literal) = literal else {
                            return Err(c.error(
                                a.span,
                                &format!("write `{name}` on `{tag}` as a literal"),
                            ));
                        };
                        if !matches!(literal.as_str(), "img" | "none" | "presentation") {
                            return Err(c.error(
                                a.span,
                                &format!("`{tag}` takes the role `img`, `none` or `presentation`"),
                            ));
                        }
                    }
                    if let Some(ty) = accessibility_type(tag, name) {
                        props.insert(name.into(), Field::new(ty.optional()));
                    }
                }
            }
            for key in [
                "data-ui-pattern",
                "data-ui-event-integrity",
                "data-ui-action",
            ] {
                props.insert(key.into(), Field::new(T::String.optional()));
            }
            if tag == "p" {
                for key in ["data-from", "data-to"] {
                    props.insert(key.into(), Field::new(T::Number.optional()));
                }
            }
            if tag == "cf-code-editor" {
                props.insert("$value".into(), Field::new(T::Text.optional()));
                let profile = T::record([("displayName", T::String), ("principal", T::Principal)]);
                props.insert(
                    "profiles".into(),
                    Field::new(T::Array(profile.into(), Mode::Readonly).optional()),
                );
                let range = T::record([("from", T::Number), ("to", T::Number)]);
                let highlight = T::record([("active", T::Bool), ("range", range)]);
                props.insert(
                    "highlights".into(),
                    Field::new(T::Array(highlight.into(), Mode::Readonly).optional()),
                );
            }
            if tag == "textarea" {
                props.insert("rows".into(), Field::new(T::Number.optional()));
            }
            if tag == "img" {
                props.insert("alt".into(), Field::new(T::String));
                props.insert("src".into(), Field::new(T::Blob));
            }
            if matches!(tag, "audio" | "video") {
                props.insert("src".into(), Field::new(T::Blob));
                props.insert("controls".into(), Field::new(T::Bool.optional()));
            }
            special.insert("style", "style");
            if tag == "a" {
                special.insert("href", "link");
            }
            let strings: &[&str] = match tag {
                "time" => &["dateTime", "datetime"],
                "svg" => &["viewBox", "xmlns", "preserveAspectRatio"],
                "path" => &["d"],
                "polyline" | "polygon" => &["points"],
                _ => &[],
            };
            for &name in strings {
                props.insert(name.into(), Field::new(T::String.optional()));
            }
            if drawing(tag) {
                for name in [
                    "fill",
                    "stroke",
                    "strokeWidth",
                    "stroke-width",
                    "stroke-linecap",
                    "stroke-linejoin",
                    "strokeLinecap",
                    "strokeLinejoin",
                    "fill-rule",
                    "fillRule",
                    "transform",
                    "opacity",
                    "fill-opacity",
                    "fillOpacity",
                    "stroke-opacity",
                    "strokeOpacity",
                    "width",
                    "height",
                    "x",
                    "y",
                    "cx",
                    "cy",
                    "r",
                    "rx",
                    "ry",
                    "x1",
                    "y1",
                    "x2",
                    "y2",
                ] {
                    special.insert(name, "geometry");
                }
            }
            if tag == "progress" {
                special.insert("max", "number | string");
                special.insert("value", "number | string");
            }
        }
        let mut supplied = Set::new();
        let mut choices = 1usize;
        for attr in &open.attributes {
            match attr {
                JSXAttributeItem::SpreadAttribute(sp) => {
                    let t = c.expr(&sp.argument, None)?;
                    for (k, f) in t
                        .fields()
                        .ok_or_else(|| c.error(sp.span, "expected record props"))?
                    {
                        let want = props
                            .get(k)
                            .ok_or_else(|| c.error(sp.span, "unknown attribute"))?;
                        c.require(&f.ty, &want.ty, sp.span)?;
                        supplied.insert(k.clone());
                    }
                }
                JSXAttributeItem::Attribute(a) => {
                    let JSXAttributeName::Identifier(id) = &a.name else {
                        return Err(c.bad(a.span, "unsupported attribute"));
                    };
                    let k = id.name.as_str();
                    if k.starts_with("data-ui-")
                        && !matches!(&a.value,Some(JSXAttributeValue::StringLiteral(l)) if !l.value.trim().is_empty())
                    {
                        let message = format!(
                            "write `{k}` as a quoted text. A person reviews this control by its \
                             name, so the pattern cannot compute it"
                        );
                        return Err(c.error(a.span, &message));
                    }
                    if tag == "cf-cfc-authorship" && k == "avatar" {
                        return Err(c.error(a.span, "remove avatar, which draws nothing"));
                    }
                    if tag == "cf-url-param"
                        && k == "name"
                        && !matches!(&a.value, Some(JSXAttributeValue::StringLiteral(l))
                            if commonfabric_core_verify::url_parameter(&String::from_utf16_lossy(&crate::frontend::jsx_attribute(l).to_utf16())))
                    {
                        return Err(c.error(
                            a.span,
                            "use a literal name of lowercase letters, digits, `-` and `_`, \
                             other than `panel`, `k` or one that begins with `cf-`",
                        ));
                    }
                    if k == "discloses" && !tag.is_empty() {
                        let Some(JSXAttributeValue::ExpressionContainer(container)) = &a.value
                        else {
                            return Err(c.error(a.span, "expected an array of disclosed values"));
                        };
                        let Some(Expression::ArrayExpression(array)) =
                            container.expression.as_expression()
                        else {
                            return Err(c.error(a.span, "expected an array of disclosed values"));
                        };
                        if !supplied.insert(k.into()) {
                            return Err(c.error(a.span, "duplicate disclosure set"));
                        }
                        for item in &array.elements {
                            c.expr(
                                item.as_expression()
                                    .ok_or_else(|| c.error(a.span, "expected a disclosed value"))?,
                                None,
                            )?;
                        }
                        continue;
                    }
                    if tag == "cf-cfc-render-boundary" && k == "maxConfidentiality" {
                        if !matches!(&a.value, Some(JSXAttributeValue::ExpressionContainer(e))
                            if matches!(e.expression.as_expression(),Some(Expression::ArrayExpression(list)) if list.elements.is_empty()))
                        {
                            return Err(c.error(a.span, "use a static public ceiling []"));
                        }
                        c.facts.public_boundary = true;
                        supplied.insert(k.into());
                        continue;
                    }
                    let want = props.get(k).map(|f| &f.ty);
                    let actual = match &a.value {
                        None => T::Bool,
                        Some(JSXAttributeValue::ExpressionContainer(e)) => {
                            let expr = e
                                .expression
                                .as_expression()
                                .ok_or_else(|| c.bad(a.span, "expected a value"))?;
                            if special.contains_key(k) && k.starts_with("on") {
                                if sends_principal(tag, k)
                                    && !matches!(
                                        expr.get_inner_expression(),
                                        Expression::ArrowFunctionExpression(_)
                                    )
                                {
                                    let T::Verb(event) = c.expr(expr, None)? else {
                                        return Err(c.error(a.span, "bind a principal handler"));
                                    };
                                    let expected = sent_data(tag, k, open);
                                    c.require(&event, &expected, a.span)?;
                                    c.require(&expected, &event, a.span)?;
                                    supplied.insert(k.into());
                                    continue;
                                }
                                let leaves = c.event_choices(expr, tag, k, open)?;
                                choices = choices.saturating_mul(leaves);
                                if !supplied.insert(k.into()) {
                                    return Err(c.error(a.span, "duplicate event"));
                                }
                                continue;
                            }
                            if special.get(k) == Some(&"AuthorshipClaim") {
                                let claim = T::record([
                                    ("kind", T::Literal("authored-by".into())),
                                    ("subject", T::Union(vec![T::String, T::Principal].into())),
                                ]);
                                c.expr(expr, Some(&claim))?
                            } else {
                                c.expr(expr, want)?
                            }
                        }
                        Some(JSXAttributeValue::StringLiteral(l)) => {
                            T::Literal(crate::frontend::jsx_attribute(l))
                        }
                        Some(JSXAttributeValue::Element(x)) => c.jsx(x)?,
                        Some(JSXAttributeValue::Fragment(x)) => {
                            c.children(&x.children)?;
                            T::View
                        }
                    };
                    if let Some(T::Instance(contract)) = want
                        && let Some(JSXAttributeValue::ExpressionContainer(expr)) = &a.value
                        && let Some(Expression::Identifier(id)) = expr
                            .expression
                            .as_expression()
                            .map(Expression::get_inner_expression)
                        && let Some((_, symbol)) = c.symbol(id)
                        && let Some(AstKind::VariableDeclarator(d)) = c.source().decls.get(&symbol)
                        && let Some(Expression::CallExpression(call)) =
                            d.init.as_ref().map(Expression::get_inner_expression)
                        && c.facts
                            .applications
                            .contains_key(&(c.file.clone(), call.span.start))
                    {
                        let start = call.span.start;
                        c.facts
                            .instance_args
                            .insert((c.file.clone(), start), (**contract).clone());
                        c.facts
                            .instance_sites
                            .entry((c.file.clone(), open.span.start))
                            .or_default()
                            .push_str(&format!("/{k}:{}", id.name));
                    }
                    if let Some(w) = want {
                        c.require(&actual, w, a.span)?;
                        if tag == "cf-map" && !map_columns(k, &actual.present()) {
                            return Err(c.error(a.span, "project map markers and positions to their declared fields"));
                        }
                    } else if !match special.get(k) {
                        Some(&"readonly { id: number; value: string | number | boolean }[]") => {
                            matches!(&actual,T::Array(item,_) if item.fields().is_some_and(|fields|
                                fields.get("id").is_some_and(|f| f.ty.wide() == T::Number)
                                && fields.get("value").is_some_and(|f| matches!(f.ty.wide(),T::String | T::Number | T::Bool))
                            ))
                        }
                        Some(&"CfcBinding") => matches!(&a.value, Some(JSXAttributeValue::ExpressionContainer(_)))
                            && matches!(actual.wide(), T::String | T::Principal | T::Number | T::Bool | T::Record(_) | T::Row(..)),
                        Some(&"AuthorshipClaim") => actual.policy_fields().is_some_and(|fields| {
                            fields.len() == 2
                                && matches!(fields.get("kind").map(|v| &v.ty), Some(T::Literal(k)) if k.index_key() == b"authored-by")
                                && fields.get("subject").is_some_and(|v| matches!(v.ty.wide(), T::String | T::Principal))
                        }),
                        Some(&"link") => matches!(actual.present().wide(),T::String|T::Undefined|T::Instance(_)|T::Row(..)|T::Ref(_)|T::Record(_)),
                        Some(&"style") => {
                            matches!(actual.present().wide(), T::String | T::Record(_))
                        }
                        Some(&"theme") => matches!(actual.wide(), T::String | T::Record(_)),
                        Some(_) if k.starts_with("on") => false,
                        Some(&"string | Record<string, string>") => {
                            actual.wide() == T::String
                                || actual.fields().is_some_and(|fields| {
                                    fields.values().all(|field| field.ty.wide() == T::String)
                                })
                        }
                        // A person is named by a principal or by an address as
                        // written, and by nothing else: the viewer's host says
                        // who that is, inside the face.
                        Some(&"PersonReference") => {
                            let names = |t: &T| {
                                t.fields().is_some_and(|fields| {
                                    fields.len() == 1
                                        && (fields
                                            .get("principal")
                                            .is_some_and(|f| f.ty.present() == T::Principal)
                                            || fields
                                                .get("address")
                                                .is_some_and(|f| f.ty.wide() == T::String))
                                })
                            };
                            match actual.present() {
                                T::Union(items) => items.iter().all(names),
                                one => names(&one),
                            }
                        }
                        // A list of references holds one kind, and the
                        // property it is given to says which.
                        Some(&"PersonPrincipals") => {
                            matches!(&actual.present(), T::Array(item, _) if item.fields().is_some_and(|fields| {
                                fields.len() == 1
                                    && fields
                                        .get("principal")
                                        .is_some_and(|f| f.ty.present() == T::Principal)
                            }))
                        }
                        Some(&"PersonAddresses") => {
                            matches!(&actual.present(), T::Array(item, _) if item.fields().is_some_and(|fields| {
                                fields.len() == 1
                                    && fields
                                        .get("address")
                                        .is_some_and(|f| f.ty.wide() == T::String)
                            }))
                        }
                        Some(&"CellLike<any>") if tag == "cf-profile-badge" => {
                            matches!(
                                actual.present(),
                                T::Writable(_) | T::Row(..) | T::Record(_) | T::Instance(_)
                            )
                        }
                        Some(text) if text.starts_with("CellLike") => {
                            matches!(actual, T::Writable(_))
                                || (*text == "CellLike<any>"
                                    && matches!(actual, T::Row(..) | T::Instance(_)))
                                || text.ends_with("| string") && actual.wide() == T::String
                        }
                        Some(&"geometry") => geometry(&actual.without_absence()),
                        Some(&"TailwindNumberType" | &"number | string") => {
                            matches!(actual.wide(), T::Number | T::String)
                        }
                        _ => false,
                    } {
                        return Err(c.error(a.span, &format!("invalid attribute {k}")));
                    }
                    supplied.insert(k.into());
                }
            }
        }
        if tag == "cf-space-act" && !x.children.is_empty() {
            return Err(c.error(open.span, "space controls have no children"));
        }
        if tag == "cf-url-param" && !x.children.is_empty() {
            return Err(c.error(open.span, "URL parameters have no children"));
        }
        if matches!(
            tag,
            "cf-access" | "cf-principal" | "cf-principal-input" | "cf-person-input" | "cf-people"
        ) && !x.children.is_empty()
        {
            return Err(c.error(open.span, "principal controls have no children"));
        }
        if tag == "cf-cfc-authorship" && supplied.contains("author") == supplied.contains("$author")
        {
            return Err(c.error(open.span, "supply one author claim"));
        }
        if choices > 1 {
            // One binary region per internal node of the binding tree.
            c.budget
                .charge(&c.file, choices.saturating_mul(x.span.size() as usize))?;
            c.facts
                .regions
                .insert((c.file.clone(), open.span.start), choices - 1);
        }
        for (k, f) in props {
            if !matches!(f.ty, T::Optional(_)) && !supplied.contains(&k) {
                return Err(c.error(open.span, &format!("missing attribute {k}")));
            }
        }
        let place = (c.file.clone(), open.span.start);
        if c.facts.applications.contains_key(&place) {
            c.facts.given.insert(place, supplied.clone());
        }
        if let Some(component) = c.table.components.get(tag) {
            for (k, t) in &component.attributes {
                if !t.starts_with('?') && !supplied.contains(*k) {
                    return Err(c.error(open.span, &format!("missing attribute {k}")));
                }
            }
        }
        c.children(&x.children)?;
        Ok(T::View)
    }
}

/// Whether `[]` is written here. As a child it shows nothing.
pub(crate) fn empty_list(e: &Expression) -> bool {
    matches!(e.get_inner_expression(), Expression::ArrayExpression(a) if a.elements.is_empty())
}

/// Says what to write instead of a child for which a page would show nothing.
/// `item` is what `value` holds if it is a list.
fn unshown(value: &Ty, item: &Ty) -> Option<&'static str> {
    let listed = matches!(value, Ty::Array(..));
    match item {
        Ty::Row(..) | Ty::Ref(_) | Ty::Record(_) | Ty::Union(_) if !item.printable() => {
            Some(if listed {
                "A page cannot show a record. Write what to show of each one, as in \
                 `items.map((item) => <li>{item.title}</li>)`"
            } else {
                "A page cannot show a record. Write the field to show, as in `{item.title}`"
            })
        }
        Ty::Instance(_) if listed => {
            Some("Write where each instance goes, as in `boards.map((board) => <li>{board}</li>)`")
        }
        Ty::Map(..) => Some(
            "A page cannot show a `Map`. Make a list of its entries, as in \
             `[...counts].map(([name, count]) => <li>{name}: {count}</li>)`",
        ),
        Ty::Set(_) => Some(
            "A page cannot show a `Set`. Make a list of its entries, as in \
             `[...tags].map((tag) => <li>{tag}</li>)`",
        ),
        Ty::Blob
        | Ty::Bytes
        | Ty::Vector(_)
        | Ty::Regex(_)
        | Ty::Match(_)
        | Ty::Headers(_)
        | Ty::Tuple(_)
        | Ty::Function(..)
        | Ty::Verb(_)
        | Ty::Handler(..)
        | Ty::Pattern(..) => Some(
            "A page cannot show this value. Write a text, a number or an element that shows it",
        ),
        _ => None,
    }
}

/// Reports whether an element belongs to a drawing.
pub(crate) fn drawing(tag: &str) -> bool {
    commonfabric_core_verify::drawing_element(&tag.into())
}

/// Reports whether each value of the type is a number, or each one a text.
fn geometry(ty: &Ty) -> bool {
    let cases = match ty {
        T::Union(cases) => &cases[..],
        ty => std::slice::from_ref(ty),
    };
    let text = |ty: &Ty| ty.wide() == T::String;
    cases.iter().all(text)
        || cases
            .iter()
            .all(|ty| matches!(ty.wide(), T::Number | T::Int))
}

/// Reads an attribute whose value is written as a string or a boolean. An
/// attribute with no value is true.
fn literal_attribute(attribute: &JSXAttribute) -> Option<String> {
    let text = match &attribute.value {
        None => "true",
        Some(JSXAttributeValue::StringLiteral(s)) => s.value.as_str(),
        Some(JSXAttributeValue::ExpressionContainer(c)) => {
            match c.expression.as_expression()?.get_inner_expression() {
                Expression::StringLiteral(s) => s.value.as_str(),
                Expression::BooleanLiteral(b) if b.value => "true",
                Expression::BooleanLiteral(_) => "false",
                _ => return None,
            }
        }
        _ => return None,
    };
    Some(text.into())
}

/// Reports whether the browser lets a person move the focus to this element.
fn focusable(tag: &str) -> bool {
    matches!(
        tag,
        "a" | "audio"
            | "button"
            | "details"
            | "input"
            | "select"
            | "summary"
            | "textarea"
            | "video"
    )
}

/// Types the language, direction and ARIA attributes of a native element. The
/// verifier refuses the ARIA attributes that change how a screen reader
/// presents elements outside this one, so they have no type:
/// `aria-activedescendant`, `aria-flowto`, `aria-modal` and `aria-owns`. The
/// deprecated `aria-dropeffect` and `aria-grabbed` have none either.
fn accessibility_type(tag: &str, name: &str) -> Option<Ty> {
    let words = |text: &str| -> Vec<Ty> { text.split('|').map(|w| T::Literal(w.into())).collect() };
    let flag = |others: &[&str]| {
        let mut types = vec![T::Bool];
        types.extend(words("true|false"));
        types.extend(others.iter().map(|&w| T::Literal(w.into())));
        T::Union(types.into())
    };
    if drawing(tag) && name != "aria-hidden" {
        return None;
    }
    Some(match name {
        "lang"
        | "aria-braillelabel"
        | "aria-brailleroledescription"
        | "aria-colindextext"
        | "aria-controls"
        | "aria-describedby"
        | "aria-description"
        | "aria-details"
        | "aria-errormessage"
        | "aria-keyshortcuts"
        | "aria-labelledby"
        | "aria-placeholder"
        | "aria-roledescription"
        | "aria-rowindextext"
        | "aria-valuetext" => T::String,
        "aria-colcount" | "aria-colindex" | "aria-colspan" | "aria-level" | "aria-posinset"
        | "aria-rowcount" | "aria-rowindex" | "aria-rowspan" | "aria-setsize" | "aria-valuemax"
        | "aria-valuemin" | "aria-valuenow" => T::Number,
        "aria-atomic"
        | "aria-busy"
        | "aria-disabled"
        | "aria-expanded"
        | "aria-hidden"
        | "aria-multiline"
        | "aria-multiselectable"
        | "aria-readonly"
        | "aria-required"
        | "aria-selected" => flag(&[]),
        "aria-checked" | "aria-pressed" => flag(&["mixed"]),
        "aria-current" => flag(&["page", "step", "location", "date", "time"]),
        "aria-haspopup" => flag(&["menu", "listbox", "tree", "grid", "dialog"]),
        "aria-invalid" => flag(&["grammar", "spelling"]),
        "dir" => T::Union(words("ltr|rtl|auto").into()),
        "aria-autocomplete" => T::Union(words("none|inline|list|both").into()),
        "aria-live" => T::Union(words("off|assertive|polite").into()),
        "aria-orientation" => T::Union(words("horizontal|vertical").into()),
        "aria-relevant" => T::Union(
            words(
                "additions|additions removals|additions text|all|removals|removals additions\
                 |removals text|text|text additions|text removals",
            )
            .into(),
        ),
        "aria-sort" => T::Union(words("none|ascending|descending|other").into()),
        _ => return None,
    })
}

const SERVER_ONLY: &str = "The browser computes what this event sends, and htmlToMarkdown and parseMail run \
     only on the server. Send the source, and convert it in the handler.";

fn has_field(ty: &Ty, name: &str) -> bool {
    ty.fields().is_some_and(|fields| fields.contains_key(name))
}

/// Whether the event is a choice of a principal.
fn sends_principal(tag: &str, attribute: &str) -> bool {
    matches!(
        (tag, attribute),
        ("cf-principal-input", "oncf-change") | ("cf-person-input", "oncf-pick-principal")
    )
}

/// What to do with a value that some of the events do not have.
fn not_always(name: &str) -> String {
    format!(
        "does not always send `{name}`: a press with the keyboard has no place. Take it in an \
         optional field of the handler, such as `x?: number`"
    )
}

/// Fields the browser host supplies for this binding (CLIENT-30). A handler
/// can ignore fields or take no argument. Every unlisted event sends none.
/// Never add a property that `commonfabric_core_verify::drawn_properties` lists.
fn sent_data(tag: &str, attribute: &str, open: &JSXOpeningElement) -> Ty {
    match (tag, attribute) {
        _ if sends_principal(tag, attribute) => T::record([("value", T::Principal)]),
        ("input", "onInput" | "onChange") => match checkable(open) {
            Some(true) => T::record([("checked", T::Bool), ("type", T::String)]),
            Some(false) => T::record([("value", T::String), ("type", T::String)]),
            None => T::record([("type", T::String)]),
        },
        ("textarea" | "select", "onInput" | "onChange") => {
            T::record([("value", T::String), ("type", T::String)])
        }
        (_, "onClick" | "onPointerDown" | "onPointerUp" | "onPointerMove")
            if !tag.contains('-') =>
        {
            place_data()
        }
        ("cf-drop-zone", "oncf-drop") => {
            let row = || ("sourceCell", T::Dropped);
            let detail = ("detail", T::record([row()]));
            let [x, y] = PLACE.map(|name| (name, T::Number.optional()));
            T::record([row(), detail, x, y])
        }
        ("cf-input" | "cf-textarea", "oncf-input" | "oncf-change" | "oncf-submit")
        | ("cf-select", "oncf-change" | "onChange")
        | ("cf-tabs" | "cf-image-input" | "cf-url-param", "oncf-change") => text_data(),
        ("cf-input" | "cf-textarea", "oncf-keydown") => T::record([
            ("key", T::String),
            ("altKey", T::Bool),
            ("ctrlKey", T::Bool),
            ("metaKey", T::Bool),
            ("shiftKey", T::Bool),
        ]),
        ("cf-checkbox", "oncf-change") => T::record([("checked", T::Bool)]),
        ("cf-map", "oncf-marker-click") => T::record([("index", T::Number)]),
        ("cf-map", "oncf-click") => map_position(),
        ("cf-map", "oncf-bounds-change") => {
            T::record([("lat", T::Number), ("lng", T::Number), ("zoom", T::Number)])
        }
        ("cf-list-item", "oncf-expand") => T::record([("expanded", T::Bool)]),
        ("cf-collapsible", "oncf-toggle") => T::record([("open", T::Bool)]),
        ("cf-vscroll", "oncf-scroll") => T::record([
            ("scrollTop", T::Number),
            ("scrollHeight", T::Number),
            ("clientHeight", T::Number),
        ]),
        ("cf-keybind", "oncf-keybind") => T::record([
            ("code", T::String),
            ("key", T::String),
            ("alt", T::Bool),
            ("ctrl", T::Bool),
            ("meta", T::Bool),
            ("shift", T::Bool),
            ("repeat", T::Bool),
        ]),
        ("cf-markdown", "oncf-checkbox-change") => {
            T::record([("checked", T::Bool), ("index", T::Number)])
        }
        ("cf-message-input", "oncf-send") => T::record([("message", T::String)]),
        ("cf-person-input", "oncf-pick-address") => T::record([("address", T::String)]),
        ("cf-submit-input", "onSubmit") => T::record([
            ("text", T::String),
            ("value", T::String),
            ("detail", T::record([("value", T::String)])),
        ]),
        ("cf-file", "oncf-files") => {
            let file = T::record([("file", T::Blob), ("name", T::String)]);
            T::record([("files", file.array())])
        }
        ("cf-code-editor", "oncf-selection-change" | "oncf-change") => {
            let selection = T::record([
                ("from", T::Number),
                ("to", T::Number),
                ("version", T::Number),
                ("hasUnconfirmedBefore", T::Bool),
            ]);
            if attribute == "oncf-selection-change" {
                T::record([("detail", selection)])
            } else {
                selection
            }
        }
        _ => T::record([]),
    }
}

/// Where the person pointed, inside the element that has the handler. A press
/// with the keyboard has no place. The element's size is left out, because it
/// follows from the text that is shown there and would lose that text's label.
/// So is the place in the window: two of them with their fractions give the size.
fn place_data() -> Ty {
    T::record(PLACE.map(|name| (name, T::Number.optional())))
}

/// The names under which an event sends its place in the element.
const PLACE: [&str; 2] = ["fractionX", "fractionY"];

/// A compiled detail argument wraps the same scalar as a direct value.
fn text_data() -> Ty {
    T::record([
        ("value", T::String),
        ("detail", T::record([("value", T::String)])),
    ])
}

/// A dynamic input type guarantees only the event name.
fn checkable(open: &JSXOpeningElement) -> Option<bool> {
    for item in &open.attributes {
        let JSXAttributeItem::Attribute(a) = item else {
            continue;
        };
        if !matches!(&a.name, JSXAttributeName::Identifier(id) if id.name == "type") {
            continue;
        }
        let literal = match &a.value {
            Some(JSXAttributeValue::StringLiteral(l)) => crate::frontend::jsx_attribute(l),
            Some(JSXAttributeValue::ExpressionContainer(e)) => {
                let Some(Expression::StringLiteral(l)) = e
                    .expression
                    .as_expression()
                    .map(Expression::get_inner_expression)
                else {
                    return None;
                };
                l.value.as_str().into()
            }
            _ => return None,
        };
        return Some(
            literal.index_key().eq_ignore_ascii_case(b"checkbox")
                || literal.index_key().eq_ignore_ascii_case(b"radio"),
        );
    }
    Some(false)
}

impl Ty {
    /// The four shapes of a membership display.
    pub(crate) fn access() -> Self {
        Self::access_for(T::Principal)
    }

    fn access_for(subject: Ty) -> Self {
        let words = |names: &[&str]| {
            T::Union(
                names
                    .iter()
                    .map(|s| T::Literal((*s).into()))
                    .collect::<Vec<_>>()
                    .into(),
            )
        };
        let role = words(&["reader", "writer", "owner"]);
        T::Union(
            vec![
                T::record([
                    ("act", words(&["give", "invite"])),
                    ("subject", subject.clone()),
                    ("role", role.clone()),
                    ("space", T::String),
                ]),
                T::record([
                    ("act", T::Literal("take".into())),
                    ("subject", subject.clone()),
                    ("space", T::String),
                ]),
                T::record([
                    ("act", T::Literal("delete".into())),
                    ("space", T::String),
                    ("members", T::Number),
                ]),
                T::record([
                    ("act", T::Literal("link".into())),
                    ("role", role),
                    ("space", T::String),
                    ("limit", T::Number),
                    ("until", T::Number),
                ]),
            ]
            .into(),
        )
    }

    /// Only a space action can address every authenticated principal.
    pub(crate) fn space_subject() -> Self {
        T::Union(vec![T::Principal, T::Literal("everyone".into())].into())
    }
}

// The map reads a marker's values from the record itself. A stored row would
// arrive as a reference, and an extra field has no meaning to the map.
fn map_columns(name: &str, value: &Ty) -> bool {
    let position = |ty: &Ty| matches!(ty, T::Record(fields) if fields.len() == 2);
    match (name, value) {
        (_, T::Undefined) => true,
        ("center", ty) => position(ty),
        ("markers", T::Array(item, _)) => matches!(&**item, T::Record(fields)
            if fields.keys().all(|key| matches!(key.as_str(), "position" | "title"))
                && fields.get("position").is_some_and(|field| position(&field.ty))),
        _ => true,
    }
}

fn map_position() -> Ty {
    T::record([("lat", T::Number), ("lng", T::Number)])
}

fn attribute_type(tag: &str, text: &str) -> Option<Ty> {
    match text {
        "readonly { role: string; subject: Principal }[]" if tag == "cf-space-act" => {
            let member = T::record([("role", T::String), ("subject", T::space_subject())]);
            Some(T::Array(member.into(), Mode::Readonly))
        }
        "MapPosition" => Some(map_position()),
        "readonly MapMarker[]" => {
            let marker = T::record([
                ("position", map_position()),
                ("title", T::String.optional()),
            ]);
            Some(T::Array(marker.into(), Mode::Readonly))
        }
        "Principal" if tag == "cf-space-act" => Some(T::space_subject()),
        "Access" => Some(T::access_for(T::space_subject())),
        "Principal" => Some(T::Principal),
        "string[]" => Some(T::Array(T::String.into(), Mode::Readonly)),
        "boolean" | "boolean | CellLike<boolean>" => Some(T::Bool),
        "string" | "string | CellLike<string>" => Some(T::String),
        "number" => Some(T::Number),
        "BlobRef" => Some(T::Blob),
        s if s.starts_with(['"', '|']) => {
            let variants = s
                .split('|')
                .map(str::trim)
                .filter(|s| s.starts_with('"'))
                .map(|s| T::Literal(s.trim_matches('"').into()))
                .collect::<Vec<_>>();
            Some(T::Union(variants.into()))
        }
        _ => None,
    }
}

impl<'a> Checker<'a, '_> {
    fn guest_attributes(&mut self, x: &'a JSXElement<'a>, contract: &Ty) -> Result<()> {
        let open = &x.opening_element;
        if !x.children.is_empty() {
            return Err(self.error(open.span, "a guest has no children"));
        }
        let mut props = Map::new();
        for (section, value) in contract.fields().unwrap() {
            if matches!(section.as_str(), "self" | "participants") {
                props.insert(section.clone(), (section.as_str(), &value.ty));
                continue;
            }
            for (name, field) in value.ty.fields().unwrap() {
                let key = if section == "verbs" {
                    verb_attribute(name)
                } else {
                    name.clone()
                };
                if matches!(key.as_str(), "self" | "participants")
                    || props.insert(key, (section.as_str(), &field.ty)).is_some()
                {
                    return Err(self.error(open.span, "duplicate guest attribute"));
                }
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        for item in &open.attributes {
            let JSXAttributeItem::Attribute(a) = item else {
                return Err(self.error(open.span, "name each guest attribute"));
            };
            let JSXAttributeName::Identifier(id) = &a.name else {
                return Err(self.error(a.span, "expected a guest attribute"));
            };
            let key = id.name.as_str();
            if !seen.insert(key) {
                return Err(self.error(a.span, "duplicate guest attribute"));
            }
            let (section, want) = match props.remove(key) {
                Some(pair) => pair,
                None if matches!(key, "title" | "aria-label" | "aria-describedby") => {
                    ("attribute", &T::String)
                }
                None => return Err(self.error(a.span, "unknown or duplicate guest attribute")),
            };
            let actual = match &a.value {
                None if matches!(section, "self" | "participants") => continue,
                Some(JSXAttributeValue::ExpressionContainer(c)) => {
                    let expr = c
                        .expression
                        .as_expression()
                        .ok_or_else(|| self.error(a.span, "expected a guest binding"))?;
                    self.expr(expr, None)?
                }
                Some(JSXAttributeValue::StringLiteral(l)) => {
                    T::Literal(crate::frontend::jsx_attribute(l))
                }
                _ => return Err(self.error(a.span, "expected a guest binding")),
            };
            match section {
                "verbs" => {
                    let event = match &actual {
                        T::Verb(t) | T::Writable(t) => t.as_ref(),
                        T::Function(args, _, _)
                            if args.is_empty() && matches!(want, T::Void | T::Undefined) =>
                        {
                            continue;
                        }
                        _ => &actual,
                    };
                    self.require(event, want, a.span)?;
                    self.require(want, event, a.span)?;
                }
                "presence" => {
                    self.require(&actual.present(), want, a.span)?;
                    self.require(want, &actual.present(), a.span)?;
                }
                "self" | "participants" => {
                    let profile = if section == "participants" {
                        actual
                            .item()
                            .ok_or_else(|| self.error(a.span, "expected profiles"))?
                    } else {
                        actual
                    };
                    self.require(
                        &profile,
                        &T::record([("principal", T::Principal), ("displayName", T::String)]),
                        a.span,
                    )?;
                    self.require(&profile, want, a.span)?;
                }
                _ => self.require(&actual, want, a.span)?,
            }
        }
        if let Some(key) = props.keys().next() {
            return Err(self.error(open.span, &format!("missing guest attribute {key}")));
        }
        Ok(())
    }
}

pub(crate) fn verb_attribute(name: &str) -> String {
    let mut chars = name.chars();
    format!(
        "on{}{}",
        chars
            .next()
            .map(|c| commonfabric_core_oplib::casing::uppercase(c.encode_utf8(&mut [0; 4])))
            .unwrap_or_default(),
        chars.as_str()
    )
}

#[cfg(test)]
mod tests {
    use super::accessibility_type;

    #[test]
    fn a_native_element_takes_each_declared_aria_attribute_except_the_refused_ones() {
        let declarations = include_str!("../../../../../base/pattern-language/src/dom.d.ts");
        let mut refused: Vec<_> = declarations
            .lines()
            .filter_map(|line| line.trim().strip_prefix('"')?.split_once("\"?:"))
            .map(|(name, _)| name)
            .filter(|name| name.starts_with("aria-") && accessibility_type("p", name).is_none())
            .filter(|&name| name != "aria-label")
            .collect();
        refused.sort_unstable();
        refused.dedup();
        assert_eq!(
            refused,
            [
                "aria-activedescendant",
                "aria-dropeffect",
                "aria-flowto",
                "aria-grabbed",
                "aria-modal",
                "aria-owns",
            ]
        );
    }
}
