//! Strings of a compiled program.
//!
//! A string in the program is one address, there is always `Head` at it. A short string has its
//! bytes right after it, a long one has them in shared memory, so that another actor could take
//! the string without copying. A string from the text of the program lies in its file.

use std::alloc::{Layout, handle_alloc_error};
use std::cmp::Ordering;
use std::sync::Arc;

use super::arrays::Array;
use super::{Site, numbers, output, panic, range};
use crate::error_kind::ErrorKind;
use crate::heap::{Heap, Object, Shape};
use crate::not_a_number;
use crate::strings::{at, chars, index, pad, quoted, repeat, size, slice, split, strip};
use crate::strings::{parse_float, parse_int};

/// The longest string in the heap of an actor, in bytes. A longer one goes to shared memory.
const SHORT: usize = 64;

#[repr(C)]
pub struct Head {
    pub object: Object,
    len: usize,
}

/// A string whose bytes are in shared memory.
#[repr(C)]
struct Long {
    head: Head,
    /// From `Arc<[u8]>`.
    bytes: *const u8,
}

static SHORT_SHAPE: Shape = Shape {
    mark: None,
    drop: None,
    outside: None,
};

static LONG_SHAPE: Shape = Shape {
    mark: None,
    drop: Some(drop_long),
    outside: Some(outside_long),
};

unsafe extern "C" fn drop_long(object: *mut Object) {
    // SAFETY: only long strings have this shape.
    drop(unsafe { Arc::from_raw(shared(object.cast())) });
}

unsafe extern "C" fn outside_long(object: *const Object) -> usize {
    // SAFETY: as above.
    unsafe { (*object.cast::<Head>()).len }
}

/// # Safety
/// It must be a good long string.
unsafe fn shared(text: *const Long) -> *const [u8] {
    // SAFETY: the caller promises this.
    unsafe { std::ptr::slice_from_raw_parts((*text).bytes, (*text).head.len) }
}

/// # Safety
/// It must be a good string, and the GC must not free it while the result is used.
pub unsafe fn get<'a>(text: *const Head) -> &'a str {
    // SAFETY: the caller promises this. There is always UTF-8 in a string.
    unsafe {
        let bytes = if Object::has(text.cast(), &LONG_SHAPE) {
            &*shared(text.cast())
        } else {
            std::slice::from_raw_parts(text.add(1).cast(), (*text).len)
        };
        str::from_utf8_unchecked(bytes)
    }
}

/// A new string. The caller has already called `Heap::tidy`.
pub fn new(heap: &mut Heap, text: &str) -> *mut Head {
    let len = text.len();
    if len > SHORT {
        let bytes: Arc<[u8]> = Arc::from(text.as_bytes());
        let object: *mut Long = heap.take(size_of::<Long>(), &LONG_SHAPE).cast();
        heap.note(len);
        // SAFETY: the place is new and big enough.
        unsafe {
            (*object).head.len = len;
            (*object).bytes = Arc::into_raw(bytes).cast();
        }
        return object.cast();
    }
    let object: *mut Head = heap.take(size_of::<Head>() + len, &SHORT_SHAPE).cast();
    // SAFETY: as above.
    unsafe {
        (*object).len = len;
        std::ptr::copy_nonoverlapping(text.as_ptr(), object.add(1).cast(), len);
    }
    object
}

/// Puts new strings into an array that has nothing yet.
///
/// # Safety
/// `array` must be the header of an array.
unsafe fn fill(heap: &mut Heap, array: *mut Array, parts: &[&str]) {
    let size = i64::try_from(parts.len()).expect("the parts are in memory");
    // SAFETY: the caller promises this. There is a place for every part.
    unsafe {
        if !(*array).reserve(size, size_of::<*mut Head>()) {
            let place = Layout::array::<*mut Head>(parts.len());
            handle_alloc_error(place.expect("the parts are in memory"));
        }
        for (n, part) in parts.iter().enumerate() {
            (*array)
                .data
                .cast::<*mut Head>()
                .add(n)
                .write(new(heap, part));
        }
        (*array).size = size;
    }
}

/// Takes the heap of the program and cleans it if it is time.
///
/// # Safety
/// It must be the heap of the program, and all its references must be in the stack of references.
pub unsafe fn open<'a>(heap: *mut Heap) -> &'a mut Heap {
    // SAFETY: the caller promises this.
    unsafe {
        (*heap).tidy();
        &mut *heap
    }
}

pub fn check<T>(site: &Site, kind: ErrorKind, result: Result<T, String>) -> T {
    result.unwrap_or_else(|reason| panic(site, kind, &reason))
}

// The rules are the same for all the functions below: `heap` is the heap of the program, strings
// are good, and everything that the program needs is in the stack of references.

