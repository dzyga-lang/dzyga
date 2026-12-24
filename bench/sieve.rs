// The same program as sieve.dzg.

const LIMIT: i64 = 5_000_000;
const TIMES: i64 = 10;

fn cross_out(prime: &mut Vec<bool>, limit: i64) {
    let mut n = 2;
    while n * n <= limit {
        if prime[n as usize] {
            let mut multiple = n * n;
            while multiple <= limit {
                prime[multiple as usize] = false;
                multiple += n;
            }
        }
        n += 1;
    }
}

fn count(flags: &[bool]) -> i64 {
    let mut found = 0;
    for flag in flags {
        if *flag {
            found += 1;
        }
    }
    found
}

fn main() {
    let mut total = 0;
    for _ in 1..=TIMES {
        let mut prime: Vec<bool> = Vec::new();
        for n in 0..=LIMIT {
            prime.push(n >= 2);
        }
        cross_out(&mut prime, LIMIT);
        total += count(&prime);
    }
    println!("{total}");
}
