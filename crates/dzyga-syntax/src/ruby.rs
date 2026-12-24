//! Слова из Ruby, которых в языке нет. У нас это обычные имена.

/// Что писать вместо такого слова. `None`, если это не слово из Ruby.
pub fn ruby_hint(name: &str) -> Option<String> {
    let advice = match name {
        "unless" => "пиши `if !(...)`",
        "until" => "пиши `while !(...)`",
        "ensure" => "пиши `finally`",
        "yield" => "возьми блок параметром `&block` и вызови его: `try block.call(...)`",
        "and" => "пиши `&&`",
        "or" => "пиши `||`",
        "not" => "пиши `!`",
        "when" => "ветку `case` пиши так: `in 1`",
        _ => return None,
    };
    Some(format!("слова `{name}` нет, {advice}"))
}
