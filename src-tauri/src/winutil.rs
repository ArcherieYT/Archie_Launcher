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

const SHOW_EVENT_NAME: &str = "Local\\ArchieLauncherShowEvent";

/// Named auto-reset event used by a second launch to ask the running instance to restore its
/// window through Tauri's own APIs (keeping Tauri's visibility/suspend state in sync).
#[cfg(windows)]
pub fn create_show_event() -> isize {
    use windows_sys::Win32::System::Threading::CreateEventW;
    let name = wide(SHOW_EVENT_NAME);
    unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) as isize }
}

#[cfg(windows)]
pub fn signal_show_event() {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenEventW, SetEvent};
    const EVENT_MODIFY_STATE: u32 = 0x0002;
    let name = wide(SHOW_EVENT_NAME);
    unsafe {
        let h = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
        if !h.is_null() {
            SetEvent(h);
            CloseHandle(h);
        }
    }
}

#[cfg(windows)]
pub fn wait_show_event(handle: isize) {
    use windows_sys::Win32::System::Threading::WaitForSingleObject;
    const INFINITE: u32 = 0xFFFFFFFF;
    unsafe {
        WaitForSingleObject(handle as *mut std::ffi::c_void, INFINITE);
    }
}

#[cfg(not(windows))]
pub fn create_show_event() -> isize {
    0
}

#[cfg(not(windows))]
pub fn signal_show_event() {}

#[cfg(not(windows))]
pub fn wait_show_event(_handle: isize) {}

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

#[cfg(windows)]
#[repr(C)]
struct UnicodeStringPtr {
    length: u16,
    maximum_length: u16,
    buffer: *mut u16,
}

#[cfg(windows)]
#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationProcess(
        process_handle: *mut std::ffi::c_void,
        process_information_class: u32,
        process_information: *mut std::ffi::c_void,
        process_information_length: u32,
        return_length: *mut u32,
    ) -> i32;
}

#[cfg(windows)]
fn process_command_line(pid: u32) -> Option<String> {
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
    const PROCESS_COMMAND_LINE_INFORMATION: u32 = 60;
    const STATUS_INFO_LENGTH_MISMATCH: i32 = 0xC0000004u32 as i32;
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut needed: u32 = 0;
        let mut status = NtQueryInformationProcess(h, PROCESS_COMMAND_LINE_INFORMATION, std::ptr::null_mut(), 0, &mut needed);
        if status != STATUS_INFO_LENGTH_MISMATCH || needed == 0 {
            if status < 0 {
                // Some callers report the required length even on failure; try again if so.
                if needed == 0 {
                    CloseHandle(h);
                    return None;
                }
            }
        }
        let mut buf = vec![0u8; needed.max(2) as usize];
        status = NtQueryInformationProcess(
            h,
            PROCESS_COMMAND_LINE_INFORMATION,
            buf.as_mut_ptr() as *mut std::ffi::c_void,
            buf.len() as u32,
            &mut needed,
        );
        CloseHandle(h);
        if status < 0 {
            return None;
        }
        let us = &*(buf.as_ptr() as *const UnicodeStringPtr);
        if us.buffer.is_null() || us.length == 0 {
            return None;
        }
        let slice = std::slice::from_raw_parts(us.buffer, (us.length / 2) as usize);
        Some(String::from_utf16_lossy(slice))
    }
}

/// Kills leftover WebView2 processes from an earlier Archie Launcher process that died without
/// cleaning up (for example after being force-closed in Task Manager). Called only when this is
/// the single running launcher instance, so any matching WebView2 process is stale and would
/// otherwise leave the new window blank.
#[cfg(windows)]
pub fn kill_stale_webview_processes() -> usize {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

    let mut pids: Vec<u32> = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE || snap.is_null() {
            return 0;
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut pe) != 0 {
            loop {
                let name = String::from_utf16_lossy(&pe.szExeFile[..pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(pe.szExeFile.len())]);
                if name.eq_ignore_ascii_case("msedgewebview2.exe") {
                    pids.push(pe.th32ProcessID);
                }
                if Process32NextW(snap, &mut pe) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    let mut killed = 0;
    for pid in pids {
        let Some(cmd) = process_command_line(pid) else { continue };
        let low = cmd.to_lowercase();
        if low.contains("com.archie.launcher") || low.contains("webview-exe-name=archie-launcher.exe") {
            unsafe {
                let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
                if !h.is_null() {
                    if TerminateProcess(h, 1) != 0 {
                        killed += 1;
                    }
                    CloseHandle(h);
                }
            }
        }
    }
    killed
}

#[cfg(not(windows))]
pub fn kill_stale_webview_processes() -> usize {
    0
}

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
