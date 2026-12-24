//! A Windows job object: a container that ends every process inside it.

use std::process::Child;

use crate::fail::{Fail, Result};

#[cfg(windows)]
pub use windows_job::JobObject;

#[cfg(windows)]
mod windows_job {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};

    use windows::Win32::Foundation::{HANDLE, HWND, LPARAM};
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectBasicProcessIdList,
        JobObjectExtendedLimitInformation, QueryInformationJobObject, SetInformationJobObject, TerminateJobObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible};
    use windows::core::BOOL;

    use super::{Child, Fail, Result};

    pub struct JobObject(OwnedHandle);

    impl JobObject {
        /// Puts a just-started child in a new job. If Deskside itself dies, the
        /// last handle closes and Windows ends everything in the job.
        pub fn holding(child: &Child) -> Result<Self> {
            let fail =
                |e: windows::core::Error| Fail::error(format!("could not contain the command, so it was not run: {e}"));
            // SAFETY: a null name and default security are valid arguments; the
            // returned handle is owned by us alone.
            let job = unsafe { OwnedHandle::from_raw_handle(CreateJobObjectW(None, None).map_err(fail)?.0) };
            let job = Self(job);
            job.limit(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE).map_err(fail)?;
            // SAFETY: both handles are valid for the duration of the call.
            unsafe { AssignProcessToJobObject(job.raw(), HANDLE(child.as_raw_handle())) }.map_err(fail)?;
            Ok(job)
        }

        /// Lets everything in the job outlive Deskside.
        pub fn let_go(&self) {
            let _ = self.limit(JOB_OBJECT_LIMIT(0));
        }

        /// Whether anything in the job has a window the friend can see.
        pub fn has_window(&self) -> bool {
            unsafe extern "system" fn look(window: HWND, found: LPARAM) -> BOOL {
                // SAFETY: `found` points at the tuple below, which outlives
                // the enumeration.
                let (members, hit) = unsafe { &mut *(found.0 as *mut (Vec<usize>, bool)) };
                let mut owner = 0;
                let mut cloaked = 0u32;
                // SAFETY: reads window state into locals of the right size.
                let visible = unsafe {
                    GetWindowThreadProcessId(window, Some(&raw mut owner));
                    let _ = DwmGetWindowAttribute(
                        window,
                        DWMWA_CLOAKED,
                        (&raw mut cloaked).cast(),
                        size_of::<u32>() as u32,
                    );
                    IsWindowVisible(window).as_bool() && cloaked == 0
                };
                *hit |= visible && members.contains(&(owner as usize));
                (!*hit).into()
            }
            let mut found = (self.members(), false);
            // SAFETY: the callback only runs during this call.
            let _ = unsafe { EnumWindows(Some(look), LPARAM(&raw mut found as isize)) };
            found.1
        }

        fn members(&self) -> Vec<usize> {
            #[repr(C)]
            struct List {
                head: JOBOBJECT_BASIC_PROCESS_ID_LIST,
                more: [usize; 1_023],
            }
            let mut list = List {
                head: JOBOBJECT_BASIC_PROCESS_ID_LIST::default(),
                more: [0; 1_023],
            };
            // SAFETY: the pointer and size describe `list`; the ids continue
            // from the head's one-element array into `more`.
            let read = unsafe {
                QueryInformationJobObject(
                    Some(self.raw()),
                    JobObjectBasicProcessIdList,
                    (&raw mut list).cast(),
                    size_of::<List>() as u32,
                    None,
                )
            };
            if read.is_err() {
                return Vec::new();
            }
            let count = list.head.NumberOfProcessIdsInList as usize;
            std::iter::once(list.head.ProcessIdList[0])
                .chain(list.more)
                .take(count)
                .collect()
        }

        pub fn terminate(&self) {
            // SAFETY: the job handle is valid while `self` exists.
            let _ = unsafe { TerminateJobObject(self.raw(), 1) };
        }

        fn limit(&self, flags: JOB_OBJECT_LIMIT) -> windows::core::Result<()> {
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = flags;
            // SAFETY: the pointer and size describe `info`, which outlives the call.
            unsafe {
                SetInformationJobObject(
                    self.raw(),
                    JobObjectExtendedLimitInformation,
                    (&raw const info).cast(),
                    size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
                )
            }
        }

        fn raw(&self) -> HANDLE {
            HANDLE(self.0.as_raw_handle())
        }
    }
}

/// Elsewhere (used only for development), end the direct child.
#[cfg(not(windows))]
pub struct JobObject(u32);

#[cfg(not(windows))]
impl JobObject {
    pub fn holding(child: &Child) -> Result<Self> {
        Ok::<_, Fail>(Self(child.id()))
    }

    pub fn let_go(&self) {}

    pub fn has_window(&self) -> bool {
        false
    }

    pub fn terminate(&self) {
        let _ = std::process::Command::new("kill").arg(self.0.to_string()).status();
    }
}
