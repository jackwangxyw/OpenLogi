//! Whether Windows drops the input this process posts to another one.
#![expect(unsafe_code, reason = "read-only Win32 process token queries")]

use std::os::windows::io::{AsRawHandle as _, FromRawHandle as _, OwnedHandle};
use std::ptr::null_mut;

use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, GetLastError};
use windows_sys::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION,
};

use crate::PostedInput;

/// What becomes of input posted while `processes` own the windows it depends
/// on. A window that could not be identified is taken to receive it.
pub(super) fn posted_past(processes: [Option<u32>; 2]) -> PostedInput {
    if processes.into_iter().flatten().any(outranks_this_process) {
        PostedInput::Dropped
    } else {
        PostedInput::Arrives
    }
}

/// Whether process `pid` runs at a higher integrity level than this one, as an
/// elevated application does. Windows silently drops input `SendInput` posts
/// to such a process.
fn outranks_this_process(pid: u32) -> bool {
    match (integrity_level(pid), integrity_level(std::process::id())) {
        (Ok(theirs), Ok(ours)) => theirs > ours,
        // Windows guards a process above this one from being read at all.
        (Err(ERROR_ACCESS_DENIED), _) => true,
        _ => false,
    }
}

/// The integrity level of process `pid`, or the Win32 error that hid it.
fn integrity_level(pid: u32) -> Result<u32, u32> {
    // SAFETY: OpenProcess accepts a PID by value and returns a handle or null.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(last_error());
    }
    // SAFETY: the handle was just opened, and nothing else owns it.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };

    let mut token = null_mut();
    // SAFETY: the process handle is live and `token` is a writable out-pointer.
    if unsafe { OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &raw mut token) } == 0 {
        return Err(last_error());
    }
    // SAFETY: the handle was just opened, and nothing else owns it.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };

    // The label and the SID it points to, which has at most 68 bytes, in
    // storage aligned for both.
    let mut buffer = [0_u64; 16];
    let mut written = 0;
    // SAFETY: the token handle is live, `buffer` is writable for the size
    // passed, and `written` is a writable out-pointer.
    let read = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenIntegrityLevel,
            buffer.as_mut_ptr().cast(),
            128,
            &raw mut written,
        )
    };
    if read == 0 {
        return Err(last_error());
    }
    // SAFETY: the successful call wrote a TOKEN_MANDATORY_LABEL at the start of
    // the aligned buffer. Its SID lies in the same live buffer, and an
    // integrity SID ends in the level, so the last sub-authority exists.
    unsafe {
        let sid = (*buffer.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let last = u32::from(*GetSidSubAuthorityCount(sid)) - 1;
        Ok(*GetSidSubAuthority(sid, last))
    }
}

fn last_error() -> u32 {
    // SAFETY: GetLastError has no preconditions. Callers read it right after
    // the call that failed.
    unsafe { GetLastError() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_process_does_not_outrank_itself() {
        assert!(!outranks_this_process(std::process::id()));
    }

    #[test]
    fn a_focused_or_hovered_window_above_this_process_drops_posted_input() {
        const SYSTEM: Option<u32> = Some(4);
        let own = Some(std::process::id());
        assert_eq!(posted_past([own, own]), PostedInput::Arrives);
        assert_eq!(posted_past([None, None]), PostedInput::Arrives);
        assert_eq!(posted_past([SYSTEM, own]), PostedInput::Dropped);
        assert_eq!(posted_past([own, SYSTEM]), PostedInput::Dropped);
    }

    /// Process 4 is the System process, above even an elevated test run.
    #[test]
    fn the_system_process_outranks_this_one() {
        assert!(outranks_this_process(4));
    }

    /// Process ids are multiples of four, so nothing runs as 3. A window
    /// whose process just ended must not read as one that refuses input.
    #[test]
    fn a_process_that_is_gone_does_not_outrank_this_one() {
        assert!(!outranks_this_process(3));
    }
}
