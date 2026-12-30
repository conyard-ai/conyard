//! A cancel during the question to GitHub ends it at once (publish::tool_until).

use conyard_engine::publish::tool_until;
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

#[test]
fn a_stop_ends_a_slow_command_long_before_it_is_over() {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(200));
        flag.store(true, Ordering::Relaxed);
    });
    let start = Instant::now();
    let why = tool_until("/bin/sleep", &["30"], &std::env::temp_dir(), &|| {
        stop.load(Ordering::Relaxed)
    })
    .unwrap_err();
    let elapsed = start.elapsed();
    assert!(why.contains("sleep"), "{why}");
    assert!(
        elapsed < Duration::from_secs(5),
        "stop took {elapsed:?}, but the sleep was 30 s"
    );
}
