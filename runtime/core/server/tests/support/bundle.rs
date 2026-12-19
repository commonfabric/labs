//! Installation bindings and loopback server shared by compiled source tests.

use commonfabric_core_compiler::PlanLock;

pub fn singleton_inputs(lock: &PlanLock) -> Vec<[u32; 3]> {
    // Bind both the value and state inputs of each singleton from the
    // compiler's lock. The collection relations have their own row keys.
    let mut inputs = Vec::new();
    for (name, &relation) in &lock.relations.active {
        if let Some((pattern, _)) = name.split_once('/')
            && !pattern.contains('.')
        {
            for (name, &field) in &lock.fields[&relation].active {
                for kind in ["input", "state"] {
                    let input = lock.exports.active[&format!("{kind}:{pattern}.{name}")];
                    inputs.push([input, relation, field]);
                }
            }
        }
    }
    inputs
}
