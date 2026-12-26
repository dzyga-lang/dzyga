# Speed next to Rust

Nine small programs, each written in Dzyga and in Rust the same way:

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
| `objects` | objects that change, a method that heirs change, five million short-lived objects, a tree |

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
| `objects` | 0.158 | 0.330 | 0.336 | 0.48 | 0.47 |

`blocks` with `for` in the place of blocks takes 0.367 s, the same time.

The goal was not to be more than 1.5 times slower than Rust, and eight programs are within it. `blocks` is 1.62 times slower, see below.

"Rust with checks" is `-C overflow-checks=on`: like Dzyga, it stops when an `Int` overflows, and plain `rustc -O` does not. That check is almost the whole difference in `fib` and `collatz`. In `mandelbrot` it is the check that a `Float` did not become infinite: one for several operations in a row.

In `nbody` it is the same check. Structs themselves cost nothing: in a trial without the check the time was the same as in Rust. There is no square root in the language yet, so both programs count it with Newton's method. In the trial with the ready square root of the processor the check took a bigger part, and the program was 2.18 times slower than Rust. The compiled `nbody` takes 464 KB, `fib` takes 411 KB.

In `sieve` and `matrix` every index is checked, like in Rust. In `sieve` the limit is a number in the code, so `clang` puts the functions into the main code and proves a part of the checks away. When functions stay separate in both languages, `sieve` is 1.41 times slower than Rust and `matrix` 1.07.

In `blocks` the blocks themselves cost nothing: `blocks_for` is the same program with `for`, and the script prints its time too. A trial with only `each` was 1.2 times slower than Rust. The difference is in the chain: `<<` checks the place for every element, and `sum` checks overflow.

In `strings` both programs make every string anew. Rust frees each one at once, and Dzyga frees many of them together when the garbage collector runs.

`objects` was measured on 2026-12-26. Rust keeps shapes in `Rc<dyn Shape>` and finds a method in a table. The Dzyga compiler knows all the classes of the program, so it compares the number of the class and calls the method directly, and `clang` can put short methods in place. There is no goal for the speed of classes yet.

A string of up to 64 bytes lies in the heap of the program, a longer one in shared memory, so that actors will be able to pass it without copying. In a trial with other limits three million strings of 50 bytes took 0.128 s in the heap and 0.202 s in shared memory, strings of 150 bytes took 0.124 s and 0.200 s. So the heap is faster for any size, and the limit is only about actors.

Known weak places, they are not in the table:

- A sum of `Int` in an array of 100 000 numbers is 3.5 times slower than plain Rust, and the same as Rust with checks. Plain Rust adds several numbers at once, and with a check of overflow after every addition this is impossible.
- `nbody` with the ready square root, see above: 2.18.

# Next to Ruby and Python

The same programs in Ruby (`*.rb`) and Python (`*.py`), and every language in several modes:

```bash
cargo build --release && python3 bench/compare.py
```

They do less work here than in the table above: the slowest modes would need minutes. The script checks that all answers are the same, runs every program at least 3 times and takes the smallest number. The time has the start of the process in it, and for JIT the compilation too. `RUBY=...` and `PYTHON=...` choose other interpreters, `--full` does all the work and leaves only compiled programs.

2026-12-25, Apple M1 Max, macOS 27.3.1, Rust 1.96.0, Apple clang 21.0.0, Ruby 4.0.10, Python 3.14.5. The computer was busy with other work, so small differences mean nothing:

Processor time, ms:

