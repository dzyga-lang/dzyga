//! The memory of a compiled program that nobody frees by hand. When it is time, the GC marks
//! everything the program can still reach and frees the rest. Objects never move.
//!
//! Each actor will have a heap of its own, so there are no global variables here: the program gets
//! the heap when it starts and passes it to the functions that need it.
//!
//! The GC finds the first references in a separate stack. A function that can take memory puts one
//! entry there: the place with all its references and a function that goes over them. A place is
//! filled with zeros before the entry appears, so a reference is either null or good.

use std::alloc::{Layout, alloc, dealloc, handle_alloc_error};
use std::ffi::c_void;
use std::ptr::null_mut;

use crate::MAX_CALLS;
use crate::native::later::Later;

/// Small objects lie in blocks of this size, one block has objects of one size.
const BLOCK: usize = 64 * 1024;

/// Sizes in blocks differ by this many bytes.
const STEP: usize = 16;

/// An object that is bigger gets memory of its own.
const SMALL: usize = 256;

/// There is no point in cleaning up more often than this many bytes.
const LEAST: usize = 1024 * 1024;

/// The bit in `Object::shape` of an object that the program can reach.
const MARK: usize = 1;

/// `Object::shape` of a place without an object. A shape itself is always even.
const FREE: usize = MARK;

/// How many entries the stack of references has: every call adds at most two, one for its function
/// and one for a bridge before it, see `copies/objects.rs` of `dzyga-ir`. Constants have an entry
/// too. The rest is a reserve.
const ROOTS: usize = 3 * MAX_CALLS;

/// How to work with the objects of one kind. The compiler makes them too, see `llvm/heap.rs` of
/// `dzyga-native`.
#[repr(C, align(8))]
pub struct Shape {
    /// Calls `Marks::add` for every reference in the object. `None` if there are none.
    pub mark: Option<unsafe extern "C" fn(*mut Marks, *mut Object)>,
    /// Frees what the object holds outside of the heap.
    pub drop: Option<unsafe extern "C" fn(*mut Object)>,
    /// How many bytes the object holds outside of the heap.
    pub outside: Option<unsafe extern "C" fn(*const Object) -> usize>,
}

/// The beginning of every object.
#[repr(C)]
pub struct Object {
    /// The address of a `Shape`. In an object that is a part of the program it is 0: the GC does
    /// not touch it.
    shape: usize,
}

impl Object {
    /// Whether the object has this shape.
    ///
    /// # Safety
    /// `object` must be good.
    pub unsafe fn has(object: *const Self, shape: &'static Shape) -> bool {
        // SAFETY: the caller promises this.
        let own = unsafe { (*object).shape };
        if own == FREE {
            lost();
        }
        own == address(shape)
    }

    /// The shape of the object. `None` if it is a part of the program or lies on the stack.
    ///
    /// # Safety
    /// `object` must be good, and there must be no cleaning now.
    pub unsafe fn shape(object: *const Self) -> Option<&'static Shape> {
        // SAFETY: the caller promises this.
        unsafe { ((*object).shape as *const Shape).as_ref() }
    }

    /// Gives another shape to an object of the heap.
    ///
    /// # Safety
    /// As above, and the object must fit the shape.
    pub unsafe fn put_shape(object: *mut Self, shape: &'static Shape) {
        // SAFETY: the caller promises this.
        unsafe { (*object).shape = address(shape) };
    }
}

fn address(shape: &'static Shape) -> usize {
    std::ptr::from_ref(shape) as usize
}

/// It is better to stop than to go on with wrong data.
#[cold]
fn lost() -> ! {
    eprintln!("dzyga: a mistake of the compiler: the program uses an object that is already freed");
    std::process::abort();
}

/// An entry in the stack of references.
#[repr(C)]
struct Root {
    place: *mut c_void,
    mark: unsafe extern "C" fn(*mut Marks, *mut c_void),
}

/// The objects that are found, but the references in them are not looked at yet. It is a list, not
/// recursion: a long chain of objects cannot overflow the stack.
#[derive(Default)]
pub struct Marks {
    rest: Vec<*mut Object>,
    /// How many references the GC has looked at.
    seen: usize,
}

