//! Objects of a compiled program, and data of variants that lies in the heap.

use std::ffi::c_void;

use super::strings::open;
use super::{Site, Text, panic, stop};
use crate::error_kind::ErrorKind;
use crate::heap::{Heap, Object, Shape};

/// The beginning of every object, the fields of its class go after it. The program works with it
/// itself, see `llvm/classes.rs` of `dzyga-native`.
#[repr(C)]
pub struct Instance {
    object: Object,
    /// Which class it is.
    class: u32,
    /// The lowest bit says that nobody checks `invariant` now. The rest is how many texts that
    /// contain the object wait for own `to_s`.
    flags: u32,
}

impl Instance {
    /// Changes how many texts wait.
    ///
    /// # Safety
    /// `object` must be good.
    pub unsafe fn wait(object: *mut Self, starts: bool) {
        // SAFETY: the caller promises this.
        unsafe {
            let flags = (*object).flags;
            (*object).flags = if starts { flags + 2 } else { flags - 2 };
        }
    }
}

/// A new object, there are zeros in all its fields.
///
/// # Safety
/// `heap` is the heap of the program, and everything that the program needs is in the stack of
/// references. `size` is the size of the whole object.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_object(
    heap: *mut Heap,
    shape: &'static Shape,
    size: usize,
    class: u32,
    flags: u32,
) -> *mut Instance {
    // SAFETY: the caller promises this. The place is new and big enough.
    unsafe {
        let object: *mut Instance = open(heap).take(size, shape).cast();
        let start = size_of::<Instance>();
        object.cast::<u8>().add(start).write_bytes(0, size - start);
        (*object).class = class;
        (*object).flags = flags;
        object
    }
}

/// A place for the data of a variant, there are zeros in it.
///
/// # Safety
/// See `dzyga_object`.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_box(
    heap: *mut Heap,
    shape: &'static Shape,
    size: usize,
) -> *mut Object {
    // SAFETY: the caller promises this. The place is new and big enough.
    unsafe {
        let object = open(heap).take(size, shape);
        let start = size_of::<Object>();
        object.cast::<u8>().add(start).write_bytes(0, size - start);
        object
    }
}

/// A field has no value. `names` are the names of the classes, and the message is `before`, the
/// name of the class of this object and `after`.
///
/// # Safety
/// The object must be good, and the texts must be constants of the program.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_panic_field(
    site: &Site,
    object: *const Instance,
    names: *const Text,
    before: *const u8,
    before_len: usize,
    after: *const u8,
    after_len: usize,
) -> ! {
    let text = |start: *const u8, len: usize| Text { start, len };
    // SAFETY: the caller promises this.
    let reason = unsafe {
        let name = (*names.add((*object).class as usize)).get();
        let (before, after) = (text(before, before_len), text(after, after_len));
        format!("{}{name}{}", before.get(), after.get())
    };
    panic(site, ErrorKind::NoValue, &reason);
}

/// `invariant` is broken. `site` is the one who is to blame. If a method has broken it, there is
/// only the name of the method, and the place is `own`, the `invariant` itself.
///
/// # Safety
/// The texts must be constants of the program.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_panic_invariant(
    site: &Site,
    own: &Site,
    class: *const c_void,
    class_len: usize,
    contract: *const c_void,
    contract_len: usize,
) -> ! {
    let text = |start: *const c_void, len: usize| Text {
        start: start.cast(),
        len,
    };
    let (class, contract) = (text(class, class_len), text(contract, contract_len));
    // SAFETY: the caller promises this.
    let (class, contract, method) = unsafe { (class.get(), contract.get(), site.method.get()) };
    let name = Some(ErrorKind::Invariant.name());
    if site.before.start.is_null() {
        let reason = format!("contract of `{class}` is broken after `{method}`: {contract}");
        stop(own, name, &reason);
    }
    stop(
        site,
        name,
        &format!("contract of `{class}` is broken: {contract}"),
    );
}
