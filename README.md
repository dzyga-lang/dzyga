# Dzyga

Язык программирования: элегантность Ruby, скорость Rust в горячем коде, акторы как в Erlang.

Компилятор написан на Rust. Проект в самом начале: команда `dzyga` запускает через интерпретатор программы и проекты с классами, модулями, коллекциями, ошибками и тестами. Проверки типов до запуска, пакетов и акторов ещё нет. Programs with numbers already compile into machine code.

## Установка

```bash
brew install dzyga-lang/tap/dzyga
```

или через [mise](https://mise.jdx.dev):

```bash
mise use -g github:dzyga-lang/dzyga
```

Готовые сборки есть для macOS и Linux, на ARM и x86-64.

## Сборка

Нужен Rust 1.96 или новее.

```bash
cargo run -- --version
cargo test
```

## Запуск программы

```bash
cargo run -- run examples/hello.dzg
```

Сама команда: `dzyga run файл.dzg аргументы`. Аргументы программа получает в `ARGS`. Код выхода 0, если программа дошла до конца, свой у `exit код`, 1 при ошибке в программе или `panic`, 2 при неверном вызове команды.

`dzyga run --watch файл.dzg аргументы` следит за файлами проекта и после каждой правки запускает программу заново. Если в правке ошибка, показывает её, а старая программа работает дальше. Остановить: Ctrl+C.

## Compiling a program

```bash
cargo run -- build examples/numbers.dzg
./numbers
```

`dzyga build [-o PATH] FILE.dzg` makes an executable file, by default in the current folder. It does not need `dzyga` or the source to run. The build itself needs `clang` 15 or newer: `xcode-select --install` on macOS, the package `clang` on Linux. To use another one, write its path in `DZYGA_CLANG`. The tests of this repository need it too.

The compiled program works the same as in `dzyga run`: the same output, the same `panic`, the same limit of recursion. Speed next to Rust is in [bench](bench/README.md).

For now it compiles:

- `Int`, `Float`, `Bool`, all their operators, `to_f`, `to_i`, `floor`, `round` and `abs`
- functions with types of parameters and results
- `if`, `?:`, `while`, `for` over a range, `break`, `next`, `return`
- `puts` and `panic`, strings only right inside them

The rest gives the error `not supported yet`. Types are checked only here, `dzyga run` does not look at them.

## Проект из нескольких файлов

```bash
cargo run -- run examples/project/main.dzg
```

Корень проекта это папка с файлом `Spinfile`, в нём пока может быть только версия языка: `dzyga "0.1"`. Команда ищет его от папки файла вверх. Все файлы `.dzg` из этой папки и вложенных видят функции, константы, классы и модули друг друга, подключать ничего не нужно.

Команды выполняются только из запущенного файла, в остальных могут быть объявления, константы и тесты. Без `Spinfile` файл работает сам по себе.

## Тесты в программе

```bash
cargo run -- test examples/tests.dzg
```

`dzyga test файл.dzg` выполняет тесты из файла и печатает отчёт. `dzyga test` без файла выполняет тесты всего проекта, запускать можно из любой его папки. Код выхода 0, если все прошли, 1, если упал хотя бы один или в программе ошибка.

## Консоль

```bash
cargo run -- console
```

`dzyga console` читает код по строкам, сразу выполняет и показывает ответ:

```
dzyga 1> def twice(x : Int) : Int
dzyga 1*   x * 2
dzyga 1* end
dzyga 2> twice(4)
=> 8
```

`*` в приглашении значит, что ввод ещё не закончен. Ctrl+D отменяет такой ввод, а на пустом приглашении закрывает консоль. `exit` тоже её закрывает. Ctrl+C останавливает консоль целиком, и всё введённое пропадает.

Функцию, класс или константу можно объявить заново, новое объявление работает для следующих вводов. В папке проекта видны все его имена, а команды его файлов не выполняются.

Стрелок и истории пока нет. С ними консоль работает через `rlwrap`, если он установлен: `rlwrap dzyga console`.

## Что где лежит

- `crates/dzyga`: команда `dzyga`
- `crates/dzyga-syntax`: разбор текста программ: лексер и парсер этапа 1а
- `crates/dzyga-ir`: промежуточный код (IR), проверка имён и аргументов
- `crates/dzyga-interp`: интерпретатор, выполняет IR
- `crates/dzyga-native`: compiles IR through LLVM and `clang`
- `crates/dzyga-runtime`: what the interpreter and compiled programs share
- `bench`: speed of compiled programs next to Rust
- `examples`: программы на Dzyga с ожидаемым выводом
- `release`: упаковка архивов и формула Homebrew

## Новая версия

Поднять `version` в `Cargo.toml`, выполнить `cargo check`, чтобы обновился `Cargo.lock`, и отправить тег `v` с тем же номером. Архивы и релиз сделает `.github/workflows/release.yml`.

Формулу Homebrew раз в день обновляет [homebrew-tap](https://github.com/dzyga-lang/homebrew-tap). Обновить сразу после релиза:

```bash
gh workflow run update.yml -R dzyga-lang/homebrew-tap
```

## Лицензия

[MIT](LICENSE-MIT) или [Apache 2.0](LICENSE-APACHE) на выбор.
