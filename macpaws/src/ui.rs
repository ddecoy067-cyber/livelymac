//! The little bit of UI surface the language needs, per platform.
//!
//! Barscript talks in terms of this module instead of naming windows, so the
//! same `bar hide` or `preset aurora` line means something on both platforms:
//! on macOS it moves the floating panel, on Linux it explains where to look.
//!
//! AppKit may only be touched on the main thread, and the command panel runs
//! every line on a worker so a slow command cannot freeze it. That makes this
//! module the seam where work hops back: anything below is safe to call from
//! either thread.

#[cfg(target_os = "macos")]
pub(crate) use main_thread::{on_main, on_main_wait};

/// Running work on the main thread: `on_main` queues it on the run loop,
/// `on_main_wait` also waits for its result. Both run it inline when they are
/// already on the main thread.
#[cfg(target_os = "macos")]
mod main_thread {
    use std::sync::mpsc::channel;
    use std::sync::Mutex;

    use objc2::rc::Retained;
    use objc2::runtime::{AnyObject, NSObjectProtocol};
    use objc2::{define_class, msg_send, sel, AnyThread, DefinedClass};
    use objc2_foundation::{MainThreadMarker, NSObject};

    /// One closure waiting to be picked up by the main thread.
    #[derive(Default)]
    struct JobIvars {
        job: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    define_class!(
        #[unsafe(super(NSObject))]
        #[name = "TBCommandJob"]
        #[ivars = JobIvars]
        struct Job;

        impl Job {
            #[unsafe(method(runJob))]
            fn run_job(&self) {
                let job = self.ivars().job.lock().unwrap().take();
                if let Some(job) = job {
                    job();
                }
            }
        }

        unsafe impl NSObjectProtocol for Job {}
    );

    impl Job {
        fn make(job: Option<Box<dyn FnOnce() + Send>>) -> Retained<Self> {
            let allocated = Self::alloc().set_ivars(JobIvars {
                job: Mutex::new(job),
            });
            let object: Retained<Self> = unsafe { msg_send![super(allocated), init] };
            object
        }

        /// Queues the job on the main run loop; `wait` blocks here until it has
        /// run. The run loop retains the target until it fires.
        fn post(job: Option<Box<dyn FnOnce() + Send>>, wait: bool) {
            let target = Job::make(job);
            unsafe {
                let _: () = msg_send![
                    &*target,
                    performSelectorOnMainThread: sel!(runJob),
                    withObject: None::<&AnyObject>,
                    waitUntilDone: wait
                ];
            }
        }
    }

    pub fn on_main(work: impl FnOnce() + Send + 'static) {
        if MainThreadMarker::new().is_some() {
            work();
            return;
        }
        Job::post(Some(Box::new(work)), false);
    }

    /// Runs `work` on the main thread and waits for its value; used by the few
    /// commands that show something back to the user.
    pub fn on_main_wait<R: Send + 'static>(work: impl FnOnce() -> R + Send + 'static) -> Option<R> {
        if MainThreadMarker::new().is_some() {
            return Some(work());
        }
        let (sender, value) = channel::<R>();
        Job::post(
            Some(Box::new(move || {
                let _ = sender.send(work());
            })),
            true,
        );
        value.try_recv().ok()
    }
}

#[cfg(target_os = "macos")]
pub fn reload_bar() {
    on_main(|| {
        crate::bar::reload();
        crate::docks::reload();
    });
}

#[cfg(target_os = "macos")]
pub fn show_bar() {
    on_main(crate::bar::show);
}

#[cfg(target_os = "macos")]
pub fn hide_bar() {
    on_main(crate::bar::hide);
}

#[cfg(target_os = "macos")]
pub fn bar_visible() -> bool {
    on_main_wait(crate::bar::visible).unwrap_or(false)
}

#[cfg(target_os = "macos")]
pub fn open_settings() {
    on_main(crate::settings::show);
}

#[cfg(target_os = "macos")]
pub fn clear_panel() {
    on_main(crate::cmdbar::clear_output);
}

#[cfg(target_os = "macos")]
pub fn install_shortcuts() {
    on_main(crate::mac::install_shortcuts);
}

// MARK: - Linux

#[cfg(not(target_os = "macos"))]
pub fn reload_bar() {
    // The terminal front end reads the config on every line it runs.
}

#[cfg(not(target_os = "macos"))]
pub fn show_bar() {
    println!("This build has no floating bar — run `macpaws` to open the panel.");
}

#[cfg(not(target_os = "macos"))]
pub fn hide_bar() {
    println!("This build has no floating bar.");
}

#[cfg(not(target_os = "macos"))]
pub fn bar_visible() -> bool {
    false
}

#[cfg(not(target_os = "macos"))]
pub fn open_settings() {
    println!(
        "Settings live in {}\nEdit that file, or use `theme`, `preset` and the panel commands.",
        crate::store::config_path().display()
    );
}

#[cfg(not(target_os = "macos"))]
pub fn clear_panel() {
    crate::tui::clear();
}

#[cfg(not(target_os = "macos"))]
pub fn install_shortcuts() {
    // Linux shortcuts are bound by the desktop, not by us: see `binds`.
}