/// Makes a string from the line that is ready.
///
/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_text_done(heap: *mut Heap) -> *mut Head {
    let line = &mut output().line;
    // SAFETY: only UTF-8 text is added to the line.
    let text = unsafe { new(open(heap), str::from_utf8_unchecked(line)) };
    line.clear();
    text
}

/// Adds the string to the line that is being put together.
///
/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_text_string(text: *const Head) {
    // SAFETY: the caller promises this.
    let text = unsafe { get(text) };
    output().line.extend_from_slice(text.as_bytes());
}

/// The same, but as the string is written in code.
///
/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_text_quoted(text: *const Head) {
    // SAFETY: the caller promises this.
    let text = quoted(unsafe { get(text) });
    output().line.extend_from_slice(text.as_bytes());
}

/// One of the strings can be null if it is not there: then nobody needs the result.
///
/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_equal(a: *const Head, b: *const Head) -> bool {
    // SAFETY: the caller promises this.
    a == b || !a.is_null() && !b.is_null() && unsafe { get(a) == get(b) }
}

/// -1, 0 or 1. The order of UTF-8 bytes is the same as the order of character codes.
///
/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_compare(a: *const Head, b: *const Head) -> i64 {
    // SAFETY: the caller promises this.
    match unsafe { get(a).cmp(get(b)) } {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_size(text: *const Head) -> i64 {
    // SAFETY: the caller promises this.
    size(unsafe { get(text) })
}

/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_empty(text: *const Head) -> bool {
    // SAFETY: the caller promises this.
    unsafe { (*text).len == 0 }
}

/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_include(text: *const Head, part: *const Head) -> bool {
    // SAFETY: the caller promises this.
    unsafe { get(text).contains(get(part)) }
}

/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_start_with(text: *const Head, part: *const Head) -> bool {
    // SAFETY: the caller promises this.
    unsafe { get(text).starts_with(get(part)) }
}

/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_end_with(text: *const Head, part: *const Head) -> bool {
    // SAFETY: the caller promises this.
    unsafe { get(text).ends_with(get(part)) }
}

/// -1 if there is no such part.
///
/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_index(text: *const Head, part: *const Head) -> i64 {
    // SAFETY: the caller promises this.
    unsafe { index(get(text), get(part)) }.unwrap_or(-1)
}

/// Puts the elements of an array in order.
///
/// # Safety
/// There must be `size` good strings in a row at `items`, or `size` is 0.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_sort_text(items: *mut *mut Head, size: usize) {
    // SAFETY: the caller promises this.
    unsafe { numbers(items, size).sort_by(|a, b| get(*a).cmp(get(*b))) };
}

/// Whether there is a number in the string. The number goes to `result`.
///
/// # Safety
/// See above. `result` must be a place for a number.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_to_i(text: *const Head, result: *mut i64) -> bool {
    // SAFETY: the caller promises this.
    unsafe {
        let number = parse_int(get(text));
        *result = number.unwrap_or(0);
        number.is_some()
    }
}

/// # Safety
/// See `dzyga_string_to_i`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_to_f(text: *const Head, result: *mut f64) -> bool {
    // SAFETY: the caller promises this.
    unsafe {
        let number = parse_float(get(text));
        *result = number.unwrap_or(0.0);
        number.is_some()
    }
}

/// # Safety
/// `text` is a live string.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_need_int(site: &Site, text: *const Head) -> i64 {
    // SAFETY: the caller promises this.
    let text = unsafe { get(text) };
    let number = parse_int(text).ok_or_else(|| not_a_number("to_i!", text));
    check(site, ErrorKind::Parse, number)
}

/// # Safety
/// See `dzyga_string_need_int`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_need_float(site: &Site, text: *const Head) -> f64 {
    // SAFETY: the caller promises this.
    let text = unsafe { get(text) };
    let number = parse_float(text).ok_or_else(|| not_a_number("to_f!", text));
    check(site, ErrorKind::Parse, number)
}

/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_strip(heap: *mut Heap, text: *const Head) -> *mut Head {
    // SAFETY: the caller promises this.
    unsafe { new(open(heap), strip(get(text))) }
}

/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_downcase(heap: *mut Heap, text: *const Head) -> *mut Head {
    // SAFETY: the caller promises this.
    unsafe { new(open(heap), &get(text).to_lowercase()) }
}

/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_upcase(heap: *mut Heap, text: *const Head) -> *mut Head {
    // SAFETY: the caller promises this.
    unsafe { new(open(heap), &get(text).to_uppercase()) }
}

/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_sub(
    heap: *mut Heap,
    text: *const Head,
    from: *const Head,
    to: *const Head,
) -> *mut Head {
    // SAFETY: the caller promises this.
    unsafe { new(open(heap), &get(text).replacen(get(from), get(to), 1)) }
}

