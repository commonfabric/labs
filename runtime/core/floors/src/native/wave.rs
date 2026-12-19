//! Publish a producer snapshot and propagate one changed slot through a diamond.

use super::{ROWS, Run, probes};
use std::{
    array,
    hint::black_box,
    sync::{
        Arc, Barrier,
        atomic::{AtomicPtr, AtomicUsize, Ordering},
        mpsc,
    },
    thread,
};

type Snapshot = [usize; ROWS];

// Only the swap takes ownership of the displaced Arc. Readers receive
// their own strong reference with the work notification.
struct Head(AtomicPtr<Snapshot>);

impl Head {
    fn new() -> Self {
        Self(AtomicPtr::new(
            Arc::into_raw(Arc::new([0; ROWS])).cast_mut(),
        ))
    }

    fn swap(&self, next: Arc<Snapshot>) -> Arc<Snapshot> {
        let old = self
            .0
            .swap(Arc::into_raw(next).cast_mut(), Ordering::AcqRel);
        // Each pointer came from into_raw and is removed exactly once.
        unsafe { Arc::from_raw(old) }
    }
}

impl Drop for Head {
    fn drop(&mut self) {
        // Exclusive access gives us the last pointer still owned by the head.
        drop(unsafe { Arc::from_raw(*self.0.get_mut()) });
    }
}

pub(super) fn run(run: &Run) {
    if run.includes("F40-swap") {
        let head = Head::new();
        run.measure_prepared(
            "F40-swap",
            "Swap one atomic Arc snapshot head",
            |sample| Arc::new([sample + 1; ROWS]),
            |next| head.swap(next),
            |sample, old| assert_eq!(old[0], sample),
        );
    }
    if !run.includes("F40") {
        return;
    }

    let ready = &Barrier::new(4);
    let joined = &[const { AtomicUsize::new(0) }; ROWS];
    thread::scope(|scope| {
        let producer = Head::new();
        let (derived, inputs) = mpsc::channel();
        let branches: [_; 2] = array::from_fn(|branch| {
            let (start, work) = mpsc::channel::<(usize, Arc<Snapshot>)>();
            let derived = derived.clone();
            scope.spawn(move || {
                let slots = Arc::new([const { AtomicUsize::new(0) }; ROWS]);
                ready.wait();
                for (slot, upstream) in work {
                    slots[slot].store(probes::row(upstream[slot]) + branch + 1, Ordering::Relaxed);
                    probes::written(1);
                    derived
                        .send((slot, slots.clone(), probes::take_local()))
                        .unwrap();
                }
            });
            start
        });
        drop(derived);
        let (done, result) = mpsc::channel();
        scope.spawn(move || {
            ready.wait();
            while let Ok((slot, left, first)) = inputs.recv() {
                let (other, right, second) = inputs.recv().unwrap();
                assert_eq!(slot, other);
                probes::merge_local(first);
                probes::merge_local(second);
                // Both sends precede the reads. The next wave waits for done.
                let total = probes::row(left[slot].load(Ordering::Relaxed))
                    + probes::row(right[slot].load(Ordering::Relaxed));
                joined[slot].store(total, Ordering::Relaxed);
                probes::written(1);
                black_box(joined);
                done.send((total, probes::take_local())).unwrap();
            }
        });
        ready.wait();
        run.measure_prepared(
            "F40",
            "Publish an atomic Arc and update two branches then one join on three space workers",
            |sample| (sample % ROWS, Arc::new([sample + 1; ROWS])),
            |(slot, next)| {
                drop(producer.swap(next.clone()));
                for branch in &branches {
                    branch.send((slot, next.clone())).unwrap();
                }
                let (total, counts) = result.recv().unwrap();
                probes::merge_local(counts);
                total
            },
            |sample, total| {
                let expected = 2 * (sample + 1) + 3;
                assert_eq!(total, expected);
                assert_eq!(joined[sample % ROWS].load(Ordering::Relaxed), expected);
            },
        );
    });
}
