# Dzyga

A programming language with the elegance of Ruby, the speed of Rust in hot code and actors like in Erlang.

The compiler is written in Rust. The project is at the very beginning: the `dzyga` command uses an interpreter to run programs and projects with classes, modules, collections, errors and tests. Types are checked before the run, but not everywhere yet. There are no packages or actors. Programs with numbers, structs and arrays already compile into machine code.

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

The command itself: `dzyga run file.dzg args`. The program gets the arguments in `ARGS`. The exit code is 0 if the program reached the end, the one you give to `exit`, 1 on an error in the program, 2 if the command is called incorrectly.

`dzyga run --watch file.dzg args` watches the project files. After a change in the bodies of methods the program goes on with the new code and keeps its state, after other changes it runs again. If the change has an error, it is shown and the old program keeps running. Stop: Ctrl+C.

## Types

`run`, `test`, `console` and `build` check types first. If something is wrong, all errors are shown and nothing is run:

```ruby
x : Int = 1.5      # expected `Int`, but this is `Float`, write `.round`, `.floor` or `.to_i`
puts "a" + "b"     # `+` does not work with strings, write `"#{a}#{b}"`
```

`dzyga check file.dzg` only looks for errors and runs nothing. Without a file it checks the whole project with its tests. If there are no errors, it lists every call of a name with `!` outside tests: by custom these are the places that raise an error in the code if there is no value.

For now types are known for numbers, `Bool`, strings, symbols, ranges, structs, classes, `enum`, errors, arrays, `Hash`, `Set`, tuples, constants, values that can be `nil` and calls of functions and methods. A typo in a name, a wrong argument and a write to a closed field are errors too, even if this line never runs:

```
a.dzg:5:6: `User` has no method `nmae`, maybe you meant `name`
puts user.nmae
     ^^^^^^^^^
```

A value that can be `nil` has a type with `?`. It must be checked before it is used. After a check the variable is an ordinary value:

```ruby
class User
  name : String
end
def find(id : Int) : User?
  id == 1 ? User.new(name: "Anya") : nil
end
user = find(1)
puts user.name    # error
if user
  puts user.name  # `user` is `User` here
end
```

```
a.dzg:8:6: `user` is `User?`, it can be `nil`. Write `?.name` or check it first: `if user`
puts user.name    # error
     ^^^^
```

All elements of a collection have one type, and it is written in brackets: `Array(Int)`, `Set(String)`, `Hash(String, Int)`. A tuple has a type for each part: `(String, Int)`. An empty collection needs a written type, and reading from a `Hash` can give `nil`:

```ruby
ages : Hash(String, Int) = {}
ages["Anya"] = 30
name, age = ("Boris", 25)
ages[name] = age
puts ages["Anya"] + 1    # error
puts (ages["Anya"] ?? 0) + 1
```

```
a.dzg:5:6: this is `Int?`, it can be `nil`, `+` does not work with `nil`. Write a value for `nil` after `??` or put it into a variable first and check it with `if`
puts ages["Anya"] + 1    # error
     ^^^^^^^^^^^^
```

A block takes the types of its parameters from the function or the method it is given to, and its last line must fit the result. The type of a lambda is written the same way, `Int -> Int`. Its parameters need types only where nothing else says them:

```ruby
def repeat(times : Int, start : Int, &block : Int -> Int) : Int
  x = start
  for _ in 1..times
    x = block.call(x)
  end
  x
end
half = ->(x : Float) { x / 2 }
puts repeat(3, 1) { |x| x * 2 }
puts half.call(3)
repeat(3, 1) { |x| "#{x}" }    # error
```

```
a.dzg:11:20: expected `Int`, but this is `String`
repeat(3, 1) { |x| "#{x}" }    # error
                   ^^^^^^
```

The branches of `case` and `def` must take all the values, and a forgotten one is shown. A branch with a condition after `if` does not count, because the condition can be false. It must also change nothing: no output, no writes to fields. A branch that never runs gives a warning.

```ruby
enum Payment
  pending
  paid(sum : Int)
  failed(reason : String)
end
def text(payment : Payment) : String
  in :pending   then "waiting"
  in :paid(sum) then "paid #{sum}"
end
```

