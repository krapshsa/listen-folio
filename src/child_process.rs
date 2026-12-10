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

    // An unnamed, non-inheritable job closes when the parent process exits.
    let handle = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if handle.is_null() {
        let error = io::Error::last_os_error();
        let _ = child.kill();
        let _ = child.wait();
        return Err(error).context("Failed to create child process job object");
    }
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // Both handles are valid and the limits structure matches the selected information class.
    let configured = unsafe {
        SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            ptr::from_ref(&limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) != 0
            && AssignProcessToJobObject(handle, child.as_raw_handle()) != 0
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
