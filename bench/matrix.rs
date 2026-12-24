// The same program as matrix.dzg.

const SIZE: i64 = 300;
const TIMES: i64 = 8;

fn multiply(a: &[f64], b: &[f64], to: &mut Vec<f64>, size: i64) {
    for row in 0..size {
        for column in 0..size {
            let mut sum = 0.0;
            for k in 0..size {
                sum += a[(row * size + k) as usize] * b[(k * size + column) as usize];
            }
            to.push(sum);
        }
    }
}

fn main() {
    let mut a: Vec<f64> = Vec::new();
    let mut b: Vec<f64> = Vec::new();
    for n in 0..SIZE * SIZE {
        a.push((n % 7) as f64 + 0.5);
        b.push((n % 5) as f64 - 1.5);
    }
    let mut total = 0.0;
    for n in 0..TIMES {
        let mut product: Vec<f64> = Vec::new();
        multiply(&a, &b, &mut product, SIZE);
        total += product[(n * SIZE + 3) as usize];
    }
    println!("{total:?}");
}
