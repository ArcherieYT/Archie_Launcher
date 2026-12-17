use std::path::{Path, PathBuf};
use std::time::Duration;

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[cfg(windows)]
pub fn open_with_shell(target: &str) -> Result<(), String> {
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    let verb = wide("open");
    let file = wide(target);
    let result = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
    if (result as isize) > 32 {
        Ok(())
    } else {
        Err(format!("Windows couldn't open {}", target))
    }
}

#[cfg(not(windows))]
pub fn open_with_shell(target: &str) -> Result<(), String> {
    let _ = target;
    Err("Opening files is only supported on Windows.".to_string())
}

pub fn open_url(url: &str) -> Result<(), String> {
    open_with_shell(url)
}

pub fn open_folder(path: &Path) -> Result<(), String> {
    open_with_shell(&path.to_string_lossy())
}

/// Runs an installer elevated (UAC) and waits for it to finish, returning its exit code.
#[cfg(windows)]
pub fn run_elevated_wait(program: &Path, args: &str) -> Result<u32, String> {
    use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, WaitForSingleObject, INFINITE};
    use windows_sys::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let verb = wide("runas");
    let file = wide(&program.to_string_lossy());
    let params = wide(args);
    let mut info: SHELLEXECUTEINFOW = unsafe { std::mem::zeroed() };
    info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    info.fMask = SEE_MASK_NOCLOSEPROCESS;
    info.lpVerb = verb.as_ptr();
    info.lpFile = file.as_ptr();
    info.lpParameters = if args.is_empty() { std::ptr::null() } else { params.as_ptr() };
    info.nShow = SW_SHOWNORMAL;
    let started = unsafe { ShellExecuteExW(&mut info) };
    if started == 0 {
        let err = unsafe { GetLastError() };
        if err == 1223 {
            return Err("Administrator permission was declined.".to_string());
        }
        return Err(format!("Could not start {} (Windows error {}).", program.display(), err));
    }
    if info.hProcess.is_null() {
        return Err(format!("{} didn't start.", program.display()));
    }
    unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code: u32 = 0;
        GetExitCodeProcess(info.hProcess, &mut code);
        CloseHandle(info.hProcess);
        Ok(code)
    }
}

#[cfg(not(windows))]
pub fn run_elevated_wait(program: &Path, _args: &str) -> Result<u32, String> {
    Err(format!("Elevated installs are only supported on Windows ({}).", program.display()))
}

/// Waits for another process to exit (up to `timeout`). Returns true if it is gone.
pub fn wait_for_process_exit(pid: u32, timeout: Duration) -> bool {
    if pid == 0 {
        return true;
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION};
        const SYNCHRONIZE: u32 = 0x00100000;
        const WAIT_OBJECT_0: u32 = 0;
        let h = unsafe { OpenProcess(SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if h.is_null() {
            return true;
        }
        let ms = timeout.as_millis().min(u32::MAX as u128) as u32;
        let wait = unsafe { WaitForSingleObject(h, ms) };
        unsafe { CloseHandle(h) };
        wait == WAIT_OBJECT_0
    }
    #[cfg(not(windows))]
    {
        let _ = (pid, timeout);
        true
    }
}

/// Native single-instance mutex. Returns (is_first_instance, handle_to_keep_alive).
#[cfg(windows)]
pub fn single_instance_lock(name: &str) -> (bool, *mut std::ffi::c_void) {
    use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    let name_w = wide(name);
    let handle = unsafe { CreateMutexW(std::ptr::null(), 0, name_w.as_ptr()) };
    if handle.is_null() {
        return (true, handle);
    }
    let err = unsafe { GetLastError() };
    (err != ERROR_ALREADY_EXISTS, handle)
}

#[cfg(not(windows))]
pub fn single_instance_lock(_name: &str) -> (bool, *mut std::ffi::c_void) {
    (true, std::ptr::null_mut())
}

#[cfg(windows)]
pub fn focus_window(title: &str) {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, EnumWindows, GetWindowTextLengthW, GetWindowTextW, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };

    static FOUND: AtomicIsize = AtomicIsize::new(0);
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> i32 {
        let title = &*(lparam as *const String);
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; len as usize + 1];
        let n = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if n <= 0 {
            return 1;
        }
        let text = String::from_utf16_lossy(&buf[..n as usize]);
        // The document title is "Home · Archie Launcher" etc, so match the suffix, and never
        // accidentally focus the "Archie Launcher Setup" window.
        let matches = text == *title || (text.ends_with(title.as_str()) && !text.contains("Setup"));
        if matches {
            FOUND.store(hwnd as isize, Ordering::SeqCst);
            return 0;
        }
        1
    }

    FOUND.store(0, Ordering::SeqCst);
    let target = title.to_string();
    unsafe {
        EnumWindows(Some(enum_proc), &target as *const String as isize);
        let hwnd = FOUND.load(Ordering::SeqCst) as HWND;
        if !hwnd.is_null() {
            ShowWindow(hwnd, SW_SHOW);
            ShowWindow(hwnd, SW_RESTORE);
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(not(windows))]
pub fn focus_window(_title: &str) {}

/// These flags cut WebView2's memory use to well under 100 MB (combines Chromium processes and
/// uses software rasterisation). Existing environment flags (e.g. debugging) are preserved.
pub fn configure_low_memory_webview() {
    let mut args = std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS").unwrap_or_default();
    for flag in ["--single-process", "--disable-gpu"] {
        if !args.split_whitespace().any(|a| a == flag) {
            if !args.is_empty() {
                args.push(' ');
            }
            args.push_str(flag);
        }
    }
    std::env::set_var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS", args);
}

pub fn desktop_dir() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from).map(|p| p.join("Desktop"))
}

