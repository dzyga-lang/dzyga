# Speed next to Rust

Four small programs, each written in Dzyga and in Rust the same way:

| Program | What it measures |
|---|---|
| `fib` | calls of functions |
| `collatz` | operations with `Int` in a loop |
| `mandelbrot` | operations with `Float` in a loop |
| `nbody` | structs with `Float` inside each other: the Sun and four planets |

```bash
cargo build && python3 bench/run.py
```

The script checks answers, runs the programs in turn 12 times and takes the smallest processor time.

2026-12-24, Apple M1 Max, macOS 27.3.1, Rust 1.96.0, Apple clang 21.0.0:

| Program | Dzyga, s | Rust, s | Rust with checks, s | To Rust | To Rust with checks |
|---|---|---|---|---|---|
| `fib` | 0.159 | 0.126 | 0.159 | 1.26 | 1.00 |
| `collatz` | 0.195 | 0.140 | 0.192 | 1.39 | 1.02 |
| `mandelbrot` | 0.302 | 0.275 | 0.272 | 1.10 | 1.11 |
| `nbody` | 0.279 | 0.206 | 0.206 | 1.36 | 1.36 |

"Rust with checks" is `-C overflow-checks=on`: like Dzyga, it stops when an `Int` overflows, and plain `rustc -O` does not. That check is almost the whole difference in `fib` and `collatz`. In `mandelbrot` it is the check that a `Float` did not become infinite: one for several operations in a row.

In `nbody` it is the same check. Structs themselves cost nothing: in a trial without the check the time was the same as in Rust. There is no square root in the language yet, so both programs count it with Newton's method. In the trial with the ready square root of the processor the check took a bigger part, and the program was 2.18 times slower than Rust. The compiled `nbody` takes 464 KB, `fib` takes 411 KB.