| | `fib` | `collatz` | `mandelbrot` | `nbody` | `sieve` | `matrix` |
|---|---|---|---|---|---|---|
| Dzyga `run` | 645 | 523 | 704 | 4320 | 2715 | 1015 |
| Dzyga `build`, `-O0` | 21 | 93 | 56 | 95 | 71 | 76 |
| Dzyga `build` (`-O2`) | 11 | 19 | 23 | 13 | 13 | 9 |
| Dzyga `build`, `-O3 -mcpu=native` | 11 | 19 | 23 | 13 | 13 | 9 |
| Rust, no optimization | 18 | 50 | 53 | 59 | 97 | 52 |
| Rust `-O` | 9 | 14 | 21 | 10 | 12 | 8 |
| Rust `-O`, overflow checks | 11 | 19 | 21 | 10 | 17 | 8 |
| Rust `-O3`, native, LTO | 9 | 13 | 21 | 10 | 12 | 9 |
| Ruby | 233 | 550 | 815 | 793 | 774 | 779 |
| Ruby `--yjit` | 72 | 117 | 319 | 355 | 678 | 389 |
| Ruby `--zjit` | 213 | 178 | 502 | 423 | 691 | 447 |
| Python | 183 | 613 | 553 | 647 | 512 | 512 |
| Python, JIT | 186 | 599 | 500 | 642 | 508 | 642 |

Time on the clock, ms:

| | `fib` | `collatz` | `mandelbrot` | `nbody` | `sieve` | `matrix` |
|---|---|---|---|---|---|---|
| Dzyga `run` | 650 | 530 | 709 | 4344 | 2741 | 1020 |
| Dzyga `build`, `-O0` | 23 | 95 | 58 | 98 | 72 | 78 |
| Dzyga `build` (`-O2`) | 12 | 21 | 25 | 14 | 14 | 10 |
| Dzyga `build`, `-O3 -mcpu=native` | 13 | 21 | 25 | 14 | 14 | 10 |
| Rust, no optimization | 19 | 52 | 54 | 61 | 99 | 54 |
| Rust `-O` | 10 | 15 | 23 | 11 | 13 | 10 |
| Rust `-O`, overflow checks | 12 | 20 | 23 | 11 | 19 | 10 |
| Rust `-O3`, native, LTO | 11 | 15 | 23 | 11 | 13 | 10 |
| Ruby | 236 | 556 | 826 | 798 | 781 | 785 |
| Ruby `--yjit` | 74 | 120 | 323 | 359 | 683 | 395 |
| Ruby `--zjit` | 217 | 181 | 507 | 427 | 697 | 451 |
| Python | 186 | 619 | 557 | 653 | 516 | 517 |
| Python, JIT | 189 | 602 | 505 | 647 | 512 | 648 |

Memory at the peak, MB:

| | `fib` | `collatz` | `mandelbrot` | `nbody` | `sieve` | `matrix` |
|---|---|---|---|---|---|---|
| Dzyga `run` | 7.7 | 7.8 | 7.8 | 8.4 | 123.8 | 11.9 |
| Dzyga `build`, `-O0` | 1.5 | 1.5 | 1.5 | 1.6 | 8.4 | 2.9 |
| Dzyga `build` (`-O2`) | 1.5 | 1.5 | 1.5 | 1.5 | 8.4 | 3.0 |
| Dzyga `build`, `-O3 -mcpu=native` | 1.5 | 1.5 | 1.5 | 1.5 | 8.4 | 3.0 |
| Rust, no optimization | 1.5 | 1.5 | 1.5 | 1.6 | 8.4 | 3.1 |
| Rust `-O` | 1.5 | 1.5 | 1.5 | 1.6 | 8.4 | 3.1 |
| Rust `-O`, overflow checks | 1.5 | 1.5 | 1.5 | 1.6 | 8.4 | 3.1 |
| Rust `-O3`, native, LTO | 1.5 | 1.5 | 1.5 | 1.5 | 8.4 | 3.0 |
| Ruby | 16.5 | 16.6 | 16.7 | 16.8 | 56.3 | 17.9 |
| Ruby `--yjit` | 17.1 | 17.0 | 17.3 | 17.6 | 56.9 | 18.5 |
| Ruby `--zjit` | 17.2 | 17.2 | 17.9 | 21.6 | 57.1 | 18.8 |
| Python | 13.8 | 13.8 | 13.9 | 14.8 | 54.2 | 19.2 |
| Python, JIT | 13.8 | 14.0 | 14.0 | 14.9 | 54.4 | 19.0 |

- `dzyga build` always uses `-O2`. The other levels are here only to compare: the script puts another `clang` in `DZYGA_CLANG`.
- One processor core is enough for all these programs, so the time on the clock is almost the processor time.
