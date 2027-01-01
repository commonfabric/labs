//! Counts how the pages of compiled patterns are delivered, and what their
//! controls need before a result can show without an answer. Each argument is
//! a directory that the compiler wrote with `--out-dir`. The output is one JSON
//! object with the entries and the totals, and the error stream has the table of
//! `docs/plans/client-row-store.md`. For all entries in `patterns/`, with
//! `DIR` as the absolute path of a new directory, from `runtime/core`:
//!
//! ```sh
//! deno task check-row-patterns --out "$DIR"
//! find "$DIR" -name manifest.json -print0 | xargs -0 -n1 dirname | xargs \
//!   cargo run -p commonfabric-core-server --example count_pages
//! ```

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use commonfabric_core_compiler::PlanLock;
    use commonfabric_core_ir::plan::{PlanHash, ViewId};
    use commonfabric_core_server::{
        HostResult,
        exec_core::facts::{Control, Finished, Need, Page, Shown, page},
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
        let mut hash = PlanHash([0; 32]);
        hex::decode_to_slice(&manifest.root.plan_hash, &mut hash.0)?;
        page(&assets, hash, &lock, ViewId(view)).map(Some)
    }

    type Counts = BTreeMap<String, usize>;

    /// What the browser learns to compute, in the order of the plan.
    const ABILITIES: [(&str, &[Need]); 5] = [
        (
            "Every view that needs only rows and looked-up values",
            &[Need::Wish, Need::Instances],
        ),
        (
            "Views with a pattern that the browser draws",
            &[Need::Parts],
        ),
        ("Views with files", &[Need::File]),
        ("Views of lists that each person has", &[Need::Own]),
        ("Views with other instances", &[Need::Mounts]),
    ];

    /// For how many controls the browser can show everything that changes. Each
    /// line includes the ones above it. A control whose author wrote a preview
    /// counts in the last column only.
    fn table(controls: &[Control]) -> String {
        let changes = |c: &&Control| !matches!(c.shown, Shown::Unread | Shown::Unknown);
        let (previews, controls): (Vec<_>, Vec<_>) =
            controls.iter().filter(changes).partition(|c| c.preview);
        let mut lines = format!(
            "| The browser can also compute | Controls, of {} | With a preview, of {} |\n\
             | --- | ---: | ---: |\n",
            controls.len(),
            previews.len(),
        );
        let mut line = |name: &str, shows: &dyn Fn(&Control) -> bool| {
            let [controls, previews] =
                [&controls, &previews].map(|all| all.iter().filter(|c| shows(c)).count());
            lines += &format!("| {name} | {controls} | {previews} |\n");
        };
        line("What it computes now", &|c| c.local == Shown::All);
        let mut computed = vec![];
        for (name, needs) in ABILITIES {
            computed.extend(needs);
            line(name, &|c| c.follows_with(&computed));
        }
        lines
    }

    fn add(counts: &mut Counts, key: impl std::fmt::Debug) {
        *counts.entry(format!("{key:?}")).or_default() += 1;
    }

    fn line(name: &str, page: &Page) -> Value {
        let follows = page.views.values().filter(|v| v.follows_from_rows());
        let rows = follows.clone().filter(|v| v.reads_rows).count();
        let local = page.views.values().filter(|v| v.local).count();
        json!({
            "entry": name,
            "finished": page.finished.iter().map(|r| format!("{r:?}")).collect::<Vec<_>>(),
            "joined": page.joined,
            "views": page.views.len(),
            "viewsWithoutTheServer": follows.count(),
            "ofTheseViewsWithRows": rows,
            "viewsInTheBrowserToday": local,
            "lists": page.lists.len(),
            "controls": page.controls.len(),
        })
    }

    pub fn run(dirs: impl Iterator<Item = String>) -> HostResult<(Value, String)> {
        let mut controls = vec![];
        let mut entries = vec![];
        let mut without_page = vec![];
        let (mut reasons, mut alone, mut needs) = (Counts::new(), Counts::new(), Counts::new());
        let (mut lists, mut bounds) = (Counts::new(), Counts::new());
        let (mut steps, mut shown, mut tabs) = (Counts::new(), Counts::new(), Counts::new());
        let (mut held, mut local, mut views) = (Counts::new(), Counts::new(), Counts::new());
        for dir in dirs {
            let Some(page) = read(Path::new(&dir)).map_err(|e| format!("{dir}: {e}"))? else {
                without_page.push(dir);
                continue;
            };
            let set: BTreeSet<Finished> = page.finished.clone();
            if set.is_empty() && !page.joined {
                *reasons.entry("RowsAlready".into()).or_default() += 1;
            }
            for reason in &set {
                add(&mut reasons, reason);
            }
            if let (Some(reason), 1, false) = (set.first(), set.len(), page.joined) {
                add(&mut alone, reason);
            }
            if page.joined {
                *reasons.entry("Joined".into()).or_default() += 1;
                if set.is_empty() {
                    *alone.entry("Joined".into()).or_default() += 1;
                }
            }
            for view in page.views.values() {
                add(&mut views, view.local);
            }
            for need in page.views.values().flat_map(|view| &view.needs) {
                add(&mut needs, need);
            }
            for list in &page.lists {
                add(&mut bounds, list.bound);
                let Some(view) = page.views.get(&list.view) else {
                    *lists.entry("Unmounted".into()).or_default() += 1;
                    continue;
                };
                add(&mut lists, view.follows_from_rows());
            }
            for control in &page.controls {
                add(&mut steps, control.step);
                add(&mut shown, (control.step, control.shown));
                add(&mut local, (control.step, control.local));
                if !matches!(control.shown, Shown::Unread | Shown::Unknown) {
                    add(&mut held, &control.held_by);
                }
                if control.tab {
                    add(&mut tabs, (control.step, control.shown));
                }
            }
            entries.push(line(&dir, &page));
            controls.extend(page.controls);
        }
        let report = json!({
            "entries": entries,
            "withoutPage": without_page,
            "finishedAsRoot": reasons,
            "onlyReasonAsRoot": alone,
            "viewsInTheBrowserToday": views,
            "viewsWithNeed": needs,
            "listsThatFollowFromRows": lists,
            "listsByBound": bounds,
            "controlsByStep": steps,
            "controlsByStepAndResult": shown,
            "controlsByStepAndResultToday": local,
            "controlsByWhatHoldsTheirResultBack": held,
            "controlsOfThisTabByStepAndResult": tabs,
        });
        Ok((report, table(&controls)))
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> commonfabric_core_server::HostResult<()> {
    let (report, table) = native::run(std::env::args().skip(1))?;
    println!("{}", serde_json::to_string_pretty(&report)?);
    eprint!("{table}");
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
