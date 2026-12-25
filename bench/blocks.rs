// The same program as blocks.dzg.

fn twist(items: &[i64], block: impl Fn(i64) -> i64) -> i64 {
    let mut total = 0;
    items.iter().for_each(|item| {
        if item % 3 != 0 {
            total += block(*item);
        }
    });
    total
}

fn main() {
    let items: Vec<i64> = (0..1000).map(|i| i * 7919 % 10007).collect();
    let mut total = 0;
    (1..=100_000).for_each(|pass| {
        total += twist(&items, |item| item ^ pass);
        // Each step makes a new array, like in Dzyga.
        let left: Vec<i64> = items.iter().copied().filter(|item| item % 5 != 0).collect();
        let changed: Vec<i64> = left.iter().map(|item| item & pass).collect();
        total += changed.iter().sum::<i64>();
    });
    println!("{total}");
}
