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
        let refused_at_write = self
            .report
            .writes
            .iter()
            .any(|w| w.paths.iter().any(|p| p.decision == Decision::Refused));
        if !refused_at_write
            && !self
                .report
                .completions
                .iter()
                .any(|end| end.admission.values().any(|d| *d == Decision::Refused))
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
            let refused = visits.iter().find(|(_, p)| p.decision == Decision::Refused);
            let (id, path, late, severity) = if let Some(&(id, path)) = refused {
                let severity = if outcome(visits.iter().map(|(_, p)| *p)) == Outcome::Refused {
                    Severity::Error
                } else {
                    Severity::Notice
                };
                (id, path, None, severity)
            } else if let Some((id, path, end)) = visits.iter().find_map(|&(id, path)| {
                path.completions.iter().find_map(|&i| {
                    let end = &self.report.completions[i];
                    (end.admission.get(&id) == Some(&Decision::Refused)).then_some((id, path, end))
                })
            }) {
                // A later observation affects the batch at commit. It
                // cannot turn a permitted assignment into a source error.
                (id, path, Some(end), Severity::Notice)
            } else {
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
            let mut include = |p: &Witness, observed: &[usize]| -> Result<(), Diagnostic> {
                self.budget.charge(self.entry, 64 * observed.len())?;
                for &i in observed {
                    let roles = reads.entry(i).or_default();
                    roles[0] |= p.value.binary_search(&i).is_ok();
                    roles[1] |= p.destination.binary_search(&i).is_ok();
                    roles[2] |= p.control.binary_search(&i).is_ok();
                }
                Ok(())
            };
            if severity == Severity::Notice {
                let choices = if let Some(end) = late {
                    include(path, &end.observed)?;
                    message.push_str(" refused at commit after a later observation.");
                    &end.choices
                } else {
                    include(path, &path.observed)?;
                    message.push_str(" refused on some paths.");
                    &path.choices
                };
                if !choices.is_empty() {
                    message.push_str(" One refused path takes");
                    for (i, choice) in choices.iter().enumerate() {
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
                    include(p, &p.observed)?;
                }
            }
            message.push_str(&format!(
                " Destination readers are {}.",
                flow::readers(ceiling.fixed.iter())
            ));
            // The passes of a loop visit one read several times.
            let mut sources: Vec<(String, String, [bool; 4])> = vec![];
            let mut source = None;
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
                let loc = location(request, &read.origin.at, self.budget)?;
                let mut place = format!("{name} at {}", flow::location(&loc));
                for (j, &call) in read.origin.calls.iter().enumerate() {
                    let at = &self.report.calls[call].at;
                    let loc = location(request, at, self.budget)?;
                    place.push_str(if j == 0 { " via " } else { " → " });
                    place.push_str(&flow::location(&loc));
                }
                let later = late.is_some() && path.observed.binary_search(&i).is_err();
                self.budget
                    .charge(self.entry, place.len() * sources.len())?;
                let known = match sources.iter().position(|(known, ..)| *known == place) {
                    Some(index) => index,
                    None => {
                        let readers = flow::readers(std::iter::once(fixed));
                        sources.push((place, readers, [false; 4]));
                        sources.len() - 1
                    }
                };
                let [value, destination, branch] = roles;
                if (value || destination || branch)
                    && source.is_none()
                    && ceiling
                        .fixed
                        .as_ref()
                        .is_some_and(|target| !kernel::can_write(fixed, target))
                {
                    use crate::advice::ReadRole;
                    let role = if value {
                        ReadRole::Value
                    } else if destination {
                        ReadRole::Destination
                    } else {
                        ReadRole::Branch
                    };
                    source = Some((name.as_str(), role));
                }
                for (known, role) in
                    sources[known]
                        .2
                        .iter_mut()
                        .zip([value, destination, branch, later])
                {
                    *known |= role;
                }
            }
            for (place, readers, roles) in sources {
                let names = ["value", "destination", "branch", "later branch observation"];
                let mut kinds: Vec<_> = names
                    .into_iter()
                    .zip(roles)
                    .filter_map(|(name, role)| role.then_some(name))
                    .collect();
                if kinds.is_empty() {
                    kinds.push("prior branch observation");
                }
                message.push_str(&format!(
                    " The {} {} {place} (readers {readers}).",
                    kinds.join(" and "),
                    if kinds.len() == 1 { "reads" } else { "read" },
                ));
            }
            message.push(' ');
            message.push_str(&crate::advice::write(field, source, false));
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

/// The visits to one write of a handler or of one helper invocation.
pub(crate) struct CheckedWrite<'a> {
    report: &'a Report,
    visits: Vec<usize>,
}

