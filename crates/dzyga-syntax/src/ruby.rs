//! Words from Ruby that the language does not have. Here they are ordinary names.

/// What to write instead of such a word. `None` if it is not a word from Ruby.
pub fn ruby_hint(name: &str) -> Option<String> {
    let advice = match name {
        "unless" => "write `if !(...)`",
        "until" => "write `while !(...)`",
        "ensure" => "write `finally`",
        "yield" => "take the block as the parameter `&block` and call it: `try block.call(...)`",
        "and" => "write `&&`",
        "or" => "write `||`",
        "not" => "write `!`",
        "when" => "write a `case` branch like this: `in 1`",
        _ => return None,
    };
    Some(format!("there is no `{name}` keyword, {advice}"))
}
