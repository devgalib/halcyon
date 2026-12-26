//! The few Windows functions we need beyond the standard library.
use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::process::Child;
use windows_sys::Win32::Foundation::{FILETIME, HANDLE};
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::LibraryLoader::*;
use windows_sys::Win32::System::ProcessStatus::*;
use windows_sys::Win32::System::SystemInformation::*;
pub use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
use windows_sys::Win32::System::Threading::*;

fn check(ok: i32) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Ends the virtual machine together with this program, even after a crash.
pub struct Job(#[allow(dead_code)] OwnedHandle);

impl Job {
    pub fn new(child: &Child) -> io::Result<Self> {
        // SAFETY: plain calls with valid pointers; the new handle is owned right away.
        unsafe {
            let raw = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            if raw.is_null() {
                return Err(io::Error::last_os_error());
            }
            let job = OwnedHandle::from_raw_handle(raw);
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            check(SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&raw const limits).cast(),
                size_of_val(&limits) as u32,
            ))?;
            check(AssignProcessToJobObject(
                job.as_raw_handle(),
                child.as_raw_handle(),
            ))?;
            Ok(Self(job))
        }
    }
}

fn open(pid: u32, access: u32) -> io::Result<OwnedHandle> {
    // SAFETY: the returned handle is checked and then owned.
    unsafe {
        let h = OpenProcess(access, 0, pid);
        if h.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(OwnedHandle::from_raw_handle(h))
    }
}

/// Lets a process use only this many processors; `None` lifts the limit.
pub fn limit_process(pid: u32, count: Option<usize>) -> io::Result<()> {
    let p = open(pid, PROCESS_SET_INFORMATION | PROCESS_QUERY_INFORMATION)?;
    let (mut own, mut all) = (0usize, 0usize);
    // SAFETY: valid handle and pointers.
    unsafe {
        check(GetProcessAffinityMask(
            p.as_raw_handle() as HANDLE,
            &mut own,
            &mut all,
        ))?;
        let mut left = count.unwrap_or(usize::MAX).max(1);
        let mut mask = 0;
        for bit in (0..usize::BITS).rev().map(|b| 1usize << b) {
            if all & bit != 0 && left > 0 {
                mask |= bit;
                left -= 1;
            }
        }
        check(SetProcessAffinityMask(p.as_raw_handle() as HANDLE, mask))
    }
}

/// CPU time in 1/100 s and memory in MB.
pub fn usage(pid: u32) -> io::Result<(u64, u64)> {
    let p = open(pid, PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ)?;
    // SAFETY: valid handle; the structures are plain data that the calls fill in.
    unsafe {
        let mut t: [FILETIME; 4] = std::mem::zeroed();
        let [a, b, kernel, user] = &mut t;
        check(GetProcessTimes(p.as_raw_handle(), a, b, kernel, user))?;
        let ticks = |f: &FILETIME| {
            ((u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime)) / 100_000
        };
        let mut m: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        let size = size_of_val(&m) as u32;
        check(K32GetProcessMemoryInfo(p.as_raw_handle(), &mut m, size))?;
        Ok((ticks(kernel) + ticks(user), m.WorkingSetSize as u64 >> 20))
    }
}

/// Total and available memory of this PC in MiB.
pub fn memory_mib() -> (u64, u64) {
    // SAFETY: the structure is plain data with its size filled in, as the function requires.
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = size_of_val(&m) as u32;
        GlobalMemoryStatusEx(&mut m);
        (m.ullTotalPhys >> 20, m.ullAvailPhys >> 20)
    }
}

/// Bytes the user can still write to the drive of this folder.
pub fn free_space(dir: &std::path::Path) -> io::Result<u64> {
    use std::os::windows::ffi::OsStrExt;
    let path: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    // SAFETY: the path ends with a zero and `free` outlives the call.
    unsafe {
        check(GetDiskFreeSpaceExW(
            path.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        ))?;
    }
    Ok(free)
}

/// Whether the Windows Hypervisor Platform is switched on.
pub fn has_hypervisor() -> bool {
    // SAFETY: loads a system library by its full name and calls it with a buffer of the stated size.
    unsafe {
        let name: Vec<u16> = "WinHvPlatform.dll\0".encode_utf16().collect();
        let lib = LoadLibraryExW(
            name.as_ptr(),
            std::ptr::null_mut(),
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        );
        if lib.is_null() {
            return false;
        }
        let Some(f) = GetProcAddress(lib, c"WHvGetCapability".as_ptr().cast()) else {
            return false;
        };
        type GetCapability = unsafe extern "system" fn(u32, *mut u32, u32, *mut u32) -> i32;
        let f: GetCapability = std::mem::transmute(f);
        let mut present = 0;
        // Capability 0 tells whether the hypervisor runs.
        f(0, &mut present, 4, std::ptr::null_mut()) >= 0 && present != 0
    }
}

/// Local time minus UTC, in minutes, daylight saving included.
pub fn utc_offset() -> i32 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    // SAFETY: the structure is plain data that the function fills in.
    unsafe {
        let mut z: TIME_ZONE_INFORMATION = std::mem::zeroed();
        const DAYLIGHT: u32 = 2;
        let extra = if GetTimeZoneInformation(&mut z) == DAYLIGHT {
            z.DaylightBias
        } else {
            z.StandardBias
        };
        -(z.Bias + extra)
    }
}
