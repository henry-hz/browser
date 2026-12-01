//! Screen-time ticker on the UI thread: counts time while the window is focused.

use crate::{state, ui};
use cef::*;

const TICK_SECS: u64 = 15;

pub fn start() {
    schedule(0);
}

fn schedule(delay_ms: i64) {
    let mut task = Tick::new();
    post_delayed_task(ThreadId::UI, Some(&mut task), delay_ms);
}

wrap_task! {
    struct Tick;

    impl Task {
        fn execute(&self) {
            tick();
            schedule((TICK_SECS * 1000) as i64);
        }
    }
}

fn tick() {
    let s = state::get();
    if let Some(host) = ui::active_host() {
        s.record_usage(TICK_SECS, host.as_deref());
    }
    let remaining = s.remaining_secs();
    ui::set_remaining(remaining);
    if remaining == Some(0) {
        ui::show_time_up();
    }
}
