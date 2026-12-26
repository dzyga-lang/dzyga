//! The part of a compiled program that is written in Rust. The program calls these functions by
//! name, so names and parameters here must match `dzyga-native/src/llvm.rs`.

pub mod arrays;
pub mod classes;
pub mod later;
pub mod strings;

use std::cmp::Ordering;
use std::ffi::c_void;
use std::io::{self, Write};
use std::process::exit;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;

use crate::error_kind::ErrorKind;
use crate::range::{Range, check_count, int_with_float};
use crate::{
    STACK_SIZE, TOO_DEEP, ZERO_DIVISION, abs_overflow, float_overflow, float_text,
    int_out_of_range, int_overflow, neg_overflow, negative_shift, no_element, no_memory,
    shift_overflow, wrong_output,
};

/// Output is written in parts of this size.
const BUFFER: usize = 8 * 1024;

/// A piece of text inside the program.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    start: *const u8,
    len: usize,
}

impl Text {
    /// # Safety
    /// `start` and `len` must describe UTF-8 text that lives as long as the program.
    unsafe fn get(self) -> &'static str {
        // SAFETY: the caller promises this.
        unsafe { str::from_utf8_unchecked(std::slice::from_raw_parts(self.start, self.len)) }
    }
}

/// A place in the program that can panic. The message is ready except for the reason.
#[repr(C)]
pub struct Site {
    before: Text,
    /// The reason starts with this: the method of the library, or nothing.
    method: Text,
    after: Text,
}

struct Output {
    /// What is not written yet.
    ready: Vec<u8>,
    /// The line or the panic reason that is being put together.
    line: Vec<u8>,
}

static OUTPUT: Mutex<Output> = Mutex::new(Output {
    ready: Vec::new(),
    line: Vec::new(),
});

fn output() -> MutexGuard<'static, Output> {
    OUTPUT.lock().unwrap_or_else(PoisonError::into_inner)
}

fn write_ready(output: &mut Output) -> io::Result<()> {
    let mut out = io::stdout().lock();
    let result = out.write_all(&output.ready).and_then(|()| out.flush());
    output.ready.clear();
    result
}

fn stop_if_failed(result: io::Result<()>) {
    if let Err(error) = result {
        eprintln!("{}", wrong_output(&error));
        exit(1);
    }
}

fn panic(site: &Site, kind: ErrorKind, reason: &str) -> ! {
    stop(site, Some(kind.name()), reason);
}

/// `name` is the name of the error if it has one.
fn stop(site: &Site, name: Option<&str>, reason: &str) -> ! {
    // The panic matters more than output that could not be written.
    let _ = write_ready(&mut output());
    // SAFETY: the compiler writes these texts into the program.
    let (before, method, after) =
        unsafe { (site.before.get(), site.method.get(), site.after.get()) };
    let (name, colon) = name.map_or(("", ""), |name| (name, ": "));
    eprintln!("{before}{name}{colon}{method}{reason}{after}");
    exit(1);
}

/// # Safety
/// `text` must be a constant of the program.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_text(start: *const u8, len: usize) {
    // SAFETY: the caller promises this.
    let text = unsafe { Text { start, len }.get() };
    output().line.extend_from_slice(text.as_bytes());
}

#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_text_int(value: i64) {
    let _ = write!(output().line, "{value}");
}

#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_text_float(value: f64) {
    let text = float_text(value);
    output().line.extend_from_slice(text.as_bytes());
}

#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_text_bool(value: bool) {
    let _ = write!(output().line, "{value}");
}

/// Which bounds a range has: these bits are in the third number.
const HAS_START: i64 = 1;
const HAS_END: i64 = 2;
const EXCLUSIVE: i64 = 4;

/// A range as it lies in a compiled program. A bound that is not there is 0.
fn range(start: i64, end: i64, kind: i64) -> Range {
    Range {
        start: (kind & HAS_START != 0).then_some(start),
        end: (kind & HAS_END != 0).then_some(end),
        exclusive: kind & EXCLUSIVE != 0,
    }
}

#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_text_range(start: i64, end: i64, kind: i64) {
    let _ = write!(output().line, "{}", range(start, end, kind));
}

/// How many times `for` goes over the range.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_range_passes(site: &Site, start: i64, end: i64, kind: i64) -> i64 {
    let passes = range(start, end, kind).passes();
    passes.unwrap_or_else(|reason| panic(site, ErrorKind::Call, &reason))
}

/// The methods `size` and `sum`.
///
/// # Safety
/// `name` must be a constant of the program.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_range_number(
    site: &Site,
    name: *const u8,
    len: usize,
    start: i64,
    end: i64,
    kind: i64,
) -> i64 {
    // SAFETY: the caller promises this.
    let name = unsafe { Text { start: name, len }.get() };
    let range = range(start, end, kind);
    let number = range.number(name);
    number.unwrap_or_else(|reason| {
        let kind = match range.both_edges(name) {
            Ok(_) => ErrorKind::Overflow,
            Err(_) => ErrorKind::Call,
        };
        panic(site, kind, &reason)
    })
}

