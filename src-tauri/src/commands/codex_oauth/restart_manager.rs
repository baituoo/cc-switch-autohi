// The Electron close button may hide the last window. Request a normal
// application shutdown, scoped to the specific process instance. Never force.
use windows_sys::Win32::{Foundation::FILETIME, System::RestartManager::*};

struct Session(u32);
impl Drop for Session {
    fn drop(&mut self) {
        // SAFETY: this handle was returned by RmStartSession and is owned by us.
        unsafe {
            RmEndSession(self.0);
        }
    }
}

pub(super) fn request_exit(pid: u32, created: u64) -> Result<(), u32> {
    let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
    let mut handle = 0;
    let instance = RM_UNIQUE_PROCESS {
        dwProcessId: pid,
        ProcessStartTime: FILETIME {
            dwLowDateTime: created as u32,
            dwHighDateTime: (created >> 32) as u32,
        },
    };
    let check = |code: u32| if code == 0 { Ok(()) } else { Err(code) };
    // SAFETY: key and affected have the advertised sizes. No pointer is retained.
    unsafe {
        check(RmStartSession(&mut handle, 0, key.as_mut_ptr()))?;
        let session = Session(handle);
        check(RmRegisterResources(
            session.0,
            0,
            std::ptr::null(),
            1,
            &instance,
            0,
            std::ptr::null(),
        ))?;
        let (mut needed, mut count, mut reasons) = (0, 1, 0);
        let mut affected = RM_PROCESS_INFO::default();
        check(RmGetList(
            session.0,
            &mut needed,
            &mut count,
            &mut affected,
            &mut reasons,
        ))?;
        let actual = affected.Process;
        if count != 1
            || reasons != 0
            || actual.dwProcessId != pid
            || actual.ProcessStartTime.dwHighDateTime != instance.ProcessStartTime.dwHighDateTime
            || actual.ProcessStartTime.dwLowDateTime != instance.ProcessStartTime.dwLowDateTime
        {
            return Err(1168);
        }
        check(RmShutdown(session.0, 0, None))
    }
}
