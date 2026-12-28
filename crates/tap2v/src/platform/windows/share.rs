//! WinRT share sheet for an unpackaged desktop window. Share only on explicit
//! user action, transfer on demand, and never put a temporary copy on disk.
use super::{Capture, PANEL};
use ::windows::{
    ApplicationModel::DataTransfer::{
        DataPackage, DataRequestedEventArgs, DataTransferManager, HtmlFormatHelper,
    },
    Foundation::{TypedEventHandler, Uri},
    Storage::{
        IStorageItem, StorageFile, StorageFolder, StreamedFileDataRequestedHandler,
        StreamedFileFailureMode,
        Streams::{DataWriter, InMemoryRandomAccessStream, RandomAccessStreamReference},
    },
    Win32::{
        Foundation::HWND,
        System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize, RoUninitialize},
        UI::Shell::IDataTransferManagerInterop,
    },
    core::{HSTRING, Interface, factory},
};
use anyhow::{Result, ensure};
use std::{cell::RefCell, path::Path, sync::Mutex};
use windows_collections::IIterable;

thread_local! {
    static SESSION:RefCell<Option<(DataTransferManager,i64)>>=const{RefCell::new(None)};
}

pub(super) fn clear() {
    if let Some((manager, token)) = SESSION.take() {
        let _ = manager.RemoveDataRequested(token);
    }
}

fn streamed_file(name: String, bytes: Vec<u8>) -> Result<IStorageItem> {
    let source = StreamedFileDataRequestedHandler::new(move |args| {
        let stream = args.ok()?;
        let transfer = || -> ::windows::core::Result<()> {
            let writer = DataWriter::CreateDataWriter(stream)?;
            writer.WriteBytes(&bytes)?;
            writer.StoreAsync()?.join()?;
            writer.DetachStream()?;
            stream.Close()
        };
        if transfer().is_err() {
            stream.FailAndClose(StreamedFileFailureMode::Failed)?;
        }
        Ok(())
    });
    Ok(
        StorageFile::CreateStreamedFileAsync(&name.into(), &source, None)?
            .join()?
            .cast()?,
    )
}

fn provide(package: DataPackage, clip: Capture) -> Result<()> {
    package.Properties()?.SetTitle(&HSTRING::from("Tap2V"))?;
    let text = clip
        .items
        .iter()
        .map(|s| s.text.as_str())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join("\r\n");
    if !text.is_empty() {
        package.SetText(&HSTRING::from(&text))?;
        if clip.kind() == tap2v_core::Kind::Link
            && (text.starts_with("https://") || text.starts_with("http://"))
            && let Ok(url) = Uri::CreateUri(&HSTRING::from(&text))
        {
            package.SetWebLink(&url)?;
        }
    }
    let mut files = Vec::new();
    let mut rich = false;
    let mut bitmap = false;
    for (num, item) in clip.items.into_iter().enumerate() {
        for file in item.files {
            let path = Path::new(&file);
            ensure!(path.is_absolute(), "local file required");
            let entry: IStorageItem = if path.is_dir() {
                StorageFolder::GetFolderFromPathAsync(&file.into())?
                    .join()?
                    .cast()?
            } else {
                StorageFile::GetFileFromPathAsync(&file.into())?
                    .join()?
                    .cast()?
            };
            files.push(Some(entry));
        }
        let mut has_image = false;
        let png = item.formats.iter().any(|f| f.uti == "public.png");
        for repr in item.formats {
            let data = repr.data;
            match repr.uti.as_str() {
                "public.html" | "text/html" => {
                    if let Ok(s) = std::str::from_utf8(&data) {
                        package.SetHtmlFormat(&HtmlFormatHelper::CreateHtmlFormat(&s.into())?)?;
                        rich = true;
                    }
                }
                "text/rtf" | "public.rtf" => {
                    package
                        .SetRtf(&String::from_utf8_lossy(&data).trim_end_matches('\0').into())?;
                    rich = true;
                }
                "com.adobe.pdf" | "application/pdf" => {
                    files.push(Some(streamed_file(format!("Tap2V-{}.pdf", num + 1), data)?))
                }
                t if !has_image && (!png || t == "public.png") && tap2v_core::is_image(t) => {
                    has_image = true;
                    let (ext, bytes) = match t {
                        "public.png" | "image/png" => ("png", data),
                        "public.jpeg" | "image/jpeg" => ("jpg", data),
                        "public.tiff" | "image/tiff" => ("tiff", data),
                        "com.compuserve.gif" | "image/gif" => ("gif", data),
                        _ => {
                            use base64::Engine as _;
                            let raw = super::image::convert(&serde_json::json!({"clip":Capture{
                                items:vec![super::Item{formats:vec![tap2v_core::Representation{uti:t.into(),data}],..Default::default()}],
                                ..Default::default()
                            }}))?;
                            (
                                "png",
                                base64::engine::general_purpose::STANDARD.decode(raw)?,
                            )
                        }
                    };
                    if !bitmap {
                        let stream = InMemoryRandomAccessStream::new()?;
                        let writer = DataWriter::CreateDataWriter(&stream)?;
                        writer.WriteBytes(&bytes)?;
                        writer.StoreAsync()?.join()?;
                        writer.DetachStream()?;
                        stream.Seek(0)?;
                        package
                            .SetBitmap(&RandomAccessStreamReference::CreateFromStream(&stream)?)?;
                        bitmap = true;
                    }
                    files.push(Some(streamed_file(
                        format!("Tap2V-{}.{ext}", num + 1),
                        bytes,
                    )?));
                }
                _ => {}
            }
        }
    }
    ensure!(
        rich || bitmap || !files.is_empty() || !text.is_empty(),
        "unsupported content"
    );
    if !files.is_empty() {
        let entries: IIterable<IStorageItem> = files.into();
        package.SetStorageItemsReadOnly(&entries)?;
    }
    Ok(())
}

pub(super) fn show(clip: Capture) -> Result<bool> {
    clear();
    clip.validate()?;
    let hwnd = HWND(PANEL.get());
    let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let manager: DataTransferManager = unsafe { interop.GetForWindow(hwnd)? };
    let payload = Mutex::new(Some(clip));
    let callback =
        TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, args| {
            let request = args.ok()?.Request()?;
            let Some(data) = payload.lock().unwrap_or_else(|e| e.into_inner()).take() else {
                return Ok(());
            };
            let deferral = request.GetDeferral()?;
            std::thread::spawn(move || {
                if unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok() {
                    let result = request
                        .Data()
                        .map_err(anyhow::Error::from)
                        .and_then(|pkg| provide(pkg, data));
                    if result.is_err() {
                        let _ = request
                            .FailWithDisplayText(&HSTRING::from("Tap2V · Share unavailable"));
                    }
                    let _ = deferral.Complete();
                    drop((deferral, request));
                    unsafe { RoUninitialize() };
                } else {
                    let _ = deferral.Complete();
                }
            });
            Ok(())
        });
    let token = manager.DataRequested(&callback)?;
    SESSION.set(Some((manager, token)));
    if let Err(e) = unsafe { interop.ShowShareUIForWindow(hwnd) } {
        clear();
        return Err(e.into());
    }
    Ok(true)
}
