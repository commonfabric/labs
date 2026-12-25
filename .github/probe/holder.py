"""Records who holds a space when the start of the server finds it busy."""
import sys
sweep = sys.argv[1] == "sweep"
p = "server/src/directory/create.rs"
t = open(p).read()
def once(a, b):
    global t
    assert t.count(a) == 1, (t.count(a), a)
    t = t.replace(a, b)
hold = "            std::thread::sleep(Duration::from_millis(3));\n"
if not sweep:
    # Every other holder can still take the space.
    once("        for id in ids {\n            let Ok(mut turn) = self.available(id) else {\n",
         "        for id in ids {\n            if !STARTED.load(std::sync::atomic::Ordering::Relaxed) {\n                continue;\n            }\n            let Ok(mut turn) = self.available(id) else {\n")
once("            // A caller can acquire a reader lease after the candidate scan\n",
     '            *HOLDER.lock().unwrap() = Some((id, "sweep"));\n' + hold +
     "            // A caller can acquire a reader lease after the candidate scan\n")
once("                        turn.sweeping = true;\n",
     '                        *HOLDER.lock().unwrap() = Some((id, "maintenance"));\n                        turn.sweeping = true;\n')
t += '''
/// Whether the server has published its patterns, for the probe.
pub(crate) static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Who took a space last outside a request, for the probe.
pub(crate) static HOLDER: Mutex<Option<(SpaceId, &'static str)>> = Mutex::new(None);
'''
open(p, "w").write(t)
p = "server/src/directory/system/publication.rs"
t = open(p).read()
once('''    let mut turn = dir.available(id).map_err(|_| "Publication space busy")?;
''', '''    std::thread::sleep(std::time::Duration::from_millis(GAP));
    let taken = dir.available(id);
    crate::directory::create::STARTED.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut turn = taken.map_err(|_| {
        let holder = *crate::directory::create::HOLDER.lock().unwrap();
        match holder {
            Some((held, who)) if held == id => format!("Publication space busy: {who}"),
            Some((_, who)) => format!("Publication space busy: another space, {who}"),
            None => "Publication space busy: nobody recorded".into(),
        }
    })?;
'''.replace("GAP", "2" if sweep else "20"))
open(p, "w").write(t)
