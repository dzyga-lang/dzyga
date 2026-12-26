//! Arrays of a compiled program.
//!
//! An array in the program is the address of its header. If only one function needs the array, the
//! header is on its stack, and the program frees the elements itself. Otherwise it is an object of
//! the heap. The elements lie in a place of their own, so the header does not move when they do.

use std::ffi::c_void;
use std::ptr::null_mut;

use super::strings::{check, open};
use super::{Site, range, realloc_items, stop};
use crate::error_kind::ErrorKind;
use crate::heap::{Heap, Object, Shape};
use crate::range::{MAX_ITEMS, Owner, check_spread};
use crate::{no_memory, no_memory_for_size};

/// The program works with these fields itself, see `llvm/arrays.rs` of `dzyga-native`.
#[repr(C)]
pub struct Array {
    object: Object,
    pub data: *mut c_void,
    pub size: i64,
    pub room: i64,
    /// How many `for`s go over the array now.
    walks: i64,
    /// Null if the header is on the stack.
    heap: *mut Heap,
}

/// Arrays with elements of one type.
#[repr(C)]
pub struct ArrayShape {
    shape: Shape,
    /// The size of an element in bytes.
    item: usize,
}

unsafe extern "C" {
    /// From the C library.
    fn free(data: *mut c_void);
}

impl Array {
    /// Makes a place for `room` elements. `false` if there is no memory.
    ///
    /// # Safety
    /// The array must be good, and `item` the size of its elements.
    pub unsafe fn reserve(&mut self, room: i64, item: usize) -> bool {
        // SAFETY: the caller promises this. Only `realloc_items` gives places to arrays.
        let place = unsafe { realloc_items(self.data, room, item) };
        if place.is_null() {
            return false;
        }
        // SAFETY: the heap of the program lives as long as the program.
        if let Some(heap) = unsafe { self.heap.as_mut() } {
            let more = usize::try_from(room - self.room).unwrap_or(0);
            heap.note(more * item);
        }
        self.data = place;
        self.room = room;
        true
    }

    /// The same, but without memory the program ends.
    unsafe fn grow(&mut self, site: &Site, room: i64, item: usize) {
        // SAFETY: the caller promises this.
        if !unsafe { self.reserve(room, item) } {
            stop(site, None, &no_memory(room));
        }
    }

    /// Adds copies of the elements `from..to` of another array.
    ///
    /// # Safety
    /// Both arrays must be good, the elements of both have this size, and there must be so many of
    /// them.
    unsafe fn add(&mut self, site: &Site, other: *const Self, (from, to): (i64, i64), item: usize) {
        let count = to - from;
        if count <= 0 {
            return;
        }
        // SAFETY: the caller promises this. Numbers of elements fit in `usize`.
        unsafe {
            if self.size + count > self.room {
                self.grow(site, self.size + count, item);
            }
            let start = (*other).data.cast::<u8>().add(from as usize * item);
            let place = self.data.cast::<u8>().add(self.size as usize * item);
            std::ptr::copy_nonoverlapping(start, place, count as usize * item);
        }
        self.size += count;
    }
}

/// A new array without elements.
///
/// # Safety
/// `heap` is the heap of the program, and everything that the program needs is in the stack of
/// references. It is the same for all the functions below. Arrays must be good.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_array(heap: *mut Heap, shape: &'static ArrayShape) -> *mut Array {
    // SAFETY: the caller promises this. The place is new and big enough.
    unsafe {
        let array: *mut Array = open(heap).take(size_of::<Array>(), &shape.shape).cast();
        (*array).data = null_mut();
        (*array).size = 0;
        (*array).room = 0;
        (*array).walks = 0;
        (*array).heap = heap;
        array
    }
}

/// Makes a place for `room` elements in an array that can have other owners. `[]` learns here what
/// it holds.
///
/// # Safety
/// See `dzyga_array`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_array_grow(
    site: &Site,
    array: *mut Array,
    room: i64,
    shape: &'static ArrayShape,
) {
    // SAFETY: the caller promises this.
    unsafe {
        if !(*array).heap.is_null() {
            Object::put_shape(array.cast(), &shape.shape);
        }
        (*array).grow(site, room, shape.item);
    }
}

