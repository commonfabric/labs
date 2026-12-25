"""Prints every step that merges the segments of the text index. patch_merge.py <runtime/core>"""
import sys
p = sys.argv[1] + '/store/src/binding/mod.rs'; s = open(p).read()
a = "            match self.text_transaction(pass, frames, |db, _| db.run(|c| index.merge(c, pages))) {\n"; assert s.count(a) == 1
s = s.replace(a, """            let start = std::time::Instant::now();
            let merged = self.text_transaction(pass, frames, |db, _| db.run(|c| index.merge(c, pages)));
            eprintln!("MERGE step {pages} limit {frames} ok {} in {} ms", merged.is_ok(), start.elapsed().as_millis());
            match merged {
""")
a = "                MergeStep::Retire => {\n                    self.text_transaction"; assert s.count(a) == 1
s = s.replace(a, "                MergeStep::Retire => {\n                    eprintln!(\"RETIRED\");\n                    self.text_transaction")
open(p, 'w').write(s)