impl Marks {
    /// # Safety
    /// `object` must be good or null.
    pub unsafe fn add(&mut self, object: *mut Object) {
        self.seen += 1;
        if object.is_null() {
            return;
        }
        // SAFETY: the caller promises this.
        unsafe {
            let shape = (*object).shape;
            if shape == FREE {
                lost();
            }
            if shape == 0 || shape & MARK != 0 {
                return;
            }
            (*object).shape = shape | MARK;
            if (*(shape as *const Shape)).mark.is_some() {
                self.rest.push(object);
            }
        }
    }
}

/// A place without an object in a block.
#[repr(C)]
struct Gap {
    shape: usize,
    next: *mut Gap,
}

/// The blocks with objects of one size.
struct Places {
    size: usize,
    blocks: Vec<*mut u8>,
    gaps: *mut Gap,
    /// The part of the last block that nobody has used yet.
    fresh: *mut u8,
    /// How many places there are in it.
    left: usize,
}

struct Big {
    object: *mut Object,
    size: usize,
}

/// The program works with the first field itself, so the order matters.
#[repr(C)]
pub struct Heap {
    /// Where the next entry goes in the stack of references.
    top: *mut Root,
    roots: Box<[Root]>,
    places: Vec<Places>,
    big: Vec<Big>,
    marks: Marks,
    /// How many bytes the program has taken since the last cleaning.
    taken: usize,
    /// When to clean next time.
    limit: usize,
    /// Calls of the program that wait for their turn, see `native/later.rs`.
    pub later: Later,
    /// For tests: clean every time.
    always: bool,
}

unsafe extern "C" fn no_marks(_: *mut Marks, _: *mut c_void) {}

fn layout(size: usize) -> Layout {
    Layout::from_size_align(size, STEP).expect("the size is not that big")
}

fn system(size: usize) -> *mut u8 {
    let layout = layout(size);
    // SAFETY: the size is never 0.
    let memory = unsafe { alloc(layout) };
    if memory.is_null() {
        handle_alloc_error(layout);
    }
    memory
}

impl Heap {
    pub fn new(always: bool) -> Box<Self> {
        let empty = || Root {
            place: null_mut(),
            mark: no_marks,
        };
        let mut heap = Box::new(Self {
            top: null_mut(),
            roots: (0..ROOTS).map(|_| empty()).collect(),
            places: (1..=SMALL / STEP).map(|n| Places::new(n * STEP)).collect(),
            big: Vec::new(),
            marks: Marks::default(),
            taken: 0,
            limit: LEAST,
            later: Later::default(),
            always,
        });
        heap.top = heap.roots.as_mut_ptr();
        heap
    }

    /// Cleans the memory if it is time. Every function that takes memory calls this once, before
    /// everything else: later it can already have objects that no entry knows about.
    ///
    /// # Safety
    /// All the references of the program must be in the stack of references.
    pub unsafe fn tidy(&mut self) {
        if self.taken >= self.limit || self.always {
            // SAFETY: the caller promises this.
            unsafe { self.clean() };
        }
    }

    /// A place for an object. The caller fills in the rest of its `size` bytes.
    pub fn take(&mut self, size: usize, shape: &'static Shape) -> *mut Object {
        let object: *mut Object = if size > SMALL {
            let object = system(size).cast();
            self.big.push(Big { object, size });
            self.taken += size;
            object
        } else {
            let places = &mut self.places[size.max(1).div_ceil(STEP) - 1];
            self.taken += places.size;
            places.take().cast()
        };
        // SAFETY: there are at least `STEP` bytes there, and nobody else uses them.
        unsafe { (*object).shape = address(shape) };
        object
    }

    /// An object holds this many bytes more outside of the heap.
    pub fn note(&mut self, bytes: usize) {
        self.taken += bytes;
    }

    #[cold]
    unsafe fn clean(&mut self) {
        let mut marks = std::mem::take(&mut self.marks);
        marks.seen = 0;
        let mut root = self.roots.as_mut_ptr();
        // SAFETY: the program has filled the entries before `top`, and all the references in them
        // are good.
        unsafe {
            while root < self.top {
                ((*root).mark)(&raw mut marks, (*root).place);
                root = root.add(1);
            }
            for object in self.later.objects() {
                marks.add(object);
            }
            while let Some(object) = marks.rest.pop() {
                let shape = ((*object).shape & !MARK) as *const Shape;
                if let Some(mark) = (*shape).mark {
                    mark(&raw mut marks, object);
                }
            }
        }
        // A big array of the same string takes no memory in the heap, but going over it is not free.
        let seen = marks.seen * size_of::<*mut Object>();
        self.marks = marks;

        let mut live = 0;
        self.big.retain(|big| {
            // SAFETY: the object is in the list, so nobody has freed it.
            unsafe {
                let size = keep(big.object).map(|outside| outside + big.size);
                if size.is_none() {
                    dealloc(big.object.cast(), layout(big.size));
                }
                live += size.unwrap_or(0);
                size.is_some()
            }
        });
        let mut spare = LEAST;
        for places in &mut self.places {
            // SAFETY: everything reachable is marked.
            live += unsafe { places.sweep(&mut spare) };
        }
        self.limit = live.max(seen).max(LEAST);
        self.taken = 0;
    }
}

