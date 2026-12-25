"""Waits 2 ms after the creation of the publication space, and lets a sweep hold a space for 3 ms."""
p = "server/src/directory/system/publication.rs"
t = open(p).read()
a = "    turn.slot.wake(dir, id)?;\n    let live = turn.slot.live.as_mut().ok_or(\"Missing publication space\")?;\n"
assert t.count(a) == 1
open(p, "w").write(t.replace(a, "    std::thread::sleep(std::time::Duration::from_millis(2));\n" + a))
p = "server/src/directory/create.rs"
t = open(p).read()
a = "            // A caller can acquire a reader lease after the candidate scan\n"
assert t.count(a) == 1
open(p, "w").write(t.replace(a, "            std::thread::sleep(Duration::from_millis(3));\n" + a))
