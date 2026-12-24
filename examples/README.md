# Примеры

Каждый пример это пара файлов: программа `имя.dzg` и её ожидаемый вывод `имя.out`. Если программа читает ввод, рядом лежит `имя.in`.

На примерах согласуем синтаксис, потом они становятся тестами для интерпретатора и компилятора.

Уже запускаются `hello`, `variables`, `functions`, `control_flow`, `blocks`, `lambdas`, `fields`, `classes`, `inheritance`, `modules`, `matching`, `enums`, `nil`, `collections`, `errors`, `short_forms`, `ruby_syntax`, `script` и `tests`, `cargo test` сверяет их вывод с `.out`:

```bash
cargo run -- run examples/hello.dzg
```

`script` получает аргумент и ввод, а заканчивается с кодом 3:

```bash
cargo run -- run examples/script.dzg 100 < examples/script.in
```

`tests` это пример с тестами, `.out` у него это отчёт `dzyga test`. Последний тест падает нарочно, чтобы было видно, что печатает команда, поэтому код выхода 1:

```bash
cargo run -- test examples/tests.dzg
```

Остальным нужны следующие этапы:

| Пример | Что в нём | Этап |
|---|---|---|
| `decorators` | декораторы | 3 |