/// Removes the mark and says how many bytes the object holds outside of the heap. Without a mark
/// it frees them: nobody needs the object.
///
/// # Safety
/// The object must be good.
unsafe fn keep(object: *mut Object) -> Option<usize> {
    // SAFETY: the caller promises this.
    unsafe {
        let own = (*object).shape;
        let shape = &*((own & !MARK) as *const Shape);
        if own & MARK != 0 {
            (*object).shape = own & !MARK;
            return Some(shape.outside.map_or(0, |outside| outside(object)));
        }
        if let Some(drop) = shape.drop {
            drop(object);
        }
        None
    }
}

impl Places {
    fn new(size: usize) -> Self {
        Self {
            size,
            blocks: Vec::new(),
            gaps: null_mut(),
            fresh: null_mut(),
            left: 0,
        }
    }

    fn take(&mut self) -> *mut u8 {
        if self.left == 0 {
            if !self.gaps.is_null() {
                let gap = self.gaps;
                // SAFETY: only `sweep` adds gaps, and it leaves the next one there.
                self.gaps = unsafe { (*gap).next };
                return gap.cast();
            }
            self.fresh = system(BLOCK);
            self.left = BLOCK / self.size;
            self.blocks.push(self.fresh);
        }
        let place = self.fresh;
        // SAFETY: `left` says that there is a place here.
        self.fresh = unsafe { self.fresh.add(self.size) };
        self.left -= 1;
        place
    }

    /// Frees the objects without a mark and says how many bytes the rest take. A block without
    /// objects goes back to the system, except for the first `spare` bytes: the program will need
    /// them soon.
    ///
    /// # Safety
    /// Every object that is needed must have a mark.
    unsafe fn sweep(&mut self, spare: &mut usize) -> usize {
        let mut live = 0;
        self.gaps = null_mut();
        let mut end = &raw mut self.gaps;
        let last = self.blocks.last().copied();
        let (size, left) = (self.size, self.left);
        self.blocks.retain(|&block| {
            let is_last = left > 0 && Some(block) == last;
            let count = BLOCK / size - if is_last { left } else { 0 };
            let before = end;
            let mut empty = !is_last;
            for n in 0..count {
                // SAFETY: there are `count` places in the block, in each one there is an object
                // or a gap. `end` is the last gap or `self.gaps`.
                unsafe {
                    let object: *mut Object = block.add(n * size).cast();
                    if (*object).shape != FREE {
                        if let Some(outside) = keep(object) {
                            live += size + outside;
                            empty = false;
                            continue;
                        }
                        (*object).shape = FREE;
                    }
                    let gap: *mut Gap = object.cast();
                    *end = gap;
                    end = &raw mut (*gap).next;
                }
            }
            if !empty {
                return true;
            }
            if *spare >= BLOCK {
                *spare -= BLOCK;
                return true;
            }
            end = before;
            // SAFETY: the block is from `system`, and there are no gaps of it in the list.
            unsafe { dealloc(block, layout(BLOCK)) };
            false
        });
        // SAFETY: see above.
        unsafe { *end = null_mut() };
        live
    }
}

/// The program itself lives as long as its heap, so nobody frees the heap.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub extern "C" fn dzyga_heap(always: bool) -> *mut Heap {
    Box::into_raw(Heap::new(always))
}