/// Checks a range before a method of the library goes over it.
///
/// # Safety
/// `name` must be a constant of the program.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_check_items(
    site: &Site,
    name: *const u8,
    len: usize,
    start: i64,
    end: i64,
    kind: i64,
) {
    // SAFETY: the caller promises this.
    let name = unsafe { Text { start: name, len }.get() };
    match range(start, end, kind).check(name) {
        Ok(()) => {}
        Err((Some(kind), reason)) => panic(site, kind, &reason),
        Err((None, reason)) => stop(site, None, &reason),
    }
}

/// Checks the argument of `first` and `each_slice`.
///
/// # Safety
/// `name` must be a constant of the program.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_check_count(site: &Site, name: *const u8, len: usize, count: i64) {
    // SAFETY: the caller promises this.
    let name = unsafe { Text { start: name, len }.get() };
    if let Err(reason) = check_count(name, count) {
        panic(site, ErrorKind::Call, &reason);
    }
}

/// The last number of a range that has one.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_range_last(start: i64, end: i64, kind: i64) -> i64 {
    let edges = range(start, end, kind).edges(start, end);
    edges.map_or(end, |(_, last)| last)
}

/// # Safety
/// There must be `size` numbers in a row at `items`, or `size` is 0.
unsafe fn numbers<'a, T>(items: *mut T, size: usize) -> &'a mut [T] {
    if size == 0 {
        return &mut [];
    }
    // SAFETY: the caller promises this.
    unsafe { std::slice::from_raw_parts_mut(items, size) }
}

/// # Safety
/// See `numbers`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_sort_int(items: *mut i64, size: usize) {
    // SAFETY: the caller promises this.
    unsafe { numbers(items, size) }.sort();
}

/// # Safety
/// See `numbers`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_sort_float(items: *mut f64, size: usize) {
    // SAFETY: the caller promises this.
    let items = unsafe { numbers(items, size) };
    items.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
}

/// Whether a `Float` is between the bounds. The program itself looks for an `Int`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_range_float(start: i64, end: i64, kind: i64, value: f64) -> bool {
    range(start, end, kind).has(|bound| int_with_float(bound, value))
}

/// Takes away the line that is ready: it will be a part of another one. The program gives it to
/// `dzyga_text_saved` or to `dzyga_text_drop`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_text_save() -> *mut Vec<u8> {
    Box::into_raw(Box::new(std::mem::take(&mut output().line)))
}

/// Adds a saved line to the one that is being put together.
///
/// # Safety
/// `text` must be from `dzyga_text_save`, or null. Nobody can use it after that.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_text_saved(text: *mut Vec<u8>) {
    if !text.is_null() {
        // SAFETY: the caller promises this.
        let mut text = unsafe { Box::from_raw(text) };
        output().line.append(&mut text);
    }
}

/// # Safety
/// See `dzyga_text_saved`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_text_drop(text: *mut Vec<u8>) {
    if !text.is_null() {
        // SAFETY: the caller promises this.
        drop(unsafe { Box::from_raw(text) });
    }
}

unsafe extern "C" {
    /// From the C library: the program itself calls `free`.
    fn realloc(data: *mut c_void, bytes: usize) -> *mut c_void;
}

/// How many bytes such an array takes, `None` if there can be no such place.
fn bytes(room: i64, item: usize) -> Option<usize> {
    let bytes = usize::try_from(room).ok()?.checked_mul(item)?;
    isize::try_from(bytes).ok()?;
    // For 0 bytes `realloc` can give null.
    Some(bytes.max(1))
}

/// Moves the elements to a place for `room` of them. Null if there is no memory.
///
/// # Safety
/// See `dzyga_grow`.
unsafe fn realloc_items(data: *mut c_void, room: i64, item: usize) -> *mut c_void {
    // SAFETY: the caller promises this.
    bytes(room, item).map_or(std::ptr::null_mut(), |bytes| unsafe {
        realloc(data, bytes)
    })
}

/// Moves the elements to a place for `room` of them, `item` is the size of one in bytes. The array
/// is on the stack of the program.
///
/// # Safety
/// `data` must be from this function and not freed, or null.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_grow(
    site: &Site,
    data: *mut c_void,
    room: i64,
    item: usize,
) -> *mut c_void {
    // SAFETY: the caller promises this.
    let place = unsafe { realloc_items(data, room, item) };
    if place.is_null() {
        stop(site, None, &no_memory(room));
    }
    place
}

#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_panic_index(site: &Site, index: i64, size: i64) -> ! {
    panic(site, ErrorKind::Index, &no_element(index, size));
}

/// Prints the line that is ready.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_puts() {
    let mut output = output();
    let output = &mut *output;
    output.ready.append(&mut output.line);
    output.ready.push(b'\n');
    if output.ready.len() >= BUFFER {
        stop_if_failed(write_ready(output));
    }
}

/// `panic` from the program: the reason is the line that is ready.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_panic(site: &Site) -> ! {
    let line = std::mem::take(&mut output().line);
    panic(site, ErrorKind::Panic, &String::from_utf8_lossy(&line));
}

