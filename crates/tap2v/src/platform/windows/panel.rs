use super::*;
use windows_sys::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint, MonitorFromWindow,
};

pub(super) const CLASS: &str = "Tap2VClipEvents";
const MESSAGE: usize = 0x32565054;

thread_local! {
    static PLACEMENT:RefCell<String>=const{RefCell::new(String::new())};
    static SAVED:Cell<Option<[i32;4]>>=const{Cell::new(None)};
    static NOTE:Cell<HWND>=const{Cell::new(null_mut())};
    pub(super) static TASKBAR:Cell<u32>=const{Cell::new(0)};
}

pub(crate) fn forward(args: &[String]) -> bool {
    let name = wide(CLASS);
    unsafe {
        let sink = FindWindowW(name.as_ptr(), name.as_ptr());
        if sink.is_null() {
            return false;
        }
        if args.iter().any(|s| s == "--background") {
            return true;
        }
        let text = args
            .iter()
            .find(|s| tap2v_core::item_from_link(s).is_some())
            .map_or("show", String::as_str);
        let msg = COPYDATASTRUCT {
            dwData: MESSAGE,
            cbData: text.len() as u32,
            lpData: text.as_ptr().cast_mut().cast(),
        };
        let mut pid = 0;
        GetWindowThreadProcessId(sink, &mut pid);
        if pid != 0 {
            AllowSetForegroundWindow(pid);
        }
        let mut delivered = 0;
        SendMessageTimeoutW(
            sink,
            WM_COPYDATA,
            0,
            (&msg as *const COPYDATASTRUCT) as isize,
            SMTO_ABORTIFHUNG,
            900,
            &mut delivered,
        ) != 0
            && delivered == 1
    }
}
pub(super) unsafe fn receive(lp: LPARAM) -> LRESULT {
    let Some(msg) = (unsafe { (lp as *const COPYDATASTRUCT).as_ref() }) else {
        return 0;
    };
    if msg.dwData != MESSAGE || msg.lpData.is_null() || !(1..=64).contains(&msg.cbData) {
        return 0;
    }
    let bytes = unsafe { slice::from_raw_parts(msg.lpData.cast::<u8>(), msg.cbData as usize) };
    if let Ok(s) = std::str::from_utf8(bytes)
        && (s == "show" || tap2v_core::item_from_link(s).is_some())
    {
        super::post(s);
        return 1;
    }
    0
}

pub(super) fn lookup(title: &str) -> HWND {
    let wide = wide(title);
    let mut previous = null_mut();
    unsafe {
        loop {
            previous = FindWindowExW(null_mut(), previous, null(), wide.as_ptr());
            if previous.is_null() {
                return previous;
            }
            let mut pid = 0;
            GetWindowThreadProcessId(previous, &mut pid);
            if pid == std::process::id() {
                return previous;
            }
        }
    }
}

