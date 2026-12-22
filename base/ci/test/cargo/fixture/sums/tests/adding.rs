#[test]
fn adds_from_outside() {
    sums::log("adds_from_outside");
    assert_eq!(sums::add(1, 1), 2);
}