pub fn start_menu_programs_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .map(|p| p.join("Microsoft").join("Windows").join("Start Menu").join("Programs"))
}

pub fn shortcut_paths() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(d) = desktop_dir() {
        out.push(d.join("Archie Launcher.lnk"));
    }
    if let Some(p) = start_menu_programs_dir() {
        out.push(p.join("Archie Launcher.lnk"));
    }
    out
}

#[cfg(windows)]
pub fn create_shortcut(lnk_path: &Path, target: &Path, working_dir: &Path, description: &str) -> Result<(), String> {
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED};
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};

    if let Some(parent) = lnk_path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("Could not create shortcut folder: {e}"))?;
    }
    let target_w = wide(&target.to_string_lossy());
    let work_w = wide(&working_dir.to_string_lossy());
    let desc_w = wide(description);
    let icon_w = wide(&format!("{},0", target.to_string_lossy()));
    let lnk_w = wide(&lnk_path.to_string_lossy());
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).map_err(|e| format!("Could not create shortcut: {e}"))?;
        link.SetPath(PCWSTR(target_w.as_ptr())).map_err(|e| format!("Could not set shortcut target: {e}"))?;
        link.SetWorkingDirectory(PCWSTR(work_w.as_ptr())).map_err(|e| format!("Could not set shortcut folder: {e}"))?;
        link.SetDescription(PCWSTR(desc_w.as_ptr())).map_err(|e| format!("Could not set shortcut name: {e}"))?;
        link.SetIconLocation(PCWSTR(icon_w.as_ptr()), 0).map_err(|e| format!("Could not set shortcut icon: {e}"))?;
        let persist: IPersistFile = link.cast().map_err(|e| format!("Could not save shortcut: {e}"))?;
        persist.Save(PCWSTR(lnk_w.as_ptr()), true).map_err(|e| format!("Could not save shortcut: {e}"))?;
    }
    Ok(())
}

#[cfg(not(windows))]
pub fn create_shortcut(_lnk_path: &Path, _target: &Path, _working_dir: &Path, _description: &str) -> Result<(), String> {
    Err("Shortcuts are only supported on Windows.".to_string())
}

/// Best effort delayed delete on reboot for an already-exited helper file.
#[cfg(windows)]
pub fn schedule_delete_on_reboot(path: &Path) {
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_DELAY_UNTIL_REBOOT};
    if let Some(p) = path.to_str() {
        let w = wide(p);
        unsafe {
            MoveFileExW(w.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT);
        }
    }
}

#[cfg(not(windows))]
pub fn schedule_delete_on_reboot(_path: &Path) {}
