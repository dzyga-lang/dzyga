# Dzyga

A programming language with the elegance of Ruby, the speed of Rust in hot code and actors like in Erlang.

The compiler is written in Rust. The project is at the very beginning: the `dzyga` command uses an interpreter to run programs and projects with classes, modules, collections, errors and tests. There are no type checks before running, packages, actors or machine code yet.

## Installation

```bash
brew install dzyga-lang/tap/dzyga
```

or with [mise](https://mise.jdx.dev):

```bash
mise use -g github:dzyga-lang/dzyga
```

Prebuilt binaries are available for macOS and Linux, on ARM and x86-64.

## Building

You need Rust 1.96 or newer.

```bash
cargo run -- --version
cargo test
```

## Running a program

```bash
cargo run -- run examples/hello.dzg
```

The command itself: `dzyga run file.dzg args`. The program gets the arguments in `ARGS`. The exit code is 0 if the program reached the end, the one you give to `exit`, 1 on an error in the program or a `panic`, 2 if the command is called incorrectly.

`dzyga run --watch file.dzg args` watches the project files and runs the program again after every change. If the change has an error, it is shown and the old program keeps running. Stop: Ctrl+C.

## A project with several files

```bash
cargo run -- run examples/project/main.dzg
```

The project root is the directory with a `Spinfile`, which for now can only contain the language version: `dzyga "0.1"`. The command looks for it from the directory of the file upwards. All `.dzg` files in this directory and nested ones see each other's functions, constants, classes and modules, nothing needs to be imported.

Commands are executed only from the file you run, the others can contain declarations, constants and tests. Without a `Spinfile` a file works on its own.

## Tests in a program

```bash
cargo run -- test examples/tests.dzg
```

`dzyga test file.dzg` runs the tests from the file and prints a report. `dzyga test` without a file runs the tests of the whole project and can be started from any of its directories. The exit code is 0 if all tests passed, 1 if at least one failed or the program has an error.

## Console

```bash
cargo run -- console
```

`dzyga console` reads code line by line, runs it at once and shows the answer:

```
dzyga 1> def twice(x : Int) : Int
dzyga 1*   x * 2
dzyga 1* end
dzyga 2> twice(4)
=> 8
```

`*` in the prompt means that the input is not finished yet. Ctrl+D cancels such input, and on an empty prompt it closes the console. `exit` closes it too. Ctrl+C stops the console completely, and everything you entered is lost.

A function, class or constant can be declared again, the new declaration works for the following inputs. In a project directory all project names are visible, and the commands in its files are not executed.

There are no arrow keys or history yet. The console gets them with `rlwrap` if it is installed: `rlwrap dzyga console`.

## What is where

- `crates/dzyga`: the `dzyga` command
- `crates/dzyga-syntax`: parsing of program text: the lexer and parser of stage 1a
- `crates/dzyga-ir`: intermediate code (IR), checks of names and arguments
- `crates/dzyga-interp`: the interpreter, runs the IR
- `examples`: programs in Dzyga with their expected output
- `release`: packing of the archives and the Homebrew formula

## New version

Raise `version` in `Cargo.toml`, run `cargo check` to update `Cargo.lock`, and push a `v` tag with the same number. `.github/workflows/release.yml` does the rest.

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your choice.