/// No branch has matched, the reason is the line that is ready.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_panic_match(site: &Site) -> ! {
    let line = std::mem::take(&mut output().line);
    panic(site, ErrorKind::Match, &String::from_utf8_lossy(&line));
}

#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_panic_zero(site: &Site) -> ! {
    panic(site, ErrorKind::ZeroDivision, ZERO_DIVISION);
}

#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_panic_deep(site: &Site) -> ! {
    panic(site, ErrorKind::Recursion, TOO_DEEP);
}

/// # Safety
/// The text must be a constant of the program, here and below.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_panic_int(
    site: &Site,
    op: *const u8,
    len: usize,
    a: i64,
    b: i64,
) -> ! {
    // SAFETY: the caller promises this.
    let op = unsafe { Text { start: op, len }.get() };
    panic(site, ErrorKind::Overflow, &int_overflow(a, op, b));
}

/// # Safety
/// See `dzyga_panic_int`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_panic_float(
    site: &Site,
    op: *const u8,
    len: usize,
    a: f64,
    b: f64,
) -> ! {
    // SAFETY: the caller promises this.
    let op = unsafe { Text { start: op, len }.get() };
    panic(site, ErrorKind::Overflow, &float_overflow(a, op, b));
}

/// The whole message with the name of the error is known when the program is built.
///
/// # Safety
/// See `dzyga_panic_int`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_panic_ready(site: &Site, reason: *const u8, len: usize) -> ! {
    // SAFETY: the caller promises this.
    let reason = unsafe { Text { start: reason, len }.get() };
    let (name, reason) = reason.split_once(": ").expect("the name is in the text");
    stop(site, Some(name), reason);
}

#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_panic_neg(site: &Site, value: i64) -> ! {
    panic(site, ErrorKind::Overflow, &neg_overflow(value));
}

#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_panic_abs(site: &Site, value: i64) -> ! {
    panic(site, ErrorKind::Overflow, &abs_overflow(value));
}

#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_panic_shift(site: &Site, a: i64, places: i64) -> ! {
    panic(site, ErrorKind::Overflow, &shift_overflow(a, places));
}

/// # Safety
/// See `dzyga_panic_int`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_panic_places(
    site: &Site,
    op: *const u8,
    len: usize,
    places: i64,
) -> ! {
    // SAFETY: the caller promises this.
    let op = unsafe { Text { start: op, len }.get() };
    panic(site, ErrorKind::Math, &negative_shift(op, places));
}

/// # Safety
/// See `dzyga_panic_int`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_panic_to_int(
    site: &Site,
    name: *const u8,
    len: usize,
    value: f64,
) -> ! {
    // SAFETY: the caller promises this.
    let name = unsafe { Text { start: name, len }.get() };
    panic(site, ErrorKind::Overflow, &int_out_of_range(name, value));
}

/// Runs the commands of the program on a big stack and writes the rest of its output.
pub fn start(program: extern "C" fn()) -> i32 {
    let thread = thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(move || program());
    match thread {
        // A compiled program does not unwind, it can only end the whole process.
        Ok(thread) => drop(thread.join()),
        Err(error) => {
            eprintln!("dzyga: could not start the program: {error}");
            return 1;
        }
    }
    stop_if_failed(write_ready(&mut output()));
    0
}

#[cfg(dzyga_native)]
mod entry {
    unsafe extern "C" {
        /// The commands of the file.
        safe fn dzyga_main();
        #[cfg(unix)]
        fn signal(signal: i32, action: usize) -> usize;
    }

    extern "C" fn program() {
        dzyga_main();
    }

    #[unsafe(no_mangle)]
    pub extern "C" fn main() -> i32 {
        // Like in every Rust program: writing to a closed pipe is an error, not a silent death.
        #[cfg(unix)]
        // SAFETY: 13 is `SIGPIPE` and 1 is `SIG_IGN` both on macOS and Linux.
        unsafe {
            signal(13, 1);
        }
        super::start(program)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_for_an_array() {
        assert_eq!(bytes(4, 8), Some(32));
        assert_eq!(bytes(4, 0), Some(1));
        assert_eq!(bytes(i64::MAX, 1), Some(isize::MAX as usize));
        assert_eq!(bytes(i64::MAX, 2), None);
        assert_eq!(bytes(i64::MAX, 16), None);
        assert_eq!(bytes(-8, 1), None);
    }

    #[test]
    fn line_goes_to_the_output_after_the_previous_one() {
        let first = "n = ";
        // SAFETY: the text is a constant.
        unsafe { dzyga_text(first.as_ptr(), first.len()) };
        dzyga_text_int(-5);
        dzyga_puts();
        dzyga_text_float(7.0);
        dzyga_text_bool(true);
        dzyga_puts();
        dzyga_puts();
        let output = std::mem::take(&mut output().ready);
        assert_eq!(String::from_utf8(output).unwrap(), "n = -5\n7.0true\n\n");
    }
}
