use anyhow::{Context as _, Result, ensure};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{cell::RefCell, collections::VecDeque, path::PathBuf};
use tap2v_core::{Capture, ClipboardProvider, Header, HotkeyProvider, PasteTarget};

#[cfg(any(target_os = "macos", target_os = "ios"))]
#[path = "macos.rs"]
mod apple;
#[cfg(target_os = "macos")]
pub(crate) mod recovery;
#[cfg(any(target_os = "macos", target_os = "ios"))]
use apple as os;
#[cfg(target_os = "windows")]
mod windows;
#[cfg(target_os = "windows")]
use windows as os;
#[cfg(target_os = "windows")]
pub(crate) use windows::{forward, request_repaint};
#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
use android as os;
pub const MOBILE: bool = cfg!(any(target_os = "ios", target_os = "android"));
pub fn mobile_home() -> Result<PathBuf> {
    invoke::<String>("home", &json!({})).map(Into::into)
}

thread_local! {
    static EVENTS:RefCell<VecDeque<String>>=const{RefCell::new(VecDeque::new())};
}
// There is one panel and therefore one event loop. Notifications also arrive
// from a sync worker. Keep the queue local to the UI, only share its waker.
static SIGNAL: std::sync::Mutex<(bool, Option<std::task::Waker>)> =
    std::sync::Mutex::new((false, None));
#[cfg_attr(target_vendor = "apple", unsafe(no_mangle))]
pub extern "C" fn tap2v_wake() {
    let waiter = {
        let mut slot = SIGNAL.lock().unwrap_or_else(|e| e.into_inner());
        slot.0 = true;
        slot.1.take()
    };
    if let Some(waker) = waiter {
        waker.wake();
    }
}
pub async fn wait_or_event(timer: impl std::future::Future) {
    let mut timer = std::pin::pin!(timer);
    std::future::poll_fn(|cx| {
        let timer_ready = timer.as_mut().poll(cx).is_ready();
        let mut slot = SIGNAL.lock().unwrap_or_else(|e| e.into_inner());
        if std::mem::take(&mut slot.0) || timer_ready {
            slot.1 = None;
            std::task::Poll::Ready(())
        } else {
            slot.1 = Some(cx.waker().clone());
            std::task::Poll::Pending
        }
    })
    .await
}
pub fn post(s: impl Into<String>) {
    EVENTS.with(|q| q.borrow_mut().push_back(s.into()));
    tap2v_wake();
}
pub fn pop() -> Option<String> {
    EVENTS
        .with(|q| q.borrow_mut().pop_front())
        .or_else(os::event)
}
pub fn invoke<T: DeserializeOwned>(op: &str, args: &impl Serialize) -> Result<T> {
    let raw = serde_json::to_string(args)?;
    let result = os::call(op, &raw).with_context(|| format!("platform call: {op}"))?;
    serde_json::from_str(&result).with_context(|| format!("platform reply: {op}"))
}
pub fn action(op: &str) {
    let _: Result<Value> = invoke(op, &json!({}));
}
pub fn flag(op: &str) -> bool {
    invoke(op, &json!({})).unwrap_or(false)
}
pub fn choose(save: bool, name: &str) -> Option<PathBuf> {
    invoke::<Option<String>>("choose", &json!({"save":save,"name":name}))
        .ok()
        .flatten()
        .map(Into::into)
}
pub fn cloud_allowed() -> bool {
    #[cfg(target_vendor = "apple")]
    {
        os::cloud_allowed()
    }
    #[cfg(not(target_vendor = "apple"))]
    {
        false
    }
}
pub fn cloud_dir() -> Option<PathBuf> {
    os::cloud_dir()
}
pub fn generation() -> i64 {
    os::generation()
}

pub struct Native {
    pub max_bytes: usize,
}
impl ClipboardProvider for Native {
    fn header(&self) -> Result<Option<Header>> {
        invoke("header", &json!({}))
    }
    fn read(&self, generation: i64) -> Result<Option<Capture>> {
        invoke(
            "read",
            &json!({"generation":generation,"max":self.max_bytes}),
        )
    }
    fn write(&self, clip: &Capture) -> Result<i64> {
        clip.validate()?;
        invoke("write", clip)
    }
    fn clear(&self) -> Result<i64> {
        invoke("clear", &json!({}))
    }
}
impl HotkeyProvider for Native {
    fn register(&self, id: u32, key: &str) -> Result<()> {
        ensure!(
            invoke::<bool>("hotkey", &json!({"id":id,"key":key}))?,
            "shortcut unavailable"
        );
        Ok(())
    }
}
impl PasteTarget for Native {
    fn remember(&self) {
        action("remember");
    }
    fn paste(&self, generation: i64) -> Result<bool> {
        invoke("paste", &json!({"generation":generation}))
    }
}