```
a.dzg:6:1: `:failed(_)` has no branch, add `in :failed(_)` or `in _`
def text(payment : Payment) : String
^^^
```

A function names in `raises` the errors that can leave it. An error of a call goes further by itself, so inside a function it is either caught with `rescue` or named in `raises`. Directly in a file neither is needed. A `rescue` of an error that the code cannot raise is an error too.

```ruby
error NotFound
  id : Int
end

def find(id : Int) : String raises NotFound
  raise NotFound.new(id: id) if id > 2
  "user#{id}"
end

def title(id : Int) : String
  "Name: #{find(id)}"
end
```

```
a.dzg:11:12: `find` can raise `NotFound`, but `title` does not say so. Catch the error with `rescue` or add it to the first line: `raises NotFound`
  "Name: #{find(id)}"
           ^^^^^^^^
```

Errors in the code itself have names too: `ZeroDivisionError`, `IndexError`, `TypeError`, `PanicError` for `panic "text"`. Their parent is `CodeError`. Nobody has to write them in `raises`, and `rescue` catches them, see `examples/code_errors.dzg`:

```ruby
items = [1, 2]
begin
  puts items[5]
rescue e : IndexError
  puts e.message
end
puts (1 / 0 rescue 0)
```

If nobody catches an error, the program stops:

```
a.dzg:1:6: ZeroDivisionError: division by zero
puts 1 / 0
     ^^^^^
```

Errors can have a common parent, the fields of the parent come first. `rescue` and `raises` with the parent are for its heirs too, see `examples/error_groups.dzg`:

```ruby
error HttpError
  url : String
end

error Timeout < HttpError
  seconds : Int
end
```

A class, a struct and an `enum` can have types in parentheses, and a function has them after `forall`. For a class the types are written before `new`, for a function they are found by its arguments:

```ruby
class Stack(T)
  private items : Array(T) = []

  def push(item : T)
    items << item
  end
end

def second(items : Array(T)) : T? forall T
  items[1]
end

stack = Stack(Int).new
stack.push(1)
puts second([1, 2])
stack.push("a")
```

```
a.dzg:16:12: argument `item` of `push`: expected `Int`, but this is `String`
stack.push("a")
           ^^^
```

A `mixin` gives fields and methods to classes and structs that `include` it. With `abstract def` it says what they must have themselves. Its name is a type too:

```ruby
mixin Shape
  abstract def area : Int
  def to_s : String
    "area #{area}"
  end
end

struct Square
  include Shape
  side : Int
  def area : Int
    side * side
  end
end

def show(shape : Shape)
  puts shape
end

show(Square.new(side: 3))
show(5)
```

```
a.dzg:21:6: expected `Shape`, but this is `Int`
show(5)
     ^
```

A file whose first line is `# dynamic` is not checked at all. There a wrong type is a `TypeError` while the program runs, and parameters need no types. In a project with a `Spinfile` ordinary files can use such a file, for example `lib/math.dzg`:

```ruby
# dynamic
def add(a, b) : Dynamic
  a + b
end
```

Everything that comes from there has the type `Dynamic`, and a call can raise any error, so a function that makes it needs `rescue` or `raises Error`. `Dynamic` can be printed, compared with `nil` and passed further. For anything else say its type with `.as`:

```ruby
sum = add(1, 2).as(Int)
puts sum + 1    # 4
```

If the value has another type, `.as` raises `TypeError`: `expected Int, got String "a"`. When a dynamic file calls a function from an ordinary one, the arguments are checked in the same way, so a wrong value never gets into checked code.

Arrays, `Hash` and `Set` remember what can lie in them. A string does not get into `Array(Int)` even in a dynamic file: `items << "a"` raises `TypeError` there. An array made in a dynamic file has the type `Array(Dynamic)` and does not fit `Array(Int)`. `.to` checks every element and makes a copy. For example, `lib/load.dzg` has a function without types:

```ruby
# dynamic
def load : Dynamic
  [1, 2, 3]
end
```

```ruby
numbers = load.to(Array(Int))
puts numbers.sum    # 6
```

If something does not fit, the text of the error tells where it is: `element 1: expected Int, got String "a"`.

