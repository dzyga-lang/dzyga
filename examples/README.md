# Примеры

Каждый пример это пара файлов: программа `имя.dzg` и её ожидаемый вывод `имя.out`. Если программа читает ввод, рядом лежит `имя.in`.

На примерах согласуем синтаксис, потом они становятся тестами для интерпретатора и компилятора.

Пример из нескольких файлов это папка со `Spinfile`, сейчас такой один: `project`.

Уже запускаются `hello`, `variables`, `functions`, `control_flow`, `blocks`, `lambdas`, `fields`, `classes`, `inheritance`, `modules`, `matching`, `enums`, `nil`, `collections`, `errors`, `short_forms`, `ruby_syntax`, `ruby_operators`, `numbers`, `script` и `tests`, `cargo test` сверяет их вывод с `.out`:

```bash
cargo run -- run examples/hello.dzg
```

`numbers` is the only example that also compiles:

```bash
cargo run -- build examples/numbers.dzg && ./numbers
```

`script` получает аргумент и ввод, а заканчивается с кодом 3:

```bash
cargo run -- run examples/script.dzg 100 < examples/script.in
```

`tests` это пример с тестами, `.out` у него это отчёт `dzyga test`. Последний тест падает нарочно, чтобы было видно, что печатает команда, поэтому код выхода 1:

```bash
cargo run -- test examples/tests.dzg
```

`project` это проект из нескольких файлов:

| Файлы | Что в них |
|---|---|
| `Spinfile` | отмечает корень проекта |
| `main.dzg` | команды программы, её вывод в `main.out` |
| `lib/` | функция, класс, структура и константы, модуль `Shop` разложен по трём файлам |
| `tests/` | тесты, отчёт в `test.out` |

```bash
cargo run -- run examples/project/main.dzg
```

`dzyga test` без файла выполняет тесты всего проекта, её запускают из его папки:

```bash
(cd examples/project && cargo run -- test)
```

Остальным нужны следующие этапы:

| Пример | Что в нём | Этап |
|---|---|---|
| `decorators` | декораторы | 3 |
