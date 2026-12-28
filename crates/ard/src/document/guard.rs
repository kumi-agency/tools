use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

const MAX_BYTES: isize = 1024 * 1024 * 1024;

pub(super) const THREAD: &str = "ard-pdf";

static IS_EXHAUSTED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static HELD: Cell<Option<isize>> = const { Cell::new(None) };
}

pub(super) fn limit_this_thread() {
    IS_EXHAUSTED.store(false, Ordering::Relaxed);
    HELD.set(Some(0));
}

pub(super) fn is_exhausted() -> bool {
    IS_EXHAUSTED.load(Ordering::Relaxed)
}

pub struct Allocator;

fn count(change: isize) {
    let held = HELD.try_with(Cell::get).ok().flatten();
    let Some(held) = held else { return };
    let held = held.saturating_add(change);
    let _ = HELD.try_with(|cell| cell.set(Some(held)));
    if change > 0 && held > MAX_BYTES {
        IS_EXHAUSTED.store(true, Ordering::Relaxed);
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }
}

unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        count(layout.size().cast_signed());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        count(layout.size().cast_signed());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, block: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        count(size.cast_signed() - layout.size().cast_signed());
        unsafe { System.realloc(block, layout, size) }
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        count(-layout.size().cast_signed());
        unsafe { System.dealloc(block, layout) }
    }
}

pub fn silence_panics() {
    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        if std::thread::current().name() != Some(THREAD) {
            print(info);
        }
    }));
}
