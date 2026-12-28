//! What one engine reserves up front. The app keeps two engines per open page.

use core::alloc::{GlobalAlloc, Layout};
use core::cell::Cell;
use std::alloc::System;

use ink_ffi::{ink_engine_create, ink_engine_destroy};

const MIB: usize = 1024 * 1024;

thread_local! {
    static LIVE_BYTES: Cell<usize> = const { Cell::new(0) };
}

struct CountingAlloc;

#[global_allocator]
static GLOBAL: CountingAlloc = CountingAlloc;

// SAFETY: Every call is forwarded unchanged to `System`.
unsafe impl GlobalAlloc for CountingAlloc {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = LIVE_BYTES.try_with(|n| n.set(n.get().wrapping_add(layout.size())));
        // SAFETY: Upheld by the caller.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        let _ = LIVE_BYTES.try_with(|n| n.set(n.get().wrapping_sub(layout.size())));
        // SAFETY: Upheld by the caller.
        unsafe { System.dealloc(ptr, layout) }
    }
}

fn engine_bytes(max_vertices: usize, max_stamps: usize) -> usize {
    let before = LIVE_BYTES.get();
    let engine = ink_engine_create(max_vertices, max_stamps);
    assert!(!engine.is_null());
    let used = LIVE_BYTES.get().wrapping_sub(before);
    // SAFETY: Created above and destroyed exactly once.
    unsafe { ink_engine_destroy(engine) };
    assert_eq!(LIVE_BYTES.get(), before, "the engine leaks");
    used
}

#[test]
fn an_engine_reserves_what_its_capacity_needs() {
    let default = engine_bytes(16_384, 8_192);
    let medium = engine_bytes(4_096, 512);
    let small = engine_bytes(256, 64);
    println!("default {default}, 4,096 vertices {medium}, 256 vertices {small} bytes");
    assert!(default < 24 * MIB, "default engine: {default} bytes");
    assert!(medium < 13 * MIB, "4,096 vertices: {medium} bytes");
    assert!(small < 7 * MIB, "256 vertices: {small} bytes");
}