/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_gsub(
    heap: *mut Heap,
    text: *const Head,
    from: *const Head,
    to: *const Head,
) -> *mut Head {
    // SAFETY: the caller promises this.
    unsafe { new(open(heap), &get(text).replace(get(from), get(to))) }
}

/// The methods `ljust` and `rjust`. A space is `fill` if it is null.
///
/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_pad(
    heap: *mut Heap,
    site: &Site,
    text: *const Head,
    left: bool,
    width: i64,
    fill: *const Head,
) -> *mut Head {
    let name = if left { "ljust" } else { "rjust" };
    // SAFETY: the caller promises this.
    unsafe {
        let fill = if fill.is_null() { " " } else { get(fill) };
        new(
            open(heap),
            &check(site, ErrorKind::Call, pad(get(text), name, width, fill)),
        )
    }
}

/// `text * count`
///
/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_repeat(
    heap: *mut Heap,
    site: &Site,
    text: *const Head,
    count: i64,
) -> *mut Head {
    // SAFETY: the caller promises this.
    unsafe {
        new(
            open(heap),
            &check(site, ErrorKind::Call, repeat(get(text), count)),
        )
    }
}

/// `text[index]`
///
/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_at(
    heap: *mut Heap,
    site: &Site,
    text: *const Head,
    index: i64,
) -> *mut Head {
    // SAFETY: the caller promises this.
    unsafe {
        new(
            open(heap),
            check(site, ErrorKind::Index, at(get(text), index)),
        )
    }
}

/// `text[start..end]`
///
/// # Safety
/// See above.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_slice(
    heap: *mut Heap,
    site: &Site,
    text: *const Head,
    start: i64,
    end: i64,
    kind: i64,
) -> *mut Head {
    let part = range(start, end, kind);
    // SAFETY: the caller promises this.
    unsafe {
        new(
            open(heap),
            check(site, ErrorKind::Index, slice(get(text), &part)),
        )
    }
}

/// # Safety
/// See above. `array` must be the header of an array.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_chars(heap: *mut Heap, text: *const Head, array: *mut Array) {
    // SAFETY: the caller promises this.
    unsafe {
        let parts: Vec<&str> = chars(get(text)).collect();
        fill(open(heap), array, &parts);
    }
}

/// # Safety
/// See `dzyga_string_chars`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_lines(heap: *mut Heap, text: *const Head, array: *mut Array) {
    // SAFETY: the caller promises this.
    unsafe {
        let parts: Vec<&str> = get(text).lines().collect();
        fill(open(heap), array, &parts);
    }
}

/// By spaces if `separator` is null.
///
/// # Safety
/// See `dzyga_string_chars`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_string_split(
    heap: *mut Heap,
    text: *const Head,
    separator: *const Head,
    array: *mut Array,
) {
    // SAFETY: the caller promises this.
    unsafe {
        let separator = if separator.is_null() {
            " "
        } else {
            get(separator)
        };
        fill(open(heap), array, &split(get(text), separator));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::heap::dzyga_heap;

    #[test]
    fn strings_of_every_length() {
        let heap = dzyga_heap(false);
        for len in [0, 1, 15, 16, 17, SHORT - 1, SHORT, SHORT + 1, 1000] {
            let text = "ї".repeat(len / 2) + &"a".repeat(len % 2);
            // SAFETY: there is no cleaning here.
            unsafe {
                let a = new(&mut *heap, &text);
                let b = new(&mut *heap, &text);
                assert_eq!(get(a), text);
                assert_eq!(Object::has(a.cast(), &LONG_SHAPE), len > SHORT);
                assert!(dzyga_string_equal(a, b));
                assert_eq!(dzyga_string_compare(a, b), 0);
                assert_eq!(dzyga_string_empty(a), len == 0);
            }
        }
    }

    #[test]
    fn string_of_the_program() {
        #[repr(C)]
        struct Ready {
            shape: usize,
            len: usize,
            bytes: [u8; 3],
        }
        let ready = Ready {
            shape: 0,
            len: 3,
            bytes: *b"abc",
        };
        // SAFETY: the compiler writes strings into the program in the same way.
        assert_eq!(unsafe { get((&raw const ready).cast()) }, "abc");
    }

    #[test]
    fn long_strings_are_freed_too() {
        let heap = dzyga_heap(true);
        // SAFETY: there are no references, so everything can be freed.
        unsafe {
            let bytes: Arc<[u8]> = Arc::from([b'a'; 100].as_slice());
            let object: *mut Long = (*heap).take(size_of::<Long>(), &LONG_SHAPE).cast();
            (*object).head.len = 100;
            (*object).bytes = Arc::into_raw(bytes.clone()).cast();
            assert_eq!(Arc::strong_count(&bytes), 2);
            open(heap);
            assert_eq!(Arc::strong_count(&bytes), 1);
        }
    }
}
