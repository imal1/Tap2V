use anyhow::{Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};
use sha2::{Digest, Sha256};
use std::path::Path;

pub const TEXT: &str = "public.utf8-plain-text";
pub const PNG: &str = "public.png";
pub const FILE: &str = "public.file-url";
pub const MAX_CAPTURE: usize = 128 * 1024 * 1024;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Header {
    pub generation: i64,
    pub source: String,
    pub app: String,
    pub types: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Representation {
    pub uti: String,
    #[serde(serialize_with = "encode", deserialize_with = "decode")]
    pub data: Vec<u8>,
}
fn encode<S: Serializer>(data: &[u8], s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(&STANDARD.encode(data))
}
fn decode<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
    let encoded = String::deserialize(d)?;
    STANDARD.decode(encoded).map_err(D::Error::custom)
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Item {
    pub text: String,
    pub files: Vec<String>,
    pub formats: Vec<Representation>,
}
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(default)]
pub struct Capture {
    pub source: String,
    pub app: String,
    pub items: Vec<Item>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Rich,
    Link,
    Color,
    Image,
    File,
    Pdf,
    Mixed,
    Data,
}

impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Rich => "rich",
            Self::Link => "link",
            Self::Color => "color",
            Self::Image => "image",
            Self::File => "file",
            Self::Pdf => "pdf",
            Self::Mixed => "mixed",
            Self::Data => "data",
        }
    }
    pub fn textual(self) -> bool {
        matches!(self, Self::Text | Self::Link | Self::Rich | Self::Color)
    }
}
pub fn is_image(t: &str) -> bool {
    matches!(
        t,
        "public.image"
            | "public.png"
            | "public.jpeg"
            | "public.tiff"
            | "public.heic"
            | "public.heif"
            | "public.svg-image"
            | "com.compuserve.gif"
            | "com.microsoft.bmp"
            | "com.microsoft.ico"
            | "org.webmproject.webp"
            | "public.webp"
            | "com.apple.icns"
    ) || t.starts_with("image/")
}
pub fn color_hex(s: &str) -> Option<u32> {
    let h = s.trim().strip_prefix('#')?;
    if !h.bytes().all(|x| x.is_ascii_hexdigit()) {
        return None;
    }
    match h.len() {
        3 => u32::from_str_radix(&h.chars().flat_map(|c| [c, c]).collect::<String>(), 16).ok(),
        6 | 8 => u32::from_str_radix(&h[..6], 16).ok(),
        _ => None,
    }
}
pub(crate) fn is_rich(uti: &str) -> bool {
    matches!(
        uti,
        "public.rtf"
            | "com.apple.rtfd"
            | "public.html"
            | "com.apple.webarchive"
            | "com.apple.flat-rtfd"
            | "text/html"
            | "text/rtf"
    )
}

