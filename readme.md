# Tokenmeter

Считает токены текста в `o200k_base`, кодировке GPT-4o, GPT-4.1, моделей серии o и GPT-5, и делит начало текста на группы токенов, не разрывая графемные кластеры. Токены группы не выходят за её края, поэтому группу можно показать целиком и подписать числом токенов.

## Установка

Rust:

```bash
cargo add tokenmeter-core
```

JavaScript:

```bash
pnpm add --save-dev --save-exact @meritt/tokenmeter-wasm
```

Swift:

```swift
.package(url: "https://github.com/meritt/tokenmeter.rs", exact: "0.2.0")
```

## Использование

### Rust

```rust
let text = "Пользователи — это наше всё.";
let count = tokenmeter_core::count(text)?;
let groups = tokenmeter_core::split(text, 200)?;
assert_eq!(count, 9);
```

### JavaScript

Страница загружает статические ресурсы, компилирует Wasm и передаёт готовый модуль в Worker. Внутри Worker:

```js
import { load } from '@meritt/tokenmeter-wasm';

const meter = await load(compiledModule);
const text = 'Пользователи — это наше всё.';
const tokens = meter.count(text);       // 9
const result = meter.split(text, 200);
```

`split(text, limit = 200)` принимает целое от 0 до 4 294 967 295. `tokens` относится ко всей строке, `groups` содержит до `limit` пар `{text, tokens}`, а `truncated` сообщает, что показано только начало. При полном разбиении склейка групп точно восстанавливает ввод, включая U+FEFF.

### Swift

```swift
import TokenMeter

let text = "Пользователи — это наше всё."
let count = try TokenMeter.count(text)
let result = try TokenMeter.split(text, limit: 200)
```

Для одного вызова допустимо до 1 048 576 байт UTF-8. Специальные маркеры вроде `<|endoftext|>` учитываются как обычный текст. JS готовит таблицу при `load`, Rust и Swift — при первом вычислении или вызове `prepare`.

В JavaScript `TokenMeterError.code` сообщает об ошибке аргумента (`invalid_argument`), одиночном суррогате (`invalid_utf8`), превышении предела (`input_too_large`) или отказе токенизатора (`tokenization`). Код `version` означает расхождение версий JS и Wasm. При `internal` загрузчик заменяет Worker и передаёт новому Worker уже скомпилированный модуль. Повтор ввода остаётся за пользователем.

## Автор

[Алексей Симоненко](https://simonenko.xyz)

## Лицензия

MIT. Смотрите файл `LICENSE`.
