//! In-process timers for the command panel.
//!
//! One scheduler thread exists for the life of the app, but it only runs when
//! there is something to wait for: with no timers it parks on a condition
//! variable and costs nothing. Firing a timer posts a notification through
//! `sys::notify`, which is Notification Center on macOS and `notify-send` on
//! Linux.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

struct Entry {
    id: u64,
    label: String,
    deadline: Instant,
}

static PENDING: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static SIGNAL: Condvar = Condvar::new();
static STARTED: OnceLock<()> = OnceLock::new();
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn ensure_thread() {
    STARTED.get_or_init(|| {
        std::thread::Builder::new()
            .name("taskbar-timers".to_string())
            .spawn(scheduler)
            .expect("taskbar timer thread");
    });
}

/// Registers a timer; returns the number `timers` and `cancel` use.
pub fn start(seconds: u64, label: &str) -> u64 {
    ensure_thread();
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let entry = Entry {
        id,
        label: label.to_string(),
        deadline: Instant::now() + Duration::from_secs(seconds.max(1)),
    };
    PENDING.lock().unwrap().push(entry);
    SIGNAL.notify_all();
    id
}

/// Live timers, soonest first, with the whole seconds each has left.
pub fn list() -> Vec<(u64, String, u64)> {
    let now = Instant::now();
    let mut entries: Vec<(u64, String, u64)> = PENDING
        .lock()
        .unwrap()
        .iter()
        .map(|entry| {
            let left = entry.deadline.saturating_duration_since(now).as_secs();
            (entry.id, entry.label.clone(), left)
        })
        .collect();
    entries.sort_by_key(|entry| entry.2);
    entries
}

/// Stops one timer by number, or every timer with `all`.
pub fn cancel(target: &str) -> Result<usize, String> {
    if target.eq_ignore_ascii_case("all") || target == "*" {
        let mut pending = PENDING.lock().unwrap();
        let stopped = pending.len();
        pending.clear();
        SIGNAL.notify_all();
        return Ok(stopped);
    }
    let id: u64 = target
        .parse()
        .map_err(|_| format!("`{target}` is not a timer number — try `cancel all`"))?;
    let mut pending = PENDING.lock().unwrap();
    let before = pending.len();
    pending.retain(|entry| entry.id != id);
    let stopped = before - pending.len();
    if stopped == 0 {
        return Err(format!("timer {id} is not running"));
    }
    SIGNAL.notify_all();
    Ok(stopped)
}

/// Waits for the soonest deadline, waking early when a new timer is added.
fn scheduler() {
    loop {
        let mut pending = PENDING.lock().unwrap();
        let now = Instant::now();
        let mut fired: Vec<Entry> = Vec::new();
        pending.retain(|entry| {
            if entry.deadline <= now {
                fired.push(Entry {
                    id: entry.id,
                    label: entry.label.clone(),
                    deadline: entry.deadline,
                });
                false
            } else {
                true
            }
        });
        let next = pending.iter().map(|entry| entry.deadline).min();
        drop(pending);

        for entry in fired {
            crate::sys::sys().notify(&entry.label, "Timer finished");
        }

        match next {
            Some(deadline) => {
                let wait = deadline.saturating_duration_since(Instant::now());
                if wait.is_zero() {
                    continue;
                }
                let pending = PENDING.lock().unwrap();
                // Wake early if a timer is added with an earlier deadline.
                drop(SIGNAL.wait_timeout_while(pending, wait, |entries| {
                    entries.iter().all(|entry| entry.deadline >= deadline)
                }));
            }
            None => {
                // Nothing to wait for: park until `start` adds a timer. The
                // predicate is re-checked under the lock, so a timer added
                // between the scan above and this line is never missed.
                let pending = PENDING.lock().unwrap();
                drop(SIGNAL.wait_while(pending, |entries| entries.is_empty()));
            }
        }
    }
}
