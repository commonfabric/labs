"""Records who holds a space when the start of the server finds it busy."""
import sys
wide = sys.argv[1] == "wide"
p = "server/src/directory/create.rs"
t = open(p).read()
def once(a, b):
    global t
    assert t.count(a) == 1, (t.count(a), a)
    t = t.replace(a, b)
hold = "            std::thread::sleep(Duration::from_millis(3));\n" if wide else ""
once("            // A caller can acquire a reader lease after the candidate scan\n",
     '            *HOLDER.lock().unwrap() = Some((id, "sweep"));\n' + hold +
     "            // A caller can acquire a reader lease after the candidate scan\n")
once("                        turn.sweeping = true;\n",
     '                        *HOLDER.lock().unwrap() = Some((id, "maintenance"));\n                        turn.sweeping = true;\n')
t += '''
/// Who took a space last outside a request, for the probe.
pub(crate) static HOLDER: Mutex<Option<(SpaceId, &'static str)>> = Mutex::new(None);
'''
open(p, "w").write(t)
p = "server/src/directory/system/publication.rs"
t = open(p).read()
once('''    let mut turn = dir.available(id).map_err(|_| "Publication space busy")?;
''', '''    let mut turn = dir.available(id).map_err(|_| {
        let holder = *crate::directory::create::HOLDER.lock().unwrap();
        match holder {
            Some((held, who)) if held == id => format!("Publication space busy: {who}"),
            Some((_, who)) => format!("Publication space busy: another space, {who}"),
            None => "Publication space busy: nobody recorded".into(),
        }
    })?;
''')
open(p, "w").write(t)
