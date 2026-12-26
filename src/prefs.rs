use crate::w;
use windows_sys::Win32::System::Registry::*;
const KEY: &str = r"Software\SwiftLink";
pub fn get(name: &str) -> Vec<u8> {
    let mut buf = vec![0; 32768];
    let mut len = buf.len() as u32;
    if unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w(KEY).as_ptr(),
            w(name).as_ptr(),
            RRF_RT_REG_BINARY,
            std::ptr::null_mut(),
            buf.as_mut_ptr() as _,
            &mut len,
        )
    } != 0
    {
        return vec![];
    }
    buf.truncate(len as usize);
    buf
}
pub fn set(name: &str, data: &[u8]) -> bool {
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            w(KEY).as_ptr(),
            w(name).as_ptr(),
            REG_BINARY,
            data.as_ptr() as _,
            data.len() as u32,
        ) == 0
    }
}
