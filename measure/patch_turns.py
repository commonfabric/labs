"""Prints how long each step of a build holds the space, for a measurement. patch_turns.py <runtime/core>"""
import sys
p = sys.argv[1] + '/server/src/exec_core/text.rs'; s = open(p).read()
a = "        store.advance_text_build(build, |w, row| add(w, &site, row))\n"; assert s.count(a) == 1
open(p, 'w').write(s.replace(a, """        let named = format!("{build:?}");
        let phase = ["Clear", "Number", "Fill"].into_iter().find(|p| named.contains(p)).unwrap_or("Other");
        let start = std::time::Instant::now();
        let done = store.advance_text_build(build, |w, row| add(w, &site, row));
        eprintln!("STEP {phase} {} us done {} pages 0", start.elapsed().as_micros(), matches!(done, Ok(true)));
        done
"""))
