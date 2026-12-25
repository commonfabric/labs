"""Prints what a build costs, for a measurement. patch.py <runtime/core>"""
import sys
def sub(p, a, b, some=False):
    s = open(p).read(); assert s.count(a) == 1 or some, (p, s.count(a), a); open(p, 'w').write(s.replace(a, b))
R = sys.argv[1]
sub(R + '/server/src/exec_core/text.rs', """        return Ok(());
    }
    backfill(store, relation, site, definition)
}""", """        return Ok(());
    }
    let (undone, start) = (store.wal_budget_rollbacks(), std::time::Instant::now());
    let result = backfill(store, relation, site, definition);
    eprintln!("TEXT build {} ms, {} undone", start.elapsed().as_millis(), store.wal_budget_rollbacks() - undone);
    result
}""")
sub(R + '/server/src/exec_core/text.rs', "                store.clear_text_site(id)?;\n            }\n        }\n        Ok(batch)", """                let start = std::time::Instant::now();
                store.clear_text_site(id)?;
                eprintln!("TEXT clear {} ms", start.elapsed().as_millis());
            }
        }
        Ok(batch)""")
sub(R + '/store/src/binding/mod.rs', "            self.wal_budget_rollbacks += 1;\n", "            self.wal_budget_rollbacks += 1;\n            eprintln!(\"TEXT undone at {frames} pages\");\n")
# The pages that one transaction writes. The counter of the log hook is the length of the whole log.
sub(R + '/store/src/binding/probe.c', "static int exceeds_wal_budget(ObservedFile *file,", """static _Thread_local sqlite3_int64 tx_bytes;

int cf_store_take_tx_pages(void) {
    int pages = (int)(tx_bytes / 4120);
    tx_bytes = 0;
    return pages;
}

static int exceeds_wal_budget(ObservedFile *file,""")
sub(R + '/store/src/binding/probe.c', "    return end - file->wal_first_frame > file->wal_limit_bytes;", "    if (end - file->wal_first_frame > tx_bytes) tx_bytes = end - file->wal_first_frame;\n    return end - file->wal_first_frame > file->wal_limit_bytes;")
sub(R + '/store/src/binding/probe.rs', "    fn cf_store_take_wal_frames() -> i32;", "    fn cf_store_take_wal_frames() -> i32;\n    fn cf_store_take_tx_pages() -> i32;")
sub(R + '/store/src/binding/probe.rs', "pub(super) fn take_wal_frames() -> u32 {", """pub(super) fn take_tx_pages() -> i32 {
    // SAFETY: the function reads and resets a thread-local integer.
    unsafe { cf_store_take_tx_pages() }
}

pub(super) fn take_wal_frames() -> u32 {""")
sub(R + '/store/src/binding/mod.rs', "        probe::take_wal_frames();\n        let combined", "        probe::take_wal_frames();\n        probe::take_tx_pages();\n        let combined")
sub(R + '/store/src/binding/mod.rs', "        if probe::take_wal_frames() >= limits.checkpoint {", """        let written = probe::take_tx_pages();
        if written > 0 && result.is_ok() {
            eprintln!("PAGES {written}");
        }
        if probe::take_wal_frames() >= limits.checkpoint {""")