/// A named pasteboard is selected before any reads or writes in this test.
#[cfg(target_os = "macos")]
pub fn smoke() -> Result<()> {
    use tap2v_core::{Item, PasteMode, Representation, compose};
    ensure!(
        invoke::<bool>("init", &json!({"testing":true}))?,
        "initialization"
    );
    ensure!(flag("title-test"), "local title policy and extraction");
    println!("test mac_offline_title_policy_and_extraction ... ok");
    ensure!(
        flag("test-dvorak-layout"),
        "Dvorak and US paste key mapping"
    );
    println!("test mac_dvorak_and_us_command_key_layouts ... ok");
    ensure!(flag("test-paste-permissions"), "paste permission scope");
    ensure!(
        !invoke::<bool>("access-target", &json!({"bundle":"app.tap2v.qa.one"}))?,
        "test mode must not request access"
    );
    println!("test mac_access_checks_the_intended_bundle_without_prompting ... ok");
    ensure!(flag("test-position"), "panel bounds after display changes");
    println!("test mac_cursor_menu_saved_and_disconnected_monitor_geometry ... ok");
    let provider = Native {
        max_bytes: 1024 * 1024,
    };
    provider.register(0, "cmd-shift-v")?;
    let mut sample = Capture::text("你好 Tap2V 🦀");
    sample.items[0].formats.push(Representation {
        uti: "public.html".into(),
        data: "<b>你好 Tap2V 🦀</b>".as_bytes().to_vec(),
    });
    sample.items.push(Item {
        files: vec!["/tmp/Tap2V 验证.txt".into()],
        ..Default::default()
    });
    let seq = provider.write(&sample)?;
    let meta = provider.header()?.context("empty header")?;
    ensure!(meta.generation == seq, "pasteboard generation mismatch");
    let result = provider.read(seq)?.context("unreadable pasteboard")?;
    ensure!(
        result.items.len() == 2
            && result.items[0].text == sample.items[0].text
            && result.items[1].files == sample.items[1].files,
        "mixed payload mismatch"
    );
    ensure!(
        result.items[0]
            .formats
            .iter()
            .any(|f| f.uti == "public.html" && f.data == sample.items[0].formats[0].data),
        "html mismatch"
    );
    let plain = compose(&[result], PasteMode::Plain)?;
    ensure!(
        plain.items[0].formats.is_empty() && !plain.items[1].files.is_empty(),
        "plain paste mismatch"
    );
    println!("test mac_html_mixed_file_and_plain_conversion ... ok");
    let paths = vec![
        "/tmp/Tap2V Alpha.txt".to_owned(),
        "/tmp/Tap2V 测试.pdf".to_owned(),
    ];
    let pair = Capture {
        items: vec![Item {
            files: paths.clone(),
            ..Item::default()
        }],
        ..Capture::default()
    };
    let file_seq = provider.write(&pair)?;
    let result = provider.read(file_seq)?.context("read multiple files")?;
    ensure!(
        result.items.iter().flat_map(|i| &i.files).eq(paths.iter()),
        "file order"
    );
    ensure!(
        compose(&[result], PasteMode::Paths)?.label() == paths.join("\n"),
        "paths"
    );
    println!("test mac_multifile_paths_in_order ... ok");
    let rtf = br"{\rtf1\ansi Rich \b Text\b0}".to_vec();
    let mut rich = Capture::text("");
    rich.items[0].formats.push(Representation {
        uti: "public.rtf".into(),
        data: rtf.clone(),
    });
    let rich_seq = provider.write(&rich)?;
    let result = provider.read(rich_seq)?.context("RTF read")?;
    ensure!(
        result.items[0]
            .formats
            .iter()
            .any(|r| r.uti == "public.rtf" && r.data == rtf),
        "RTF round-trip"
    );
    ensure!(result.items[0].text == "Rich Text", "RTF fallback");
    let spans: Vec<Value> = invoke("rtf-preview", &rich.items[0].formats[0])?;
    ensure!(
        spans
            .iter()
            .any(|span| span["bold"] == true && span["text"] == "Text"),
        "RTF preview lost emphasis"
    );
    println!("test mac_rtf_preserved_and_extract_plain_text ... ok");
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    let pdf: String = invoke("test-pdf", &json!({}))?;
    let mut doc = Capture::text("");
    doc.items[0].formats.push(Representation {
        uti: "com.adobe.pdf".into(),
        data: STANDARD.decode(pdf)?,
    });
    let seq_doc = provider.write(&doc)?;
    let read = provider.read(seq_doc)?.context("PDF read")?;
    ensure!(
        read.kind() == tap2v_core::Kind::Pdf
            && read.items[0].formats.contains(&doc.items[0].formats[0]),
        "PDF mismatch"
    );
    let preview: String = invoke("pdf-preview", &doc.items[0].formats[0])?;
    let pixels = STANDARD.decode(preview)?;
    ensure!(
        pixels.get(16..24) == Some(&[0, 0, 4, 76, 0, 0, 2, 38][..]),
        "PDF preview size"
    );
    ensure!(
        invoke::<usize>("test-share", &doc)? == 1,
        "PDF sharing payload"
    );
    println!("test mac_pdf_first_page_preview_and_preserve ... ok");
    let xml=br#"<?xml version="1.0"?><plist version="1.0"><dict><key>demo</key><array><integer>42</integer></array></dict></plist>"#;
    let preview: String = invoke("plist-preview", &json!({"data":STANDARD.encode(xml)}))?;
    ensure!(
        preview.contains("<integer>42</integer>"),
        "property list preview"
    );
    let invalid: Option<String> = invoke(
        "plist-preview",
        &json!({"data":STANDARD.encode(b"bplist00invalid")}),
    )?;
    ensure!(invalid.is_none(), "invalid plist");
    println!("test mac_inert_property_list_inspection ... ok");
    let marker: i64 = invoke("test-markers", &json!({}))?;
    let remote = provider.read(marker)?.context("remote read")?;
    ensure!(remote.source == "example.test", "declared source");
    ensure!(
        remote
            .types()
            .iter()
            .any(|t| t == "com.apple.is-remote-clipboard"),
        "origin lost"
    );
    provider.write(&remote)?;
    ensure!(
        !provider
            .header()?
            .context("missing header")?
            .types
            .iter()
            .any(|t| t == "com.apple.is-remote-clipboard"),
        "origin leaked"
    );
    println!("test mac_remote_marker_is_input_only ... ok");
    let mut hidden = Capture::text("ordinary first item");
    hidden.items.push(Item::plain_text("second item"));
    hidden.items[1].formats.push(Representation {
        uti: "org.nspasteboard.ConcealedType".into(),
        data: vec![1],
    });
    provider.write(&hidden)?;
    let header = provider.header()?.context("missing privacy marker")?;
    ensure!(
        tap2v_core::Privacy::default()
            .compile()?
            .header_reason(&header)
            .is_some(),
        "concealed type was not blocked"
    );
    println!("test mac_block_mixed_group_before_materializing_private_payload ... ok");
    provider.clear()?;
    ensure!(provider.read(seq)?.is_none(), "stale generation");
    ensure!(!provider.paste(seq)?, "unexpected direct paste");
    ensure!(
        !invoke::<bool>("test-paste-generation", &json!({"generation":seq}))?,
        "stale paste"
    );
    let written = provider.write(&Capture::text("private fixture"))?;
    ensure!(
        invoke::<bool>("test-paste-generation", &json!({"generation":written}))?,
        "fresh paste"
    );
    ensure!(
        invoke::<bool>("test-paste-focus", &json!({"generation":written}))?,
        "paste focus or deadline guard"
    );
    println!("test mac_paste_waits_for_target_and_stops_on_timeout_or_focus_change ... ok");
    provider.clear()?;
    ensure!(
        !invoke::<bool>("test-paste-generation", &json!({"generation":written}))?,
        "replaced paste"
    );
    println!("test mac_late_paste_rejects_replaced_generation ... ok");
    action("shutdown");
    Ok(())
}
