# Programs

Bigger programs than in [`examples`](../examples): they show how the language feels in real work. `cargo test -p dzyga --test programs` runs all of them and compares the output.

| Program | What it does |
|---|---|
| `adventure` | a text game, commands come from the input |
| `bank` | accounts of different kinds, transfers and errors |
| `bigint` | integers of any size |
| `calculator` | expressions, variables and functions from the input |
| `collections_test` | a stack, a queue, a cache and other collections with tests |
| `csv_report` | reads CSV and prints tables |
| `editor` | a line editor with undo and macros |
| `elevator` | a simulation of elevators |
| `huffman` | compresses text |
| `json` | parses and prints JSON |
| `life` | Conway's Game of Life |
| `lisp` | a Lisp interpreter |
| `logs` | reads a web server log from the input |
| `markdown` | Markdown to HTML |
| `matrix` | exact fractions and matrices |
| `pathfinding` | the shortest and the cheapest way on a map |
| `payroll` | salaries of different employees |
| `poker` | names and compares hands |
| `regex` | regular expressions |
| `router` | a web router: `@get("/orders")` above a method, no server |
| `scheduler` | tasks that depend on each other, several workers |
| `sudoku` | solves sudoku |
| `tictactoe` | a computer player that never loses |
| `tree` | a sorted map on a balanced tree |
| `vm` | an assembler and a stack machine |
| `warehouse` | goods, orders and expiry days |
| [`library`](library) | a project: books, readers and fines |
| [`shop`](shop) | a project with two spins, `invoice` needs `money` |
| [`spelling`](spelling) | a project with a crate in Rust: finds typos and counts words |
| [`todo`](todo) | a project: a list of tasks, commands come from the input |

Files of one program:

| File | What it is |
|---|---|
| `name.dzg` | the program, `dzyga run name.dzg` |
| `name_test.dzg` | tests, `dzyga test name_test.dzg` |
| `name.in` | the input, if the program reads it |
| `name.out` | the expected output |
| `name.code` | the expected exit code, if it is not 0 |

A directory with a `Spinfile` is a project: `main.out` is the output of `dzyga run main.dzg`, and `test.out` is the output of `dzyga test`. Its spins are in `spins/`, and each one has its own `test.out`. A crate in Rust is in `rust/`, `cargo` has to be installed to run such a project.

A comment `# workaround:` marks a place where something is missing in the language or in its library.