/// # Safety
/// The GC calls it for an array of the heap that nobody needs.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_array_drop(array: *mut Object) {
    // SAFETY: the caller promises this. The elements are from `realloc`.
    unsafe { free((*array.cast::<Array>()).data) };
}

/// # Safety
/// The GC calls it for an array of the heap.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_array_outside(array: *const Object) -> usize {
    // SAFETY: the caller promises this. Only arrays have such a shape, and the GC has already
    // removed the mark.
    unsafe {
        let shape = Object::shape(array).map(std::ptr::from_ref);
        let shape: *const ArrayShape = shape.expect("it is in the heap").cast();
        usize::try_from((*array.cast::<Array>()).room).unwrap_or(0) * (*shape).item
    }
}

/// `items[1..3]`: a new array with copies of these elements.
///
/// # Safety
/// See `dzyga_array`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_array_slice(
    heap: *mut Heap,
    site: &Site,
    shape: &'static ArrayShape,
    from: *const Array,
    start: i64,
    end: i64,
    kind: i64,
) -> *mut Array {
    // SAFETY: the caller promises this.
    unsafe {
        let size = usize::try_from((*from).size).unwrap_or(0);
        let part = range(start, end, kind).slice(size, Owner::Array);
        let part = check(site, ErrorKind::Index, part);
        let array = dzyga_array(heap, shape);
        let part = (part.start as i64, part.end as i64);
        (*array).add(site, from, part, shape.item);
        array
    }
}

/// A new array without the first `before` elements and the last `after` ones: `a, *rest = items`.
///
/// # Safety
/// See `dzyga_array`. There must be that many elements.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_array_rest(
    heap: *mut Heap,
    site: &Site,
    shape: &'static ArrayShape,
    from: *const Array,
    before: i64,
    after: i64,
) -> *mut Array {
    // SAFETY: the caller promises this.
    unsafe {
        let array = dzyga_array(heap, shape);
        (*array).add(site, from, (before, (*from).size - after), shape.item);
        array
    }
}

/// Adds copies of the elements to the end of a new array.
///
/// # Safety
/// See `dzyga_array`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_array_add(
    site: &Site,
    array: *mut Array,
    from: *const Array,
    shape: &'static ArrayShape,
) {
    // SAFETY: the caller promises this.
    unsafe { (*array).add(site, from, (0, (*from).size), shape.item) };
}

/// Fills a new array with the numbers of a range: `[*1..3]`. `is_call` is about a call with `*`,
/// where there can be only so many of them.
///
/// # Safety
/// See `dzyga_array`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_array_numbers(
    site: &Site,
    array: *mut Array,
    start: i64,
    end: i64,
    kind: i64,
    is_call: bool,
) {
    let range = range(start, end, kind);
    let count = check(site, ErrorKind::Call, range.spread());
    if is_call {
        check(site, ErrorKind::Call, check_spread(count));
    }
    if count > MAX_ITEMS as i64 {
        stop(site, None, &no_memory_for_size(count));
    }
    // SAFETY: the caller promises this.
    unsafe {
        if count == 0 {
            return;
        }
        (*array).grow(site, count, size_of::<i64>());
        for n in 0..count {
            (*array)
                .data
                .cast::<i64>()
                .add(n as usize)
                .write(start.wrapping_add(n));
        }
        (*array).size = count;
    }
}

/// Checks how many arguments `*items` gives.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_check_spread(site: &Site, count: i64) {
    check(site, ErrorKind::Call, check_spread(count));
}

/// Checks that `a, b, *rest = items` has enough elements.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_check_parts(site: &Site, count: i64, given: i64) {
    if given < count {
        let reason = crate::few_parts(count, "array", given);
        super::panic(site, ErrorKind::Type, &reason);
    }
}