unsafe extern "system" fn observe(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    id: usize,
    _: usize,
) -> LRESULT {
    unsafe {
        match msg {
            WM_ACTIVATE if wp & 65535 == WA_INACTIVE as usize && !PIN.get() && !TEST.get() => {
                let mut pid = 0;
                if lp != 0 {
                    GetWindowThreadProcessId(lp as HWND, &mut pid);
                }
                if pid != std::process::id() {
                    super::post("blur");
                }
            }
            WM_EXITSIZEMOVE if !TEST.get() => {
                let mut r = RECT::default();
                if GetWindowRect(hwnd, &mut r) != 0 {
                    let frame = [r.left, r.top, r.right - r.left, r.bottom - r.top];
                    SAVED.set(Some(frame));
                    super::post(format!("frame:{}", json!(frame)));
                }
            }
            WM_NCDESTROY => {
                RemoveWindowSubclass(hwnd, Some(observe), id);
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

pub(super) fn configure(value: &Value, first: bool) {
    PLACEMENT
        .with(|p| *p.borrow_mut() = value["placement"].as_str().unwrap_or("remember").to_owned());
    unsafe {
        if first {
            SAVED.set(serde_json::from_value(value["frame"].clone()).ok());
            TASKBAR.set(RegisterWindowMessageW(wide("TaskbarCreated").as_ptr()));
            SetWindowSubclass(PANEL.get(), Some(observe), 1, 0);
        }
        SetWindowPos(
            PANEL.get(),
            if PIN.get() {
                HWND_TOPMOST
            } else {
                HWND_NOTOPMOST
            },
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
}

pub(super) fn float(title: &str) -> bool {
    let note = lookup(title);
    if note.is_null() {
        return false;
    }
    NOTE.set(note);
    unsafe {
        SetWindowPos(
            note,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        ) != 0
    }
}
pub(super) fn note_visible() -> bool {
    unsafe { IsWindowVisible(NOTE.get()) != 0 }
}

pub(super) fn show() {
    let hwnd = PANEL.get();
    if hwnd.is_null() {
        return;
    }
    let how = PLACEMENT.with(|p| p.borrow().clone());
    unsafe {
        let mut r = RECT::default();
        GetWindowRect(hwnd, &mut r);
        let (mut w, mut h) = (r.right - r.left, r.bottom - r.top);
        let (mut x, mut y) = (r.left, r.top);
        let mut cursor = POINT::default();
        GetCursorPos(&mut cursor);
        if how == "menu" {
            let id = NOTIFYICONIDENTIFIER {
                cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32,
                hWnd: SINK.get(),
                uID: 1,
                ..Default::default()
            };
            let mut tray = RECT::default();
            if Shell_NotifyIconGetRect(&id, &mut tray) >= 0 {
                cursor = POINT {
                    x: tray.left,
                    y: tray.top,
                };
            }
        }
        let monitor = if how == "remember" {
            if let Some([sx, sy, sw, sh]) = SAVED.get() {
                x = sx;
                y = sy;
                w = sw.clamp(360, 16384);
                h = sh.clamp(336, 16384);
                MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST)
            } else {
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)
            }
        } else {
            MonitorFromPoint(cursor, MONITOR_DEFAULTTONEAREST)
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) != 0 {
            let a = info.rcWork;
            w = w.min(a.right - a.left);
            h = h.min(a.bottom - a.top);
            if how == "center" {
                x = a.left + (a.right - a.left - w) / 2;
                y = a.top + (a.bottom - a.top - h) / 2;
            } else if matches!(how.as_str(), "menu" | "cursor") {
                x = cursor.x - 24;
                y = if how == "menu" {
                    cursor.y - h - 8
                } else {
                    cursor.y + 8
                };
            }
            x = x.clamp(a.left, a.right - w);
            y = y.clamp(a.top, a.bottom - h);
            SetWindowPos(hwnd, null_mut(), x, y, w, h, SWP_NOACTIVATE | SWP_NOZORDER);
        }
        ShowWindow(hwnd, SW_SHOW);
        SetForegroundWindow(hwnd);
    }
}

pub(super) fn register_links() -> Result<bool> {
    if TEST.get() {
        return Ok(false);
    }
    let command = format!("\"{}\" \"%1\"", std::env::current_exe()?.display());
    let path = r"Software\Classes\tap2v";
    for (p, name, value) in [
        (path.into(), "", "URL:Tap2V"),
        (path.into(), "URL Protocol", ""),
        (format!(r"{path}\shell\open\command"), "", command.as_str()),
    ] {
        let mut key = null_mut();
        let v = wide(value);
        unsafe {
            ensure!(
                RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    wide(&p).as_ptr(),
                    0,
                    null(),
                    0,
                    KEY_SET_VALUE,
                    null(),
                    &mut key,
                    null_mut()
                ) == ERROR_SUCCESS,
                "unable to register protocol"
            );
            let status = RegSetValueExW(
                key,
                wide(name).as_ptr(),
                0,
                REG_SZ,
                v.as_ptr().cast(),
                (v.len() * 2) as u32,
            );
            RegCloseKey(key);
            ensure!(status == ERROR_SUCCESS, "unable to register link handler");
        }
    }
    Ok(true)
}
