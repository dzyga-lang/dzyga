# Примеры

Каждый пример это пара файлов: программа `имя.dzg` и её ожидаемый вывод `имя.out`.

На примерах согласуем синтаксис, потом они становятся тестами для интерпретатора и компилятора.

Уже запускаются `hello`, `variables`, `functions`, `control_flow`, `blocks`, `lambdas`, `fields`, `classes`, `inheritance`, `modules`, `matching`, `enums`, `nil`, `collections`, `errors`, `short_forms` и `ruby_syntax`, `cargo test` сверяет их вывод с `.out`:

```bash
cargo run -- run examples/hello.dzg
```

Остальным нужны следующие этапы:

| Пример | Что в нём | Этап |
|---|---|---|
| `decorators` | декораторы | 3 |
