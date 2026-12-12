//! Fallible stable selection for ordered query windows.

use std::cmp::Ordering;

/// Keeps the first `limit` items of each merge run. A discarded suffix
/// cannot contribute to the prefix of any enclosing merge. The midpoint split
/// matches the top-down stable sort in `sort_indices`,
/// including for a numeric comparator that treats NaN as a tie.
pub fn sorted_prefix<T, E, C>(
    context: &mut C,
    count: usize,
    limit: usize,
    mut item: impl FnMut(&mut C, usize) -> Result<T, E>,
    mut compare: impl FnMut(&mut C, &T, &T) -> Result<Ordering, E>,
) -> Result<Vec<T>, E> {
    fn run<T, E, C>(
        context: &mut C,
        start: usize,
        count: usize,
        limit: usize,
        item: &mut impl FnMut(&mut C, usize) -> Result<T, E>,
        compare: &mut impl FnMut(&mut C, &T, &T) -> Result<Ordering, E>,
    ) -> Result<Vec<T>, E> {
        if count == 0 {
            return Ok(Vec::new());
        }
        if count == 1 {
            let value = item(context, start)?;
            return Ok(if limit == 0 { vec![] } else { vec![value] });
        }
        let split = count / 2;
        let mut left = run(context, start, split, limit, item, compare)?.into_iter();
        let mut right =
            run(context, start + split, count - split, limit, item, compare)?.into_iter();
        let mut output = Vec::with_capacity(count.min(limit));
        while output.len() < limit {
            let (Some(a), Some(b)) = (left.as_slice().first(), right.as_slice().first()) else {
                break;
            };
            let next = if compare(context, a, b)?.is_gt() {
                right.next()
            } else {
                left.next()
            };
            output.push(next.expect("peeked item"));
        }
        for value in left.chain(right).take(limit - output.len()) {
            output.push(value);
        }
        Ok(output)
    }
    run(context, 0, count, limit, &mut item, &mut compare)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nan_ties_follow_the_same_merge_tree_as_sort() {
        let keys = [2.0, f64::NAN, 1.0];
        let mut expected = [0, 1, 2];
        super::super::callback::sort_indices(&mut expected, &mut [0; 3], &mut |a, b| {
            Ok(keys[a] > keys[b])
        })
        .unwrap();
        for n in 1..=3 {
            let prefix = sorted_prefix(
                &mut (),
                3,
                n,
                |_, i| Ok::<_, ()>(i),
                |_, &a, &b| Ok(keys[a].partial_cmp(&keys[b]).unwrap_or(Ordering::Equal)),
            )
            .unwrap();
            assert_eq!(prefix, expected[..n]);
        }
    }

    #[test]
    fn keeps_ties_in_input_order_and_visits_even_the_dropped_suffix() {
        for n in [0, 1, 2, 3, 15, 33, 4097] {
            let mut expected: Vec<_> = (0..n).collect();
            expected.sort_by_key(|i| i % 7);
            for k in [0, 1, 7, 50, n, n + 1] {
                let mut visited = Vec::new();
                let actual = sorted_prefix(
                    &mut visited,
                    n,
                    k,
                    |seen, i| {
                        seen.push(i);
                        Ok::<_, ()>(i)
                    },
                    |_, a, b| Ok((a % 7).cmp(&(b % 7))),
                )
                .unwrap();
                assert_eq!(actual, expected[..k.min(n)]);
                assert_eq!(visited, (0..n).collect::<Vec<_>>());
            }
        }
        let failure = sorted_prefix(
            &mut (),
            100,
            1,
            |_, i| if i == 99 { Err("key") } else { Ok(i) },
            |_, a, b| Ok(a.cmp(b)),
        );
        assert_eq!(failure, Err("key"));
    }
}
