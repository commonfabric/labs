//! Tests failure isolation at a cross-space publication barrier.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use commonfabric_core_server::directory::wave::{Head, Heads, Mount, WaveCoordinator};
use commonfabric_core_store::watermarks::ExportKey;

#[test]
fn evaluation_panics_leave_one_or_many_consumers_ready_to_retry() {
    let source = [0; 32];
    let export = ExportKey {
        instance: [5; 32],
        export: 7,
        params_digest: [9; 32],
    };
    let update = Head {
        position: 1,
        exports: [(export, 1)].into(),
        ..Default::default()
    };
    for count in [1, 2] {
        let mut graph = WaveCoordinator::default();
        graph.seed(source, Head::default());
        for n in 1..=count {
            let consumer = [n; 32];
            graph.retain(consumer, Head::default());
            graph
                .retarget(
                    consumer,
                    1,
                    Some(Mount {
                        source,
                        export,
                        link_label: vec![1],
                        supplier_integrity: vec![7],
                        authority_spaces: Default::default(),
                    }),
                )
                .unwrap();
        }
        let commits = Heads::from([(source, update.clone())]);
        let error = graph
            .run(commits.clone(), Heads::new, |_, _, _| {
                panic!("evaluation failed")
            })
            .unwrap_err();
        assert_eq!(error.to_string(), "Space worker panicked");

        let staged = graph
            .run(
                commits,
                Heads::new,
                |_, heads, _| Ok(heads[&source].clone()),
            )
            .unwrap();
        assert_eq!(staged.len(), usize::from(count));
        assert!(staged.values().all(|head| head == &update));
    }
}
