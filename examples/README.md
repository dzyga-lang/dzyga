# Examples

Each example is a pair of files: the program `name.dzg` and its expected output `name.out`. If the program reads input, there is a `name.in` next to it. If it writes to the log, the log is in `name.err`.

We agree on the syntax using the examples, then they become tests for the interpreter and the compiler.

An example with several files is a directory with a `Spinfile`, for now there is one: `project`.

These already run: `hello`, `variables`, `functions`, `control_flow`, `unless`, `blocks`, `borrow`, `lambdas`, `fields`, `classes`, `inheritance`, `modules`, `kernel`, `matching`, `enums`, `nil`, `collections`, `errors`, `error_groups`, `short_forms`, `ruby_syntax`, `ruby_operators`, `strings`, `numbers`, `structs`, `struct_of_one`, `type_names`, `arrays`, `generics`, `type_arguments`, `mixins`, `comparable`, `enumerable`, `extensions`, `decorators`, `memoized`, `macros`, `auditable`, `json`, `actors`, `config`, `actor_restarts`, `single_actors`, `supervisor`, `on_error`, `parallel_map`, `shared_table`, `futures`, `actor_timeouts`, `actor_stop`, `keyed_actors`, `timers`, `contracts`, `constructors`, `code_errors`, `script` and `tests`, `cargo test` compares their output with `.out`:

```bash
cargo run -- run examples/hello.dzg
```

`numbers`, `structs` and `arrays` also compile:

```bash
cargo run -- build examples/numbers.dzg && ./numbers
```

`on_error` ends with an error on purpose: the block gets it before the program stops, so the exit code is 1. `Billing` has its own `on_error` in `supervisor Root` there.

`script` gets an argument and input, and ends with exit code 3:

```bash
cargo run -- run examples/script.dzg 100 < examples/script.in
```

`tests` is an example with tests, its `.out` is the `dzyga test` report. The last test fails on purpose to show what the command prints, so the exit code is 1:

```bash
cargo run -- test examples/tests.dzg
```

`test_setup` shows code around tests, tags and `test_setup`, its `.out` is a report too:

```bash
cargo run -- test examples/test_setup.dzg
```

`stub` replaces a function in tests, its `.out` is a report too:

```bash
cargo run -- test examples/stub.dzg
```

`test_helpers` shows what tests can share: mixins and macros in groups, `shared_examples` and
`matcher`. Its `.out` is a report too:

```bash
cargo run -- test examples/test_helpers.dzg
```

`factories` shows ready objects for tests: `factory`, `build` and `build_list`. Its `.out` is a
report too:

```bash
cargo run -- test examples/factories.dzg
```

`doc_examples` shows code in comments above methods: `dzyga test` runs it. Its `.out` is a report:

```bash
cargo run -- test examples/doc_examples.dzg
```

`project` is a project with several files:

| Files | What is in them |
|---|---|
| `Spinfile` | marks the project root |
| `main.dzg` | the commands of the program, its output is in `main.out` |
| `lib/` | a function, a class, a struct and constants, the `Shop` module is split into three files |
| `tests/` | tests, the report is in `test.out` |

```bash
cargo run -- run examples/project/main.dzg
```

`dzyga test` without a file runs the tests of the whole project, it is started from the project directory:

```bash
(cd examples/project && cargo run -- test)
```
