# Fuzzing

Looks for crashes of the compiler with random programs. The rule: any text gives a result or an error of the language, but never a panic of Rust, a hang or a crash.

| Kind | What it checks |
|---|---|
| `text` | spoiled programs in the lexer, the parser, lowering, a project of two files and the console, nothing runs |
| `mutant` | spoiled programs in the interpreter and the console |
| `program` | correct programs run and print the same as their twins, where some values go through `[x][0]`, a lambda and so on |
| `build` | correct programs with numbers do the same in `dzyga run` and after `dzyga build` |
| `tweak` | the same with random changes |

A short run is a part of `cargo test`. A long one:

```bash
cargo build --profile fuzz
```

```bash
target/fuzz/dzyga-fuzz text --seed 1 --seconds 600 --jobs 4
```

Everything found is made smaller and goes to `target/fuzz-found`. The same seed gives the same program on the same commit: `text`, `mutant` and `tweak` take programs from `examples` and from the tests.

```bash
target/fuzz/dzyga-fuzz show text 1
```

Programs are checked in separate processes. One program gets 2 GB of memory and from 3 to 90 seconds, depending on the kind. An endless loop in a spoiled program is not a problem, in all others it is.

## When something is found

1. Add a small program to `tests/found.rs` with `#[ignore]` and the reason.
2. Add a line to `src/known.rs`, so that the next runs do not stop on it.
3. After a fix remove both.
