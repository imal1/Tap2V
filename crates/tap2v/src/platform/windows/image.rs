//! System GDI+ handles image decoding, downsampling, cropping and annotation.
//! The input stays in memory. No transient clipboard data is written to disk.
use super::*;
use ::windows::{
    Win32::{
        System::Com::{STREAM_SEEK_END, STREAM_SEEK_SET},
        UI::Shell::SHCreateMemStream,
    },
    core::Interface,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use windows_sys::Win32::Graphics::GdiPlus as gd;

struct Handle<T>(*mut T, unsafe extern "system" fn(*mut T) -> i32);
impl<T> Drop for Handle<T> {
    fn drop(&mut self) {
        unsafe {
            (self.1)(self.0);
        }
    }
}
fn check(status: gd::Status) -> Result<()> {
    ensure!(status == 0, "image conversion failed");
    Ok(())
}

fn dib_file(dib: &[u8]) -> Result<Vec<u8>> {
    ensure!(dib.len() >= 40, "truncated bitmap");
    let word = |i: usize| u32::from_le_bytes(dib[i..i + 4].try_into().unwrap());
    let header = word(0) as usize;
    ensure!(
        matches!(header, 40 | 52 | 56 | 108 | 124),
        "invalid bitmap header"
    );
    let bpp = u16::from_le_bytes([dib[14], dib[15]]);
    ensure!(
        matches!(bpp, 1 | 4 | 8 | 16 | 24 | 32),
        "unsupported bit depth"
    );
    let masks = if header == 40 {
        match word(16) {
            3 => 12,
            6 => 16,
            _ => 0,
        }
    } else {
        0
    };
    let colors = match word(32) {
        0 if bpp <= 8 => 1usize << bpp,
        n => n as usize,
    };
    let offset = header + masks + 4 * colors;
    ensure!(
        offset < dib.len() && dib.len() <= tap2v_core::MAX_CAPTURE,
        "invalid bitmap data"
    );
    let mut data = Vec::with_capacity(14 + dib.len());
    data.extend(b"BM");
    data.extend(((14 + dib.len()) as u32).to_le_bytes());
    data.extend([0; 4]);
    data.extend(((offset + 14) as u32).to_le_bytes());
    data.extend(dib);
    Ok(data)
}

fn label(graphics: *mut gd::GpGraphics, text: &str, width: i32, height: i32) -> Result<()> {
    let size = (height / 22).clamp(12, 72);
    let top = (height - 2 * size).max(0);
    unsafe {
        let mut family = null_mut();
        if gd::GdipCreateFontFamilyFromName(wide("Segoe UI").as_ptr(), null_mut(), &mut family) != 0
        {
            check(gd::GdipGetGenericFontFamilySansSerif(&mut family))?;
        }
        let family = Handle(family, gd::GdipDeleteFontFamily);
        let mut font = null_mut();
        check(gd::GdipCreateFont(
            family.0,
            size as f32,
            gd::FontStyleRegular,
            gd::UnitPixel,
            &mut font,
        ))?;
        let font = Handle(font, gd::GdipDeleteFont);
        let mut brush = null_mut();
        check(gd::GdipCreateSolidFill(0xb0000000, &mut brush))?;
        let brush = Handle(brush.cast(), gd::GdipDeleteBrush);
        check(gd::GdipFillRectangleI(
            graphics,
            brush.0,
            0,
            top,
            width,
            2 * size,
        ))?;
        check(gd::GdipSetSolidFillColor(brush.0.cast(), 0xffffffff))?;
        let rect = gd::RectF {
            X: size as f32 * 0.4,
            Y: top as f32 + size as f32 * 0.25,
            Width: width as f32,
            Height: 2. * size as f32,
        };
        check(gd::GdipDrawString(
            graphics,
            wide(text).as_ptr(),
            -1,
            font.0,
            &rect,
            null(),
            brush.0,
        ))
    }
}

pub(super) fn convert(v: &Value) -> Result<String> {
    static ENGINE: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let token = ENGINE.get_or_init(|| {
        let args = gd::GdiplusStartupInput {
            GdiplusVersion: 1,
            SuppressExternalCodecs: 1,
            ..Default::default()
        };
        let mut token = 0;
        if unsafe { gd::GdiplusStartup(&mut token, &args, null_mut()) } == 0 {
            token
        } else {
            0
        }
    });
    ensure!(*token != 0, "image services unavailable");
    let clip: Capture = serde_json::from_value(v["clip"].clone())?;
    let f = clip
        .items
        .iter()
        .flat_map(|i| &i.formats)
        .filter(|f| tap2v_core::is_image(&f.uti))
        .min_by_key(|f| f.uti != PNG)
        .context("missing image")?;
    let bmp;
    let data = if f.uti.starts_with("image/bmp-dib") {
        bmp = dib_file(&f.data)?;
        &bmp
    } else {
        &f.data
    };
    unsafe {
        let input = SHCreateMemStream(Some(data)).context("input stream")?;
        let mut original = null_mut();
        check(gd::GdipLoadImageFromStream(input.as_raw(), &mut original))?;
        let original = Handle(original, gd::GdipDisposeImage);
        let (mut w, mut h) = (0, 0);
        check(gd::GdipGetImageWidth(original.0, &mut w))?;
        check(gd::GdipGetImageHeight(original.0, &mut h))?;
        ensure!(
            w > 0 && h > 0 && w <= 32768 && h <= 32768 && w * h <= 64_000_000,
            "image too large"
        );
        let [l, t, cw, ch] = if v["crop"].is_array() {
            serde_json::from_value(v["crop"].clone())?
        } else {
            [0u32, 0, 100, 100]
        };
        ensure!(
            cw > 0 && ch > 0 && l <= 100 && t <= 100 && cw <= 100 - l && ch <= 100 - t,
            "invalid crop"
        );
        let (x, y, sw, sh) = (
            w * l / 100,
            h * t / 100,
            (w * cw / 100).max(1),
            (h * ch / 100).max(1),
        );
        let scale = (v["max"].as_u64().unwrap_or(32768) as f64 / sw.max(sh) as f64).min(1.);
        let (dw, dh) = (
            (sw as f64 * scale).round().max(1.) as i32,
            (sh as f64 * scale).round().max(1.) as i32,
        );
        let mut dest = null_mut();
        // PixelFormat32bppARGB is a macro in Gdipluspixelformats.h.
        check(gd::GdipCreateBitmapFromScan0(
            dw,
            dh,
            0,
            0x26200a,
            null(),
            &mut dest,
        ))?;
        let dest = Handle(dest.cast(), gd::GdipDisposeImage);
        let mut graphics = null_mut();
        check(gd::GdipGetImageGraphicsContext(dest.0, &mut graphics))?;
        let graphics = Handle(graphics, gd::GdipDeleteGraphics);
        check(gd::GdipSetInterpolationMode(
            graphics.0,
            gd::InterpolationModeHighQualityBicubic,
        ))?;
        check(gd::GdipDrawImageRectRectI(
            graphics.0,
            original.0,
            0,
            0,
            dw,
            dh,
            x as i32,
            y as i32,
            sw as i32,
            sh as i32,
            gd::UnitPixel,
            null(),
            0,
            null_mut(),
        ))?;
        if let Some(marks) = v["marks"].as_array() {
            for mark in marks {
                let [l, t, r, b, argb]: [u32; 5] = serde_json::from_value(mark.clone())?;
                ensure!(l <= r && t <= b && r <= 10000 && b <= 10000, "invalid mark");
                let x = (l * dw as u32 / 10000) as i32;
                let y = (t * dh as u32 / 10000) as i32;
                let right = (r * dw as u32).div_ceil(10000) as i32;
                let bottom = (b * dh as u32).div_ceil(10000) as i32;
                let mut brush = null_mut();
                check(gd::GdipCreateSolidFill(argb, &mut brush))?;
                let brush = Handle(brush.cast(), gd::GdipDeleteBrush);
                check(gd::GdipFillRectangleI(
                    graphics.0,
                    brush.0,
                    x,
                    y,
                    right - x,
                    bottom - y,
                ))?;
            }
        }
        if let Some(text) = v["label"].as_str().filter(|s| !s.is_empty()) {
            label(graphics.0, text, dw, dh)?;
        }
        drop(graphics);
        let out = SHCreateMemStream(None).context("output stream")?;
        let png = windows_sys::core::GUID::from_u128(0x557cf406_1a04_11d3_9a73_0000f81ef32e);
        check(gd::GdipSaveImageToStream(
            dest.0,
            out.as_raw(),
            &png,
            null(),
        ))?;
        let mut len = 0;
        out.Seek(0, STREAM_SEEK_END, Some(&mut len))?;
        ensure!(
            len > 0 && len <= tap2v_core::MAX_CAPTURE as u64,
            "converted image too large"
        );
        out.Seek(0, STREAM_SEEK_SET, None)?;
        let mut bytes = vec![0u8; len as usize];
        let mut n = 0;
        out.Read(bytes.as_mut_ptr().cast(), len as u32, Some(&mut n))
            .ok()?;
        ensure!(n as u64 == len, "truncated image");
        Ok(STANDARD.encode(bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dib_to_png_and_annotation() -> Result<()> {
        let mut dib = vec![0u8; 40 + 96 * 64 * 4];
        dib[0] = 40;
        dib[4] = 96;
        dib[8] = 64;
        dib[12] = 1;
        dib[14] = 32;
        dib[40..].fill(0xff);
        let mut clip = Capture::image(dib);
        clip.items[0].formats[0].uti = "image/bmp-dib".into();
        let encoded = convert(&json!({"clip":clip,"crop":[25,0,50,100],"label":"Tap2V"}))?;
        let bytes = STANDARD.decode(encoded)?;
        assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n");
        assert_eq!(&bytes[16..24], &[0, 0, 0, 48, 0, 0, 0, 64]);
        let encoded = convert(&json!({"clip":Capture::image(bytes),"max":16}))?;
        assert_eq!(
            &STANDARD.decode(encoded)?[16..24],
            &[0, 0, 0, 12, 0, 0, 0, 16]
        );
        assert!(dib_file(&[0; 12]).is_err());
        Ok(())
    }
}
