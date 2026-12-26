//! Words from Ruby and `try` from old code, which the language does not have. Here they are ordinary
//! names.

/// What to write instead of such a word. `None` if it is not such a word.
pub fn ruby_hint(name: &str) -> Option<String> {
    let advice = match name {
        "until" => "write `while !(...)`",
        "ensure" => "write `finally`",
        "yield" => "take the block as the parameter `&block` and call it: `block.call(...)`",
        "and" => "write `&&`",
        "or" => "write `||`",
        "not" => "write `!`",
        "try" => "just remove it: an error goes further by itself",
        "when" => "write a `case` branch like this: `in 1`",
        _ => return None,
    };
    Some(format!("there is no `{name}` keyword, {advice}"))
}
