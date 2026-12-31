//! Contextual expression types and path-sensitive facts about narrowed reads.
use super::*;
/// A page can show another kind of value for each side of `??` and `||`, but not
/// for the sides of a condition before them.
const WHOLE_CONDITION: &str = "Put the whole condition before `?`, as in \
                               `{open && card ? card : <p>No card</p>}`";

/// `(a ?? b) ?? c` gives what `a ?? (b ?? c)` gives.
const REST: &str = "Put what stands after the first `??` or `||` in parentheses, as in \
                    `{card ?? (other ?? <p>No card</p>)}`";

const LIST_FIRST: &str = "A list is there also when it has no rows, so a page never shows what \
                          stands after `||` or `??`. Ask for the length, as in \
                          `{rows.length > 0 ? rows.map((row) => <li>{row.name}</li>) : \
                          <p>None</p>}`";

const KEEPS_NULL: &str = "`??` replaces a value that is absent and keeps `null`, for which a page \
                          shows nothing. Write `||` to replace both, or ask for `null`, as in \
                          `{card === null ? <p>No card</p> : card}`";

/// What a test found at the end of an optional chain.
enum Found {
    /// Exactly `null`.
    Null,
    /// A value, which can be `null`.
    Present,
    /// A value other than `null`.
    Value,
}

impl Found {
    /// What `===` finds if the other side has the type `ty`, which excludes
    /// absence.
    fn equal_to(ty: &Ty) -> Self {
        match ty {
            T::Null => Self::Null,
            ty if ty.admits_null() => Self::Present,
            _ => Self::Value,
        }
    }
}

