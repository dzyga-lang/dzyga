# Speed next to Rust

Six small programs, each written in Dzyga and in Rust the same way:

| Program | What it measures |
|---|---|
| `fib` | calls of functions |
| `collatz` | operations with `Int` in a loop |
| `mandelbrot` | operations with `Float` in a loop |
| `nbody` | structs with `Float` inside each other: the Sun and four planets |
| `sieve` | an array of `Bool`: filling, writing by index and a loop over it |
| `matrix` | arrays of `Float`: reading by index in three nested loops |

```bash
cargo build && python3 bench/run.py
```

The script checks answers, runs the programs in turn 12 times and takes the smallest processor time.

2026-12-24, Apple M1 Max, macOS 27.3.1, Rust 1.96.0, Apple clang 21.0.0:

| Program | Dzyga, s | Rust, s | Rust with checks, s | To Rust | To Rust with checks |
|---|---|---|---|---|---|
| `fib` | 0.160 | 0.127 | 0.160 | 1.26 | 1.00 |
| `collatz` | 0.196 | 0.140 | 0.193 | 1.40 | 1.02 |
| `mandelbrot` | 0.302 | 0.275 | 0.272 | 1.10 | 1.11 |
| `nbody` | 0.280 | 0.206 | 0.207 | 1.36 | 1.35 |
| `sieve` | 0.110 | 0.099 | 0.153 | 1.11 | 0.72 |
| `matrix` | 0.197 | 0.190 | 0.190 | 1.04 | 1.04 |

The goal was not to be more than 1.5 times slower than Rust, and all six programs are within it.

"Rust with checks" is `-C overflow-checks=on`: like Dzyga, it stops when an `Int` overflows, and plain `rustc -O` does not. That check is almost the whole difference in `fib` and `collatz`. In `mandelbrot` it is the check that a `Float` did not become infinite: one for several operations in a row.

In `nbody` it is the same check. Structs themselves cost nothing: in a trial without the check the time was the same as in Rust. There is no square root in the language yet, so both programs count it with Newton's method. In the trial with the ready square root of the processor the check took a bigger part, and the program was 2.18 times slower than Rust. The compiled `nbody` takes 464 KB, `fib` takes 411 KB.

In `sieve` and `matrix` every index is checked, like in Rust. In `sieve` the limit is a number in the code, so `clang` puts the functions into the main code and proves a part of the checks away. When functions stay separate in both languages, `sieve` is 1.41 times slower than Rust and `matrix` 1.07.

Known weak places, they are not in the table:

- A sum of `Int` in an array of 100 000 numbers is 3.5 times slower than plain Rust, and the same as Rust with checks. Plain Rust adds several numbers at once, and with a check of overflow after every addition this is impossible.
- `nbody` with the ready square root, see above: 2.18.
