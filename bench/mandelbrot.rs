fn point(cx: f64, cy: f64) -> i64 {
    let mut x = 0.0;
    let mut y = 0.0;
    let mut i = 0;
    while i < 200 {
        let xx = x * x;
        let yy = y * y;
        if xx + yy > 4.0 {
            return i;
        }
        y = 2.0 * x * y + cy;
        x = xx - yy + cx;
        i += 1;
    }
    i
}

fn main() {
    let mut total = 0;
    let mut row = 0i64;
    while row < 1500 {
        let mut col = 0i64;
        while col < 1500 {
            let cx = col as f64 * 3.0 / 1500.0 - 2.0;
            let cy = row as f64 * 3.0 / 1500.0 - 1.5;
            total += point(cx, cy);
            col += 1;
        }
        row += 1;
    }
    println!("{total}");
}