impl Item {
    pub fn kind(&self) -> Kind {
        let has = |t: &str| self.formats.iter().any(|f| f.uti == t);
        if !self.files.is_empty() || has(FILE) {
            // A share sheet can provide an expiring file URL alongside the
            // entire PDF. Keep the path for exclusions, but preview and save
            // the embedded bytes even after the provider removes the file.
            if let [path] = self.files.as_slice()
                && Path::new(path)
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
                && self.formats.iter().any(|f| {
                    matches!(f.uti.as_str(), "com.adobe.pdf" | "application/pdf")
                        && f.data.starts_with(b"%PDF-")
                })
            {
                return Kind::Pdf;
            }
            return Kind::File;
        }
        if has("com.adobe.pdf") || has("application/pdf") {
            return Kind::Pdf;
        }
        let s = self.text.trim();
        if s.is_empty() && self.formats.iter().any(|f| is_image(&f.uti)) {
            return Kind::Image;
        }
        if has("public.url")
            || ((s.starts_with("https://") || s.starts_with("http://"))
                && !s.contains(char::is_whitespace))
        {
            return Kind::Link;
        }
        if color_hex(s).is_some() || has("com.apple.cocoa.pasteboard.color") {
            return Kind::Color;
        }
        if self.formats.iter().any(|f| is_rich(&f.uti)) {
            return Kind::Rich;
        }
        if !self.text.is_empty() || has(TEXT) {
            return Kind::Text;
        }
        Kind::Data
    }
    pub fn plain_text(s: impl Into<String>) -> Self {
        Self {
            text: s.into(),
            ..Self::default()
        }
    }
    pub fn display(&self) -> String {
        if !self.files.is_empty() {
            self.files
                .iter()
                .map(|p| {
                    Path::new(p)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(p)
                })
                .collect::<Vec<_>>()
                .join(", ")
        } else if !self.text.trim().is_empty() {
            self.text.clone()
        } else {
            self.formats
                .first()
                .map(|f| f.uti.clone())
                .unwrap_or_else(|| "?".into())
        }
    }
}
impl Capture {
    pub fn text(s: impl Into<String>) -> Self {
        Self {
            source: "app.tap2v".into(),
            app: "Tap2V".into(),
            items: vec![Item::plain_text(s)],
        }
    }
    pub fn image(bytes: Vec<u8>) -> Self {
        Self {
            source: "app.tap2v".into(),
            app: "Tap2V".into(),
            items: vec![Item {
                formats: vec![Representation {
                    uti: PNG.to_string(),
                    data: bytes,
                }],
                ..Default::default()
            }],
        }
    }
    pub fn kind(&self) -> Kind {
        let mut iter = self.items.iter().map(Item::kind);
        let first = iter.next().unwrap_or(Kind::Data);
        if iter.all(|k| k == first) {
            first
        } else {
            Kind::Mixed
        }
    }
    pub(crate) fn separate_files(self) -> Result<Vec<Self>> {
        let n: usize = self.items.iter().map(|i| i.files.len()).sum();
        ensure!((1..=8192).contains(&n), "invalid file count");
        // A mixed representation tied to an entire group is indivisible.
        // Never duplicate it onto a single file or silently drop its payload.
        if self.items.iter().any(|i| {
            i.files.len() != 1
                && (!i.text.is_empty()
                    || i.formats
                        .iter()
                        .any(|f| f.uti != "com.apple.is-remote-clipboard" || !f.data.is_empty()))
        }) {
            return Ok(vec![self]);
        }
        let mut result = Vec::with_capacity(n);
        let mut emit = |item: Item| {
            result.push(Self {
                source: self.source.clone(),
                app: self.app.clone(),
                items: vec![item],
            })
        };
        for item in self.items {
            if item.files.len() == 1 {
                emit(item);
            } else {
                for file in item.files {
                    let clip = Item {
                        files: vec![file],
                        formats: item.formats.clone(),
                        ..Default::default()
                    };
                    emit(clip);
                }
            }
        }
        Ok(result)
    }
    pub fn types(&self) -> Vec<String> {
        let mut out = Vec::new();
        for i in &self.items {
            for f in &i.formats {
                if !out.contains(&f.uti) {
                    out.push(f.uti.clone())
                }
            }
            if !i.text.is_empty() && !out.iter().any(|x| x == TEXT) {
                out.push(TEXT.into())
            }
            if !i.files.is_empty() && !out.iter().any(|x| x == FILE) {
                out.push(FILE.into())
            }
        }
        out
    }
    pub fn size(&self) -> usize {
        self.items
            .iter()
            .map(|i| {
                i.text.len()
                    + i.files.iter().map(String::len).sum::<usize>()
                    + i.formats.iter().map(|f| f.data.len()).sum::<usize>()
            })
            .sum()
    }
    pub fn validate(&self) -> Result<()> {
        ensure!(
            !self.items.is_empty() && self.items.len() <= 8192,
            "invalid item count"
        );
        ensure!(
            self.size() > 0 && self.size() <= MAX_CAPTURE,
            "invalid clipboard size"
        );
        ensure!(
            self.app.len() <= 4096 && self.source.len() <= 4096,
            "invalid app"
        );
        for item in &self.items {
            ensure!(
                item.files
                    .iter()
                    .all(|p| !p.contains('\0') && p.len() <= 32768),
                "invalid file"
            );
            ensure!(
                item.formats.len() <= 512
                    && item
                        .formats
                        .iter()
                        .all(|x| !x.uti.is_empty() && x.uti.len() <= 512 && !x.uti.contains('\0')),
                "invalid type"
            );
        }
        Ok(())
    }
    /// Exclude app names, the order of type declarations and redundant text flavours.
    pub fn fingerprint(&self) -> String {
        fn chunk(hash: &mut Sha256, b: &[u8]) {
            hash.update((b.len() as u64).to_le_bytes());
            hash.update(b)
        }
        let mut hash = Sha256::new();
        for item in &self.items {
            hash.update([0xff]);
            chunk(&mut hash, item.text.as_bytes());
            hash.update((item.files.len() as u64).to_le_bytes());
            for file in &item.files {
                chunk(&mut hash, file.as_bytes());
            }
            let mut formats: Vec<_> = item
                .formats
                .iter()
                .filter(|v| {
                    !matches!(
                        v.uti.as_str(),
                        "com.apple.is-remote-clipboard" | "org.nspasteboard.source"
                    ) && !(matches!(
                        v.uti.as_str(),
                        TEXT | "public.utf16-external-plain-text"
                            | "NSStringPboardType"
                            | "public.url"
                    ) && !item.text.is_empty())
                })
                .collect();
            formats.sort_by_key(|v| &v.uti);
            for f in formats {
                chunk(&mut hash, f.uti.as_bytes());
                chunk(&mut hash, &f.data);
            }
        }
        crate::hex(&hash.finalize())
    }
    pub fn label(&self) -> String {
        self.items
            .iter()
            .map(Item::display)
            .collect::<Vec<_>>()
            .join("\n")
    }
    pub fn header(&self) -> Header {
        Header {
            generation: 0,
            source: self.source.clone(),
            app: self.app.clone(),
            types: self.types(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PasteMode {
    Original,
    Plain,
    Paths,
    Star,
    Dash,
    Numbered,
    NoBullets,
}
/// Treat a decimal as a marker only when punctuation precedes whitespace.
fn unbullet(line: &str) -> &str {
    let s = line.trim_start();
    let rest = s.trim_start_matches(|c: char| c.is_ascii_digit());
    let marker = if rest.len() != s.len() {
        rest.strip_prefix(['.', ')', '、'])
    } else {
        s.strip_prefix(['-', '*', '•', '·', '+'])
    };
    marker
        .filter(|r| r.starts_with(char::is_whitespace))
        .map(str::trim_start)
        .unwrap_or(s)
}

pub fn compose(clips: &[Capture], mode: PasteMode) -> Result<Capture> {
    ensure!(!clips.is_empty(), "no selection");
    let mut items = Vec::new();
    let mut number = 0;
    for item in clips.iter().flat_map(|c| &c.items) {
        let kind = item.kind();
        if mode == PasteMode::Paths && !item.files.is_empty() {
            items.push(Item::plain_text(item.files.join("\n")));
        } else if !kind.textual()
            || item.text.is_empty()
            || matches!(mode, PasteMode::Original | PasteMode::Paths)
        {
            items.push(item.clone());
        } else {
            let raw = &item.text;
            let text = match mode {
                PasteMode::Star | PasteMode::Dash | PasteMode::Numbered | PasteMode::NoBullets => {
                    let prefix = match mode {
                        PasteMode::Star => "* ",
                        PasteMode::Dash => "- ",
                        _ => "",
                    };
                    raw.split('\n')
                        .map(|line| {
                            let s = unbullet(line);
                            if s.is_empty() {
                                String::new()
                            } else if mode == PasteMode::Numbered {
                                number += 1;
                                format!("{number}. {s}")
                            } else {
                                format!("{prefix}{s}")
                            }
                        })
                        .collect::<Vec<_>>()
                        .join("\n")
                }
                _ => raw.clone(),
            };
            items.push(Item::plain_text(text));
        }
    }
    if items.len() > 1
        && items.iter().all(|i| {
            !i.text.is_empty()
                && matches!(i.kind(), Kind::Text | Kind::Color | Kind::Link)
                && !i.formats.iter().any(|f| is_image(&f.uti))
        })
    {
        return Ok(Capture::text(
            items
                .iter()
                .map(|i| i.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        ));
    }
    Ok(Capture {
        source: "app.tap2v".into(),
        app: "Tap2V".into(),
        items,
    })
}

/// One entry in the inspector. Two pasteboard items may expose the same type
/// with different bytes. Borrow the data so inspecting does not copy attachments.
pub struct Flavor<'a> {
    pub index: usize,
    pub uti: &'a str,
    pub data: &'a [u8],
    file: Option<&'a str>,
}
impl Capture {
    pub fn flavors(&self) -> Vec<Flavor<'_>> {
        let mut result = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            let has = |t: &str| item.formats.iter().any(|r| r.uti == t);
            if !item.text.is_empty() && !has(TEXT) {
                result.push(Flavor {
                    index,
                    uti: TEXT,
                    data: item.text.as_bytes(),
                    file: None,
                });
            }
            for r in &item.formats {
                result.push(Flavor {
                    index,
                    uti: &r.uti,
                    data: &r.data,
                    file: None,
                });
            }
            for path in item.files.iter().skip(usize::from(has(FILE))) {
                result.push(Flavor {
                    index,
                    uti: FILE,
                    data: path.as_bytes(),
                    file: Some(path),
                });
            }
        }
        result
    }
}
impl Flavor<'_> {
    pub fn extension(&self) -> &'static str {
        match self.uti {
            TEXT | "text/plain" => "txt",
            FILE if self.file.is_some() => "txt",
            "public.html" | "text/html" => "html",
            "public.rtf" | "text/rtf" => "rtf",
            "public.tiff" | "image/tiff" => "tiff",
            PNG | "image/png" => "png",
            "public.jpeg" | "image/jpeg" => "jpg",
            "public.heic" | "image/heic" => "heic",
            "com.adobe.pdf" | "application/pdf" => "pdf",
            "public.json" | "application/json" => "json",
            _ => "bin",
        }
    }
    pub fn to_capture(&self) -> Result<Capture> {
        if self.uti == TEXT {
            return Ok(Capture::text(std::str::from_utf8(self.data)?));
        }
        let mut out = Capture::text("");
        if let Some(path) = self.file {
            out.items[0].files.push(path.to_owned());
        } else {
            out.items[0].formats.push(Representation {
                uti: self.uti.into(),
                data: self.data.to_owned(),
            });
        }
        out.validate()?;
        Ok(out)
    }
}