impl<'a> Checker<'a, '_> {
    pub(super) fn checked(&mut self, e: &'a Expression<'a>, want: &Ty) -> Result<Ty> {
        let t = self.expr(e, Some(want))?;
        self.require(&t, want, e.span())?;
        Ok(t)
    }

    /// The names and constant numbers through which `e` reads a variable.
    pub(super) fn path(&self, e: &Expression) -> Option<Path> {
        if let Some(m) = e.as_member_expression() {
            let name = match (m.static_property_info(), m) {
                (Some((_, name)), _) => name.to_owned(),
                (None, MemberExpression::ComputedMemberExpression(m)) => {
                    self.constant_index(&m.expression)?
                }
                _ => return None,
            };
            let (root, mut fields) = self.path(m.object())?;
            fields.push(name);
            return Some((root, fields));
        }
        crate::resolve::path(e, |id| self.symbol(id))
    }

    /// The number that `e` writes, or that a constant with its name has.
    fn constant_index(&self, e: &Expression) -> Option<String> {
        match e.get_inner_expression() {
            Expression::NumericLiteral(number) => Some(number.value.to_string()),
            Expression::Identifier(id) => match self.values.get(&self.symbol(id)?)? {
                T::Numeric(number) => Some(number.clone()),
                _ => None,
            },
            _ => None,
        }
    }

    /// The path of a value whose type a test can narrow. An element of an array
    /// has none, and neither has what it holds, because another name of the
    /// array can change it.
    fn narrowable(&mut self, e: &'a Expression<'a>) -> Result<Option<Path>> {
        let mut part = e;
        while let Some(m) = part.as_member_expression() {
            if m.static_property_info().is_none()
                && !matches!(
                    self.expr(m.object(), None)?.present(),
                    T::Match(_) | T::Tuple(_)
                )
            {
                return Ok(None);
            }
            part = m.object();
        }
        Ok(self.path(e))
    }

    /// The path of what an optional chain reads, without its `?.`.
    fn chain_path(&self, m: &MemberExpression, object: &Ty) -> Option<Path> {
        let name = if let Some((_, name)) = m.static_property_info() {
            name.to_owned()
        } else if let MemberExpression::ComputedMemberExpression(m) = m
            && matches!(object.present(), T::Match(_) | T::Tuple(_))
        {
            self.constant_index(&m.expression)?
        } else {
            return None;
        };
        let (root, mut fields) = self.path(m.object())?;
        fields.push(name);
        Some((root, fields))
    }

    pub(super) fn write(&mut self, span: Span) {
        self.change(Effect::STATE, span);
    }

    /// Records what an expression changes.
    pub(super) fn change(&mut self, effect: Effect, span: Span) {
        if effect == Effect::PURE {
            return;
        }
        let (prior, site) = self.flow.effect.unwrap_or((Effect::PURE, span));
        let stronger = effect.0.leading_zeros() < prior.0.leading_zeros();
        let site = if stronger { span } else { site };
        self.flow.effect = Some((prior.and(effect), site));
        if effect.has(Effect::STATE) {
            self.forget_fields(span);
        }
    }

    /// Records what the call of a function changes. The body is elsewhere, so
    /// the call can change every field. A function that changes a variable of
    /// an enclosing function can change every captured one.
    pub(super) fn called(&mut self, effect: Effect, span: Span) {
        self.change(effect, span);
        if !effect.has(Effect::LOCAL) && !effect.has(Effect::STATE) {
            return;
        }
        self.forget_fields(span);
        if effect.has(Effect::LOCAL) {
            self.changes.insert((self.file.clone(), span.start), true);
            self.forget_captured();
        }
    }

    /// Ends the narrowing of fields. Two names can hold the same row, so a
    /// change to a field can change the field that a test read.
    fn forget_fields(&mut self, span: Span) {
        self.changes
            .entry((self.file.clone(), span.start))
            .or_default();
        let mut facts = std::mem::take(&mut self.flow.facts);
        facts.retain(|path, _| path.1.is_empty() || self.fixed(path));
        self.flow.facts = facts;
    }

    /// Ends the narrowing of the variables that the code in `span` assigns.
    pub(super) fn forget_assigned(&mut self, span: Span) {
        let mut facts = std::mem::take(&mut self.flow.facts);
        for (_, symbol) in self.source().assigned.range(span.start..span.end) {
            facts.retain(|((file, root), _), _| *file != self.file || root != symbol);
        }
        self.flow.facts = facts;
    }

    fn forget_captured(&mut self) {
        let captured = &self.sources[self.file.as_str()].captured;
        self.flow
            .facts
            .retain(|((file, root), _), _| *file != self.file || !captured.contains(root));
    }

    /// The changes to fields in `span`, and whether one is a call.
    fn changes_in(&self, span: Span) -> Option<bool> {
        let place = |position| (self.file.clone(), position);
        let changes = self.changes.range(place(span.start)..place(span.end));
        changes.map(|(_, call)| *call).max()
    }

    /// Whether the code in `span` changes a field or assigns a variable.
    pub(super) fn changes_any(&self, span: Span) -> bool {
        let mut assigned = self.source().assigned.range(span.start..span.end);
        assigned.next().is_some() || self.changes_in(span).is_some()
    }

    /// Ends the narrowing of what the code in `span` changes.
    pub(super) fn forget_changed(&mut self, span: Span) {
        self.forget_assigned(span);
        let changes = self.changes_in(span);
        if changes.is_some() {
            self.forget_fields(span);
        }
        if changes == Some(true) {
            self.forget_captured();
        }
    }

    /// Whether nothing can change the field. It belongs to a match of a regular
    /// expression, or to the event itself and not to a row that the event refers
    /// to.
    pub(super) fn fixed(&self, (root, fields): &Path) -> bool {
        fn owned(ty: &Ty, fields: &[String]) -> bool {
            let Some((name, rest)) = fields.split_first() else {
                return true;
            };
            match ty {
                T::Optional(ty) | T::Nullable(ty) => owned(ty, fields),
                T::Union(cases) => cases.iter().all(|case| owned(case, fields)),
                T::Record(members) => members.get(name).is_none_or(|field| owned(&field.ty, rest)),
                T::Match(_) => true,
                _ => false,
            }
        }
        self.sources[root.0.as_str()].stable.contains(&root.1)
            && self.values.get(root).is_some_and(|ty| {
                (self.events.contains(root) || matches!(ty.present(), T::Match(_)))
                    && owned(ty, fields)
            })
    }

    /// Checks a loop. Each round starts with what holds before the loop and at
    /// the end of every round. So the loop is checked again without what the
    /// end of a round does not keep, until it keeps everything. `rest` is what
    /// follows the body and each `continue`. The loop ends only at a `break`,
    /// and `round` and `rest` add the other exits as breaks. Reports whether
    /// there is no exit.
    pub(super) fn repeat(
        &mut self,
        span: Span,
        mut round: impl FnMut(&mut Self) -> Result<bool>,
        mut rest: impl FnMut(&mut Self) -> Result<()>,
    ) -> Result<bool> {
        let place = (self.file.clone(), span.start);
        let around = (self.breaks.take(), self.continues.take());
        let comparisons = self.comparisons.len();
        // An outer loop checks this one again with the same facts or fewer.
        let mut dropped = self.dropped.remove(&place).unwrap_or_default();
        let mut start = self.flow.facts.clone();
        start.retain(|path, ty| dropped.get(path) != Some(ty));
        self.loops += 1;
        loop {
            self.flow.facts = start.clone();
            (self.breaks, self.continues) = (None, None);
            let result = round(self).and_then(|ended| {
                let mut next = self.continues.take();
                if !ended {
                    arrive(&mut next, &self.flow.facts);
                }
                let Some(next) = next else {
                    return Ok(None);
                };
                self.flow.facts = next;
                rest(self)?;
                Ok(Some(std::mem::take(&mut self.flow.facts)))
            });
            let end = result.map_err(|error| self.changed_in_loop(error, span, &dropped))?;
            let before = start.len();
            for (path, ty) in std::mem::take(&mut start.facts) {
                let keeps = end.as_ref().is_none_or(|end| end.get(&path) == Some(&ty));
                if keeps {
                    &mut start.facts
                } else {
                    &mut dropped
                }
                .insert(path, ty);
            }
            if start.len() == before {
                break;
            }
            // Forget the types of the variables that the loop declares.
            let source = &self.sources[self.file.as_str()];
            self.values.retain(|(file, symbol), _| {
                *file != self.file
                    || source.decls.get(symbol).is_none_or(|declaration| {
                        let inner = declaration.span();
                        inner.start < span.start || span.end < inner.end
                    })
            });
            self.comparisons.truncate(comparisons);
        }
        self.dropped.insert(place, dropped);
        self.loops -= 1;
        if self.loops == 0 && !self.comparisons.is_empty() {
            return Err(self.comparisons.remove(0));
        }
        let ends = self.breaks.is_none();
        self.flow.facts = self.breaks.take().unwrap_or(start);
        (self.breaks, self.continues) = around;
        Ok(ends)
    }

    /// Explains an error at an expression that uses what the loop changes.
    fn changed_in_loop(&self, mut error: Diagnostic, span: Span, dropped: &FactMap) -> Diagnostic {
        const ADVICE: &str = "Test it in the loop, or read it into a `const` before the loop.";
        let source = self.source();
        let text = source.program.source_text;
        let word = |c: char| c.is_alphanumeric() || c == '_' || c == '$';
        let line = text.lines().nth(error.line.saturating_sub(1)).unwrap_or("");
        let mut column = 1;
        let start = line.find(|c: char| {
            column += c.len_utf16();
            column > error.column
        });
        let rest = &line[start.unwrap_or(line.len())..];
        let assigned = source.assigned.range(span.start..span.end);
        let mut assigned: Set<_> = assigned.map(|(_, symbol)| symbol).collect();
        if self.changes_in(span) == Some(true) {
            assigned.extend(&source.captured);
        }
        // The error starts at the expression, so the first name in it counts.
        let changed = dropped
            .keys()
            .filter(|((file, root), fields)| {
                *file == self.file && (!fields.is_empty() || assigned.contains(root))
            })
            .filter_map(|((_, root), fields)| {
                let (&at, _) = source.refs.iter().find(|(_, symbol)| *symbol == root)?;
                let mut name = text[at as usize..].split(|c| !word(c)).next()?.to_owned();
                for field in fields {
                    name = format!("{name}.{field}");
                }
                let place = rest.match_indices(&name).map(|(at, _)| at).find(|&at| {
                    !rest[..at].ends_with(|c| word(c) || c == '.')
                        && !rest[at + name.len()..].starts_with(word)
                })?;
                Some((place, name))
            })
            .min();
        if let Some((_, name)) = changed
            && error.file == self.file
            && !error.message.ends_with(ADVICE)
        {
            error.message = format!(
                "{}. The loop changes `{name}`, so what the code before the loop shows about \
                 it does not hold in every round. {ADVICE}",
                error.message.trim_end_matches('.')
            );
        }
        error
    }

    /// The type of `e` after a test that finds a value which the known type
    /// `ty` can exclude. Then the code after the test never runs, or it runs in
    /// a later round of a loop, which starts from the declared type. So this
    /// forgets what is known about the value, and then about the records around
    /// it, until the type has such a value.
    fn found(
        &mut self,
        e: &'a Expression<'a>,
        (root, fields): &Path,
        mut ty: Ty,
        excluded: impl Fn(&mut Self, &Ty) -> Result<bool>,
    ) -> Result<Ty> {
        for length in (0..=fields.len()).rev() {
            if !excluded(self, &ty)? {
                break;
            }
            self.flow.facts.unreachable = true;
            let path = (root.clone(), fields[..length].to_vec());
            let Some(known) = self.flow.facts.remove(&path) else {
                continue;
            };
            if let Ok(found) = self.expr(e, None) {
                ty = found;
                continue;
            }
            // The declared record can be absent, or have no such field.
            let record = (length..fields.len())
                .fold(e, |e, _| e.as_member_expression().map_or(e, |m| m.object()));
            let declared = self.expr(record, None)?.present();
            self.flow.facts.insert(path.clone(), declared);
            if let Ok(found) = self.expr(e, None) {
                ty = found;
                continue;
            }
            // What is known about the records around it does not change `ty`.
            self.flow.facts.insert(path, known);
            break;
        }
        Ok(ty)
    }

    /// Narrows `e` after a test for equality with a value of the type `v`.
    pub(super) fn refine(&mut self, e: &'a Expression<'a>, v: &Ty, equal: bool) -> Result<()> {
        self.narrowing(|c| c.refine_value(e, v, equal))
    }

    /// Runs `narrow`, which reads parts of a test again with what the test
    /// found. The test itself ran before that, so the types that are recorded
    /// for its parts stay.
    fn narrowing<T>(&mut self, narrow: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let outer = std::mem::replace(&mut self.narrows, true);
        let result = narrow(self);
        self.narrows = outer;
        result
    }

    fn refine_value(&mut self, e: &'a Expression<'a>, v: &Ty, equal: bool) -> Result<()> {
        let Some(path) = self.narrowable(e)? else {
            return Ok(());
        };
        let ty = self.expr(e, None)?;
        let ty = self.found(e, &path, ty, |checker, ty| {
            Ok(if equal {
                !checker.equality_overlap(ty, v)?
            } else {
                ty == v && matches!(v, T::Undefined | T::Null | T::Literal(_))
            })
        })?;
        let narrowed = match (&ty, v) {
            (T::Optional(t), T::Undefined) | (T::Nullable(t), T::Null) => {
                if equal {
                    v.clone()
                } else {
                    (**t).clone()
                }
            }
            (T::Optional(t), T::Null) if t.admits_null() => match &**t {
                _ if equal => T::Null,
                T::Null => T::Undefined,
                t => t.present().optional(),
            },
            (T::Union(parts), T::Literal(_)) => {
                let keep: Vec<_> = parts
                    .iter()
                    .filter(|x| (*x == v) == equal)
                    .cloned()
                    .collect();
                if keep.is_empty() {
                    return Ok(());
                }
                self.union(keep, e.span())?
            }
            _ => return Ok(()),
        };
        if let Some(m) = e.as_member_expression() {
            self.refine_tag(m, v, equal)?;
        }
        self.flow.facts.insert(path, narrowed);
        Ok(())
    }

    /// Keeps the records of a tagged union whose field `m` can have the tested
    /// value `v`, or another one if the test found them different. A union that
    /// can be absent or `null` stays so.
    fn refine_tag(&mut self, m: &'a MemberExpression<'a>, v: &Ty, equal: bool) -> Result<()> {
        let (Some(path), Some((_, name))) =
            (self.narrowable(m.object())?, m.static_property_info())
        else {
            return Ok(());
        };
        let known = self.expr(m.object(), None)?;
        let T::Union(records) = known.present() else {
            return Ok(());
        };
        let tag = |record: &Ty| {
            record
                .fields()
                .and_then(|f| f.get(name))
                .map(|f| f.ty.clone())
        };
        let keep: Vec<_> = records
            .iter()
            .filter(|record| match tag(record) {
                Some(T::Union(tags)) if equal => tags.contains(v),
                Some(T::Union(tags)) => tags.iter().any(|tag| tag != v),
                Some(tag) => (tag == *v) == equal,
                None => false,
            })
            .cloned()
            .collect();
        if !keep.is_empty() {
            let mut kept = self.union(keep, m.span())?;
            if known.admits_null() {
                kept = T::Nullable(kept.into());
            }
            if matches!(known, T::Optional(_)) {
                kept = kept.optional();
            }
            self.flow.facts.insert(path, kept);
        }
        Ok(())
    }

    /// Records what holds after the condition `e` was found true or false.
    pub(super) fn narrow(&mut self, e: &'a Expression<'a>, yes: bool) -> Result<()> {
        self.narrowing(|c| c.narrow_condition(e, yes))
    }

    fn narrow_condition(&mut self, e: &'a Expression<'a>, yes: bool) -> Result<()> {
        match e {
            Expression::ParenthesizedExpression(p) => self.narrow(&p.expression, yes)?,
            Expression::UnaryExpression(u) if u.operator.as_str() == "!" => {
                self.narrow(&u.argument, !yes)?
            }
            Expression::LogicalExpression(l)
                if matches!((l.operator.as_str(), yes), ("&&", true) | ("||", false)) =>
            {
                self.narrow(&l.left, yes)?;
                // The right side runs after the left test and can change what
                // that test read.
                self.forget_changed(l.right.span());
                self.narrow(&l.right, yes)?
            }
            Expression::BinaryExpression(b) if matches!(b.operator.as_str(), "===" | "!==") => {
                for (x, y) in [(&b.left, &b.right), (&b.right, &b.left)] {
                    if self.path(x).is_some()
                        && matches!(
                            y,
                            Expression::Identifier(_)
                                | Expression::NullLiteral(_)
                                | Expression::StringLiteral(_)
                        )
                    {
                        let v = self.expr(y, None)?;
                        self.refine(x, &v, yes == (b.operator.as_str() == "==="))?;
                    } else if let Expression::ChainExpression(chain) = x
                        && matches!(
                            y,
                            Expression::Identifier(_)
                                | Expression::NullLiteral(_)
                                | Expression::StringLiteral(_)
                                | Expression::NumericLiteral(_)
                                | Expression::BooleanLiteral(_)
                        )
                    {
                        let v = self.expr(y, None)?;
                        if yes == (b.operator.as_str() == "===") {
                            if v.excludes_absence() {
                                self.narrow_chain(chain, Found::equal_to(&v))?;
                                if matches!(v, T::Literal(_))
                                    && let Some(m) = chain.expression.as_member_expression()
                                {
                                    self.refine_tag(m, &v, true)?;
                                }
                            }
                        } else if v == T::Undefined {
                            self.narrow_chain(chain, Found::Present)?;
                        } else if matches!(v, T::Literal(_))
                            && let Some(m) = chain.expression.as_member_expression()
                            && crate::frontend::chain_links(m).len() == 1
                        {
                            self.refine_tag(m, &v, false)?;
                        }
                    }
                }
            }
            Expression::CallExpression(call) => {
                if let Expression::Identifier(id) = &call.callee
                    && let T::Author(n) = self.identifier(id)?
                    && let Some(arg) = call.arguments.first().and_then(Argument::as_expression)
                    && let Some(k) = self.narrowable(arg)?
                {
                    let mut t = self.expr(arg, None)?;
                    // An earlier guard found this value ready or unavailable.
                    // A later round of a loop can find the opposite.
                    if !matches!(t, T::Available(_))
                        && let Some(known) = self.flow.facts.remove(&k)
                    {
                        let declared = self.expr(arg, None)?;
                        if matches!(declared, T::Available(_)) {
                            t = declared;
                        } else {
                            self.flow.facts.insert(k.clone(), known);
                        }
                    }
                    let narrowed = match (n.as_str(), yes, t) {
                        ("isReady", true, T::Available(x))
                        | ("isUnavailable", false, T::Available(x)) => (*x).clone(),
                        ("isUnavailable", true, _) | ("isReady", false, _) => Self::reasons(),
                        (
                            "isPending" | "isSyncing" | "isRefused" | "hasError" | "isObsolete",
                            true,
                            _,
                        ) => {
                            let tag = match n.as_str() {
                                "isPending" => "pending",
                                "isSyncing" => "syncing",
                                "isRefused" => "refused",
                                "hasError" => "error",
                                _ => "obsolete",
                            };
                            self.reason(&T::Literal(tag.into()), call.span)?
                        }
                        _ => return Ok(()),
                    };
                    self.flow.facts.insert(k, narrowed);
                }
            }
            Expression::ChainExpression(chain) => {
                if yes {
                    self.narrow_chain(chain, Found::Value)?;
                }
            }
            _ => {
                if yes && let Some(p) = self.narrowable(e)? {
                    let ty = self.expr(e, None)?;
                    let ty =
                        self.found(e, &p, ty, |_, ty| Ok(matches!(ty, T::Undefined | T::Null)))?;
                    self.flow.facts.insert(p, ty.present());
                }
            }
        }
        Ok(())
    }

    /// Narrows what an optional chain read, after a test that found a value:
    /// the receivers of its `?.` and its last field.
    fn narrow_chain(&mut self, chain: &'a ChainExpression<'a>, found: Found) -> Result<()> {
        let (member, field) = match &chain.expression {
            ChainElement::CallExpression(call) => (call.callee.as_member_expression(), false),
            element => (element.as_member_expression(), true),
        };
        let Some(member) = member else {
            return Ok(());
        };
        for link in crate::frontend::chain_links(member) {
            if link.optional() && self.narrowable(link.object())?.is_some() {
                self.narrow(link.object(), true)?;
            }
        }
        if field && self.narrowable(member.object())?.is_some() {
            let object = self.expr(member.object(), None)?;
            let Some(path) = self.chain_path(member, &object) else {
                return Ok(());
            };
            let ty = self.read_member(member, object, false)?;
            let found = match found {
                Found::Null => T::Null,
                Found::Present => ty.without_absence(),
                Found::Value => ty.present(),
            };
            if found != ty {
                self.flow.facts.insert(path, found);
            }
        }
        Ok(())
    }

    pub(super) fn member(&mut self, obj: Ty, name: &str, s: Span) -> Result<Ty> {
        self.step(|c| {
            if let Some(f) = obj.fields().and_then(|fs| fs.get(name)) {
                if f.attributes.iter().any(|(name, _)| name == "PerSession") {
                    c.session_reads += 1;
                }
                return Ok(f.ty.clone());
            }
            let owner = match &obj {
                T::Parameter(_, Some(bound)) => return c.member((**bound).clone(), name, s),
                T::Author(n) if n == "cfcAtom" && name == "user" => {
                    return Ok(T::Function(
                        vec![T::String].into(),
                        T::record([
                            (
                                "type",
                                T::Literal("https://commonfabric.org/cfc/atom/User".into()),
                            ),
                            ("subject", T::String),
                        ])
                        .into(),
                        Effect::PURE,
                    ));
                }
                T::Namespace(file) => {
                    return c.value(
                        c.lookup(file, name)
                            .ok_or_else(|| c.bad(s, "missing export"))?,
                        s,
                    );
                }
                T::Ref(k) => {
                    let row = c
                        .aliases
                        .get(k)
                        .cloned()
                        .ok_or_else(|| c.bad(s, "unresolved recursive row"))?;
                    return c.member(row, name, s);
                }
                T::Union(_) if obj.string_enum() => return c.member(T::String, name, s),
                T::Union(xs) => {
                    let mut ts = vec![];
                    for x in xs.iter() {
                        ts.push(c.member(x.clone(), name, s)?)
                    }
                    if ts.windows(2).all(|w| w[0] == w[1])
                        && let Some(t) = ts.first()
                    {
                        return Ok(t.clone());
                    }
                    if xs.iter().all(|t| t.fields().is_some()) {
                        let mut literals = Set::new();
                        if !ts.iter().all(|t| matches!(t,T::Literal(l) if literals.insert(l))) {
                            return Err(c.error(s, &format!("narrow the union before reading `{name}` with different field types")));
                        }
                    }
                    return c.union(ts, s);
                }
                T::Match(groups) => return c.match_member(groups, name, s),
                T::Nullable(_) => {
                    return Err(c.error(
                        s,
                        &format!(
                            "the value can be null here, so `{name}` cannot be read. Test the \
                             value first, use `?.`, or give another value with `||`, since `??` \
                             replaces `undefined` and keeps `null`"
                        ),
                    ));
                }
                T::Optional(_) | T::Available(_) => {
                    let message = "narrow the receiver before reading this field";
                    return Err(c.error(s, &format!("{message}. {ABSENT}")));
                }
                T::Tuple(_) | T::Bytes if name == "length" => return Ok(T::Number),
                T::Blob if name == "type" => return Ok(T::String),
                T::Blob if name == "size" => return Ok(T::Number),
                T::Text if name=="version"=>return Ok(T::Number),
                T::Builtin(owner) if owner == "space" => {
                    return Ok(T::Method(obj.into(), name.into()));
                }
                T::Builtin(owner) if owner == "Temporal" => {
                    return Temporal::named(name)
                        .map(T::Constructor)
                        .ok_or_else(|| c.error(s, &temporal::missing(name)));
                }
                T::Constructor(kind) => {
                    return match kind.member(&format!(".{name}")) {
                        Some(_) if name != "new" => Ok(T::Method(obj.into(), name.into())),
                        _ => Err(c.error(s, &kind.unknown(name))),
                    };
                }
                T::Temporal(kind) => {
                    let member = kind
                        .member(name)
                        .ok_or_else(|| c.error(s, &kind.unknown(name)))?;
                    if member.parameters.is_some() {
                        return Ok(T::Method(obj.into(), name.into()));
                    }
                    let result = member.result.clone();
                    c.facts.dates.insert(
                        (c.file.clone(), s.start, s.end),
                        DateUse::property(obj, member),
                    );
                    return Ok(result);
                }
                T::Headers(_) if name == "get" => {
                    return Ok(T::Method(obj.into(), name.into()));
                }
                T::Text if c.table.members["Text"].contains_key(name)=>"Text",
                T::Writable(_) => "Writable",
                T::Pattern(..) => "PatternRef",
                T::Array(_, Mode::Collection)
                    if c.table.members["Collection"].contains_key(name) =>
                {
                    "Collection"
                }
                _ => obj.owner(),
            };
            if let Some(op) = c.table.standard.get(owner).and_then(|m| m.get(name)) {
                if matches!(name, "size" | "length") {
                    return Ok(T::Number);
                }
                if op.writes && matches!(obj, T::Array(_, Mode::Readonly | Mode::Collection)) {
                    return Err(c.mutation_error(s, &obj, name));
                }
            } else if !c
                .table
                .members
                .get(owner)
                .is_some_and(|m| m.contains_key(name))
            {
                if obj.fields().is_some() {
                    return Err(c.error(s, &format!("unknown field {name}")));
                }
                return Err(c.bad(s, &format!("unsupported member {name} for {}", obj.plan())));
            }
            Ok(T::Method(obj.into(), name.into()))
        })
    }
    pub(super) fn index(&mut self, obj: Ty, key: Ty, s: Span) -> Result<Ty> {
        if matches!(&key,T::Author(n) if n=="TITLE") && matches!(obj, T::Instance(_)) {
            return self.member(obj, "[TITLE]", s);
        }
        if matches!(&key,T::Author(n) if n=="UI") && matches!(obj, T::Instance(_)) {
            return self.member(obj, "[UI]", s);
        }
        if let T::Literal(n) = key {
            let n = std::str::from_utf8(n.index_key())
                .map_err(|_| self.bad(s, "expected a Unicode field name"))?;
            return self.member(obj, n, s);
        }
        if let T::Match(groups) = &obj {
            return self.match_text(groups, &key, s);
        }
        self.require(&key, &T::Number, s)?;
        if matches!(obj, T::Nullable(_) | T::Optional(_)) {
            let name = match &key {
                T::Numeric(n) => n,
                _ => "[…]",
            };
            return self.member(obj, name, s);
        }
        if matches!(obj, T::String | T::Text | T::Literal(_)) {
            return Ok(T::String.optional());
        }
        if let (T::Tuple(ts), T::Numeric(n)) = (&obj, &key)
            && let Ok(i) = n.parse::<usize>()
            && let Some(t) = ts.get(i)
        {
            return Ok(t.clone());
        }
        // JavaScript gives `undefined` for a position without an element.
        if matches!(obj, T::Array(..))
            && let Some(t) = obj.item()
        {
            return Ok(t.optional());
        }
        Err(self.error(s, "expected an array or a constant key"))
    }
    fn read(&mut self, m: &'a MemberExpression<'a>, write: bool) -> Result<Ty> {
        let obj = self.expr(m.object(), None)?;
        self.read_member(m, obj, write)
    }

    pub(super) fn chain(&mut self, m: &'a MemberExpression<'a>) -> Result<Ty> {
        let links = crate::frontend::chain_links(m);
        let mut obj = self.expr(links[0].object(), None)?;
        // Only the completed chain includes the short-circuit result.
        // An optional field on the continuing path needs its own guard.
        let mut optional = false;
        let mut path = None;
        for link in links {
            if self.loops > 0 && link.optional() && matches!(obj, T::Undefined | T::Null) {
                return Ok(T::Undefined);
            }
            if link.optional() && matches!(obj, T::Optional(_) | T::Nullable(_)) {
                optional = true;
                obj = obj.present();
            }
            path = self.chain_path(link, &obj);
            obj = self.step(|c| c.read_member(link, obj, false))?;
        }
        // A test narrowed the value that the chain reads.
        if let Some(found) = path.and_then(|path| self.flow.facts.get(&path)) {
            return Ok(found.clone());
        }
        Ok(if optional { obj.optional() } else { obj })
    }

    fn read_member(&mut self, m: &'a MemberExpression<'a>, obj: Ty, write: bool) -> Result<Ty> {
        if write
            && let Some((_, f)) = m.static_property_info()
            && match &obj {
                T::Union(arms) => {
                    let first = arms[0].fields().and_then(|fs| fs.get(f));
                    first.is_none_or(|x| x.readonly)
                        || arms
                            .iter()
                            .any(|t| t.fields().and_then(|fs| fs.get(f)) != first)
                }
                _ => obj
                    .fields()
                    .and_then(|fs| fs.get(f))
                    .is_none_or(|f| f.readonly),
            }
        {
            return Err(self.error(m.span(), "field is not writable"));
        }
        let ty = match m {
            MemberExpression::StaticMemberExpression(x) => {
                self.member(obj, x.property.name.as_str(), x.span)?
            }
            MemberExpression::ComputedMemberExpression(x) => {
                if write && matches!(obj, T::Array(_, Mode::Readonly | Mode::Collection)) {
                    return Err(self.error(x.span, "index is not writable"));
                }
                let key = self.expr(&x.expression, None)?;
                let element = match &obj {
                    T::Array(item, _)
                        if write
                            || crate::frontend::first_segment(x)
                            || self.first_rows.contains(&(self.file.clone(), x.span.start)) =>
                    {
                        Some((**item).clone())
                    }
                    _ => None,
                };
                let read = self.index(obj, key, x.span)?;
                element.unwrap_or(read)
            }
            MemberExpression::PrivateFieldExpression(x) => {
                return Err(self.bad(x.span, "private field"));
            }
        };
        if write
            && matches!(ty.present(), T::Instance(_))
            && let Some((_, name)) = m.static_property_info()
            && let Expression::Identifier(owner) = m.object().get_inner_expression()
            && let Some(key) = self.symbol(owner)
        {
            self.facts
                .instance_writes
                .insert((self.file.clone(), m.span().start), (key, name.to_owned()));
        }
        Ok(ty)
    }
    // Only a let owned by the enclosing function can be accumulated
    // locally. Writes through members and module bindings remain effects.
    fn local_accumulator(&self, target: &SimpleAssignmentTarget) -> bool {
        let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target else {
            return false;
        };
        let [.., outer, inner] = self.bodies.as_slice() else {
            return false;
        };
        if self.for_each != Some(*inner) {
            return false;
        }
        let Some(key) = self.symbol(id) else {
            return false;
        };
        matches!(self.source().decls.get(&key.1),Some(AstKind::VariableDeclarator(v))
            if v.kind==VariableDeclarationKind::Let && outer.start<=v.span.start && v.span.end<=outer.end)
    }

    /// Classifies an assignment. A name can hold a stored row, so a member
    /// is local only when the name always holds the literal record it was
    /// declared with.
    fn assigned(&self, target: &SimpleAssignmentTarget<'a>) -> Effect {
        if let Some(array) = self.written_array(target) {
            return self.changed_array(array);
        }
        let (id, member) = match target {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => (&**id, false),
            _ => match target
                .as_member_expression()
                .map(|m| m.object().get_inner_expression())
            {
                Some(Expression::Identifier(id)) => (&**id, true),
                _ => return Effect::STATE,
            },
        };
        let source = self.source();
        match self.symbol(id) {
            Some((_, symbol))
                if !source.module.contains(&symbol)
                    && (!member
                        || source.stable.contains(&symbol)
                            && matches!(
                                source.decls.get(&symbol),
                                Some(AstKind::VariableDeclarator(v))
                                    if matches!(
                                        v.init.as_ref().map(|e| e.get_inner_expression()),
                                        Some(Expression::ObjectExpression(_))
                                    )
                            )) =>
            {
                Effect::LOCAL
            }
            _ => Effect::STATE,
        }
    }

    /// The array of which `target`, which was checked before, is an element.
    fn written_array<'t>(
        &self,
        target: &'t SimpleAssignmentTarget<'a>,
    ) -> Option<&'t Expression<'a>> {
        let SimpleAssignmentTarget::ComputedMemberExpression(m) = target else {
            return None;
        };
        let object = m.object.get_inner_expression().span();
        let place = (self.file.clone(), object.start, object.end);
        matches!(self.facts.expressions.get(&place), Some(T::Array(..))).then_some(&m.object)
    }

    /// Classifies a change to the elements of the mutable array `e`. State
    /// enters a function as a parameter, so a member of one can be stored.
    pub(super) fn changed_array(&self, e: &Expression) -> Effect {
        match e.get_inner_expression() {
            Expression::LogicalExpression(l) => {
                return self
                    .changed_array(&l.left)
                    .and(self.changed_array(&l.right));
            }
            Expression::ConditionalExpression(c) => {
                return self
                    .changed_array(&c.consequent)
                    .and(self.changed_array(&c.alternate));
            }
            _ => {}
        }
        let mut root = e.get_inner_expression();
        let mut member = false;
        while let Some(m) = root.as_member_expression() {
            root = m.object().get_inner_expression();
            member = true;
        }
        match root {
            Expression::Identifier(id) => match self.symbol(id) {
                Some((_, symbol)) if self.source().module.contains(&symbol) => Effect::STATE,
                Some((_, symbol)) if member && self.source().parameters.contains_key(&symbol) => {
                    Effect::STATE
                }
                Some(_) => Effect::LOCAL,
                None => Effect::STATE,
            },
            Expression::ArrayExpression(_)
            | Expression::CallExpression(_)
            | Expression::NewExpression(_) => Effect::LOCAL,
            _ => Effect::STATE,
        }
    }

    fn target(&mut self, t: &'a SimpleAssignmentTarget<'a>) -> Result<Ty> {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = t {
            let k = self
                .symbol(id)
                .ok_or_else(|| self.bad(t.span(), "unknown assignment target"))?;
            if self.source().constant.contains(&k.1) {
                return Err(self.error(t.span(), "cannot assign to const"));
            }
            return self.identifier(id);
        }
        let m = t
            .as_member_expression()
            .ok_or_else(|| self.bad(t.span(), "write a field or binding"))?;
        self.read(m, true)
    }
    /// The type of what `target` holds before a change by `+=` or `++`. An
    /// array can have no element at the position.
    fn element_or(&self, target: &SimpleAssignmentTarget<'a>, ty: &Ty) -> Ty {
        match self.written_array(target) {
            Some(_) => ty.clone().optional(),
            None => ty.clone(),
        }
    }
    /// Ends the narrowing of what an assignment changes. A variable keeps it if
    /// the assigned value has the narrowed type too, and a value that is always
    /// there narrows the variable. `&&=` can leave the old value.
    fn assign(
        &mut self,
        target: &'a SimpleAssignmentTarget<'a>,
        value: &Ty,
        op: &str,
    ) -> Result<()> {
        let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target else {
            // No test narrows an element of an array.
            if self.written_array(target).is_none() {
                self.forget_fields(target.span());
            }
            return Ok(());
        };
        let Some(key) = self.symbol(id) else {
            return Ok(());
        };
        let known = self.flow.facts.remove(&(key.clone(), vec![]));
        self.flow.facts.retain(|(root, _), _| *root != key);
        if let Some(ty) = known
            && self.assignable(value, &ty)?
        {
            self.flow.facts.insert((key, vec![]), ty);
        } else if op != "&&=" && value.excludes_absence() {
            let declared = self.identifier(id)?;
            if let T::Optional(ty) = declared {
                self.flow.facts.insert((key, vec![]), (*ty).clone());
            }
        }
        Ok(())
    }
    fn object(&mut self, o: &'a ObjectExpression<'a>, expected: Option<&Ty>) -> Result<Ty> {
        let mut fs = Fields::new();
        let mut want = expected.map(T::present);
        if let Some(T::Union(xs)) = &want {
            for prop in &o.properties {
                if let ObjectPropertyKind::ObjectProperty(p) = prop
                    && let Expression::StringLiteral(l) = &p.value
                {
                    let key = self.property_key(&p.key)?;
                    if let Some(index) = T::tagged_case(xs, &key, &literal(l)) {
                        want = Some(xs[index].clone());
                        break;
                    }
                }
            }
        }
        let fields = want.as_ref().and_then(T::fields);
        // Explicit fields can override a spread. Two explicit fields collide
        // even when a spread separates them.
        let mut declared = Set::new();
        for prop in &o.properties {
            match prop {
                ObjectPropertyKind::SpreadProperty(sp) => {
                    let t = self.expr(&sp.argument, None)?;
                    let items = t
                        .fields()
                        .ok_or_else(|| self.error(sp.span, "spread requires a record"))?;
                    self.budget.charge(&self.file, items.len())?;
                    if matches!(t, T::Instance(_)) {
                        // An instance supplies only missing names. Explicit
                        // fields win on either side of the delegate.
                        for (name, field) in items {
                            fs.entry(name.clone()).or_insert_with(|| field.clone());
                        }
                    } else {
                        for (key, item) in items {
                            let mut item = item.clone();
                            // A field that the spread can leave out keeps its
                            // earlier value.
                            if let (T::Optional(value), Some(earlier)) = (&item.ty, fs.get(key)) {
                                item.ty =
                                    self.join(earlier.ty.clone(), (**value).clone(), sp.span)?;
                            } else if declared.contains(key) {
                                return Err(self
                                    .error(sp.span, &format!("spread overwrites field `{key}`")));
                            }
                            fs.insert(key.clone(), item);
                        }
                    }
                }
                ObjectPropertyKind::ObjectProperty(p) => {
                    if p.method || p.kind != PropertyKind::Init {
                        return Err(self.bad(p.span, "write a data field"));
                    }
                    let k = self.property_key(&p.key)?;
                    if !declared.insert(k.clone()) {
                        return Err(self.error(p.span, &format!("duplicate field `{k}`")));
                    }
                    let field = if let Some(f) = fields.and_then(|fs| fs.get(&k)) {
                        let mut field = f.clone();
                        let actual = self.checked(&p.value, &f.ty)?;
                        field.ty =
                            if matches!(f.ty.present(), T::Union(_) | T::Literal(_) | T::Text) {
                                actual
                            } else {
                                actual.wide()
                            };
                        field
                    } else {
                        if fields.is_some()
                            && !matches!(k.as_str(), "[UI]" | "[TITLE]")
                            && !self
                                .facts
                                .presentations
                                .contains_key(&(self.file.clone(), p.key.span().start))
                        {
                            return Err(self.error(p.span, &format!("unexpected field {k}")));
                        }
                        let context = match (&*k, p.value.get_inner_expression()) {
                            ("ceiling", Expression::ArrayExpression(a))
                                if a.elements.is_empty() =>
                            {
                                Some(T::Principal.array())
                            }
                            ("tools" | "responseHeaders", Expression::ArrayExpression(a))
                                if a.elements.is_empty() =>
                            {
                                Some(T::String.array())
                            }
                            _ => None,
                        };
                        let actual = self.expr(&p.value, context.as_ref())?;
                        Field::new(if actual == T::Text {
                            actual
                        } else {
                            actual.wide()
                        })
                    };
                    if self
                        .facts
                        .presentations
                        .contains_key(&(self.file.clone(), p.key.span().start))
                        && !matches!(field.ty, T::View)
                    {
                        return Err(self.error(p.span, "expected JSX for a named presentation"));
                    }
                    if k == "[TITLE]"
                        && (!p.computed
                            || !matches!(field.ty.present().wide(), T::String | T::Undefined))
                    {
                        return Err(self.error(p.span, "expected a string title"));
                    }
                    fs.insert(k, field);
                }
            }
        }
        let value = T::Record(fs.into());
        if let Some(T::Row(k, f)) = want {
            self.require(&value, &T::Record(f.clone()), o.span)?;
            return Ok(T::Row(k, f));
        }
        Ok(value)
    }
    fn array(&mut self, a: &'a ArrayExpression<'a>, want: Option<&Ty>) -> Result<Ty> {
        let expected = want.map(T::present);
        let item = expected.as_ref().and_then(T::item);
        let mut types = vec![];
        for (i, el) in a.elements.iter().enumerate() {
            let target = if let Some(T::Tuple(ts)) = &expected {
                ts.get(i)
            } else {
                item.as_ref()
            };
            let t = if let ArrayExpressionElement::SpreadElement(sp) = el {
                self.expr(&sp.argument, None)?
                    .item()
                    .ok_or_else(|| self.error(sp.span, "expected iterable"))?
            } else {
                let e = el
                    .as_expression()
                    .ok_or_else(|| self.bad(el.span(), "array hole"))?;
                self.expr(e, target)?
            };
            if let Some(w) = target {
                self.require(&t, w, el.span())?
            }
            let ty = match t {
                T::Optional(item) => item.wide().optional(),
                t => t.wide(),
            };
            let written = match el {
                ArrayExpressionElement::SpreadElement(sp) => {
                    items_of(self.source(), &in_place(&sp.argument), None)
                }
                _ => el.as_expression().map(in_place).unwrap_or_default(),
            };
            types.push((ty, written));
        }
        if let Some(T::Tuple(ts)) = expected {
            if ts.len() != types.len() {
                return Err(self.error(a.span, "tuple length mismatch"));
            }
            return Ok(T::Tuple(ts));
        }
        if let Some(t) = item {
            return Ok(t.array());
        }
        let mut ts = types.into_iter();
        let mut t = ts
            .next()
            .ok_or_else(|| self.bad(a.span, "write an element type for the empty array"))?;
        for (ty, written) in ts {
            // Entries of one type are the common case.
            if t.0 != ty {
                t.0 = self.join_values((t.0, &t.1), (ty, &written), a.span)?;
            }
            t.1 = both(t.1, written);
        }
        Ok(t.0.array())
    }
    fn equality_overlap(&mut self, l: &Ty, r: &Ty) -> Result<bool> {
        for (value, other) in [(l, r), (r, l)] {
            // A literal need only fit the constraint to be a possible value
            // of T. Distinct parameters with the same bound stay distinct.
            let target = match value {
                T::Literal(_) | T::Numeric(_) | T::IntLiteral(_) | T::Boolean(_) => {
                    other.upper_bound()
                }
                _ => other,
            };
            if self.assignable(value, target)?
                || matches!((value, target), (T::Literal(_), T::Text))
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
    /// Requires that two values can be equal. A loop checks its body several
    /// times, so an error in one counts only once the loop is known.
    pub(super) fn comparable(&mut self, l: &Ty, r: &Ty, op: &str, s: Span) -> Result<()> {
        self.computable(l, r, op, s)?;
        if [l, r].iter().any(|t| t.present() == T::Opaque)
            && !matches!(
                (l, r),
                (T::Optional(_), T::Undefined) | (T::Undefined, T::Optional(_))
            )
        {
            return Err(self.error(s, UNKNOWN));
        }
        // TypeScript accepts the test of a value that is always there.
        if [l, r].contains(&&T::Undefined) || self.equality_overlap(l, r)? {
            return Ok(());
        }
        let (a, b) = (l.upper_bound().wide(), r.upper_bound().wide());
        let error = if a == b {
            self.error(s, "compared literals have no overlap")
        } else {
            let operands = format!("{} and {}", a.plan(), b.plan());
            self.error(s, &format!("invalid operands for {op}: {operands}"))
        };
        if self.loops == 0 {
            return Err(error);
        }
        self.comparisons.push(error);
        Ok(())
    }
    /// Refuses the operator between two dates, and for `time` before its call.
    fn computable(&self, l: &Ty, r: &Ty, op: &str, s: Span) -> Result<()> {
        if l.is_time() || r.is_time() {
            return Err(self.error(s, TIME));
        }
        let (l, r) = (l.upper_bound().present(), r.upper_bound().present());
        if let (T::Temporal(kind), T::Temporal(_)) = (&l, &r) {
            return Err(self.error(s, &kind.operator(op)));
        }
        Ok(())
    }
    fn binary(&mut self, op: &str, l: Ty, r: Ty, s: Span) -> Result<Ty> {
        if matches!(op, "===" | "!==") {
            self.comparable(&l, &r, op, s)?;
            return Ok(T::Bool);
        }
        let operand = |t: &Ty| {
            let t = t.upper_bound();
            if matches!(op, "+" | "<" | ">" | "<=" | ">=") && t.string_enum() {
                T::String
            } else {
                t.wide()
            }
        };
        self.computable(&l, &r, op, s)?;
        let (a, b) = (operand(&l), operand(&r));
        let invalid = |c: &Self| {
            let operands = format!("{} and {}", a.plan(), b.plan());
            let mut message = format!("invalid operands for {op}: {operands}");
            if [&l, &r].iter().any(|t| matches!(t, T::Optional(_))) {
                message.push_str(&format!(". {ABSENT}"));
            }
            c.error(s, &message)
        };
        match op {
            "<" | ">" | "<=" | ">=" if a == b && matches!(a, T::String | T::Number | T::Int) => {
                Ok(T::Bool)
            }
            "+" if a == T::String && b == T::String => Ok(T::String),
            "+" | "-" | "*" | "/" | "%" | "**" if a == b && matches!(a, T::Int | T::Number) => {
                Ok(a)
            }
            "<<" | ">>" | "&" | "|" | "^" if a == T::Int && b == T::Int => Ok(a),
            _ => Err(invalid(self)),
        }
    }
    /// Records the type of an expression, with and without its parentheses.
    fn record(&mut self, e: &Expression, ty: &Ty) {
        let (outer, inner) = (e.span(), e.get_inner_expression().span());
        self.record_at(inner, ty);
        if outer != inner {
            self.record_at(outer, ty);
        }
    }

    pub(super) fn record_at(&mut self, span: Span, ty: &Ty) {
        let place = (self.file.clone(), span.start, span.end);
        if !self.narrows || !self.facts.expressions.contains_key(&place) {
            self.facts.expressions.insert(place, ty.clone());
        }
    }

    /// The type of an expression that was checked before.
    pub(super) fn checked_type(&self, e: &Expression) -> Option<&Ty> {
        let span = e.get_inner_expression().span();
        let place = (self.file.clone(), span.start, span.end);
        self.facts.expressions.get(&place)
    }

    /// Checks a condition. Only the truth of its operands counts, so they need
    /// no type in common.
    pub(super) fn condition(&mut self, e: &'a Expression<'a>) -> Result<Ty> {
        let l = match e.get_inner_expression() {
            Expression::LogicalExpression(l) if l.operator.as_str() != "??" => l,
            _ => {
                let ty = self.expr(e, None)?;
                self.testable(e, &ty)?;
                return Ok(ty);
            }
        };
        self.step(|c| {
            let reads = c.session_reads;
            c.condition(&l.left)?;
            let guard = c.session_guard;
            c.session_guard |= reads != c.session_reads;
            let saved = c.flow.facts.clone();
            c.narrow(&l.left, l.operator.as_str() == "&&")?;
            c.condition(&l.right)?;
            c.session_guard = guard;
            meet(&mut c.flow.facts, &saved);
            Ok(())
        })?;
        self.record(e, &T::Bool);
        let place = (self.file.clone(), l.span.start, l.span.end);
        self.facts.conditions.insert(place);
        Ok(T::Bool)
    }

    /// Refuses a value whose truth a condition cannot read.
    fn testable(&self, e: &Expression, ty: &Ty) -> Result<()> {
        match ty.present() {
            T::Temporal(kind) => Err(self.error(e.span(), &kind.always_true())),
            _ => Ok(()),
        }
    }

    pub(super) fn expr(&mut self, e: &'a Expression<'a>, expected: Option<&Ty>) -> Result<Ty> {
        let ty = self.step(|c| c.expression(e, expected))?;
        let inner = e.get_inner_expression();
        let span = inner.span();
        let region = match inner {
            Expression::ConditionalExpression(branch) if ty.nullable_view() => {
                // Keep the inferred nullable type. Only literal null and
                // view branches have a template representation.
                let renderable = |arm: &Expression| {
                    let span = arm.get_inner_expression().span();
                    matches!(arm.without_parentheses(), Expression::NullLiteral(_))
                        || matches!(
                            self.facts
                                .expressions
                                .get(&(self.file.clone(), span.start, span.end)),
                            Some(ty) if ty.placed()
                        )
                        || self
                            .facts
                            .regions
                            .contains_key(&(self.file.clone(), span.start))
                };
                renderable(&branch.consequent) && renderable(&branch.alternate)
            }
            Expression::LogicalExpression(l) if l.operator.as_str() != "&&" => {
                ty == T::View || ty.nullable_view()
            }
            Expression::ConditionalExpression(_) | Expression::LogicalExpression(_) => {
                ty == T::View
            }
            _ => false,
        };
        if region {
            self.facts
                .regions
                .insert((self.file.clone(), span.start), 1);
        }
        self.record(e, &ty);
        Ok(ty)
    }
    fn expression(&mut self, e: &'a Expression<'a>, expected: Option<&Ty>) -> Result<Ty> {
        use Expression::*;
        let s = e.span();
        let c = self;
        let child = c.place.take() == Some(s)
            || !c.placed_results.is_empty()
                && c.placed_results.contains(&(c.file.clone(), s.start, s.end));
        let left_of = c.left_side.take().filter(|(left, _)| *left == s);
        let left_of = left_of.map(|(_, operator)| operator);
        // Each row shows what the callback of such a `map` returns.
        if child
            && let CallExpression(call) = e
            && let Some(m) = call.callee.as_member_expression()
            && m.static_property_name() == Some("map")
            && let Some(ArrowFunctionExpression(row)) =
                call.arguments.first().and_then(|a| a.as_expression())
            && let Some(result) = crate::resolve::Body::arrow(row).returned()
        {
            let span = result.span();
            c.placed_results
                .insert((c.file.clone(), span.start, span.end));
        }
        if let Identifier(id) = e
            && c.symbol(id)
                .is_some_and(|key| c.session_bindings.contains(&key))
        {
            c.session_reads += 1;
        }
        if let Some(path) = c.path(e)
            && let Some(t) = c.flow.facts.get(&path).cloned()
        {
            // The lowering needs the types of what the value is read from too.
            if let Some(m) = e.as_member_expression() {
                c.expr(m.object(), None)?;
                if let MemberExpression::ComputedMemberExpression(m) = m {
                    c.expr(&m.expression, None)?;
                }
            }
            return Ok(t);
        }
        let t = match e {
            BooleanLiteral(x) => T::Boolean(x.value),
            NumericLiteral(x) => T::Numeric(x.value.to_string()),
            StringLiteral(x) => T::Literal(literal(x)),
            BigIntLiteral(n) => T::IntLiteral(
                n.value
                    .as_str()
                    .parse::<i64>()
                    .map_err(|_| c.error(s, "expected a signed 64-bit integer"))?,
            ),
            NullLiteral(_) => T::Null,
            RegExpLiteral(r) => {
                let flags = r.regex.flags.to_string();
                let regex = matches::Regex::new(&r.regex.pattern.text, &flags);
                T::Regex(regex.map_err(|why| c.error(s, why))?.into())
            }
            Identifier(id) => c.identifier(id)?,
            TemplateLiteral(l) => {
                for x in &l.expressions {
                    let ty = c.expr(x, None)?;
                    if !ty.printable() {
                        let message = match ty.present() {
                            T::Opaque => UNKNOWN,
                            T::Temporal(kind) => &kind.text(),
                            _ if ty.is_time() => TIME,
                            _ => {
                                "expected printable scalar. Use cf-principal to display a principal"
                            }
                        };
                        return Err(c.error(x.span(), message));
                    }
                }
                T::String
            }
            ArrayExpression(a) => c.array(a, expected)?,
            ObjectExpression(o) => c.object(o, expected)?,
            ParenthesizedExpression(p) => {
                c.place = child.then(|| p.expression.span());
                c.left_side = left_of.map(|operator| (p.expression.span(), operator));
                c.expr(&p.expression, expected)?
            }
            StaticMemberExpression(_) | ComputedMemberExpression(_) | PrivateFieldExpression(_) => {
                c.read(e.to_member_expression(), false)?
            }
            ChainExpression(x) => {
                if let ChainElement::CallExpression(call) = &x.expression {
                    c.call(call, expected, false)?
                } else {
                    c.chain(
                        x.expression
                            .as_member_expression()
                            .ok_or_else(|| c.bad(s, "unsupported optional chain"))?,
                    )?
                }
            }
            ArrowFunctionExpression(f) => {
                if let Some(T::Function(ps, r, _)) = expected {
                    c.arrow(f, ps, Some((**r).clone()))?.0
                } else {
                    c.arrow(f, &[], None)?.0
                }
            }
            FunctionExpression(f) => c.function(f)?,
            BinaryExpression(b) => {
                let op = b.operator.as_str();
                let a = c.expr(&b.left, None)?;
                let r = c.expr(&b.right, None)?;
                if matches!(op, "<" | ">" | "<=" | ">=" | "===" | "!==") {
                    let literal = match (a.upper_bound().wide(), r.upper_bound().wide()) {
                        (T::Int, T::Number) => Some(&b.right),
                        (T::Number, T::Int) => Some(&b.left),
                        _ => None,
                    };
                    if let Some(expr) = literal
                        && let NumericLiteral(n) = expr.get_inner_expression()
                        && n.value.fract() == 0.0
                        && n.value < 2_f64.powi(63)
                    {
                        return Err(c.error(
                            s,
                            &format!(
                                "invalid operands for {op}: use {}n to compare bigint values",
                                n.value
                            ),
                        ));
                    }
                }
                c.binary(op, a, r, s)?
            }
            UnaryExpression(u)
                if u.operator.as_str() == "-"
                    && matches!(u.argument.get_inner_expression(),BigIntLiteral(n) if n.value.as_str()=="9223372036854775808") =>
            {
                T::IntLiteral(i64::MIN)
            }
            UnaryExpression(u) if u.operator.as_str() == "!" => {
                c.condition(&u.argument)?;
                T::Bool
            }
            UnaryExpression(u) => {
                let argument = c.expr(&u.argument, None)?;
                let t = argument.upper_bound().wide();
                match u.operator.as_str() {
                    "-" => match (u.argument.without_parentheses(), argument) {
                        (NumericLiteral(n), _) => T::Numeric((0.0 - n.value).to_string()),
                        (BigIntLiteral(_), T::IntLiteral(n)) => T::IntLiteral(-n),
                        _ if matches!(t, T::Number | T::Int) => t,
                        _ => return Err(c.error(s, "invalid unary operator")),
                    },
                    "+" if t == T::Number => t,
                    "void" => T::Undefined,
                    _ => return Err(c.error(s, "invalid unary operator")),
                }
            }
            LogicalExpression(l) => {
                let reads = c.session_reads;
                let op = l.operator.as_str();
                if child {
                    c.left_side = Some((l.left.span(), op));
                } else if left_of == Some("&&") {
                    c.left_side = Some((l.left.span(), "&&"));
                }
                let a = c.expr(&l.left, None)?;
                if op != "??" {
                    c.testable(&l.left, &a)?
                }
                let guard = c.session_guard;
                c.session_guard |= reads != c.session_reads;
                let saved = c.flow.facts.clone();
                if op != "??" {
                    c.narrow(&l.left, op == "&&")?
                }
                // An empty list has the type of the list that it stands for,
                // also inside of a record.
                let other = a.present();
                let typed = expected.is_none() && op != "&&" && types_a_list(&l.right, &other);
                let expected = if typed { Some(&other) } else { expected };
                if op != "&&" && a.present() == T::View {
                    return Err(c.error(s, WHOLE_CONDITION));
                }
                c.place = child.then(|| l.right.span());
                let b = c.expr(&l.right, expected)?;
                c.session_guard = guard;
                meet(&mut c.flow.facts, &saved);
                // Only the truth of the left side is known, not its value.
                let left = l.left.get_inner_expression().span();
                let reduced = op == "&&"
                    && c.facts
                        .conditions
                        .contains(&(c.file.clone(), left.start, left.end));
                if let Some(operator) = left_of
                    && (operator != "&&" || op != "??")
                    && !(op == "&&" && a.present().always_true())
                    && !matches!(b, T::Null | T::Undefined)
                    && (reduced || c.differ(&a, &b)?)
                {
                    if operator != "&&" {
                        let same = op == operator || (op, operator) == ("||", "??");
                        return Err(c.error(s, if same { REST } else { WHOLE_CONDITION }));
                    }
                    // Only the truth of this side of a `&&` counts, so its own
                    // sides need no common type.
                    c.testable(&l.right, &b)?;
                    c.facts
                        .conditions
                        .insert((c.file.clone(), l.span.start, l.span.end));
                    return Ok(T::Bool);
                }
                if child && op != "&&" && a.placed_list() {
                    return Err(c.error(s, LIST_FIRST));
                }
                if child
                    && op == "??"
                    && a.admits_null()
                    && !matches!(b, T::Null | T::Undefined)
                    && c.differ(&a, &b)?
                {
                    return Err(c.error(s, KEEPS_NULL));
                }
                if op == "??" {
                    match a {
                        T::Undefined => b,
                        T::Optional(value) => {
                            let sides = [(&l.left, (*value).clone()), (&l.right, b)];
                            c.fallback(child, sides, expected, s)?
                        }
                        // The fallback is never used.
                        value => value,
                    }
                } else if op == "&&" && (b == T::View || matches!(&b,T::Array(t,_) if **t==T::View))
                {
                    T::View
                } else if op == "&&" && child && (b.placed_list() || b.nullable_view()) {
                    c.showable(&l.right, &b)?;
                    T::View
                } else if op == "&&"
                    && (a.present().always_true()
                        || !child && a.shows_instance() && matches!(b.present(), T::Array(..)))
                {
                    let mut parts = vec![b];
                    if let T::Optional(_) = a {
                        parts.push(T::Undefined)
                    }
                    if let T::Nullable(_) = a.without_absence() {
                        parts.push(T::Null)
                    }
                    if parts.len() == 1 {
                        parts.remove(0)
                    } else {
                        c.union(parts, s)?
                    }
                } else if op == "||" {
                    match a.present() {
                        // The left side is never truthy.
                        T::Undefined | T::Null => b,
                        value => {
                            c.fallback(child, [(&l.left, value), (&l.right, b)], expected, s)?
                        }
                    }
                } else {
                    let joined = c.join(a.wide(), b.wide(), s);
                    if child && (joined.is_err() || reduced || c.differ(&a, &b)?) {
                        // A page shows nothing for a condition that is not met.
                        c.showable(&l.right, &b)?;
                        T::View
                    } else if joined.is_err() && b.shows_instance() {
                        T::View
                    } else {
                        joined?
                    }
                }
            }
            ConditionalExpression(x) => {
                let reads = c.session_reads;
                c.condition(&x.test)?;
                let guard = c.session_guard;
                c.session_guard |= reads != c.session_reads;
                let saved = c.flow.facts.clone();
                c.narrow(&x.test, true)?;
                let empty = jsx::empty_list;
                let deferred = expected.is_none() && empty(&x.consequent);
                let a = if deferred {
                    None
                } else {
                    c.place = child.then(|| x.consequent.span());
                    Some(c.expr(&x.consequent, expected)?)
                };
                let yes = std::mem::replace(&mut c.flow.facts, saved);
                c.narrow(&x.test, false)?;
                let context = expected.or_else(|| {
                    a.as_ref()
                        .filter(|t| empty(&x.alternate) && matches!(t, T::Array(..)))
                });
                c.place = child.then(|| x.alternate.span());
                let b = c.expr(&x.alternate, context)?;
                meet(&mut c.flow.facts, &yes);
                let a = match a {
                    Some(t) => t,
                    None => c.expr(&x.consequent, Some(&b))?,
                };
                c.session_guard = guard;
                c.choice(child, [(&x.consequent, a), (&x.alternate, b)], expected, s)?
            }
            AssignmentExpression(a) => {
                let left = a
                    .left
                    .as_simple_assignment_target()
                    .ok_or_else(|| c.bad(s, "write a single assignment"))?;
                let t = c.target(left)?;
                let target = if t == T::Text { &T::String } else { &t };
                let mut v = c.checked(&a.right, target)?;
                let op = a.operator.as_str();
                if !matches!(op, "=" | "??=" | "||=" | "&&=") {
                    let old = c.element_or(left, &t);
                    v = c.binary(op.trim_end_matches('='), old, v, s)?;
                    c.require(&v, target, s)?;
                }
                c.assign(left, &v, op)?;
                if !c.local_accumulator(left) {
                    let effect = c.assigned(left);
                    c.change(effect, s);
                }
                v
            }
            UpdateExpression(u) => {
                let t = c.target(&u.argument)?;
                c.assign(&u.argument, &t, u.operator.as_str())?;
                let old = c.element_or(&u.argument, &t);
                c.binary("+", old, t.clone(), s)?;
                if !matches!(t, T::Number | T::Int) {
                    return Err(c.error(s, "expected a numeric target"));
                }
                if !c.local_accumulator(&u.argument) {
                    let effect = c.assigned(&u.argument);
                    c.change(effect, s);
                }
                t
            }
            CallExpression(call) => c.call(call, expected, false)?,
            NewExpression(n) => c.construct(n, expected)?,
            TSAsExpression(a) if is_const(&a.type_annotation) => {
                if matches!(a.expression, CallExpression(_)) {
                    return Err(c.bad(s, "as const requires a literal"));
                }
                c.constant(&a.expression, false)?
            }
            TSAsExpression(a) => c.assertion(&a.expression, &a.type_annotation)?,
            TSTypeAssertion(a) => c.assertion(&a.expression, &a.type_annotation)?,
            TSSatisfiesExpression(a) => {
                let t = c.annotation(&a.type_annotation)?;
                c.checked(&a.expression, &t)?
            }
            JSXElement(x) => c.jsx(x)?,
            JSXFragment(x) => {
                c.children(&x.children)?;
                T::View
            }
            SequenceExpression(_) => {
                return Err(c.bad(s, "a comma separates statements and not values"));
            }
            MetaProperty(_)
            | Super(_)
            | AwaitExpression(_)
            | ClassExpression(_)
            | ImportExpression(_)
            | TaggedTemplateExpression(_)
            | ThisExpression(_)
            | YieldExpression(_)
            | PrivateInExpression(_)
            | TSNonNullExpression(_)
            | TSInstantiationExpression(_)
            | V8IntrinsicExpression(_) => return Err(c.bad(s, "unsupported expression")),
        };
        Ok(t)
    }
    /// The type of `e as const`. A value inside of an array or a record can be
    /// any expression, as in TypeScript.
    fn constant(&mut self, e: &'a Expression<'a>, inside: bool) -> Result<Ty> {
        self.step(|c| match e {
            Expression::ArrayExpression(a) => {
                let mut types = vec![];
                for el in &a.elements {
                    types.push(
                        c.constant(
                            el.as_expression()
                                .ok_or_else(|| c.bad(el.span(), "expected a literal"))?,
                            true,
                        )?,
                    );
                }
                Ok(T::Tuple(types.into()))
            }
            Expression::ObjectExpression(o) => {
                let mut fs = Fields::new();
                for prop in &o.properties {
                    let ObjectPropertyKind::ObjectProperty(p) = prop else {
                        return Err(c.bad(o.span, "write literal fields"));
                    };
                    let mut f = Field::new(c.constant(&p.value, true)?);
                    f.readonly = true;
                    let key = c.property_key(&p.key)?;
                    if fs.insert(key.clone(), f).is_some() {
                        return Err(c.error(p.span, &format!("duplicate field `{key}`")));
                    }
                }
                Ok(T::Record(fs.into()))
            }
            Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::BigIntLiteral(_) => c.expr(e, None),
            Expression::UnaryExpression(u) if negative_number_literal(u) => c.expr(e, None),
            _ if inside || matches!(e, Expression::CallExpression(_)) => c.expr(e, None),
            _ => Err(c.bad(e.span(), "as const requires a literal")),
        })
    }
    fn assertion(&mut self, e: &'a Expression<'a>, a: &'a TSType<'a>) -> Result<Ty> {
        let t = self.annotation(a)?;
        let actual = self.expr(e, Some(&t))?;
        if !self.assignable(&actual, &t)? {
            return Err(self.bad(e.span(), "assertion requires proof; narrow the value first"));
        }
        Ok(t)
    }
}
impl Ty {
    pub(super) fn owner(&self) -> &str {
        match self {
            T::Array(..) => "Array",
            T::Text | T::String | T::Literal(_) => "String",
            T::Number | T::Numeric(_) => "Number",
            T::Regex(_) => "RegExp",
            T::Set(_) => "Set",
            T::Map(..) => "Map",
            T::Bytes => "Bytes",
            T::Builtin(n) if n == "Array" => "ArrayConstructor",
            T::Builtin(n) if n == "Number" => "NumberConstructor",
            T::Builtin(n) => n,
            _ => "",
        }
    }
}

pub(crate) fn negative_number_literal(u: &UnaryExpression) -> bool {
    u.operator.as_str() == "-" && matches!(u.argument, Expression::NumericLiteral(_))
}

pub(crate) fn is_const(t: &TSType) -> bool {
    let TSType::TSTypeReference(r) = t else {
        return false;
    };
    r.type_arguments.is_none()
        && matches!(&r.type_name, TSTypeName::IdentifierReference(i) if i.name == "const")
}

/// Whether `ty` gives a type to an empty list in a literal. A literal with
/// other fields keeps a type of its own.
fn types_a_list(e: &Expression, ty: &T) -> bool {
    match (e.without_parentheses(), ty.present()) {
        (Expression::ArrayExpression(list), T::Array(element, _)) => {
            list.elements.is_empty()
                || list
                    .elements
                    .iter()
                    .filter_map(ArrayExpressionElement::as_expression)
                    .any(|e| types_a_list(e, &element))
        }
        (Expression::ObjectExpression(record), T::Record(fields) | T::Row(_, fields)) => {
            let field = |property: &ObjectPropertyKind| match property {
                ObjectPropertyKind::ObjectProperty(p) => {
                    let field = fields.get(p.key.static_name()?.as_ref())?;
                    Some(types_a_list(&p.value, &field.ty))
                }
                ObjectPropertyKind::SpreadProperty(_) => Some(false),
            };
            let found: Option<Vec<_>> = record.properties.iter().map(field).collect();
            found.is_some_and(|found| found.contains(&true))
        }
        _ => false,
    }
}
