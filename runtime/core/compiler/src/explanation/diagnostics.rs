//! Summarize all visits to a write before assigning severity. An invocation
//! in a loop can see different labels on its first and last iteration.

use super::*;
use crate::{CompileRequest, Severity, flow};

fn location(
    request: &CompileRequest,
    at: &SourceRange,
    budget: &mut Budget,
) -> Result<Diagnostic, Diagnostic> {
    budget.charge(&at.file, at.start as usize + 128 + at.file.len())?;
    Ok(Diagnostic::at(
        &at.file,
        &request.modules[&at.file],
        at.start as usize,
        "D18",
        "",
    ))
}

impl Walk<'_> {
    pub(super) fn diagnostics(
        &mut self,
        request: &CompileRequest,
    ) -> Result<Vec<Diagnostic>, Diagnostic> {
        if !self
            .report
            .writes
            .iter()
            .any(|w| w.paths.iter().any(|p| p.decision == Decision::Refused))
        {
            return Ok(vec![]);
        }
        let mut sites = Map::new();
        for (id, w) in self.report.writes.iter().enumerate() {
            self.budget
                .charge(self.entry, 64 + 16 * (w.calls.len() + w.paths.len()))?;
            let calls = w
                .calls
                .iter()
                .map(|&i| &self.report.calls[i].at)
                .collect::<Vec<_>>();
            sites
                .entry((&w.at, &w.field, calls))
                .or_insert_with(Vec::new)
                .extend(w.paths.iter().map(|p| (id, p)));
        }
        let mut diagnostics = vec![];
        for ((at, field, calls), visits) in sites {
            let severity = match outcome(visits.iter().map(|(_, p)| *p)) {
                Outcome::Refused => Severity::Error,
                Outcome::Mixed => Severity::Notice,
                _ => continue,
            };
            let Some(&(id, path)) = visits.iter().find(|(_, p)| p.decision == Decision::Refused)
            else {
                continue;
            };
            let mut d = location(request, at, self.budget)?;
            let ceiling = &self.ceilings[id];
            self.budget
                .charge(self.entry, 128 + field.len() + 8 * ceiling.work)?;
            let mut message = format!("write to {field} at {}", flow::location(&d));
            for call in calls {
                message.push_str(&format!(
                    " via {}",
                    flow::location(&location(request, call, self.budget)?)
                ));
            }
            let mut reads = Map::<usize, [bool; 3]>::new();
            let mut include = |p: &Witness| -> Result<(), Diagnostic> {
                self.budget.charge(self.entry, 64 * p.observed.len())?;
                for &i in &p.observed {
                    let roles = reads.entry(i).or_default();
                    roles[0] |= p.value.binary_search(&i).is_ok();
                    roles[1] |= p.destination.binary_search(&i).is_ok();
                    roles[2] |= p.control.binary_search(&i).is_ok();
                }
                Ok(())
            };
            if severity == Severity::Notice {
                include(path)?;
                message.push_str(" refused on some paths.");
                if !path.choices.is_empty() {
                    message.push_str(" One refused path takes");
                    for (i, choice) in path.choices.iter().enumerate() {
                        let test = &self.report.tests[choice.test];
                        let test = location(request, &test.at, self.budget)?;
                        if i != 0 {
                            message.push_str(", then");
                        }
                        message.push_str(&format!(
                            " {} at {}",
                            choice.taken,
                            flow::location(&test)
                        ));
                    }
                    message.push('.');
                }
            } else {
                message.push_str(" refused on every reaching path.");
                for (_, p) in visits {
                    include(p)?;
                }
            }
            message.push_str(&format!(
                " Destination readers are {}.",
                flow::readers(ceiling.fixed.iter())
            ));
            for (i, roles) in reads {
                let read = &self.report.reads[i];
                let Input::State(name) = &read.input else {
                    continue;
                };
                let label = &self.labels[i];
                let Some(fixed) = label.fixed.as_ref() else {
                    continue;
                };
                self.budget
                    .charge(self.entry, 128 + name.len() + 8 * label.work)?;
                let mut kinds = vec![];
                for (kind, contributes) in ["value", "destination", "branch"].into_iter().zip(roles)
                {
                    if contributes {
                        kinds.push(kind);
                    }
                }
                if kinds.is_empty() {
                    kinds.push("prior branch observation");
                }
                let loc = location(request, &read.origin.at, self.budget)?;
                message.push_str(&format!(
                    " The {} {} {name} at {}",
                    kinds.join(" and "),
                    if kinds.len() == 1 { "reads" } else { "read" },
                    flow::location(&loc)
                ));
                for (j, &call) in read.origin.calls.iter().enumerate() {
                    let at = &self.report.calls[call].at;
                    let loc = location(request, at, self.budget)?;
                    message.push_str(if j == 0 { " via " } else { " → " });
                    message.push_str(&flow::location(&loc));
                }
                message.push_str(&format!(
                    " (readers {}).",
                    flow::readers(std::iter::once(fixed))
                ));
            }
            message.push_str(" Write to a destination with the same readers as the source.");
            self.budget.charge(self.entry, message.len() * 3)?;
            d.message = message;
            d.severity = severity;
            diagnostics.push(d);
        }
        diagnostics.sort_by_key(|d| (d.severity == Severity::Notice, d.line, d.column));
        Ok(diagnostics)
    }
}

/// Source module, start byte, byte length and resolved input field.
type StateRead<'a> = (&'a str, u32, u32, &'a str);

impl Report {
    /// Only a single direct site with a fully declared allowed witness can
    /// distinguish a conditional influence from an unconditional one.
    /// If a helper reads the same field at the same span in two calls,
    /// observing either occurrence retains both.
    pub(crate) fn skipped_reads(
        &self,
        file: &str,
        span: Span,
        field: &str,
        budget: &mut Budget,
    ) -> Result<Option<Set<StateRead<'_>>>, Diagnostic> {
        budget.charge(file, self.writes.len() + 64 * self.reads.len())?;
        let mut sites = self.writes.iter().filter(|w| {
            !w.indirect
                && w.calls.is_empty()
                && w.field == field
                && w.at.file == file
                && (w.at.start, w.at.end) == (span.start, span.end)
        });
        let Some(w) = sites.next() else {
            return Ok(None);
        };
        if sites.next().is_some() || !matches!(w.outcome, Outcome::Allowed | Outcome::Mixed) {
            return Ok(None);
        }
        let Some(path) = w.paths.iter().find(|p| p.decision == Decision::Allowed) else {
            return Ok(None);
        };
        let state = |i: usize| {
            let read = &self.reads[i];
            let Input::State(name) = &read.input else {
                return None;
            };
            let at = &read.origin.at;
            Some((at.file.as_str(), at.start, at.end - at.start, name.as_str()))
        };
        let mut skipped: Set<_> = (0..self.reads.len()).filter_map(state).collect();
        for &i in path.observed.iter().chain(&self.runtime_reads) {
            if let Some(key) = state(i) {
                skipped.remove(&key);
            }
        }
        Ok(Some(skipped))
    }
}
