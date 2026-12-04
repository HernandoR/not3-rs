//! The sidecar must not outlive the shell. Linux asks the kernel to signal it when the
//! spawning thread dies; Windows puts it in a job that is killed when the shell's last handle
//! closes. macOS has neither, so the next launch's home pre-flight stops a leftover sidecar.

use std::process::{Child, Command};

#[cfg(target_os = "linux")]
pub(super) fn configure(command: &mut Command) {
    use std::os::unix::process::CommandExt;
    // SAFETY: getpid is async-signal-safe.
    let parent = unsafe { libc::getpid() };
    // SAFETY: only async-signal-safe calls run between fork and exec.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                return Err(std::io::Error::last_os_error());
            }
            // The parent may have died before the request took effect.
            if libc::getppid() != parent {
                libc::_exit(1);
            }
            Ok(())
        });
    }
}

#[cfg(windows)]
pub(super) fn configure(command: &mut Command) {
    use std::os::windows::process::CommandExt;
    use windows_sys::Win32::System::Threading::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};
    command.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
}

#[cfg(not(any(target_os = "linux", windows)))]
pub(super) fn configure(_command: &mut Command) {}

#[cfg(windows)]
pub(super) fn adopt(child: &Child) {
    use std::os::windows::io::AsRawHandle;
    use std::sync::OnceLock;
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    /// One job for the shell's lifetime; its handle closes only when the shell exits.
    struct Job(isize);
    static JOB: OnceLock<Option<Job>> = OnceLock::new();
    let job = JOB.get_or_init(|| {
        // SAFETY: plain Win32 calls on a job this function owns.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if job.is_null() {
                return None;
            }
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let set = SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                std::ptr::addr_of!(limits).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            (set != 0).then_some(Job(job as isize))
        }
    });
    let assigned = job.as_ref().is_some_and(|job| {
        // SAFETY: both handles are valid for the duration of the call.
        unsafe { AssignProcessToJobObject(job.0 as _, child.as_raw_handle() as _) != 0 }
    });
    if !assigned {
        log::warn!("Could not tie the Ferrum sidecar to the app's lifetime");
    }
}

#[cfg(not(windows))]
pub(super) fn adopt(_child: &Child) {}

/// Asks the sidecar to stop: SIGTERM, or CTRL_BREAK_EVENT to its process group on Windows.
/// `false` when the request could not be sent.
pub(super) fn request_stop(child: &Child) -> bool {
    #[cfg(unix)]
    {
        let Ok(pid) = libc::pid_t::try_from(child.id()) else {
            return false;
        };
        // SAFETY: signals one child process this shell spawned and has not reaped.
        unsafe { libc::kill(pid, libc::SIGTERM) == 0 }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Console::{GenerateConsoleCtrlEvent, CTRL_BREAK_EVENT};
        // SAFETY: the child leads its own process group (CREATE_NEW_PROCESS_GROUP).
        unsafe { GenerateConsoleCtrlEvent(CTRL_BREAK_EVENT, child.id()) != 0 }
    }
}