/// # Safety
/// `object` must be good or null, `marks` is what the GC has given.
#[cfg_attr(dzyga_native, unsafe(no_mangle))]
pub unsafe extern "C" fn dzyga_mark(marks: *mut Marks, object: *mut Object) {
    // SAFETY: the caller promises this.
    unsafe { (*marks).add(object) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A pair of references.
    #[repr(C)]
    struct Pair {
        object: Object,
        left: *mut Object,
        right: *mut Object,
    }

    static PAIR: Shape = Shape {
        mark: Some(mark_pair),
        drop: None,
        outside: None,
    };
    unsafe extern "C" fn mark_pair(marks: *mut Marks, object: *mut Object) {
        let pair: *mut Pair = object.cast();
        // SAFETY: only pairs have this shape.
        unsafe {
            (*marks).add((*pair).left);
            (*marks).add((*pair).right);
        }
    }

    static PLAIN: Shape = Shape {
        mark: None,
        drop: None,
        outside: None,
    };

    fn pair(heap: &mut Heap, left: *mut Object, right: *mut Object) -> *mut Object {
        let object = heap.take(size_of::<Pair>(), &PAIR);
        // SAFETY: the place is new and big enough.
        unsafe {
            (*object.cast::<Pair>()).left = left;
            (*object.cast::<Pair>()).right = right;
        }
        object
    }

    unsafe extern "C" fn mark_one(marks: *mut Marks, place: *mut c_void) {
        // SAFETY: the tests give a place with one reference.
        unsafe { (*marks).add(*place.cast::<*mut Object>()) };
    }

    fn enter(heap: &mut Heap, place: &mut *mut Object) {
        // SAFETY: the tests make only a few entries.
        unsafe {
            heap.top.write(Root {
                place: std::ptr::from_mut(place).cast(),
                mark: mark_one,
            });
            heap.top = heap.top.add(1);
        }
    }

    fn objects(heap: &Heap) -> usize {
        let is_object = |block: *mut u8, n: usize, size: usize| {
            // SAFETY: only for blocks that are used up to the end or up to `left`.
            unsafe { (*block.add(n * size).cast::<Object>()).shape != FREE }
        };
        let small: usize = heap
            .places
            .iter()
            .map(|places| {
                let mut count = 0;
                for (i, &block) in places.blocks.iter().enumerate() {
                    let unused = if i + 1 == places.blocks.len() {
                        places.left
                    } else {
                        0
                    };
                    let used = BLOCK / places.size - unused;
                    count += (0..used)
                        .filter(|&n| is_object(block, n, places.size))
                        .count();
                }
                count
            })
            .sum();
        small + heap.big.len()
    }

    #[test]
    fn unreachable_objects_are_freed() {
        let mut heap = Heap::new(false);
        let a = heap.take(24, &PLAIN);
        let b = pair(&mut heap, a, null_mut());
        let mut root = pair(&mut heap, b, a);
        for size in [1, 16, 17, 256, 257, 100_000] {
            heap.take(size, &PLAIN);
        }
        enter(&mut heap, &mut root);
        assert_eq!(objects(&heap), 9);
        // SAFETY: `root` is in the stack.
        unsafe { heap.clean() };
        assert_eq!(objects(&heap), 3);
        root = null_mut();
        // SAFETY: as above.
        unsafe { heap.clean() };
        assert_eq!((objects(&heap), root), (0, null_mut()));
    }

    #[test]
    fn objects_can_refer_to_each_other_in_a_ring_and_in_a_long_chain() {
        let mut heap = Heap::new(false);
        let first = pair(&mut heap, null_mut(), null_mut());
        let mut root = first;
        for _ in 0..200_000 {
            root = pair(&mut heap, root, null_mut());
        }
        // SAFETY: the object is good.
        unsafe { (*first.cast::<Pair>()).left = root };
        enter(&mut heap, &mut root);
        // SAFETY: `root` is in the stack, here and below.
        unsafe { heap.clean() };
        assert_eq!(objects(&heap), 200_001);
        root = null_mut();
        unsafe { heap.clean() };
        assert_eq!((objects(&heap), root), (0, null_mut()));
        let blocks: usize = heap.places.iter().map(|places| places.blocks.len()).sum();
        assert!(blocks <= LEAST / BLOCK + 1, "{blocks}");
    }

    #[test]
    fn freed_places_are_used_again() {
        let mut heap = Heap::new(false);
        for _ in 0..3_000_000 {
            // SAFETY: there are no references.
            unsafe { heap.tidy() };
            heap.take(64, &PLAIN);
        }
        let blocks: usize = heap.places.iter().map(|places| places.blocks.len()).sum();
        assert!(blocks <= 2 * LEAST / BLOCK, "{blocks}");
    }
}
