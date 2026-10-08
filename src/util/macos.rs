//! System information that macOS provides through sysctl.

use std::ffi::CString;
use std::mem::MaybeUninit;
use std::ptr;

/// Return a string sysctl value, such as `machdep.cpu.brand_string`.
pub fn sysctl_string(name: &str) -> Option<String> {
    let name = CString::new(name).ok()?;

    // Ask for the size first, then for the value.
    let mut size = 0;
    // SAFETY: a null buffer asks only for the size, which is written to size.
    let result = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            ptr::null_mut(),
            &mut size,
            ptr::null_mut(),
            0,
        )
    };
    if result != 0 || size == 0 {
        return None;
    }
    let mut buffer = vec![0u8; size];
    // SAFETY: buffer has room for size bytes, as size says.
    let result = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            buffer.as_mut_ptr().cast(),
            &mut size,
            ptr::null_mut(),
            0,
        )
    };
    if result != 0 {
        return None;
    }
    buffer.truncate(size);
    let value = String::from_utf8_lossy(&buffer);
    let value = value.trim_end_matches('\0').trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// Return an integer sysctl value, such as `hw.logicalcpu`.
pub fn sysctl_int(name: &str) -> Option<i32> {
    let name = CString::new(name).ok()?;
    let mut value = MaybeUninit::<libc::c_int>::uninit();
    let mut size = std::mem::size_of::<libc::c_int>();
    // SAFETY: value has room for size bytes.
    let result = unsafe {
        libc::sysctlbyname(
            name.as_ptr(),
            value.as_mut_ptr().cast(),
            &mut size,
            ptr::null_mut(),
            0,
        )
    };
    if result != 0 || size != std::mem::size_of::<libc::c_int>() {
        return None;
    }
    // SAFETY: sysctlbyname succeeded and wrote an integer of this size.
    Some(unsafe { value.assume_init() })
}
