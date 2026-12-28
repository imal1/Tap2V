//! Shared, deterministic and entirely synthetic history for the QA binaries.
use tap2v_core::{Capture, Item, Representation};

pub fn sample(i: usize) -> Capture {
    let mut clip = match i % 10 {
        0 => Capture {
            items: vec![Item {
                files: vec![format!("/tmp/{i}/测试.png")],
                ..Default::default()
            }],
            ..Default::default()
        },
        1 => Capture::text(format!("https://example.org/{i}/project")),
        2 => {
            let mut clip = Capture::text(format!("Release {i}"));
            clip.items[0].formats = vec![
                Representation {
                    uti: "public.rtf".into(),
                    data: format!(r"{{\rtf1\ansi \b Release\b0  {i}}}").into_bytes(),
                },
                Representation {
                    uti: "public.html".into(),
                    data: format!("<b>Release</b> {i}").into_bytes(),
                },
            ];
            clip
        }
        3 => Capture::text(format!("#{i:06x}")),
        4 => {
            // The first icon resource is a standalone 16×16 PNG. Keep its
            // bytes intact and distinguish clips with a second representation.
            let ico = include_bytes!("../../../../packaging/windows/Tap2V.ico");
            let number =
                |offset| u32::from_le_bytes(ico[offset..offset + 4].try_into().unwrap()) as usize;
            let start = number(18);
            let mut clip = Capture::image(ico[start..start + number(14)].to_vec());
            clip.items[0].formats.push(Representation {
                uti: "app.tap2v.fixture-id".into(),
                data: i.to_string().into_bytes(),
            });
            clip
        }
        _ => Capture::text(format!("项目 {} · release #{i} · 标签 {}", i % 31, i % 13)),
    };
    clip.app = "Tap2V QA".into();
    clip
}
