//! What the interpreter and compiled programs share. No dependencies: `dzyga-native` also builds
//! this crate with plain `rustc` into the library that goes into every compiled program.

pub mod error_kind;
pub mod heap;
pub mod native;
pub mod range;
pub mod strings;

/// How many calls can be inside each other.
pub const MAX_CALLS: usize = 10_000;

/// The stack of the thread that runs a program.
pub const STACK_SIZE: usize = 512 * 1024 * 1024;

// Reasons for `panic`.

pub const ZERO_DIVISION: &str = "division by zero";
pub const TOO_DEEP: &str = "recursion is too deep";
pub const PUSH_IN_WALK: &str = "`<<` changes the size of the array, but it is being iterated";

/// The shortest text that gives the same number, always with `.0` or an exponent.
pub fn float_text(value: f64) -> String {
    format!("{value:?}")
}

pub fn int_overflow(a: i64, op: &str, b: i64) -> String {
    format!("`Int` overflow: {a} {op} {b}")
}

pub fn shift_overflow(a: i64, places: i64) -> String {
    format!("`Int` overflow: {a} << {places}. `*%` drops the extra bits: `a *% (1 << n)`")
}

pub fn negative_shift(op: &str, places: i64) -> String {
    format!("shift `{op}` by a negative number {places}")
}

pub fn neg_overflow(value: i64) -> String {
    format!("`Int` overflow: -({value})")
}

pub fn abs_overflow(value: i64) -> String {
    format!("`Int` overflow: ({value}).abs")
}

pub fn float_overflow(a: f64, op: &str, b: f64) -> String {
    let (a, b) = (float_text(a), float_text(b));
    format!("`Float` overflow: {a} {op} {b}")
}

pub fn no_element(index: i64, size: i64) -> String {
    format!("there is no element with index {index}, the array size is {size}")
}

/// `first!` and others like it of an empty collection.
pub fn no_elements(name: &str) -> String {
    format!("`{name}` needs at least one element, and there are none")
}

/// `to_i!` or `to_f!` of a text that is not a number.
pub fn not_a_number(name: &str, text: &str) -> String {
    let wanted = if name == "to_i!" { "Int" } else { "Float" };
    format!(
        "`{name}` needs a text with `{wanted}`, found {}",
        strings::quoted(text)
    )
}

/// `room` is how many elements the array wanted to have a place for.
pub fn no_memory(room: i64) -> String {
    format!("not enough memory for an array: it needs a place for {room} elements")
}

/// `[[1], [2]].join`
pub const ARRAY_IN_JOIN: &str = "`join`: there is an `Array` inside the array, join it first";

/// `a, b, *rest = items`. `what` is `array` or `tuple`.
pub fn few_parts(count: i64, what: &str, given: i64) -> String {
    format!(
        "the left side of `=` needs at least this many values: {count}, the {what} has: {given}"
    )
}

/// `[*items]` and `f(*items)`
pub fn no_memory_for_size(size: i64) -> String {
    format!("not enough memory for an array, its size is {size}")
}

/// `name` is the method that turns a `Float` into an `Int`.
pub fn int_out_of_range(name: &str, value: f64) -> String {
    format!("`{name}`: {} does not fit in `Int`", float_text(value))
}

/// `place` is the file and the line that give the value, if this is another file.
pub fn no_constant(name: &str, place: Option<(&str, usize)>) -> String {
    let mut reason = format!("constant `{name}` has no value yet");
    if let Some((file, line)) = place {
        reason += &format!(": it will get one when execution reaches {file}:{line}");
    }
    reason
}

pub fn wrong_output(error: &std::io::Error) -> String {
    format!("dzyga: could not write the output: {error}")
}
