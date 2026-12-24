# Speed next to Rust

Three small programs, each written in Dzyga and in Rust the same way:

| Program | What it measures |
|---|---|
| `fib` | calls of functions |
| `collatz` | operations with `Int` in a loop |
| `mandelbrot` | operations with `Float` in a loop |

```bash
cargo build && python3 bench/run.py
```

The script checks answers, runs the programs in turn 12 times and takes the smallest processor time.

2026-12-24, Apple M1 Max, macOS 27.3.1, Rust 1.96.0, Apple clang 21.0.0:

| Program | Dzyga, s | Rust, s | Rust with checks, s | To Rust | To Rust with checks |
|---|---|---|---|---|---|
| `fib` | 0.152 | 0.119 | 0.151 | 1.27 | 1.01 |
| `collatz` | 0.186 | 0.134 | 0.183 | 1.39 | 1.02 |
| `mandelbrot` | 0.284 | 0.261 | 0.259 | 1.09 | 1.10 |

"Rust with checks" is `-C overflow-checks=on`: like Dzyga, it stops when an `Int` overflows, and plain `rustc -O` does not. That check is almost the whole difference in `fib` and `collatz`. In `mandelbrot` it is the check that a `Float` did not become infinite: one for several operations in a row.
