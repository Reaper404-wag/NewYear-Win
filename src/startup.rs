use crate::settings::user_directory;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, KEY_SET_VALUE, REG_OPTION_NON_VOLATILE, REG_SZ, RRF_RT_REG_SZ,
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegGetValueW, RegOpenKeyExW, RegSetValueExW,
};

const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "Desktop Snow";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

fn check(status: u32) -> io::Result<()> {
    if status==ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(status as i32)) }
}

struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) { unsafe { RegCloseKey(self.0); } }
}

fn command_line(executable: &Path) -> io::Result<Vec<u16>> {
    let path: Vec<u16> = executable.as_os_str().encode_wide().collect();
    let command: Vec<u16> = [b'"' as u16].into_iter().chain(path)
        .chain("\" --startup".encode_utf16()).chain([0]).collect();
    if command.len()>261 {
        return Err(io::Error::other("Путь к приложению слишком длинный для автозапуска Windows."));
    }
    Ok(command)
}

pub fn enabled() -> bool {
    let mut buffer = [0u16;261];
    let mut size = std::mem::size_of_val(&buffer) as u32;
    let status = unsafe {
        RegGetValueW(HKEY_CURRENT_USER,wide(KEY).as_ptr(),wide(NAME).as_ptr(),
                     RRF_RT_REG_SZ,null_mut(),buffer.as_mut_ptr().cast(),&mut size)
    };
    status==ERROR_SUCCESS && buffer[0]!=0
}

pub fn enable() -> io::Result<PathBuf> {
    let directory = user_directory().ok_or_else(||
        io::Error::other("Папка локальных настроек Windows недоступна."))?;
    let current = std::env::current_exe()?;
    let installed = directory.join(concat!("Desktop Snow ",env!("CARGO_PKG_VERSION"),".exe"));
    let command = command_line(&installed)?;
    if current!=installed {
        std::fs::create_dir_all(&directory)?;
        let current_binary = std::fs::read(&current)?;
        if std::fs::read(&installed).ok().as_deref()!=Some(current_binary.as_slice()) {
            let temporary = installed.with_extension(format!("{}.tmp",std::process::id()));
            std::fs::write(&temporary,&current_binary)?;
            if let Err(error) = std::fs::rename(&temporary,&installed) {
                let _ = std::fs::remove_file(temporary);
                return Err(error);
            }
        }
    }
    unsafe {
        let mut key = null_mut();
        check(RegCreateKeyExW(HKEY_CURRENT_USER,wide(KEY).as_ptr(),0,null(),
                             REG_OPTION_NON_VOLATILE,KEY_SET_VALUE,null(),&mut key,null_mut()))?;
        let key = Key(key);
        check(RegSetValueExW(key.0,wide(NAME).as_ptr(),0,REG_SZ,command.as_ptr().cast(),
                            std::mem::size_of_val(command.as_slice()) as u32))?;
    }
    Ok(installed)
}

pub fn disable() -> io::Result<()> {
    unsafe {
        let mut key = null_mut();
        let result = RegOpenKeyExW(HKEY_CURRENT_USER,wide(KEY).as_ptr(),0,KEY_SET_VALUE,&mut key);
        if result==ERROR_FILE_NOT_FOUND { return Ok(()); }
        check(result)?;
        let key = Key(key);
        let result = RegDeleteValueW(key.0,wide(NAME).as_ptr());
        if result==ERROR_FILE_NOT_FOUND { return Ok(()); }
        check(result)
    }
}

pub fn install_and_start() -> io::Result<()> {
    let installed = enable()?;
    std::process::Command::new(installed).arg("--startup").spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_the_installation_path_separately_from_the_argument() {
        let command = command_line(Path::new(r"C:\Users\Test\App Data\Desktop Snow.exe")).unwrap();
        assert_eq!(String::from_utf16(&command[..command.len()-1]).unwrap(),
                   "\"C:\\Users\\Test\\App Data\\Desktop Snow.exe\" --startup");
        assert_eq!(command.last(),Some(&0));
    }
}
