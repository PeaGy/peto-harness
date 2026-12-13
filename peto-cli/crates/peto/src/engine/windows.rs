//! The few Win32 calls tokio does not cover.
use std::{io, os::windows::io::AsRawHandle, path::PathBuf, ptr};

use anyhow::{Context, Result};
use tokio::net::windows::named_pipe::NamedPipeClient;
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HANDLE_FLAG_INHERIT, SetHandleInformation},
    System::{
        Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
        },
        Pipes::GetNamedPipeServerProcessId,
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
};

pub const DETACHED_PROCESS: u32 = 0x0000_0008;
pub const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
pub const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Ends every process assigned to it when dropped, or when this process dies for any reason.
pub struct KillOnClose(HANDLE);

// SAFETY: a job handle is a kernel object reference that any thread may use or close.
unsafe impl Send for KillOnClose {}

impl KillOnClose {
    pub fn around(child: &tokio::process::Child) -> Result<KillOnClose> {
        let process = child.raw_handle().context("engine exited")?;
        // SAFETY: plain Win32 calls with a valid child handle and a fully initialized limit structure.
        unsafe {
            let job = CreateJobObjectW(ptr::null(), ptr::null());
            if job.is_null() {
                return Err(io::Error::last_os_error().into());
            }
            let guard = KillOnClose(job);
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
            let limits = ptr::from_ref(&limits).cast();
            if SetInformationJobObject(job, JobObjectExtendedLimitInformation, limits, size) == 0
                || AssignProcessToJobObject(job, process.cast()) == 0
            {
                return Err(io::Error::last_os_error().into());
            }
            Ok(guard)
        }
    }
}

impl Drop for KillOnClose {
    fn drop(&mut self) {
        // SAFETY: the handle is owned by this value and closed once.
        unsafe { CloseHandle(self.0) };
    }
}

/// The executable that serves a connected pipe, so a client can refuse a pipe some other program created first.
pub fn server_executable(pipe: &NamedPipeClient) -> Result<PathBuf> {
    // SAFETY: the pipe handle is alive for the call; the buffer length is passed and updated by the API.
    unsafe {
        let mut pid = 0;
        if GetNamedPipeServerProcessId(pipe.as_raw_handle().cast(), &mut pid) == 0 {
            return Err(io::Error::last_os_error().into());
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(io::Error::last_os_error().into());
        }
        let mut buffer = vec![0u16; 32_768];
        let mut length = buffer.len() as u32;
        let found = QueryFullProcessImageNameW(process, 0, buffer.as_mut_ptr(), &mut length);
        let error = io::Error::last_os_error();
        CloseHandle(process);
        if found == 0 {
            return Err(error.into());
        }
        Ok(PathBuf::from(String::from_utf16_lossy(&buffer[..length as usize])))
    }
}

/// Keeps this process's own input and output out of children. The supervisor outlives its window, and an inherited pipe
/// would leave `peto ... | other` waiting for the engine to stop.
pub fn keep_standard_handles() {
    for handle in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: clearing a flag on this process's own handle; a missing handle makes the call fail harmlessly.
        unsafe { SetHandleInformation(GetStdHandle(handle), HANDLE_FLAG_INHERIT, 0) };
    }
}
