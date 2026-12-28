//! Windows clipboard, input, window, tray and global shortcut boundary.
use super::*;
mod formats;
mod image;
mod panel;
mod share;
pub(crate) use panel::forward;
use std::{
    cell::{Cell, RefCell},
    mem::size_of,
    ptr::{null, null_mut},
    slice,
    time::{Duration, Instant},
};
use tap2v_core::{FILE, Item, PNG, Representation, TEXT};
use windows_sys::Win32::{
    Foundation::*,
    System::{
        DataExchange::*, Diagnostics::Debug::MessageBeep, LibraryLoader::GetModuleHandleW,
        Memory::*, Registry::*, Threading::*,
    },
    UI::{Controls::Dialogs::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
};

const UNICODE: u32 = 13;
const HDROP: u32 = 15;
const DIB: u32 = 8;
const DIBV5: u32 = 17;
const TRAY: u32 = WM_APP + 42;
thread_local! {
    static PANEL:Cell<HWND>=const{Cell::new(null_mut())};
    static SINK:Cell<HWND>=const{Cell::new(null_mut())};
    static TARGET:Cell<(HWND,u32)>=const{Cell::new((null_mut(),0))};
    static REQUEST:Cell<Option<PasteRequest>>=const{Cell::new(None)};
    static CHANGED:Cell<i64>=const{Cell::new(0)};
    static TEST:Cell<bool>=const{Cell::new(false)};
    static ZH:Cell<bool>=const{Cell::new(false)};
    static PAUSED:Cell<bool>=const{Cell::new(false)};
    static PIN:Cell<bool>=const{Cell::new(false)};
    static MOCK:RefCell<Option<Capture>>=const{RefCell::new(None)};
    static KEYS:RefCell<[Option<(u32,u32)>;crate::ui::GLOBAL_KEYS]>=const{RefCell::new([None;crate::ui::GLOBAL_KEYS])};
}
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
fn string(buf: &[u16]) -> String {
    String::from_utf16_lossy(&buf[..buf.iter().position(|v| *v == 0).unwrap_or(buf.len())])
}
fn format_id(name: &str) -> u32 {
    unsafe { RegisterClipboardFormatW(wide(name).as_ptr()) }
}
fn format_name(id: u32) -> String {
    match id {
        UNICODE => TEXT.into(),
        HDROP => FILE.into(),
        DIB => "image/bmp-dib".into(),
        DIBV5 => "image/bmp-dibv5".into(),
        _ => {
            let mut buf = [0; 256];
            let n = unsafe { GetClipboardFormatNameW(id, buf.as_mut_ptr(), buf.len() as i32) };
            if n <= 0 {
                return format!("win32.{id}");
            }
            let name = string(&buf);
            match name.as_str() {
                "PNG" | "image/png" => PNG.into(),
                "JFIF" | "image/jpeg" => "public.jpeg".into(),
                "GIF" => "com.compuserve.gif".into(),
                "image/svg+xml" => "public.svg-image".into(),
                "Portable Document Format" => "com.adobe.pdf".into(),
                "HTML Format" => "public.html".into(),
                "Rich Text Format" => "public.rtf".into(),
                "UniformResourceLocatorW" => "public.url".into(),
                "ExcludeClipboardContentFromMonitorProcessing"
                | "org.nspasteboard.ConcealedType" => "app.tap2v.private".into(),
                _ => name,
            }
        }
    }
}
fn id_for(t: &str) -> Option<u32> {
    Some(match t {
        "image/bmp-dib" => DIB,
        "image/bmp-dibv5" => DIBV5,
        PNG | "image/png" => format_id("PNG"),
        "public.jpeg" | "image/jpeg" => format_id("JFIF"),
        "com.compuserve.gif" | "image/gif" => format_id("GIF"),
        "public.svg-image" | "image/svg+xml" => format_id("image/svg+xml"),
        "public.webp" | "org.webmproject.webp" | "image/webp" => format_id("image/webp"),
        "public.html" | "text/html" => format_id("HTML Format"),
        "public.rtf" | "text/rtf" => format_id("Rich Text Format"),
        "com.adobe.pdf" | "application/pdf" => format_id("Portable Document Format"),
        "public.url" => format_id("UniformResourceLocatorW"),
        "org.nspasteboard.ConcealedType" | "app.tap2v.private" => {
            format_id("ExcludeClipboardContentFromMonitorProcessing")
        }
        _ => return None,
    })
}
struct Clipboard;
impl Clipboard {
    fn open() -> Result<Self> {
        for _ in 0..3 {
            if unsafe { OpenClipboard(SINK.get()) } != 0 {
                return Ok(Self);
            }
            std::thread::yield_now();
        }
        anyhow::bail!("clipboard locked")
    }
}
impl Drop for Clipboard {
    fn drop(&mut self) {
        unsafe {
            CloseClipboard();
        }
    }
}
fn owner_pid(window: HWND) -> u32 {
    let mut pid = 0;
    if !window.is_null() {
        unsafe {
            GetWindowThreadProcessId(window, &mut pid);
        }
    }
    pid
}
/// Coalesce interactive updates into a normal WM_PAINT. Never invalidate
/// the desktop (a null HWND) or repaint a hidden clipboard manager.
pub(crate) fn request_repaint() -> bool {
    let panel = PANEL.get();
    unsafe {
        !panel.is_null()
            && owner_pid(panel) == GetCurrentProcessId()
            && IsWindowVisible(panel) != 0
            && IsIconic(panel) == 0
            && windows_sys::Win32::Graphics::Gdi::InvalidateRect(panel, null(), 0) != 0
    }
}
fn source(pid: u32) -> (String, String) {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return (String::new(), String::new());
        }
        let mut b = vec![0; 32768];
        let mut n = b.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, b.as_mut_ptr(), &mut n);
        CloseHandle(process);
        let full = if ok != 0 { string(&b) } else { String::new() };
        let app = full.rsplit('\\').next().unwrap_or_default().to_owned();
        (app.clone(), app.trim_end_matches(".exe").to_owned())
    }
}
fn read_global(id: u32, remaining: usize) -> Result<Vec<u8>> {
    unsafe {
        let mem = GetClipboardData(id);
        if mem.is_null() {
            return Ok(vec![]);
        }
        let len = GlobalSize(mem);
        ensure!(len <= remaining, "oversize");
        let p = GlobalLock(mem);
        if p.is_null() {
            return Ok(vec![]);
        }
        let data = slice::from_raw_parts(p.cast::<u8>(), len).to_vec();
        GlobalUnlock(mem);
        Ok(data)
    }
}
fn read_header() -> Result<Header> {
    let _guard = Clipboard::open()?;
    let (source, app) = source(owner_pid(unsafe { GetClipboardOwner() }));
    let mut types = Vec::new();
    let mut id = 0;
    while types.len() < 256 {
        id = unsafe { EnumClipboardFormats(id) };
        if id == 0 {
            break;
        }
        let name = format_name(id);
        if matches!(
            name.as_str(),
            "CanIncludeInClipboardHistory" | "CanUploadToCloudClipboard"
        ) && read_global(id, 64)?.first() == Some(&0)
        {
            types.push("app.tap2v.private".into());
        }
        types.push(name);
    }
    Ok(Header {
        source,
        app,
        types,
        generation: unsafe { GetClipboardSequenceNumber() } as i64,
    })
}
fn capture(seq: i64, limit: usize) -> Result<Option<Capture>> {
    let header = read_header()?;
    if header.generation != seq || header.types.iter().any(|t| t == "app.tap2v.private") {
        return Ok(None);
    }
    let _guard = Clipboard::open()?;
    let mut item = Item::default();
    let mut remaining = if limit == 0 {
        tap2v_core::MAX_CAPTURE
    } else {
        limit.min(tap2v_core::MAX_CAPTURE)
    };
    unsafe {
        if i64::from(GetClipboardSequenceNumber()) != seq {
            return Ok(None);
        }
        if IsClipboardFormatAvailable(UNICODE) != 0 {
            let bytes = read_global(UNICODE, remaining)?;
            remaining -= bytes.len();
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_le_bytes([b[0], b[1]]))
                .collect();
            item.text = string(&units);
        }
        if IsClipboardFormatAvailable(HDROP) != 0 {
            let handle = GetClipboardData(HDROP);
            if !handle.is_null() {
                let count = DragQueryFileW(handle, u32::MAX, null_mut(), 0).min(8192);
                for i in 0..count {
                    let len = DragQueryFileW(handle, i, null_mut(), 0);
                    if len > 32767 {
                        continue;
                    }
                    let mut path = vec![0; len as usize + 1];
                    if DragQueryFileW(handle, i, path.as_mut_ptr(), len + 1) > 0 {
                        item.files.push(string(&path));
                    }
                }
            }
        }
        for t in &header.types {
            let Some(id) = id_for(t) else { continue };
            if id == DIB && header.types.iter().any(|v| v == "image/bmp-dibv5") {
                continue;
            }
            let data = read_global(id, remaining)?;
            if !data.is_empty() {
                remaining -= data.len();
                let data = formats::from_system(t, data);
                if item.text.is_empty() && t == "public.url" {
                    item.text = String::from_utf8_lossy(&data).into_owned();
                }
                item.formats.push(Representation {
                    uti: t.clone(),
                    data,
                });
            }
        }
    }
    drop(_guard);
    let mut c = Capture {
        source: header.source,
        app: header.app,
        items: vec![item],
    };
    // Most Win32 applications provide only CF_DIB(V5). Add a portable PNG for other devices.
    if c.kind() == tap2v_core::Kind::Image
        && !c.items[0].formats.iter().any(|r| r.uti == PNG)
        && let Ok(raw) = image::convert(&json!({"clip":c}))
        && let Ok(data) = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, raw)
        && data.len() <= remaining
    {
        c.items[0].formats.push(Representation {
            uti: PNG.into(),
            data,
        });
    }
    Ok((c.size() > 0).then_some(c))
}
fn set_data(id: u32, bytes: &[u8]) -> Result<()> {
    ensure!(!bytes.is_empty() && id != 0, "empty format");
    unsafe {
        let mem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes.len());
        ensure!(!mem.is_null(), "allocation failed");
        let dest = GlobalLock(mem);
        if dest.is_null() {
            GlobalFree(mem);
            anyhow::bail!("lock failed");
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dest.cast::<u8>(), bytes.len());
        GlobalUnlock(mem);
        if SetClipboardData(id, mem).is_null() {
            GlobalFree(mem);
            anyhow::bail!("clipboard write failed");
        }
    }
    Ok(())
}
fn encode_clip(c: &Capture) -> Result<Vec<(u32, Vec<u8>)>> {
    c.validate()?;
    let mut formats = Vec::new();
    let text = c
        .items
        .iter()
        .map(|s| s.text.as_str())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\r\n");
    if !text.is_empty() {
        formats.push((
            UNICODE,
            wide(&text).into_iter().flat_map(u16::to_le_bytes).collect(),
        ));
    }
    let mut paths = c.items.iter().flat_map(|i| i.files.iter()).peekable();
    if paths.peek().is_some() {
        // DROPFILES with 20-byte header and a double NUL-terminated UTF-16 path list.
        let mut data = vec![0; 20];
        data[0] = 20;
        data[16] = 1;
        for p in paths {
            data.extend(wide(p).into_iter().flat_map(u16::to_le_bytes));
        }
        data.extend([0u8, 0]);
        formats.push((HDROP, data));
    }
    let mut written = std::collections::HashSet::new();
    for r in c.items.iter().flat_map(|i| &i.formats) {
        if let Some(id) = id_for(&r.uti)
            && id != 0
            && !r.data.is_empty()
            && written.insert(id)
        {
            formats.push((id, formats::to_system(&r.uti, &r.data)?));
        }
    }
    if c.kind() == tap2v_core::Kind::Image
        && !written.contains(&format_id("PNG"))
        && let Ok(raw) = image::convert(&json!({"clip":c}))
        && let Ok(data) = base64::Engine::decode(&base64::engine::general_purpose::STANDARD, raw)
    {
        formats.push((format_id("PNG"), data));
    }
    ensure!(!formats.is_empty(), "unsupported clipboard format");
    Ok(formats)
}
fn write_clip(clip: Option<Capture>) -> Result<i64> {
    if TEST.get() {
        MOCK.with(|m| *m.borrow_mut() = clip);
        CHANGED.set(CHANGED.get() + 1);
        return Ok(CHANGED.get());
    }
    // Image conversion can fail or take time. Finish it before taking the
    // clipboard lock, and never clear the user's board for an unknown format.
    let formats = clip
        .as_ref()
        .map(encode_clip)
        .transpose()?
        .unwrap_or_default();
    let _guard = Clipboard::open()?;
    unsafe { ensure!(EmptyClipboard() != 0, "clipboard busy") }
    for (id, data) in formats {
        set_data(id, &data)?;
    }
    drop(_guard);
    let seq = unsafe { GetClipboardSequenceNumber() } as i64;
    CHANGED.set(seq);
    Ok(seq)
}
pub(super) fn generation() -> i64 {
    CHANGED.get()
}
pub(super) fn event() -> Option<String> {
    // A different input queue can process SetForegroundWindow asynchronously.
    // The panel's ordinary event tick retries without blocking its UI thread.
    let request = REQUEST.get()?;
    let (target, pid) = request.target;
    let foreground = unsafe { GetForegroundWindow() };
    let generation = request.generation;
    let valid = !TEST.get()
        && TARGET.get() == request.target
        && still_target(target, pid)
        && generation == i64::from(unsafe { GetClipboardSequenceNumber() });
    let posted = match request.decision(Instant::now(), valid, foreground) {
        Delivery::Wait => return None,
        Delivery::Post => post_paste(request),
        Delivery::Cancel => false,
    };
    REQUEST.set(None);
    let event = if posted {
        "paste-posted"
    } else {
        "paste-cancelled"
    };
    Some(format!("{event}:{generation}"))
}
pub(super) fn cloud_dir() -> Option<PathBuf> {
    None
}

