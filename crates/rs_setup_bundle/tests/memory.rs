//! Memory use must not depend on how large the payload is. This is the only
//! test here because it counts everything the process allocates.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use rs_setup_core::{Definition, Locations, Options, Payload, Setup, Silent};

struct Counting;

static NOW: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: everything is passed on to the system's allocator.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = NOW.fetch_add(layout.size(), Relaxed) + layout.size();
        PEAK.fetch_max(now, Relaxed);
        // SAFETY: the caller keeps the same promises.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        NOW.fetch_sub(layout.size(), Relaxed);
        // SAFETY: the caller keeps the same promises.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const MB: usize = 1024 * 1024;

/// The most memory installing a file of this size takes.
fn peak(size: usize) -> usize {
    let dir = tempfile::tempdir().unwrap();
    let app = dir.path().join("app");
    std::fs::create_dir(&app).unwrap();
    // Does not compress well, so that the pack is large too.
    let mut file = BufWriter::new(File::create(app.join("large")).unwrap());
    let mut state = 1_u64;
    for _ in 0..size / 8 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        file.write_all(&state.to_le_bytes()).unwrap();
    }
    file.into_inner().unwrap();

    let id = "com.example.demo";
    let pack = dir.path().join("pack");
    let manifest = rs_setup_bundle::scan(&app, id, "1.0.0".parse().unwrap()).unwrap();
    let open = |entry: &rs_setup_core::Entry| File::open(entry.path.under(&app));
    let mut out = File::create(&pack).unwrap();
    rs_setup_bundle::write_pack(&manifest, open, 19, &mut out).unwrap();
    assert!(pack.metadata().unwrap().len() as usize > size / 2);

    let before = NOW.load(Relaxed);
    PEAK.store(before, Relaxed);
    let locations = Locations::new(dir.path().join("apps"), dir.path().join("state"));
    let payload = Payload::open(&pack).unwrap();
    let setup = Setup::new(Definition::new(id, "Demo"), payload, locations).unwrap();
    let plan = setup.plan(&Options::default()).unwrap();
    plan.execute(&mut Silent).unwrap();
    PEAK.load(Relaxed) - before
}

#[test]
fn memory_use_does_not_grow_with_the_payload() {
    let (small, large) = (peak(24 * MB), peak(96 * MB));
    println!("{} KB and {} KB", small / 1024, large / 1024);
    assert!(large < small + MB, "{small} and {large} bytes");
    assert!(large < 32 * MB, "{large} bytes");
}
