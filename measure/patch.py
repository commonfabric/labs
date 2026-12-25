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
sub(R + '/store/src/binding/mod.rs', "        if probe::take_wal_frames() >= limits.checkpoint {", """        let written = probe::take_wal_frames();
        if written > 32 && result.is_ok() {
            eprintln!("PAGES {written}");
        }
        if written >= limits.checkpoint {""")
