# Speed next to Rust

Eight small programs, each written in Dzyga and in Rust the same way:

| Program | What it measures |
|---|---|
| `fib` | calls of functions |
| `collatz` | operations with `Int` in a loop |
| `mandelbrot` | operations with `Float` in a loop |
| `nbody` | structs with `Float` inside each other: the Sun and four planets |
| `sieve` | an array of `Bool`: filling, writing by index and a loop over it |
| `matrix` | arrays of `Float`: reading by index in three nested loops |
| `blocks` | `each` inside `each`, an own function with a block, a chain of `select`, `map` and `sum` |
| `strings` | short strings in a loop, `split`, an array of structs with strings, strings of 200 bytes |

```bash
cargo build && python3 bench/run.py
```

The script checks answers, runs the programs in turn 12 times and takes the smallest processor time.

2026-12-25, Apple M1 Max, macOS 27.3.1, Rust 1.96.0, Apple clang 21.0.0:

| Program | Dzyga, s | Rust, s | Rust with checks, s | To Rust | To Rust with checks |
|---|---|---|---|---|---|
| `fib` | 0.150 | 0.119 | 0.150 | 1.26 | 1.00 |
| `collatz` | 0.184 | 0.132 | 0.182 | 1.40 | 1.02 |
| `mandelbrot` | 0.284 | 0.259 | 0.255 | 1.10 | 1.11 |
| `nbody` | 0.264 | 0.195 | 0.194 | 1.36 | 1.36 |
| `sieve` | 0.103 | 0.093 | 0.144 | 1.10 | 0.72 |
| `matrix` | 0.185 | 0.179 | 0.178 | 1.04 | 1.04 |
| `blocks` | 0.368 | 0.227 | 0.235 | 1.62 | 1.56 |
| `strings` | 0.333 | 0.363 | 0.365 | 0.92 | 0.91 |

`blocks` with `for` in the place of blocks takes 0.367 s, the same time.

The goal was not to be more than 1.5 times slower than Rust, and seven programs are within it. `blocks` is 1.62 times slower, see below.

"Rust with checks" is `-C overflow-checks=on`: like Dzyga, it stops when an `Int` overflows, and plain `rustc -O` does not. That check is almost the whole difference in `fib` and `collatz`. In `mandelbrot` it is the check that a `Float` did not become infinite: one for several operations in a row.

In `nbody` it is the same check. Structs themselves cost nothing: in a trial without the check the time was the same as in Rust. There is no square root in the language yet, so both programs count it with Newton's method. In the trial with the ready square root of the processor the check took a bigger part, and the program was 2.18 times slower than Rust. The compiled `nbody` takes 464 KB, `fib` takes 411 KB.

In `sieve` and `matrix` every index is checked, like in Rust. In `sieve` the limit is a number in the code, so `clang` puts the functions into the main code and proves a part of the checks away. When functions stay separate in both languages, `sieve` is 1.41 times slower than Rust and `matrix` 1.07.

In `blocks` the blocks themselves cost nothing: `blocks_for` is the same program with `for`, and the script prints its time too. A trial with only `each` was 1.2 times slower than Rust. The difference is in the chain: `<<` checks the place for every element, and `sum` checks overflow.

In `strings` both programs make every string anew. Rust frees each one at once, and Dzyga frees many of them together when the garbage collector runs.

A string of up to 64 bytes lies in the heap of the program, a longer one in shared memory, so that actors will be able to pass it without copying. In a trial with other limits three million strings of 50 bytes took 0.128 s in the heap and 0.202 s in shared memory, strings of 150 bytes took 0.124 s and 0.200 s. So the heap is faster for any size, and the limit is only about actors.

Known weak places, they are not in the table:

- A sum of `Int` in an array of 100 000 numbers is 3.5 times slower than plain Rust, and the same as Rust with checks. Plain Rust adds several numbers at once, and with a check of overflow after every addition this is impossible.
- `nbody` with the ready square root, see above: 2.18.
