//! What the interpreter and compiled programs share. No dependencies: `dzyga-native` also builds
//! this crate with plain `rustc` into the library that goes into every compiled program.

pub mod native;

/// How many calls can be inside each other.
pub const MAX_CALLS: usize = 10_000;

/// The stack of the thread that runs a program.
pub const STACK_SIZE: usize = 512 * 1024 * 1024;

// Reasons for `panic`.

pub const ZERO_DIVISION: &str = "деление на ноль";
pub const TOO_DEEP: &str = "слишком глубокая рекурсия";

/// The shortest text that gives the same number, always with `.0` or an exponent.
pub fn float_text(value: f64) -> String {
    format!("{value:?}")
}

pub fn int_overflow(a: i64, op: &str, b: i64) -> String {
    format!("переполнение `Int`: {a} {op} {b}")
}

pub fn shift_overflow(a: i64, places: i64) -> String {
    format!("переполнение `Int`: {a} << {places}. Лишние биты отбрасывает `*%`: `a *% (1 << n)`")
}

pub fn negative_shift(op: &str, places: i64) -> String {
    format!("сдвиг `{op}` на отрицательное число {places}")
}

pub fn neg_overflow(value: i64) -> String {
    format!("переполнение `Int`: -({value})")
}

pub fn abs_overflow(value: i64) -> String {
    format!("переполнение `Int`: ({value}).abs")
}

pub fn float_overflow(a: f64, op: &str, b: f64) -> String {
    let (a, b) = (float_text(a), float_text(b));
    format!("переполнение `Float`: {a} {op} {b}")
}

/// `name` is the method that turns a `Float` into an `Int`.
pub fn int_out_of_range(name: &str, value: f64) -> String {
    format!("`{name}`: {} не помещается в `Int`", float_text(value))
}

pub fn wrong_output(error: &std::io::Error) -> String {
    format!("dzyga: не получилось записать вывод: {error}")
}
