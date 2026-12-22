# Примеры

Каждый пример это пара файлов: программа `имя.dzg` и её ожидаемый вывод `имя.out`.

На примерах согласуем синтаксис, потом они становятся тестами для интерпретатора и компилятора.

Уже запускаются `hello`, `variables`, `functions`, `control_flow`, `blocks`, `lambdas`, `fields`, `classes`, `inheritance` и `modules`, `cargo test` сверяет их вывод с `.out`:

```bash
cargo run -- run examples/hello.dzg
```

Остальным нужны следующие этапы:

| Пример | Что в нём | Этап |
|---|---|---|
| `matching` | ветки `in` в функции и в `case` | 1в |
| `enums` | `enum` с данными, разбор `struct`, ветка по классу | 1в |
| `errors` | `error`, `raises`, `raise`, `try`, `rescue`, `finally`, вызов с `!` | 1в |
| `nil` | `T?`, `?.`, `??`, `??=`, проверка на `nil`, вызов с `!` | 1в |
| `collections` | `Hash`, `Set`, кортежи | 1в |
| `decorators` | декораторы | 3 |
