//! Canonical interchange text is UTF-8. Windows HTML byte offsets and UTF-16
//! URL terminators belong on the Windows boundary.
use super::*;

fn field(data: &[u8], name: &str) -> Option<usize> {
    let prefix = &data[..data.len().min(4096)];
    prefix.split(|b| *b == b'\n').find_map(|s| {
        std::str::from_utf8(s.strip_prefix(name.as_bytes())?)
            .ok()?
            .trim()
            .parse()
            .ok()
    })
}

fn html(data: &[u8]) -> Vec<u8> {
    let header = |a: usize, b: usize, c: usize, d: usize| {
        format!(
            "Version:1.0\r\nStartHTML:{a:010}\r\nEndHTML:{b:010}\r\nStartFragment:{c:010}\r\nEndFragment:{d:010}\r\n"
        )
    };
    let start = header(0, 0, 0, 0).len();
    let mut content = data.to_vec();
    let marker = b"<!--StartFragment-->";
    let end = b"<!--EndFragment-->";
    let pair = content
        .windows(marker.len())
        .position(|s| s == marker)
        .zip(content.windows(end.len()).rposition(|s| s == end))
        .filter(|(a, b)| *b >= *a + marker.len());
    let (first, last) = if let Some((l, r)) = pair {
        (start + l + marker.len(), start + r)
    } else {
        content = [
            b"<html><body>".as_slice(),
            marker,
            data,
            end,
            b"</body></html>",
        ]
        .concat();
        let first = start + b"<html><body>".len() + marker.len();
        (first, first + data.len())
    };
    let mut result = header(start, start + content.len(), first, last).into_bytes();
    result.extend(content);
    result.push(0);
    result
}
pub(super) fn from_system(t: &str, data: Vec<u8>) -> Vec<u8> {
    match t {
        "public.html" => {
            for (start, end) in [
                ("StartHTML:", "EndHTML:"),
                ("StartFragment:", "EndFragment:"),
            ] {
                if let (Some(a), Some(b)) = (field(&data, start), field(&data, end))
                    && a < b
                    && let Some(body) = data.get(a..b)
                {
                    return body.to_vec();
                }
            }
            data.strip_suffix(&[0]).unwrap_or(&data).to_vec()
        }
        "public.url" => {
            let units = data
                .as_chunks::<2>()
                .0
                .iter()
                .map(|u| u16::from_le_bytes([u[0], u[1]]))
                .collect::<Vec<_>>();
            string(&units).into_bytes()
        }
        _ => data,
    }
}
pub(super) fn to_system(t: &str, data: &[u8]) -> Result<Vec<u8>> {
    Ok(match t {
        "public.html" | "text/html" => html(data),
        "public.url" => wide(std::str::from_utf8(data)?)
            .into_iter()
            .flat_map(u16::to_le_bytes)
            .collect(),
        _ => data.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn clipboard_html_counts_bytes_not_characters() {
        let text = "<b>测试 🧪</b>".as_bytes();
        let encoded = html(text);
        let left = field(&encoded, "StartFragment:").unwrap();
        let right = field(&encoded, "EndFragment:").unwrap();
        assert_eq!(&encoded[left..right], text);
        assert_eq!(encoded, html(&from_system("public.html", encoded.clone())));
        let broken = b"StartHTML:400\r\nEndHTML:2\r\n";
        assert_eq!(from_system("public.html", broken.to_vec()), broken);
    }
    #[test]
    fn windows_url_utf16_roundtrip() -> Result<()> {
        let original = "https://example.com/中文".as_bytes();
        assert_eq!(
            from_system("public.url", to_system("public.url", original)?),
            original
        );
        Ok(())
    }
}