unsafe extern "system" fn handler(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_COPYDATA => panel::receive(lp),
            m if m != 0 && m == panel::TASKBAR.get() => {
                let _ = tray(true);
                0
            }
            WM_CLIPBOARDUPDATE => {
                CHANGED.set(GetClipboardSequenceNumber() as i64);
                super::tap2v_wake();
                0
            }
            WM_HOTKEY => {
                if let Some(name) = ["toggle", "pause", "plain", "clear"].get(wp) {
                    super::post(*name)
                }
                0
            }
            TRAY if lp as u32 == WM_LBUTTONUP => {
                super::post("toggle");
                0
            }
            TRAY if lp as u32 == WM_RBUTTONUP => {
                let menu = CreatePopupMenu();
                let labels = if ZH.get() {
                    [
                        "显示 Tap2V",
                        if PAUSED.get() {
                            "恢复监控"
                        } else {
                            "暂停监控"
                        },
                        "新建",
                        "剪贴板查看器",
                        "粘贴为纯文本",
                        "清空系统剪贴板",
                        "设置",
                        "退出",
                    ]
                } else {
                    [
                        "Show Tap2V",
                        if PAUSED.get() {
                            "Resume capture"
                        } else {
                            "Pause capture"
                        },
                        "New item",
                        "Clipboard inspector",
                        "Paste as plain text",
                        "Clear system clipboard",
                        "Settings",
                        "Quit",
                    ]
                };
                for (n, label) in labels.iter().enumerate() {
                    AppendMenuW(menu, MF_STRING, n + 1, wide(label).as_ptr());
                }
                let mut p = POINT::default();
                GetCursorPos(&mut p);
                SetForegroundWindow(hwnd);
                let choice = TrackPopupMenu(
                    menu,
                    TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    p.x,
                    p.y,
                    0,
                    hwnd,
                    null(),
                );
                DestroyMenu(menu);
                if choice > 0
                    && let Some(value) = [
                        "show",
                        "pause",
                        "new",
                        "inspector",
                        "plain",
                        "clear",
                        "settings",
                        "quit",
                    ]
                    .get(choice as usize - 1)
                {
                    super::post(*value)
                }
                0
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}
fn tray(add: bool) -> Result<()> {
    let mut info = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: SINK.get(),
        uID: 1,
        uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
        uCallbackMessage: TRAY,
        ..Default::default()
    };
    info.szTip[..6].copy_from_slice(&wide("Tap2V"));
    unsafe {
        info.hIcon = LoadIconW(GetModuleHandleW(null()), 101usize as *const u16);
        if info.hIcon.is_null() {
            info.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
        }
        ensure!(
            Shell_NotifyIconW(if add { NIM_ADD } else { NIM_DELETE }, &info) != 0,
            "tray unavailable"
        );
    }
    Ok(())
}
fn init(test: bool) -> Result<()> {
    TEST.set(test);
    unsafe {
        let hwnd = panel::lookup("Tap2V");
        PANEL.set(if hwnd.is_null() {
            GetActiveWindow()
        } else {
            hwnd
        });
        if test {
            return Ok(());
        }
        ensure!(!PANEL.get().is_null(), "missing window");
        let class = wide(panel::CLASS);
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(handler),
            lpszClassName: class.as_ptr(),
            hInstance: instance,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let sink = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        );
        ensure!(!sink.is_null(), "message window");
        SINK.set(sink);
        ensure!(AddClipboardFormatListener(sink) != 0, "clipboard listener");
        CHANGED.set(GetClipboardSequenceNumber() as i64);
        tray(true)?;
    }
    Ok(())
}
fn register(i: usize, key: &str) -> bool {
    if TEST.get() {
        return true;
    }
    if i >= crate::ui::GLOBAL_KEYS {
        return false;
    }
    let mut mods = MOD_NOREPEAT;
    let combo = key.to_lowercase().replace('+', "-");
    let mut tokens = combo.split('-').collect::<Vec<_>>();
    let key = tokens.pop().unwrap_or_default();
    for t in tokens {
        mods |= match t {
            "cmd" | "win" => MOD_WIN,
            "shift" => MOD_SHIFT,
            "ctrl" => MOD_CONTROL,
            "alt" => MOD_ALT,
            _ => return false,
        };
    }
    let vk = match key {
        "space" => VK_SPACE as u32,
        "return" => VK_RETURN as u32,
        "" => 0,
        s if s.len() == 1 && s.as_bytes()[0].is_ascii_alphanumeric() => {
            s.as_bytes()[0].to_ascii_uppercase() as u32
        }
        _ => return false,
    };
    if vk != 0 && mods == MOD_NOREPEAT {
        return false;
    }
    KEYS.with(|k| unsafe {
        let hwnd = SINK.get();
        let prev = k.borrow()[i];
        UnregisterHotKey(hwnd, i as i32);
        if vk != 0 && RegisterHotKey(hwnd, i as i32, mods, vk) == 0 {
            if let Some((m, v)) = prev {
                RegisterHotKey(hwnd, i as i32, m, v);
            }
            return false;
        }
        k.borrow_mut()[i] = (vk != 0).then_some((mods, vk));
        true
    })
}

