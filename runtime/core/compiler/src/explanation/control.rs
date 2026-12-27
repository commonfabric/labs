//! Only a stable operand prunes an alternative. Joins keep the observations
//! on each reaching path, including observations inside helpers.
//!
//! A loop is followed pass by pass while the number of its passes is known and
//! small. One further pass then stands for all the others.

use super::*;

const MAX_ITERATIONS: usize = 8;

impl Walk<'_> {
    fn limit(&self, file: &str, span: Span, count: usize) -> checked::Result<()> {
        if count > MAX_PATHS {
            return Err(unsupported(file, span, "alternative limit"));
        }
        Ok(())
    }

    fn split(
        &mut self,
        file: &str,
        span: Span,
        paths: Paths,
        select: bool,
    ) -> checked::Result<(Paths, Paths)> {
        let test = self.report.tests.len();
        let origin = self.origin(file, span)?;
        let mut yes = vec![];
        let mut no = vec![];
        for mut p in paths {
            let v = p.pop(file, span)?;
            self.budget.charge(file, 64 + v.work())?;
            let stable = v
                .reads
                .first()
                .filter(|_| v.reads.len() == 1)
                .map(|&i| &self.report.reads[i])
                .filter(|r| r.origin.at == origin.at && r.origin.calls == origin.calls)
                .and_then(|r| match &r.input {
                    Input::State(name) if self.fields[name].ty == Ty::Bool => Some(name.as_str()),
                    _ => None,
                });
            let known = v
                .truth
                .or_else(|| stable.and_then(|s| p.guards.get(s).copied()));
            if let Some(name) = stable {
                self.budget.charge(file, name.len() * 2)?;
            }
            if select {
                p.selection.push(v.reads.clone())
            }
            p.control.extend(v.reads);
            let choose = |mut p: Path, taken: bool| {
                p.choices.push(Choice { test, taken });
                if let Some(name) = stable {
                    p.guards.insert(name.into(), taken);
                }
                p
            };
            match known {
                Some(true) => yes.push(choose(p, true)),
                Some(false) => no.push(choose(p, false)),
                None => {
                    yes.push(choose(p.fork(file, self.budget)?, true));
                    no.push(choose(p, false));
                }
            }
            self.limit(file, span, yes.len() + no.len())?;
        }
        self.report.tests.push(origin);
        Ok((yes, no))
    }

    fn invoke(
        &mut self,
        file: &str,
        span: Span,
        summary: &Summary,
        args: &[Span],
        mut paths: Paths,
    ) -> checked::Result<Paths> {
        if self.calls.len() >= 8 {
            return Err(unsupported(file, span, "helper depth"));
        }
        self.budget.charge(
            file,
            128 + file.len() + summary.file.len() + (32 + file.len()) * args.len(),
        )?;
        let call = self.report.calls.len();
        self.report.calls.push(Call {
            summary: summary.id,
            at: SourceRange::new(file, span),
            definition: SourceRange::new(&summary.file, summary.span),
            arguments: args.iter().map(|&s| SourceRange::new(file, s)).collect(),
        });
        // The layout uses lexical identities, including transitive captures.
        // Move the actuals into this frame so a changed capture survives
        // even when the caller discards the result.
        for path in &mut paths {
            self.budget.charge(
                file,
                (summary.params.len() + summary.captures.len()) * (64 + summary.file.len()),
            )?;
            let mut caller = std::mem::take(&mut path.env);
            for key in &summary.captures {
                if let Some(value) = caller.remove(key) {
                    path.env.insert(key.clone(), value);
                }
            }
            path.callers.push(caller);
            for key in summary.params.iter().rev() {
                let value = path.pop(file, span)?;
                path.env.insert(key.clone(), value);
            }
        }
        self.calls.push(call);
        let mut paths = self.block(&summary.file, &summary.block, paths)?;
        self.calls.pop();
        for path in &mut paths {
            self.budget
                .charge(file, summary.captures.len() * (64 + summary.file.len()))?;
            let Some(mut caller) = path.callers.pop() else {
                return Err(unsupported(file, span, "helper frame"));
            };
            for key in &summary.captures {
                if let Some(value) = path.env.remove(key) {
                    caller.insert(key.clone(), value);
                }
            }
            path.env = caller;
            match path.transfer.take() {
                Some(Transfer::Return) => (),
                None => path.stack.push(Value::default()),
                _ => return Err(unsupported(file, span, "helper exit")),
            }
        }
        Ok(paths)
    }

    /// Makes `path` stand for any later pass of a loop. What an earlier pass can
    /// have changed is unknown. The path has the reads of one pass, which every
    /// run with that pass makes, so a refusal on it is certain. The runtime read
    /// stands for the other passes, so nothing on it is known to be allowed.
    fn generalize(&mut self, file: &str, span: Span, path: &mut Path) -> checked::Result<()> {
        path.guards.clear();
        let values = path.env.values_mut().chain(&mut path.stack);
        let callers = path.callers.iter_mut().flat_map(Map::values_mut);
        for value in values.chain(callers) {
            self.budget.charge(file, 16)?;
            value.forget();
        }
        self.observe(path, file, span, Input::EarlierPasses)?;
        Ok(())
    }

    fn iterations(&mut self, file: &str, step: &Step, mut paths: Paths) -> checked::Result<Paths> {
        let span = step.span;
        let mut done = vec![];
        let mut general = false;
        for i in 0.. {
            if paths.is_empty() {
                break;
            }
            // Whether the values on each path tell if this pass runs.
            let mut known = true;
            let body = match &step.op {
                Op::Loop {
                    test, body, first, ..
                } => {
                    if !test.is_empty() && (i != 0 || !first) {
                        let checked = self.block(file, test, paths)?;
                        known = checked
                            .iter()
                            .all(|p| p.stack.last().is_some_and(|v| v.truth.is_some()));
                        let (enter, leave) = self.split(file, span, checked, false)?;
                        done.extend(leave);
                        paths = enter;
                    }
                    body
                }
                Op::Each { key, body } => {
                    let mut enter = vec![];
                    for mut path in paths {
                        let mut receiver = path.pop(file, span)?;
                        self.budget
                            .charge(file, receiver.work() + file.len() + 128)?;
                        path.heap
                            .read(&receiver.roots, &mut receiver.reads, file, self.budget)?;
                        path.control.extend(&receiver.reads);
                        match receiver.length {
                            Some(length) if i == length => {
                                done.push(path);
                                continue;
                            }
                            Some(_) => (),
                            None => {
                                known = false;
                                done.push(path.fork(file, self.budget)?);
                            }
                        }
                        let element =
                            self.project(&mut path, file, span, &receiver, Place::Element, false)?;
                        path.env.insert(key.clone(), element);
                        path.stack.push(receiver);
                        enter.push(path);
                    }
                    paths = enter;
                    body
                }
                _ => unreachable!(),
            };
            if general {
                break;
            }
            self.limit(file, span, done.len() + paths.len())?;
            if paths.is_empty() {
                if i == 0 {
                    self.block(file, body, vec![])?;
                }
                break;
            }
            // Each pass of a loop without a known length can double the paths.
            let many =
                matches!(step.op, Op::Loop { .. }) && done.len() + 2 * paths.len() >= MAX_PATHS / 2;
            if !known || many || i == MAX_ITERATIONS {
                for path in &mut paths {
                    self.generalize(file, span, path)?;
                }
                general = true;
                self.repeated += 1;
            }
            let next = self.block(file, body, paths)?;
            paths = vec![];
            for mut p in next {
                match p.transfer.take() {
                    Some(Transfer::Break) => {
                        if matches!(step.op, Op::Each { .. }) {
                            p.pop(file, span)?;
                        }
                        done.push(p);
                    }
                    Some(Transfer::Return) => {
                        if matches!(step.op, Op::Each { .. }) {
                            let value = p.pop(file, span)?;
                            p.pop(file, span)?;
                            p.stack.push(value);
                        }
                        p.transfer = Some(Transfer::Return);
                        done.push(p);
                    }
                    _ => paths.push(p),
                }
            }
            if let Op::Loop { update, .. } = &step.op {
                paths = self.block(file, update, paths)?;
            }
        }
        self.repeated -= usize::from(general);
        self.limit(file, span, done.len())?;
        Ok(done)
    }

    pub(super) fn block(
        &mut self,
        file: &str,
        steps: &Block,
        mut paths: Paths,
    ) -> checked::Result<Paths> {
        let mut stopped = vec![];
        for (index, step) in steps.iter().enumerate() {
            let span = step.span;
            self.budget.charge(file, 16 + paths.len() * 32)?;
            if paths.is_empty() {
                // Preserve known state sites without evaluating an operand
                // or attributing a same-named local field to the handler.
                match &step.op {
                    Op::Write { field, state: true } => {
                        self.site(file, span, field, false)?;
                    }
                    Op::Branch { yes, no, .. } => {
                        self.block(file, yes, vec![])?;
                        self.block(file, no, vec![])?;
                    }
                    Op::Each { body, .. } | Op::Loop { body, .. } | Op::Switch { body } => {
                        self.block(file, body, vec![])?;
                    }
                    _ => (),
                }
                continue;
            }
            match &step.op {
                Op::Break | Op::Continue | Op::Return => {
                    for mut path in paths.drain(..) {
                        path.transfer = Some(match step.op {
                            Op::Break => Transfer::Break,
                            Op::Continue => Transfer::Continue,
                            _ if self.calls.is_empty() => {
                                self.budget.charge(file, file.len())?;
                                self.complete(path, Exit::Return(SourceRange::new(file, span)))?;
                                continue;
                            }
                            _ => Transfer::Return,
                        });
                        stopped.push(path);
                    }
                }
                Op::Fault | Op::CanFault => {
                    let mut live = vec![];
                    for mut path in paths {
                        if matches!(step.op, Op::CanFault) {
                            let v = path
                                .stack
                                .last()
                                .ok_or_else(|| unsupported(file, span, "fault operand"))?;
                            self.budget.charge(file, v.work())?;
                            path.control.extend(&v.reads);
                            live.push(path.fork(file, self.budget)?);
                        }
                        self.budget.charge(file, file.len())?;
                        self.complete(path, Exit::Fault(SourceRange::new(file, span)))?;
                    }
                    paths = live;
                }
                Op::Branch { yes, no, select } => {
                    let (a, b) = self.split(file, span, paths, *select)?;
                    paths = self.block(file, yes, a)?;
                    paths.extend(self.block(file, no, b)?);
                    if *select {
                        for path in &mut paths {
                            let Some(value) = path.stack.last_mut() else {
                                return Err(unsupported(file, span, "branch result"));
                            };
                            if let Some(inputs) = path.selection.pop() {
                                value.reads.extend(inputs);
                            }
                        }
                    }
                }
                Op::Each { .. } | Op::Loop { .. } => paths = self.iterations(file, step, paths)?,
                Op::Switch { body } => {
                    paths = self.block(file, body, paths)?;
                    for path in &mut paths {
                        let result = match path.transfer {
                            Some(Transfer::Return) => Some(path.pop(file, span)?),
                            _ => None,
                        };
                        path.pop(file, span)?;
                        path.stack.extend(result);
                        if matches!(path.transfer, Some(Transfer::Break)) {
                            path.transfer = None;
                        }
                    }
                }
                Op::Invoke { summary, arguments } => {
                    paths = self.invoke(file, span, summary, arguments, paths)?
                }
                _ => {
                    let mut sites = Map::new();
                    for path in &mut paths {
                        self.value(file, step, path, &mut sites, steps.get(index + 1))?;
                    }
                }
            }
            self.limit(file, span, paths.len() + stopped.len())?;
            if paths.iter().any(|p| p.transfer.is_some()) {
                let (running, exited): (Paths, Paths) =
                    paths.into_iter().partition(|p| p.transfer.is_none());
                stopped.extend(exited);
                paths = running;
            }
        }
        paths.extend(stopped);
        Ok(paths)
    }
}
