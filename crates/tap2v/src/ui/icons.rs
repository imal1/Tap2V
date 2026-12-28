use gpui::{prelude::*, *};

pub(super) fn icon(name: &str, color: u32, side: f32) -> Svg {
    let path = match name {
        "search" => "M17.5 17.5 22 22M19 10.5a8 8 0 1 1-16 0 8 8 0 0 1 16 0Z",
        "list" => "M8 6H21M8 12H21M8 18H21M3 6h.6M3 12h.6M3 18h.6",
        "split" => {
            "M4 4H20Q21 4 21 5V19Q21 20 20 20H4Q3 20 3 19V5Q3 4 4 4ZM10 4V20M6 8H7M6 12H7M6 16H7"
        }
        "grid" => "M4 4h6v6H4zM14 4h6v6h-6zM4 14h6v6H4zM14 14h6v6h-6z",
        "pin" => "M14 3L21 10M16 5l-6 5-4 1-1 1 7 7 1-1 1-4 5-6M4 20l4-4",
        "settings" => {
            "M9.5 3 10 1.8h4L15 5l2 .8 2.4-1.1 2.3 3.7-2 2.3v2.6l2 2.3-2.3 3.7-2.4-1.1-2 .8-1 3.2h-4L9 19l-2-.8-2.4 1.1-2.3-3.7 2-2.3v-2.6l-2-2.3 2.3-3.7L7 5.8 9 5ZM15.4 12a3.4 3.4 0 1 1-6.8 0 3.4 3.4 0 0 1 6.8 0Z"
        }
        "download" => "M12 3v12M7 10l5 5 5-5M4 15v5h16v-5",
        "plus" => "M5 12H19M12 5V19",
        "minus" => "M5 12H19",
        "down" => "M6 9l6 6 6-6",
        "next" => "M9 5l7 7-7 7",
        "back" => "M14 5l-7 7 7 7",
        "close" => "M6 6l12 12M18 6 6 18",
        "check" => "M4 13l5 5L20 6",
        "checklist" => "M4 5h16v14H4zM8 12l3 3 5-6",
        "text" => "M4 7V4H20V7M12 4V20M8 20H16",
        "rich" => "M4 4H20M4 9H20M4 14H14M4 19H10M16 19l3-6 3 6M17 17h4",
        "file" => "M6 2h8l5 5v15H5V2Z M13 2v6h6M8 13h8M8 17h6",
        "pdf" => "M6 2h8l5 5v15H5V2ZM13 2v6h6M8 17l4-7 4 7-4-2z",
        "image" => {
            "M4 3h16q1 0 1 1v16q0 1-1 1H4q-1 0-1-1V4q0-1 1-1ZM4 18l6-6 4 4 3-3 4 4M17 8a1.5 1.5 0 1 1-3 0 1.5 1.5 0 0 1 3 0Z"
        }
        "color" => "M20 10a8 8 0 1 1-8-8c5 0 9 3 9 7 0 6-8 2-7 7M7 10h.4M10 6h.4M15 7h.4",
        "link" => "M10 14l4-4M8 10l-3 3a4.3 4.3 0 0 0 6 6l3-3M16 14l3-3a4.3 4.3 0 0 0-6-6l-3 3",
        "copy" => {
            "M9 8h11q1 0 1 1v11q0 1-1 1H9q-1 0-1-1V9q0-1 1-1ZM5 16H4q-1 0-1-1V4q0-1 1-1h11q1 0 1 1v1"
        }
        "return" => "M20 5v8q0 2-2 2H4M9 10l-5 5 5 5",
        "edit" => "M4 16L17 3l4 4L8 20l-5 1zM14 6l4 4M13 20h8",
        "trash" => "M3 6h18M9 3h6M6 6l1 15h10l1-15M10 10v7M14 10v7",
        "eye" => "M2 12Q12-3 22 12 12 27 2 12ZM15 12a3 3 0 1 1-6 0 3 3 0 0 1 6 0Z",
        "pause" => "M8 5v14M16 5v14",
        "play" => "M6 4l13 8-13 8Z",
        "filter" => "M3 5h18l-7 8v6l-4 2v-8Z",
        "folder" => "M3 5h7l3 3h8v12H3z",
        "history" => "M4 6v5h5M4 11A8.5 8.5 0 1 1 6 18M12 7v5l4 2",
        "expand" => "M4 10V4h6M14 4h6v6M20 14v6h-6M4 14v6h6",
        "shield" => "M12 2l8 4v5q0 7-8 11-8-4-8-11V6ZM8 11l3 3 5-5",
        "sync" => "M4 10a8 8 0 0 1 14-4l2 3M20 4v5h-5M20 14a8 8 0 0 1-14 4l-2-3M4 20v-5h5",
        "box" => "M3 7l9-5 9 5v10l-9 5-9-5zM3 7l9 5 9-5M12 12v10",
        "share" => "M12 15V3M7 8l5-5 5 5M5 12H3v9h18v-9h-2",
        "save" => "M4 16v5h16v-5M12 3v13M7 11l5 5 5-5",
        "keyboard" => {
            "M2 5h20v14H2zM6 9h.1M10 9h.1M14 9h.1M18 9h.1M6 12h.1M10 12h.1M14 12h.1M18 12h.1M8 15h8"
        }
        "clipboard" => "M8 5H5v16h14V5h-3M9 3h6v4H9zM8 12h8M8 16h5",
        "star" => "M12 2l3 6 7 1-5 5 1 7-6-3-6 3 1-7-5-5 7-1z",
        _ => "M5 12h.2M12 12h.2M19 12h.2",
    };
    let width = if name == "more" { 3.3 } else { 1.8 };
    let svg_data = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24"><path d="{path}" fill="none" stroke="black" stroke-width="{width}" stroke-linejoin="round" stroke-linecap="round"/></svg>"#
    );
    svg()
        .data(svg_data.as_bytes())
        .size(px(side))
        .flex_shrink_0()
        .text_color(rgb(color))
}

pub(super) fn brand() -> impl IntoElement {
    div()
        .relative()
        .size(px(28.))
        .flex_shrink_0()
        .rounded(px(8.))
        .bg(rgb(0x4068eb))
        .child(
            div()
                .absolute()
                .top(px(5.))
                .left(px(5.))
                .w(px(12.))
                .h(px(14.))
                .rounded(px(3.))
                .border_2()
                .border_color(rgb(0xaec7ff)),
        )
        .child(
            div()
                .absolute()
                .top(px(9.))
                .left(px(10.))
                .w(px(13.))
                .h(px(14.))
                .rounded(px(3.))
                .bg(rgb(0xffffff))
                .child(
                    div()
                        .absolute()
                        .top(px(4.))
                        .left(px(3.))
                        .w(px(7.))
                        .h(px(2.))
                        .rounded_full()
                        .bg(rgb(0x4068eb)),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(8.))
                        .left(px(3.))
                        .w(px(5.))
                        .h(px(2.))
                        .rounded_full()
                        .bg(rgb(0x4068eb)),
                ),
        )
}
