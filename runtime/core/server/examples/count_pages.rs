//! Counts how the pages of compiled patterns are delivered, and what their
//! controls need before a result can show without an answer. Each argument is
//! a directory that the compiler wrote with `--out-dir`. The output is one JSON
//! object with a line for each entry and the totals.

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use commonfabric_core_compiler::PlanLock;
    use commonfabric_core_ir::plan::{PlanHash, ViewId};
    use commonfabric_core_server::{
        HostResult,
        exec_core::facts::{Finished, Page, Shown, page},
        http::PlanAssets,
    };
    use serde_json::{Value, json};
    use std::{
        collections::{BTreeMap, BTreeSet},
        path::Path,
    };

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Artifact {
        plan: String,
        plan_hash: String,
    }

    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Manifest {
        root_view_id: Option<u32>,
        root: Artifact,
        links: Vec<Artifact>,
        lock: String,
    }

    fn hash(hex: &str) -> HostResult<PlanHash> {
        let mut bytes = [0; 32];
        for (byte, digits) in bytes.iter_mut().zip(hex.as_bytes().chunks(2)) {
            *byte = u8::from_str_radix(std::str::from_utf8(digits)?, 16)?;
        }
        Ok(PlanHash(bytes))
    }

    /// Reads the page of the entry in `dir`, or `None` if it draws none.
    fn read(dir: &Path) -> HostResult<Option<Page>> {
        let manifest: Manifest =
            serde_json::from_slice(&std::fs::read(dir.join("manifest.json"))?)?;
        let Some(view) = manifest.root_view_id else {
            return Ok(None);
        };
        let links: Vec<_> = manifest.links.iter().map(|l| dir.join(&l.plan)).collect();
        let assets = PlanAssets::with_libraries(&[dir.join(&manifest.root.plan)], &links)?;
        let lock = PlanLock::parse(&std::fs::read_to_string(dir.join(&manifest.lock))?)
            .map_err(|error| format!("{error:?}"))?;
        page(
            &assets,
            hash(&manifest.root.plan_hash)?,
            &lock,
            ViewId(view),
        )
        .map(Some)
    }

    type Counts = BTreeMap<String, usize>;

    fn add(counts: &mut Counts, key: impl std::fmt::Debug) {
        *counts.entry(format!("{key:?}")).or_default() += 1;
    }

    fn line(name: &str, page: &Page) -> Value {
        let rows = page
            .views
            .values()
            .filter(|v| v.follows_from_rows())
            .count();
        json!({
            "entry": name,
            "finished": page.finished.iter().map(|r| format!("{r:?}")).collect::<Vec<_>>(),
            "joined": page.joined,
            "views": page.views.len(),
            "viewsFromRows": rows,
            "lists": page.lists.len(),
            "controls": page.controls.len(),
        })
    }

    pub fn run(dirs: impl Iterator<Item = String>) -> HostResult<Value> {
        let mut entries = vec![];
        let mut without_page = vec![];
        let (mut reasons, mut alone, mut needs) = (Counts::new(), Counts::new(), Counts::new());
        let (mut lists, mut bounds) = (Counts::new(), Counts::new());
        let (mut steps, mut shown, mut tabs) = (Counts::new(), Counts::new(), Counts::new());
        let mut held = Counts::new();
        for dir in dirs {
            let Some(page) = read(Path::new(&dir)).map_err(|e| format!("{dir}: {e}"))? else {
                without_page.push(dir);
                continue;
            };
            let set: BTreeSet<Finished> = page.finished.clone();
            if set.is_empty() && !page.joined {
                add(&mut reasons, "RowsAlready");
            }
            for reason in &set {
                add(&mut reasons, reason);
            }
            if let (Some(reason), 1, false) = (set.first(), set.len(), page.joined) {
                add(&mut alone, reason);
            }
            if page.joined {
                add(&mut reasons, "Joined");
                if set.is_empty() {
                    add(&mut alone, "Joined");
                }
            }
            for need in page.views.values().flat_map(|view| &view.needs) {
                add(&mut needs, need);
            }
            for list in &page.lists {
                add(&mut bounds, list.bound);
                let Some(view) = page.views.get(&list.view) else {
                    add(&mut lists, "Unmounted");
                    continue;
                };
                add(&mut lists, view.follows_from_rows());
            }
            for control in &page.controls {
                add(&mut steps, control.step);
                add(&mut shown, (control.step, control.shown));
                if control.shown != Shown::Unread {
                    add(&mut held, &control.held_by);
                }
                if control.tab {
                    add(&mut tabs, (control.step, control.shown));
                }
            }
            entries.push(line(&dir, &page));
        }
        Ok(json!({
            "entries": entries,
            "withoutPage": without_page,
            "finishedAsRoot": reasons,
            "onlyReasonAsRoot": alone,
            "viewsWithNeed": needs,
            "listsThatFollowFromRows": lists,
            "listsByBound": bounds,
            "controlsByStep": steps,
            "controlsByStepAndResult": shown,
            "controlsByWhatHoldsTheirResultBack": held,
            "controlsOfThisTabByStepAndResult": tabs,
        }))
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> commonfabric_core_server::HostResult<()> {
    let report = native::run(std::env::args().skip(1))?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
