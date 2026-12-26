//! Own `to_s` and `==` inside other values.
//!
//! They are code of the program and can change what is being shown or compared. So the program goes
//! over the whole value first and only remembers copies of the structs that have such a method.
//! Then the methods are called in the same order. `dzyga run` does the same.

use std::ffi::c_void;

use super::classes::Instance;
use super::strings::{Head, get, open};
use super::{Site, output, panic};
use crate::error_kind::ErrorKind;
use crate::heap::{Heap, Object, Shape};

type Show = unsafe extern "C" fn(*mut Heap, &Site, u32, *const c_void) -> *mut Head;
type Equal = unsafe extern "C" fn(*mut Heap, &Site, u32, *const c_void, *const c_void) -> bool;

#[derive(Clone, Copy)]
enum Call {
    /// The text goes to this place of the line.
    Show(Show, usize),
    Equal(Equal),
}

/// A call with copies of its structs. When the text is ready, it is in the place of the struct.
struct Waiting {
    call: Call,
    objects: [*mut Object; 2],
    /// The objects whose text contains this one: shown again, they do not show their fields.
    around: Vec<*mut Instance>,
}

/// A value whose text is being made and the one around it.
#[repr(C)]
pub struct Around {
    outer: *const Around,
    value: *mut c_void,
    /// Negative for an object, see `show_around` in `dzyga-native`.
    class: i64,
}

/// What waits for its turn in one text or in one comparison.
#[derive(Default)]
struct List {
    calls: Vec<Waiting>,
    /// The values are nested too deep: the reason.
    deep: Option<&'static str>,
}

#[derive(Default)]
pub struct Later {
    /// The value that the program goes over now.
    next: List,
    /// The lists whose calls run now, the last one is the innermost.
    running: Vec<List>,
}

impl Later {
    /// Everything that the GC must keep.
    pub fn objects(&self) -> impl Iterator<Item = *mut Object> {
        let lists = self.running.iter().chain([&self.next]);
        let calls = lists.flat_map(|list| &list.calls);
        calls.flat_map(|call| {
            let around = call.around.iter().map(|object| object.cast());
            call.objects.into_iter().chain(around)
        })
    }

    fn start(&mut self) -> usize {
        let list = std::mem::take(&mut self.next);
        self.running.push(list);
        self.running.len() - 1
    }
}

/// The struct in a copy.
fn inside(object: *mut Object) -> *const c_void {
    // SAFETY: `copy` makes the object bigger by its beginning.
    unsafe { object.add(1).cast() }
}

/// # Safety
/// `value` must be a good value of this size, and `shape` is for its copy.
unsafe fn copy(
    heap: &mut Heap,
    shape: &'static Shape,
    value: *const c_void,
    size: usize,
) -> *mut Object {
    let object = heap.take(size_of::<Object>() + size, shape);
    // SAFETY: the caller promises this. The place is new and big enough.
    unsafe {
        std::ptr::copy_nonoverlapping(value.cast::<u8>(), object.add(1).cast(), size);
    }
    object
}

/// The own `to_s` of this struct will give the next part of the line.
///
/// # Safety
/// `heap` is the heap of the program, and everything that the program needs is in the stack of
/// references. It is the same for all the functions below. `around` is a good list.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_show_later(
    heap: *mut Heap,
    shape: &'static Shape,
    show: Show,
    value: *const c_void,
    size: usize,
    mut around: *const Around,
) {
    // SAFETY: the caller promises this.
    unsafe {
        let heap = open(heap);
        let object = copy(heap, shape, value, size);
        let mut objects = Vec::new();
        while let Some(one) = around.as_ref() {
            if one.class < 0 {
                objects.push(one.value.cast());
            }
            around = one.outer;
        }
        let place = output().line.len();
        heap.later.next.calls.push(Waiting {
            call: Call::Show(show, place),
            objects: [object, std::ptr::null_mut()],
            around: objects,
        });
    }
}

