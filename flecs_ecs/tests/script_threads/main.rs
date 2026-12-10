//! Regression test: Flecs captures script errors through process-global state
//! (log capture frames and the OS API log callback). Scripts with errors on
//! different worlds and threads at the same time must not corrupt that state.
//! Its own test binary, so nothing else runs alongside.

extern crate alloc;

#[test]
fn concurrent_script_errors_on_separate_worlds() {
    use alloc::sync::Arc;
    use flecs_ecs::prelude::*;
    use std::sync::Barrier;

    const THREADS: usize = 16;
    const ROUNDS: usize = 200;
    let barrier = Arc::new(Barrier::new(THREADS));
    let handles: Vec<_> = (0..THREADS)
        .map(|t| {
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let world = World::new();
                let mut script = world.script().build_from_code("Ok {}");
                barrier.wait();
                for i in 0..ROUNDS {
                    // Invalid code: the parser reports an error through log capture.
                    assert!(!script.reload(Some("invalid {")), "thread {t} round {i}");
                    assert!(script.reload(Some("Ok {}")));
                }
            })
        })
        .collect();
    for h in handles {
        h.join().expect("script thread panicked");
    }
}