impl Report {
    /// Each helper invocation has its own lowered body. The passes of a loop
    /// visit one write several times.
    pub(crate) fn assignment(
        &self,
        file: &str,
        site: &flow::Assignment,
        budget: &mut Budget,
    ) -> Result<Option<CheckedWrite<'_>>, Diagnostic> {
        budget.charge(file, self.writes.len() * (1 + site.calls.len()))?;
        let sites = self.writes.iter().enumerate().filter(|(_, w)| {
            !w.indirect
                && w.field == site.field
                && w.at.file == file
                && (w.at.start, w.at.end) == (site.span.start, site.span.end)
                && w.calls
                    .iter()
                    .map(|&i| &self.calls[i].at)
                    .eq(site.calls.iter().map(Rc::as_ref))
        });
        let visits: Vec<_> = sites.map(|(id, _)| id).collect();
        let report = self;
        Ok((!visits.is_empty()).then_some(CheckedWrite { report, visits }))
    }
}

impl<'a> CheckedWrite<'a> {
    /// Whether each normal completion admits the write. Several visits, or one
    /// that stands for several passes of a loop, do not show that.
    pub(crate) fn admitted(&self) -> Option<bool> {
        let [id] = self.visits[..] else {
            return None;
        };
        let write = &self.report.writes[id];
        if write.repeated {
            return None;
        }
        let mut normal = false;
        for path in &write.paths {
            for &i in &path.completions {
                if let Some(decision) = self.report.completions[i].admission.get(&id) {
                    normal = true;
                    if *decision != Decision::Allowed {
                        return Some(false);
                    }
                }
            }
        }
        Some(normal)
    }

    /// A live argument can prevent a static allowance without forcing a
    /// refusal. Keep every unresolved read and every origin observed on
    /// the selected path, including aliases at the same helper span.
    pub(crate) fn skipped_reads(
        &self,
        budget: &mut Budget,
    ) -> Result<Option<Set<StateRead<'a>>>, Diagnostic> {
        let writes = || self.visits.iter().map(|&id| &self.report.writes[id]);
        if writes().any(|w| w.runtime_ceiling) {
            return Ok(None);
        }
        let path = |decision| {
            let mut paths = writes().flat_map(|w| &w.paths);
            paths.find(|p| p.decision == decision)
        };
        let Some(path) = path(Decision::Allowed).or_else(|| path(Decision::DecidedAtRunTime))
        else {
            return Ok(None);
        };
        let file = &self.report.writes[self.visits[0]].at.file;
        budget.charge(file, 64 * self.report.reads.len())?;
        let state = |i: usize| {
            let read = &self.report.reads[i];
            let Input::State(name) = &read.input else {
                return None;
            };
            let at = &read.origin.at;
            Some((at.file.as_str(), at.start, at.end - at.start, name.as_str()))
        };
        let mut skipped: Set<_> = (0..self.report.reads.len()).filter_map(state).collect();
        for &i in path.observed.iter().chain(&self.report.runtime_reads) {
            if let Some(key) = state(i) {
                skipped.remove(&key);
            }
        }
        Ok(Some(skipped))
    }
}
