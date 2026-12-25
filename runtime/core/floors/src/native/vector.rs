use super::{Result, Run, probes};
use rusqlite::{Connection, params};
use std::{cmp::Ordering, collections::BinaryHeap, path::Path};

pub(super) const DIMENSIONS: usize = 768;
pub(super) const RETURNED: usize = 20;

#[derive(PartialEq)]
pub(super) struct Neighbor {
    pub(super) distance: f64,
    id: usize,
}
impl Eq for Neighbor {}
impl PartialOrd for Neighbor {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Neighbor {
    fn cmp(&self, other: &Self) -> Ordering {
        self.distance
            .total_cmp(&other.distance)
            .then(self.id.cmp(&other.id))
    }
}

pub(super) fn distance(values: impl Iterator<Item = f32>, target: &[f32; DIMENSIONS]) -> f64 {
    let mut lanes = [0.0; 8];
    for (index, (value, desired)) in values.zip(target).enumerate() {
        let delta = f64::from(value) - f64::from(*desired);
        lanes[index % 8] += delta * delta;
    }
    let [a, b, c, d, e, f, g, h] = lanes;
    (((a + b) + (c + d)) + ((e + f) + (g + h))).sqrt()
}

pub(super) fn keep(heap: &mut BinaryHeap<Neighbor>, id: usize, distance: f64) {
    let candidate = Neighbor { id, distance };
    if heap.len() < RETURNED {
        heap.push(candidate);
    } else if let Some(mut largest) = heap.peek_mut()
        && candidate < *largest
    {
        *largest = candidate;
    }
}

pub(super) fn target(sample: usize, per_policy: usize) -> [f32; DIMENSIONS] {
    [((sample * 43 + 17) % per_policy) as f32; DIMENSIONS]
}

pub(super) fn verify(sample: usize, actual: Vec<Neighbor>, per_policy: usize) {
    // Every vector component equals its ID, so the reference can expand from the target.
    let center = target(sample, per_policy)[0] as usize;
    let first = center.saturating_sub(RETURNED);
    let last = (center + RETURNED + 1).min(per_policy);
    let mut expected = (first..last)
        .map(|id| {
            let gap = id.abs_diff(center);
            Neighbor {
                id,
                distance: ((gap * gap * DIMENSIONS) as f64).sqrt(),
            }
        })
        .collect::<Vec<_>>();
    expected.sort_unstable();
    expected.truncate(RETURNED);
    assert!(
        expected == actual,
        "nearest window mismatch at sample {sample}"
    );
}

pub(super) fn run(run: &Run, scratch: &Path) -> Result<()> {
    for (size, readable_classes) in [(10_000, 10), (100_000, 10), (100_000, 1000)] {
        let suffix = format!("{size}-{readable_classes}-classes");
        let memory = format!("F19-{suffix}");
        let file = format!("F23-{suffix}");
        if !run.includes(&memory) && !run.includes(&file) {
            continue;
        }
        let per_policy = if run.samples < 300 {
            readable_classes * 3
        } else {
            size / 2
        };
        let values = (0..per_policy * 2)
            .flat_map(|id| std::iter::repeat_n(id as f32, DIMENSIONS))
            .collect::<Vec<_>>();
        let per_class = per_policy / readable_classes;
        let classes = values
            .chunks_exact(per_class * DIMENSIONS)
            .collect::<Vec<_>>();
        run.measure(
            &memory,
            "Exact Euclidean top 20 over readable in-memory vectors; equal denied vectors resident",
            |sample| {
                let target = target(sample, per_policy);
                let mut nearest = BinaryHeap::with_capacity(RETURNED);
                for (class, vectors) in classes.iter().take(readable_classes).enumerate() {
                    for (offset, vector) in vectors.as_chunks::<DIMENSIONS>().0.iter().enumerate() {
                        keep(
                            &mut nearest,
                            class * per_class + offset,
                            distance(probes::vector(vector).iter().copied(), &target),
                        );
                    }
                }
                nearest.into_sorted_vec()
            },
            |sample, actual| verify(sample, actual, per_policy),
        );
        if !run.includes(&file) {
            continue;
        }
        let path = scratch.join(format!("vectors-{readable_classes}.sqlite"));
        let mut db = Connection::open(&path)?;
        db.execute_batch(
            "CREATE TABLE vectors (class INTEGER NOT NULL, id INTEGER NOT NULL, value BLOB NOT NULL,
             PRIMARY KEY(class,id)) WITHOUT ROWID;",
        )?;
        let tx = db.transaction()?;
        {
            let mut insert = tx.prepare("INSERT INTO vectors VALUES(?1,?2,?3)")?;
            let mut encoded = Vec::with_capacity(DIMENSIONS * 4);
            for (id, vector) in values.as_chunks::<DIMENSIONS>().0.iter().enumerate() {
                encoded.clear();
                for component in vector {
                    encoded.extend_from_slice(&component.to_le_bytes());
                }
                insert.execute(params![id / per_class, id, encoded])?;
            }
        }
        tx.commit()?;
        let mut query =
            db.prepare("SELECT id,value FROM vectors WHERE class < ?1 ORDER BY class,id")?;
        run.measure(
            &file,
            "Read permitted vectors from the class-keyed SQLite table and scan exact Euclidean top 20",
            |sample| {
                let target = target(sample, per_policy);
                let mut nearest = BinaryHeap::with_capacity(RETURNED);
                let mut rows = query.query([readable_classes]).unwrap();
                while let Some(row) = rows.next().unwrap() {
                    let id = probes::row(row.get::<_, usize>(0).unwrap());
                    let blob = row.get_ref(1).unwrap().as_blob().unwrap();
                    assert_eq!(blob.len(), DIMENSIONS * 4);
                    let vector = blob
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|item| f32::from_le_bytes(*item));
                    keep(&mut nearest, id, distance(probes::vector(vector), &target));
                }
                nearest.into_sorted_vec()
            },
            |sample, actual| verify(sample, actual, per_policy),
        );
        drop(query);
        db.close().map_err(|(_, error)| error)?;
        std::fs::remove_file(path)?;
    }
    Ok(())
}