In a dynamic file a method can be called by a name from a variable, and `respond_to?` tells whether there is such a method:

```ruby
# dynamic
for name in [:upcase, :size, :nope]
  puts "dzyga".send(name) if "dzyga".respond_to?(name)
end
```

It prints `DZYGA` and `5`. `send` works as a call through a dot: a `private` method stays closed, and a wrong name raises `NoMethodError`. There is no `send` in ordinary files.

## Compiling a program

```bash
cargo run -- build examples/numbers.dzg
./numbers
```

`dzyga build [--only-requires] [-o PATH] FILE.dzg` makes an executable file, by default in the current folder. It does not need `dzyga` or the source to run. The build itself needs `clang` 15 or newer: `xcode-select --install` on macOS, the package `clang` on Linux. To use another one, write its path in `DZYGA_CLANG`. The tests of this repository need it too.

The compiled program works the same as in `dzyga run`: the same output, the same errors, the same limit of recursion. Speed next to Rust is in [bench](bench/README.md).

With `--only-requires` the program checks `requires`, but not `ensures` and `invariant`: this is for code where these checks cost too much. A mistake in a condition is still an error of the build.

For now it compiles:

- `Int`, `Float`, `Bool`, all their operators, `to_f`, `to_i`, `floor`, `round` and `abs`
- functions with types of parameters and results
- `if`, `?:`, `while`, `for` over a range, `break`, `next`, `return`
- `enum`, `case` and `in` branches, tuples, symbols and ranges as values. An `enum` can contain itself: `node(left : Tree, right : Tree)`
- strings anywhere a number can be, with all their methods and operators except `hash`, and `#{}`
- `puts` and `panic`
- `to_s` of these values, own `to_s` of a `struct` or a class and `join`
- `struct` with fields of these types and of other such structs: `new`, default values, methods, `def self.`, `with`, operators, `==` and printing. It has no `hash` or own setters yet
- classes: fields with default values, `writable`, `private` and `lazy`, getters and setters, own `new`, `invariant`, inheritance and `super`, operators, own `==` and `to_s`, types in brackets like `Stack(Int)`, `in dog : Dog` in branches. For now there is no `include`, no `@memoized`, no `hash` of an object, and a method with a block cannot be changed in a subclass
- constants with these values except objects of classes, only in the file you run
- arrays of these values: `[1, 2]`, `[]`, reading and writing by index, `<<`, `size`, `empty?`, `for` and printing. Parameters with an array need `borrow` or `borrow mut`
- blocks: own functions and methods of a `struct` or a class with `&block`, `loop`, `break`, `next` and `return` from a block
- methods of arrays and ranges: `each`, `map`, `select`, `reject`, `find`, `any?`, `all?`, `none?`, `count`, `include?`, `first`, `last`, `to_a`, `flat_map`, `reduce`, `sum`, `each_with_index`, `each_slice`, `sort`, `sort_by`, `max`, `min`, `max_by`, `min_by`

`dzyga build` puts the code of a block in the place of the call, so `each` is as fast as `for`. A function that calls itself with a block has no end this way, and for now it is not supported.

`borrow Array(Int)` lets a function read an array of the caller, `borrow mut Array(Int)` lets it change the array too:

```ruby
def fill(items : borrow mut Array(Int), count : Int)
  for n in 1..count
    items << n * n
  end
end
```

A function cannot change an array it only reads, keep it, or get the same array twice if it changes it. `dzyga run`, `test`, `check` and `build` all check this before the start:

```ruby
def add(items : borrow Array(Int))
  items << 5
end
```

```
add.dzg:2:3: `items` is borrowed only for reading, it cannot be changed here. To change it, write `items : borrow mut Array(Int)`
  items << 5
  ^^^^^^^^^^
```

In `run` one array can have two names, and `b = a`, then `copy(a, b)` is not an error.

A `struct`, a `Hash` and a `Set` can be borrowed too, by the same rules. A borrowed struct is not a copy: `borrow mut Point` changes the struct in the variable, the field or the array of the caller. It must be a place that can change, so the result of a function or a constant cannot be passed there. See [examples/borrow.dzg](examples/borrow.dzg). For now `dzyga build` compiles `borrow` only with an array, for other types it answers `not supported yet`.