fn remember() {
    unsafe {
        let front = GetForegroundWindow();
        let pid = owner_pid(front);
        if !TEST.get() && pid != 0 && pid != GetCurrentProcessId() {
            TARGET.set((front, pid));
        }
    }
}
fn still_target(target: HWND, pid: u32) -> bool {
    // A window handle can be recycled between opening the history and
    // selecting a clip. Never deliver a request to a different process.
    pid != 0 && owner_pid(target) == pid && unsafe { IsWindow(target) } != 0
}
#[derive(Clone, Copy)]
struct PasteRequest {
    generation: i64,
    target: (HWND, u32),
    deadline: Instant,
}

#[derive(Debug, PartialEq, Eq)]
enum Delivery {
    Wait,
    Post,
    Cancel,
}

impl PasteRequest {
    fn decision(self, now: Instant, valid: bool, front: HWND) -> Delivery {
        if !valid || now >= self.deadline {
            Delivery::Cancel
        } else if front == self.target.0 {
            Delivery::Post
        } else if front.is_null() || front == PANEL.get() {
            Delivery::Wait
        } else {
            Delivery::Cancel
        }
    }
}
fn paste(generation: i64) -> bool {
    let request = PasteRequest {
        generation,
        target: TARGET.get(),
        deadline: Instant::now() + Duration::from_millis(24),
    };
    if TEST.get() || generation != i64::from(unsafe { GetClipboardSequenceNumber() }) {
        return false;
    }
    unsafe {
        let (target, pid) = request.target;
        if request.decision(
            Instant::now(),
            still_target(target, pid),
            GetForegroundWindow(),
        ) == Delivery::Cancel
        {
            return false;
        }
        if !PIN.get() {
            ShowWindow(PANEL.get(), SW_HIDE);
        }
        match request.decision(Instant::now(), true, GetForegroundWindow()) {
            Delivery::Cancel => return false,
            Delivery::Wait => {
                SetForegroundWindow(target);
            }
            Delivery::Post => {}
        }
        REQUEST.set(Some(request));
        super::tap2v_wake();
        true
    }
}
fn post_paste(request: PasteRequest) -> bool {
    unsafe {
        let (target, pid) = request.target;
        if !still_target(target, pid)
            || request.generation != i64::from(GetClipboardSequenceNumber())
            || request.decision(Instant::now(), true, GetForegroundWindow()) != Delivery::Post
        {
            return false;
        }
        let keyboard = |key: u16, up: bool| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    dwFlags: if up { KEYEVENTF_KEYUP } else { 0 },
                    ..Default::default()
                },
            },
        };
        let input = [
            keyboard(VK_CONTROL, false),
            keyboard(0x56, false),
            keyboard(0x56, true),
            keyboard(VK_CONTROL, true),
        ];
        SendInput(4, input.as_ptr(), size_of::<INPUT>() as i32) == 4
    }
}
fn login(enabled: Option<bool>) -> Result<bool> {
    if TEST.get() {
        return Ok(false);
    }
    unsafe {
        let mut key = null_mut();
        let access = if enabled.is_some() {
            KEY_QUERY_VALUE | KEY_SET_VALUE
        } else {
            KEY_QUERY_VALUE
        };
        let name = wide("Tap2V");
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            wide("Software\\Microsoft\\Windows\\CurrentVersion\\Run").as_ptr(),
            0,
            access,
            &mut key,
        ) != ERROR_SUCCESS
        {
            return Ok(false);
        }
        if let Some(flag) = enabled {
            if flag {
                let command = wide(&format!(
                    "\"{}\" --background",
                    std::env::current_exe()?.display()
                ));
                RegSetValueExW(
                    key,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    command.as_ptr().cast(),
                    (command.len() * 2) as u32,
                );
            } else {
                RegDeleteValueW(key, name.as_ptr());
            }
        }
        let exists = RegQueryValueExW(
            key,
            name.as_ptr(),
            null(),
            null_mut(),
            null_mut(),
            null_mut(),
        ) == ERROR_SUCCESS;
        RegCloseKey(key);
        Ok(exists)
    }
}
fn choose_folder() -> Option<String> {
    use ::windows::Win32::{
        Foundation::HWND as WindowHandle,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree},
        UI::Shell::{
            FOS_FORCEFILESYSTEM, FOS_NOCHANGEDIR, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog,
            SIGDN_FILESYSPATH,
        },
    };
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        dialog
            .SetOptions(
                dialog.GetOptions().ok()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR,
            )
            .ok()?;
        dialog.Show(Some(WindowHandle(PANEL.get()))).ok()?;
        let name = dialog
            .GetResult()
            .ok()?
            .GetDisplayName(SIGDN_FILESYSPATH)
            .ok()?;
        let path = name.to_string().ok();
        CoTaskMemFree(Some(name.0.cast()));
        path
    }
}
fn choose(save: bool, name: &str) -> Option<String> {
    let mut output = vec![0u16; 32768];
    let name = wide(name);
    if save && name.len() < output.len() {
        output[..name.len()].copy_from_slice(&name);
    }
    let mut args = OPENFILENAMEW {
        lStructSize: size_of::<OPENFILENAMEW>() as u32,
        hwndOwner: PANEL.get(),
        lpstrFile: output.as_mut_ptr(),
        nMaxFile: output.len() as u32,
        Flags: OFN_EXPLORER
            | OFN_NOCHANGEDIR
            | if save {
                OFN_OVERWRITEPROMPT
            } else {
                OFN_FILEMUSTEXIST
            },
        ..Default::default()
    };
    let ok = unsafe {
        if save {
            GetSaveFileNameW(&mut args)
        } else {
            GetOpenFileNameW(&mut args)
        }
    };
    (ok != 0).then(|| string(&output))
}
fn launch(url: &str) -> bool {
    unsafe {
        (ShellExecuteW(
            PANEL.get(),
            wide("open").as_ptr(),
            wide(url).as_ptr(),
            null(),
            null(),
            SW_SHOW,
        ) as isize)
            > 32
    }
}
pub(super) fn call(op: &str, raw: &str) -> Result<String> {
    let v: Value = serde_json::from_str(raw)?;
    let ret = match op {
        "init" | "config" => {
            if op == "init" {
                init(v["testing"] == true)?;
            }
            let pin = v["pinned"] == true;
            PIN.set(pin);
            ZH.set(v["zh"] == true);
            PAUSED.set(v["paused"] == true);
            panel::configure(&v, op == "init");
            json!(true)
        }
        "header" if TEST.get() => MOCK.with(|m| {
            json!(m.borrow().as_ref().map(|c| Header {
                generation: CHANGED.get(),
                ..c.header()
            }))
        }),
        "header" => json!(read_header()?),
        "read" if TEST.get() => MOCK.with(|m| {
            if v["generation"] == CHANGED.get() {
                json!(*m.borrow())
            } else {
                Value::Null
            }
        }),
        "read" => json!(capture(
            v["generation"].as_i64().unwrap_or(-1),
            v["max"].as_u64().unwrap_or(0) as usize
        )?),
        "edit-image" => json!(image::convert(&v)?),
        "clear" => json!(write_clip(None)?),
        "write" => json!(write_clip(Some(serde_json::from_str(raw)?))?),
        "hotkey" => json!(register(
            v["id"].as_u64().unwrap_or(9) as usize,
            v["key"].as_str().unwrap_or("")
        )),
        "remember" => {
            remember();
            json!(true)
        }
        "show" => {
            remember();
            panel::show();
            json!(true)
        }
        "float" => json!(panel::float(v["title"].as_str().context("window title")?)),
        "note-visible" => json!(panel::note_visible()),
        "register-links" => json!(panel::register_links()?),
        "hide" => {
            unsafe {
                ShowWindow(PANEL.get(), SW_HIDE);
            }
            json!(true)
        }
        "visible" => json!(unsafe { IsWindowVisible(PANEL.get()) != 0 }),
        "paste-app" => {
            let (target, pid) = TARGET.get();
            json!(if !TEST.get() && still_target(target, pid) {
                source(pid).1
            } else {
                String::new()
            })
        }
        "paste" => json!(paste(v["generation"].as_i64().unwrap_or(-1))),
        "trusted" => json!(true),
        "login" => json!(login(v["enabled"].as_bool())?),
        "share" => json!(!TEST.get() && share::show(serde_json::from_value(v)?)?),
        "choose" if TEST.get() => Value::Null,
        "choose" if v["directory"] == true => json!(choose_folder()),
        "choose" if v["application"] == true => json!(choose(false, "").and_then(|p| {
            let file = std::path::Path::new(&p).file_name()?.to_str()?;
            file.to_ascii_lowercase()
                .ends_with(".exe")
                .then(|| file.to_owned())
        })),
        "choose" => json!(choose(v["save"] == true, v["name"].as_str().unwrap_or(""))),
        "open-url" => {
            let s = v["url"].as_str().context("url")?;
            ensure!(
                s.starts_with("https://") || s.starts_with("http://"),
                "unsafe url"
            );
            json!(launch(s))
        }
        "reveal" => {
            let file = PathBuf::from(v["path"].as_str().context("path")?);
            let dir = file.parent().context("parent")?;
            ensure!(dir.is_absolute(), "invalid path");
            json!(launch(&dir.to_string_lossy()))
        }
        "notify" => {
            unsafe {
                MessageBeep(MB_OK);
            }
            json!(true)
        }
        "shutdown" => {
            if !TEST.get() {
                share::clear();
                let _ = tray(false);
                unsafe {
                    let hwnd = SINK.get();
                    RemoveClipboardFormatListener(hwnd);
                    for i in 0..crate::ui::GLOBAL_KEYS as i32 {
                        UnregisterHotKey(hwnd, i);
                    }
                    DestroyWindow(hwnd);
                }
            }
            json!(true)
        }
        _ => Value::Null,
    };
    Ok(serde_json::to_string(&ret)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn prepare_multiple_files_and_reject_unsupported_before_clearing() -> Result<()> {
        let mut mixed = Capture::text("树");
        mixed.items[0].files = vec![r"C:\One\a.txt".into(), r"D:\Two\二.txt".into()];
        let data = encode_clip(&mixed)?;
        assert_eq!(data[0].0, UNICODE);
        assert_eq!(data[1].0, HDROP);
        let paths: Vec<u16> = data[1].1[20..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|b| u16::from_le_bytes([b[0], b[1]]))
            .collect();
        assert_eq!(
            String::from_utf16(&paths)?,
            "C:\\One\\a.txt\0D:\\Two\\二.txt\0\0"
        );
        let mut unknown = Capture::image(vec![7, 9]);
        unknown.items[0].formats[0].uti = "org.example.unsupported".into();
        assert!(encode_clip(&unknown).is_err());
        Ok(())
    }
    #[test]
    fn paste_waits_only_during_activation_and_before_its_deadline() {
        let now = Instant::now();
        let target = std::ptr::without_provenance_mut(100);
        let request = PasteRequest {
            generation: 42,
            target: (target, 7),
            deadline: now + Duration::from_millis(24),
        };
        assert_eq!(request.decision(now, true, null_mut()), Delivery::Wait);
        assert_eq!(request.decision(now, true, target), Delivery::Post);
        assert_eq!(
            request.decision(now, true, std::ptr::without_provenance_mut(101)),
            Delivery::Cancel
        );
        assert_eq!(request.decision(now, false, target), Delivery::Cancel);
        assert_eq!(
            request.decision(request.deadline, true, target),
            Delivery::Cancel
        );
    }
    #[test]
    fn invalid_and_reassigned_targets_are_rejected() {
        assert!(!still_target(null_mut(), 0));
        let desktop = unsafe { GetDesktopWindow() };
        let id = owner_pid(desktop);
        assert_ne!(id, 0);
        assert!(still_target(desktop, id));
        assert!(!still_target(desktop, id.wrapping_add(1)));
    }
    #[test]
    fn repaint_requires_a_panel_owned_by_this_process() {
        assert!(PANEL.get().is_null());
        assert!(!request_repaint());
    }
    #[test]
    fn windows_mock_clipboard_obeys_generation_and_denies_paste() -> Result<()> {
        init(true)?;
        let n = Native { max_bytes: 1024 };
        let s = Capture::text("隔离测试");
        let gen1 = n.write(&s)?;
        assert_eq!(n.header()?.unwrap().generation, gen1);
        assert_eq!(n.read(gen1)?, Some(s));
        assert!(!n.paste(gen1)?);
        assert_ne!(gen1, n.clear()?);
        assert_eq!(n.read(gen1)?, None);
        Ok(())
    }
}
