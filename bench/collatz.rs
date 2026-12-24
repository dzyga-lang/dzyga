fn steps(start: i64) -> i64 {
    let mut n = start;
    let mut count = 0;
    while n != 1 {
        if n % 2 == 0 {
            n = n / 2;
        } else {
            n = 3 * n + 1;
        }
        count += 1;
    }
    count
}

fn main() {
    let mut best = 0;
    let mut i = 1;
    while i < 1_000_000 {
        let count = steps(i);
        if count > best {
            best = count;
        }
        i += 1;
    }
    println!("{best}");
}