`partition`, `group_by`, `parallel_map`, `sort_in_place` and `hash` of an array are not supported yet. Compiled programs have been tested only on macOS so far.

Nobody frees strings, arrays and objects by hand: a garbage collector finds those that the program cannot reach any more and uses their memory again, even if two objects keep each other. Nothing moves in memory, and a program that only prints strings has no collector at all. How fast it is next to Rust is in [bench](bench/README.md) too.

Structs lie on the stack. A function that calls itself can have 48 KB of variables, all the others 16 MB together, for more there is an error before the build.

The rest gives the error `not supported yet`, and so does code from a dynamic file if the program gets to it.

## A project with several files

```bash
cargo run -- run examples/project/main.dzg
```

The project root is the directory with a `Spinfile`, with the language version, `dzyga "0.1"`, the list of `environments`, the spins the project needs and the style of the code, `format`. The command looks for it from the directory of the file upwards. All `.dzg` files in this directory and nested ones see each other's functions, constants, classes and modules, nothing needs to be imported.

Commands are executed only from the file you run, the others can contain declarations, constants and tests. Without a `Spinfile` a file works on its own.

A spin is a library: a directory with its own `Spinfile` and all its code in one module. `Spinfile` names the directory or a git repository:

```ruby
spin "http", path: "../http"
spin "json_api", path: "libs/json_api"
spin "money", "~> 1.2", git: "https://example.com/money"
```

The program sees `Http` and `JsonApi`, and a spin sees only what its own `Spinfile` names. See [programs/shop](programs/shop), a project with two spins.

`dzyga install` downloads spins from git with the installed `git` and writes their exact versions to `Spinfile.lock`, keep this file in git. The other commands do not use the network. A version is a tag like `v1.2.0`, and the project has one version of every spin. `dzyga install --update` takes new versions, `dzyga add money --git https://example.com/money` adds a spin. Downloaded spins are in `~/.cache/dzyga`, the variable `DZYGA_CACHE` changes the place.

To fix a method of a spin without a fork, run `dzyga patch http Http::Client#read_body`: it writes the method to `patches/http_client.dzg`, the program and the spin itself use this version, and `original` calls the former one. If a new version of the spin changes the method, the program does not start until you check the patch.

A spin with `# dynamic` files is marked in `Spinfile.lock`. `allow_dynamic false` in the `Spinfile` of the project forbids such spins, `allow_dynamic false, except: ["mocks"]` allows only the named ones.

Several projects of one repository share versions of spins if the `Spinfile` of its root names them:

```
dzyga "0.1"
members "apps/*"
```

Every directory in `apps` with a `Spinfile` is a program or a spin of its own, there is one `Spinfile.lock` in the root. `dzyga install` works for all of them from any directory, and `dzyga test`, `dzyga check` and `dzyga fmt` in the root go through all of them. `environments`, `allow_dynamic` and `force: true` can only be in the root.

## Settings

```ruby
config App
  url : String = env("DATABASE_URL")
  page_size : Int = env("PAGE_SIZE", default: 20)
  secret api_key : String = env("API_KEY")

  on :test
    page_size = 5
  end
end
```

Values come from variables of the system, then from `.env.<environment>` and `.env`, then from `on`, then from `default:`. If something is missing or has a wrong type, the program does not start. `DZYGA_ENV=production` chooses the environment. `dzyga config` shows all values and where they are from, secrets are hidden.

## Tests in a program

```bash
cargo run -- test examples/tests.dzg
```

`dzyga test file.dzg` runs the tests from the file and prints a report. `dzyga test` without a file runs the tests of the whole project and can be started from any of its directories. The exit code is 0 if all tests passed, 1 if at least one failed or the program has an error.

It also calls functions with `ensures` and methods of classes with `invariant` with random arguments and shows the simplest ones that break a contract: `broken by: cut(42)`. The arguments are the same every time, `dzyga test --seed 7` takes others.

## Console

```bash
cargo run -- console
```

`dzyga console` reads code line by line, runs it at once and shows the answer:

```
dzyga 1> def twice(x : Int) : Int
  x * 2
end
dzyga 2> twice(4)
=> 8
```

