//! Zero-dependency Windows File Explorer `Space` Quick Look daemon.
//! Uses `WH_KEYBOARD_LL` + `GetMessageW` (~0% idle CPU) and only triggers when
//! File Explorer (`CabinetWClass` / `ExploreWClass` / Desktop) is focused and
//! no text edit box (such as rename or search) is active.

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::fs;
    use std::io;
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::atomic::{AtomicBool, Ordering};

    const WH_KEYBOARD_LL: i32 = 13;
    const WM_KEYDOWN: usize = 0x0100;
    const VK_SPACE: u32 = 0x20;
    const VK_CONTROL: i32 = 0x11;
    const VK_MENU: i32 = 0x12;
    const VK_SHIFT: i32 = 0x10;
    const VK_LWIN: i32 = 0x5B;
    const VK_RWIN: i32 = 0x5C;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    static TRIGGER_PENDING: AtomicBool = AtomicBool::new(false);

    #[repr(C)]
    struct KbdLlHookStruct {
        vk_code: u32,
        scan_code: u32,
        flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Point {
        x: i32,
        y: i32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct Msg {
        hwnd: *mut c_void,
        message: u32,
        w_param: usize,
        l_param: isize,
        time: u32,
        pt: Point,
        l_private: u32,
    }

    type HookProc = unsafe extern "system" fn(i32, usize, isize) -> isize;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn SetWindowsHookExW(id_hook: i32, lpfn: HookProc, hmod: *mut c_void, dw_thread_id: u32) -> *mut c_void;
        fn UnhookWindowsHookEx(hhk: *mut c_void) -> i32;
        fn CallNextHookEx(hhk: *mut c_void, n_code: i32, w_param: usize, l_param: isize) -> isize;
        fn GetMessageW(lp_msg: *mut Msg, hwnd: *mut c_void, min: u32, max: u32) -> i32;
        fn PostThreadMessageW(id_thread: u32, msg: u32, w_param: usize, l_param: isize) -> i32;
        fn GetForegroundWindow() -> *mut c_void;
        fn GetClassNameW(hwnd: *mut c_void, lp_class_name: *mut u16, n_max_count: i32) -> i32;
        fn GetKeyState(n_virt_key: i32) -> i16;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FreeConsole() -> i32;
        fn GetCurrentThreadId() -> u32;
    }

    static MAIN_THREAD_ID: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    const WM_APP_QUICKLOOK: u32 = 0x8001;

    fn get_window_class(hwnd: *mut c_void) -> String {
        if hwnd.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 128];
        let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
        if len <= 0 {
            return String::new();
        }
        String::from_utf16_lossy(&buf[..len as usize])
    }

    fn is_explorer_foreground() -> bool {
        let fg = unsafe { GetForegroundWindow() };
        let cls = get_window_class(fg);
        matches!(
            cls.as_str(),
            "CabinetWClass" | "ExploreWClass" | "Progman" | "WorkerW"
        )
    }

    fn modifier_down() -> bool {
        unsafe {
            (GetKeyState(VK_CONTROL) as u16 & 0x8000) != 0
                || (GetKeyState(VK_MENU) as u16 & 0x8000) != 0
                || (GetKeyState(VK_SHIFT) as u16 & 0x8000) != 0
                || (GetKeyState(VK_LWIN) as u16 & 0x8000) != 0
                || (GetKeyState(VK_RWIN) as u16 & 0x8000) != 0
        }
    }

    unsafe extern "system" fn kb_hook(n_code: i32, w_param: usize, l_param: isize) -> isize {
        if n_code >= 0 && w_param == WM_KEYDOWN {
            let kb = unsafe { &*(l_param as *const KbdLlHookStruct) };
            if kb.vk_code == VK_SPACE && !modifier_down() && is_explorer_foreground() {
                if !TRIGGER_PENDING.swap(true, Ordering::SeqCst) {
                    let tid = MAIN_THREAD_ID.load(Ordering::Relaxed);
                    if tid != 0 {
                        unsafe {
                            PostThreadMessageW(tid, WM_APP_QUICKLOOK, 0, 0);
                        }
                    }
                }
            }
        }
        unsafe { CallNextHookEx(std::ptr::null_mut(), n_code, w_param, l_param) }
    }

    /// Queries the active File Explorer window for its currently selected item without
    /// modifying the clipboard.
    fn get_explorer_selected_file() -> Option<PathBuf> {
        use std::os::windows::process::CommandExt;
        let script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$sh = New-Object -ComObject Shell.Application
foreach ($w in $sh.Windows()) {
    if ($w.HWND -eq [int64]$env:LF_FG_HWND) {
        $sel = $w.Document.SelectedItems()
        if ($sel -and $sel.Count -gt 0) {
            [Console]::Out.WriteLine($sel.Item(0).Path)
            exit 0
        }
    }
}
"#;
        let fg = unsafe { GetForegroundWindow() } as isize;
        let out = Command::new("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command",
                script,
            ])
            .env("LF_FG_HWND", fg.to_string())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        let line = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim())
            .find(|l| !l.is_empty())?
            .to_string();
        let path = PathBuf::from(line);
        if path.exists() { Some(path) } else { None }
    }

    pub fn run_quicklook_daemon(silent: bool) -> io::Result<()> {
        if silent {
            unsafe {
                FreeConsole();
            }
        }
        let exe = std::env::current_exe()?;
        let tid = unsafe { GetCurrentThreadId() };
        MAIN_THREAD_ID.store(tid, Ordering::Relaxed);

        let hook = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, kb_hook, std::ptr::null_mut(), 0) };
        if hook.is_null() {
            return Err(io::Error::last_os_error());
        }

        let mut msg = Msg::default();
        loop {
            let ret = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
            if ret <= 0 {
                break;
            }
            if msg.message == WM_APP_QUICKLOOK {
                if let Some(path) = get_explorer_selected_file() {
                    let _ = Command::new(&exe).arg("--quicklook").arg(path).spawn();
                }
                TRIGGER_PENDING.store(false, Ordering::SeqCst);
            }
        }

        unsafe {
            UnhookWindowsHookEx(hook);
        }
        Ok(())
    }

    pub fn startup_script_path() -> io::Result<PathBuf> {
        let appdata = std::env::var_os("APPDATA")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA not set"))?;
        Ok(PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup")
            .join("litefiles-quicklook.vbs"))
    }

    pub fn is_quicklook_startup_installed() -> bool {
        startup_script_path().map_or(false, |p| p.exists())
    }

    pub fn install_startup_quicklook() -> io::Result<PathBuf> {
        let exe = std::env::current_exe()?;
        let script = startup_script_path()?;
        if let Some(parent) = script.parent() {
            fs::create_dir_all(parent)?;
        }
        let exe_escaped = exe.display().to_string().replace('"', "\"\"");
        let vbs = format!(
            "CreateObject(\"WScript.Shell\").Run \"\"\"{exe_escaped}\"\" --quicklook-daemon\", 0, False\r\n"
        );
        fs::write(&script, vbs)?;
        // Also start it immediately for this session
        let _ = Command::new(&exe).arg("--quicklook-daemon").spawn();
        Ok(script)
    }

    pub fn uninstall_startup_quicklook() -> io::Result<bool> {
        let script = startup_script_path()?;
        if script.exists() {
            fs::remove_file(&script)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

#[cfg(windows)]
pub use imp::{
    install_startup_quicklook, is_quicklook_startup_installed, run_quicklook_daemon,
    uninstall_startup_quicklook,
};

#[cfg(not(windows))]
pub fn run_quicklook_daemon(_silent: bool) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "File Explorer Quick Look daemon requires Windows 11.",
    ))
}

#[cfg(not(windows))]
pub fn is_quicklook_startup_installed() -> bool {
    false
}

#[cfg(not(windows))]
pub fn install_startup_quicklook() -> std::io::Result<std::path::PathBuf> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "Startup Quick Look installer requires Windows 11.",
    ))
}

#[cfg(not(windows))]
pub fn uninstall_startup_quicklook() -> std::io::Result<bool> {
    Ok(false)
}
