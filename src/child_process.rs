use crate::diagnostics::ChildLog;
use anyhow::{Context, Result};
use std::{
    io,
    process::{Child, ExitStatus},
    thread,
    time::Duration,
};

pub(crate) fn wait_with_log(
    child: &mut Child,
    output: &mut ChildLog,
    interrupted: impl Fn() -> bool,
    mut on_line: impl FnMut(&str) -> bool,
) -> Result<Option<ExitStatus>> {
    let status = loop {
        output.poll_with(&mut on_line);
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if !interrupted() => thread::sleep(Duration::from_millis(60)),
            outcome => {
                let _ = child.kill();
                let _ = child.wait();
                outcome?;
                return Ok(None);
            }
        }
    };
    output.poll_with(&mut on_line);
    Ok((!interrupted()).then_some(status))
}

pub(crate) fn bind_child_to_parent(child: &mut Child) -> Result<std::os::windows::io::OwnedHandle> {
    use std::{
        os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
        ptr,
    };
    use windows_sys::Win32::System::JobObjects::*;

    // SAFETY: Null security attributes and name request an unnamed, non-inheritable job object.
    let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        let _ = child.kill();
        let _ = child.wait();
        return Err(error).context("Failed to create child process job object");
    }
    // SAFETY: `handle` is a newly created non-null Win32 handle exclusively owned here.
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: `job` and `child` hold live OS handles, and `limits` matches `JobObjectExtendedLimitInformation`.
    let configured = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            ptr::from_ref(&limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) != 0
            && AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) != 0
    };
    if !configured {
        let error = io::Error::last_os_error();
        if child.try_wait().ok().flatten().is_none() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(error).context("Failed to bind child process lifetime");
        }
    }
    Ok(job)
}