The console waits until the input is finished, indents new lines itself and colors the code. `NO_COLOR` turns the colors off.

| Keys | What they do |
|---|---|
| Up, Down | earlier inputs, and lines inside an input of several lines |
| Ctrl+R | search in the earlier inputs |
| Tab | completes a name, a method after a dot or a name after `doc`. The second Tab shows all of them |
| Ctrl+C | cancels what is typed or stops the input that is running. If it does not stop, the second one closes the console with the code 130 |
| Ctrl+D | closes the console on an empty prompt, as `exit` does |

The last 1000 inputs are kept in `~/.dzyga_history`. Do not type passwords into the code: they get there too. What you answer to `gets` does not.

`debugger` in `dzyga run` has the same keys and the same history, but there Ctrl+C stops the whole program when it is running.

In a simple terminal (`TERM=dumb`) and with input from a file the console works without these keys and colors, and so does `debugger` under `dzyga run --watch`. In a simple terminal `*` in the prompt means that the input is not finished yet, and Ctrl+C closes the console.

A function, class or constant can be declared again, the new declaration works for the following inputs. In a project directory all project names are visible, and the commands in its files are not executed.

## Formatting

`dzyga fmt` writes all files of the project again in one style and names the ones that changed, `dzyga fmt file.dzg lib` only these files and folders. `dzyga fmt --check` changes nothing and exits with code 1 if something would change. Line breaks and comments stay where they are, and the code means the same: if it could change, the file is left as it was. The style is in `Spinfile`:

```ruby
format do
  indent 2              # from 1 to 8
  indent_branches true  # `in` is deeper than `case`
  max_blank_lines 1     # from 1 to 8
  hash_spaces false     # `{"a" => 1}`, with `true` it is `{ "a" => 1 }`
  align_columns true    # columns that you aligned with spaces stay aligned
end
```

These are the usual values, write only what differs.

## Editors

`dzyga lsp` is a language server: an editor starts it and talks to it through stdin and stdout. It shows errors and warnings of `dzyga check` for the text in the editor, also before it is saved, goes to the definition by types, shows types and comments on hover, and formats files. In a project all its files are checked. The program does not run, except its macros, and a macro that works for more than 5 seconds is stopped.

[dzyga-vscode](https://github.com/dzyga-lang/dzyga-vscode) starts it by itself. In another editor set the command `dzyga lsp` for `.dzg` files and `Spinfile`.

## What is where

- `crates/dzyga`: the `dzyga` command
- `crates/dzyga-syntax`: parsing of program text: the lexer and parser of stage 1a
- `crates/dzyga-ir`: intermediate code (IR), checks of names and arguments
- `crates/dzyga-fmt`: the formatter
- `crates/dzyga-macro`: runs macros and puts the code they give into the program
- `crates/dzyga-interp`: the interpreter, runs the IR
- `crates/dzyga-spins`: versions of spins, downloads and `Spinfile.lock`
- `crates/dzyga-native`: compiles IR through LLVM and `clang`
- `crates/dzyga-runtime`: what the interpreter and compiled programs share
- `bench`: speed of compiled programs next to Rust
- `examples`: programs in Dzyga with their expected output
- `release`: packing of the archives and the Homebrew formula

## New version

Raise `version` in `Cargo.toml`, run `cargo check` to update `Cargo.lock`, and push a `v` tag with the same number. `.github/workflows/release.yml` makes the archives and the release.

If GitHub gives no macOS machine for a long time, cancel the run and make the release on your Mac. The script takes the pushed tag, runs the checks and builds all four archives:

```bash
release/local.sh 0.2.0            # only the archives, in target/release-0.2.0
release/local.sh 0.2.0 --publish  # and the release on GitHub
```

It needs `rustup` and `gh`. With Docker running it also starts the Linux builds.

[homebrew-tap](https://github.com/dzyga-lang/homebrew-tap) updates the Homebrew formula once a day. To update it right after a release:

```bash
gh workflow run update.yml -R dzyga-lang/homebrew-tap
```

## License

[MIT](LICENSE-MIT) or [Apache 2.0](LICENSE-APACHE), at your choice.
