//! Zero-dependency Windows global hotkey support for `Win+A`.
//! Uses direct Win32 `RegisterHotKey` + `GetMessageW` FFI so no extra crates are needed.

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::fs;
    use std::io;
    use std::path::PathBuf;
    use std::process::Command;

    const MOD_WIN: u32 = 0x0008;
    const MOD_NOREPEAT: u32 = 0x4000;
    const WM_HOTKEY: u32 = 0x0312;
    const VK_A: u32 = 0x41;
    const HOTKEY_ID: i32 = 1;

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

    #[link(name = "user32")]
    unsafe extern "system" {
        fn RegisterHotKey(hwnd: *mut c_void, id: i32, fs_modifiers: u32, vk: u32) -> i32;
        fn UnregisterHotKey(hwnd: *mut c_void, id: i32) -> i32;
        fn GetMessageW(
            lp_msg: *mut Msg,
            hwnd: *mut c_void,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn FreeConsole() -> i32;
    }

    pub fn run_hotkey_daemon(silent: bool) -> io::Result<()> {
        if silent {
            // SAFETY: Detaching from the console window keeps the background listener invisible.
            unsafe {
                FreeConsole();
            }
        }

        let exe = std::env::current_exe()?;

        // SAFETY: Passing NULL hwnd registers a thread-local hotkey delivered to GetMessageW.
        let ok = unsafe { RegisterHotKey(std::ptr::null_mut(), HOTKEY_ID, MOD_WIN | MOD_NOREPEAT, VK_A) };
        if ok == 0 {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                "Could not register Win+A (Windows reserves Win+A for Quick Settings by default). \
                 See README.md for the AutoHotkey / PowerToys override option.",
            ));
        }

        if !silent {
            println!("litefiles hotkey daemon active: press Win+A to open litefiles (Ctrl+C to stop).");
        }

        let mut msg = Msg::default();
        loop {
            // SAFETY: `msg` is a valid mutable stack allocation matching Win32 MSG layout.
            let ret = unsafe { GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) };
            if ret <= 0 {
                break;
            }
            if msg.message == WM_HOTKEY && msg.w_param == HOTKEY_ID as usize {
                // Launch in Windows Terminal if present, otherwise spawn litefiles directly.
                let wt = Command::new("wt.exe")
                    .arg("--")
                    .arg(&exe)
                    .spawn();
                if wt.is_err() {
                    let _ = Command::new(&exe).spawn();
                }
            }
        }

        // SAFETY: Matches the successful RegisterHotKey call above on the same thread.
        unsafe {
            UnregisterHotKey(std::ptr::null_mut(), HOTKEY_ID);
        }
        Ok(())
    }

    fn startup_script_path() -> io::Result<PathBuf> {
        let appdata = std::env::var_os("APPDATA")
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA not set"))?;
        Ok(PathBuf::from(appdata)
            .join("Microsoft")
            .join("Windows")
            .join("Start Menu")
            .join("Programs")
            .join("Startup")
            .join("litefiles-hotkey.vbs"))
    }

    pub fn install_startup_hotkey() -> io::Result<PathBuf> {
        let exe = std::env::current_exe()?;
        let script = startup_script_path()?;
        if let Some(parent) = script.parent() {
            fs::create_dir_all(parent)?;
        }
        let exe_escaped = exe.display().to_string().replace('"', "\"\"");
        let vbs = format!(
            "CreateObject(\"WScript.Shell\").Run \"\"\"{exe_escaped}\"\" --hotkey-silent\", 0, False\r\n"
        );
        fs::write(&script, vbs)?;
        Ok(script)
    }

    pub fn uninstall_startup_hotkey() -> io::Result<bool> {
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
pub use imp::{install_startup_hotkey, run_hotkey_daemon, uninstall_startup_hotkey};

#[cfg(not(windows))]
pub fn run_hotkey_daemon(_silent: bool) -> std::io::Result<()> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "The Win+A global hotkey daemon is only supported on Windows.",
    ))
}

#[cfg(not(windows))]
pub fn install_startup_hotkey() -> std::io::Result<std::path::PathBuf> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "--install-hotkey is only supported on Windows.",
    ))
}

#[cfg(not(windows))]
pub fn uninstall_startup_hotkey() -> std::io::Result<bool> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "--uninstall-hotkey is only supported on Windows.",
    ))
}
