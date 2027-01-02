use codewhale_models::{ContentBlock, Message, Role};
use codewhale_runtime::prompt_zones::AppendLog;
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

struct Counting;

static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);
static TOTAL: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        TOTAL.fetch_add(layout.size(), Relaxed);
        PEAK.fetch_max(
            LIVE.fetch_add(layout.size(), Relaxed) + layout.size(),
            Relaxed,
        );
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size(), Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

const HISTORY: usize = 2_000;
const APPENDED: usize = 200;
const BODY: usize = 6 * 1024;

fn message(index: usize) -> Message {
    Message {
        role: if index.is_multiple_of(2) {
            Role::User
        } else {
            Role::Assistant
        },
        content: vec![ContentBlock::Text {
            text: format!("{index:06} ") + &"x".repeat(BODY - 7),
            cache_control: None,
        }],
    }
}

struct Measured {
    allocated: usize,
    peak_growth: usize,
}

fn append_while_shared<L, S>(
    mut log: L,
    push: impl Fn(&mut L, Message),
    snapshot: impl Fn(&L) -> S,
) -> Measured {
    let mut terminal = snapshot(&log);
    let base = LIVE.load(Relaxed);
    PEAK.store(base, Relaxed);
    let before = TOTAL.load(Relaxed);
    for index in HISTORY..HISTORY + APPENDED {
        push(&mut log, message(index));
        terminal = snapshot(&log);
    }
    let measured = Measured {
        allocated: TOTAL.load(Relaxed) - before,
        peak_growth: PEAK.load(Relaxed) - base,
    };
    drop(terminal);
    measured
}

#[test]
fn a_long_session_appends_without_copying_the_bodies_the_terminal_holds() {
    let history = || (0..HISTORY).map(message).collect::<Vec<_>>();
    let copied = append_while_shared(
        Arc::new(history()),
        |log, message| Arc::make_mut(log).push(message),
        Arc::clone,
    );
    let shared = append_while_shared(
        AppendLog::from(history()),
        AppendLog::push,
        AppendLog::snapshot,
    );
    let mib = |bytes: usize| bytes as f64 / 1024.0 / 1024.0;
    println!(
        "{HISTORY} messages, {:.1} MiB of text; {APPENDED} appended while the terminal holds a snapshot",
        mib(HISTORY * BODY)
    );
    for (name, measured) in [("0.10.6 list", &copied), ("shared messages", &shared)] {
        println!(
            "{name}: allocated {:.1} MiB in total, {:.3} MiB per message, peak growth {:.1} MiB",
            mib(measured.allocated),
            mib(measured.allocated) / APPENDED as f64,
            mib(measured.peak_growth)
        );
    }
    let new_bodies = APPENDED * BODY;
    let pointers = APPENDED * (HISTORY + APPENDED) * size_of::<usize>() * 2;
    assert!(copied.allocated > APPENDED * HISTORY * BODY);
    assert!(shared.allocated < 2 * new_bodies + 2 * pointers);
    assert!(copied.peak_growth > HISTORY * BODY);
    assert!(shared.peak_growth < 2 * new_bodies);
}
