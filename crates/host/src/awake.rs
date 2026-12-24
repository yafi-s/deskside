//! Keeps the PC from falling asleep while someone is helping.

/// The PC stays awake until this is dropped.
pub struct Awake {
    #[cfg(windows)]
    _release: std::sync::mpsc::Sender<()>,
}

impl Awake {
    #[cfg(windows)]
    pub fn new() -> Self {
        use windows::Win32::System::Power::{
            ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED, SetThreadExecutionState,
        };
        let (release, wait) = std::sync::mpsc::channel();
        // The request belongs to a thread, so give it one of its own.
        std::thread::spawn(move || {
            // SAFETY: only sets flags for this thread.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED) };
            let _: Result<(), _> = wait.recv();
            // SAFETY: clears the same flags.
            unsafe { SetThreadExecutionState(ES_CONTINUOUS) };
        });
        Self { _release: release }
    }

    #[cfg(not(windows))]
    pub fn new() -> Self {
        Self {}
    }
}

impl Default for Awake {
    fn default() -> Self {
        Self::new()
    }
}