/// Calls every `to_s` that waits and puts the texts into the line. `calls` is how many calls of
/// the program are around.
///
/// # Safety
/// See `dzyga_show_later`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_show_waiting(heap: *mut Heap, site: &Site, calls: u32) {
    // SAFETY: the caller promises this. The methods work with the same heap, so nothing here keeps
    // a reference to it during a call.
    unsafe {
        if (*heap).later.next.calls.is_empty() {
            return;
        }
        let list = (*heap).later.start();
        let line = std::mem::take(&mut output().line);
        let count = (&(*heap).later.running)[list].calls.len();
        for n in 0..count {
            let waiting = &mut (&mut (*heap).later.running)[list].calls[n];
            let (call, object) = (waiting.call, waiting.objects[0]);
            let around = std::mem::take(&mut waiting.around);
            around.iter().for_each(|one| Instance::wait(*one, true));
            (&mut (*heap).later.running)[list].calls[n]
                .around
                .clone_from(&around);
            let Call::Show(show, _) = call else {
                unreachable!("a text has only `to_s`");
            };
            let text = show(heap, site, calls, inside(object));
            around.iter().for_each(|one| Instance::wait(*one, false));
            (&mut (*heap).later.running)[list].calls[n].objects[0] = text.cast();
        }
        let list = (*heap).later.running.pop().expect("it was just running");
        let mut whole = Vec::with_capacity(line.len());
        let mut from = 0;
        for waiting in &list.calls {
            let Call::Show(_, place) = waiting.call else {
                unreachable!("a text has only `to_s`");
            };
            whole.extend_from_slice(&line[from..place]);
            whole.extend_from_slice(get(waiting.objects[0].cast()).as_bytes());
            from = place;
        }
        whole.extend_from_slice(&line[from..]);
        output().line = whole;
    }
}

/// The own `==` of these structs will tell whether the values are equal.
///
/// # Safety
/// See `dzyga_show_later`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_equal_later(
    heap: *mut Heap,
    shape: &'static Shape,
    equal: Equal,
    a: *const c_void,
    b: *const c_void,
    size: usize,
) {
    // SAFETY: the caller promises this.
    unsafe {
        let heap = open(heap);
        let objects = [a, b].map(|side| copy(heap, shape, side, size));
        heap.later.next.calls.push(Waiting {
            call: Call::Equal(equal),
            objects,
            around: Vec::new(),
        });
    }
}

/// The values are nested too deep. If an own `==` finds a difference before this place, there will
/// be no error. `reason` is a whole message without the name of the error. Without `heap` there are
/// no own `==`.
///
/// # Safety
/// See `dzyga_show_later`. The text must be a constant of the program.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_equal_deep(
    heap: *mut Heap,
    site: &Site,
    reason: *const u8,
    len: usize,
) {
    // SAFETY: the caller promises this.
    let reason = unsafe { super::Text { start: reason, len }.get() };
    // SAFETY: as above.
    match unsafe { heap.as_mut() } {
        Some(heap) => heap.later.next.deep = Some(reason),
        None => panic(site, ErrorKind::Recursion, reason),
    }
}

/// Calls every `==` that waits until one of them finds a difference. `same` is the answer if they
/// do not find any.
///
/// # Safety
/// See `dzyga_show_later`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_equal_waiting(
    heap: *mut Heap,
    site: &Site,
    calls: u32,
    same: bool,
) -> bool {
    // SAFETY: see `dzyga_show_waiting`.
    unsafe {
        let list = (*heap).later.start();
        let count = (&(*heap).later.running)[list].calls.len();
        for n in 0..count {
            let waiting = &(&(*heap).later.running)[list].calls[n];
            let (call, [a, b]) = (waiting.call, waiting.objects);
            let Call::Equal(equal) = call else {
                unreachable!("a comparison has only `==`");
            };
            if !equal(heap, site, calls, inside(a), inside(b)) {
                (*heap).later.running.pop();
                return false;
            }
        }
        let list = (*heap).later.running.pop().expect("it was just running");
        if let Some(reason) = list.deep {
            panic(site, ErrorKind::Recursion, reason);
        }
        same
    }
}
