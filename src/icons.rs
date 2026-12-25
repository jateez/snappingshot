//! Inline SVG icons (24×24, 2px round strokes) and a minimal tooltip view.
//!
//! Icons are compiled into the binary and served through [`Assets`] under static paths, so
//! a frame only passes a `&'static str` (no per-frame hashing or copying, unlike
//! `svg().data(..)`). GPUI rasterizes each icon once into its sprite atlas; the set is small
//! and fixed, so that cache is bounded.

use std::borrow::Cow;

use gpui::{
    AnyView, App, AppContext, AssetSource, Context, Hsla, IntoElement, ParentElement, Render,
    SharedString, Styled, Svg, Window, div, px, svg,
};

use crate::theme::Theme;

/// Declares the icon enum, its asset path and SVG body in one place.
macro_rules! icons {
    ($($name:ident => $file:literal, $body:literal;)*) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Icon { $($name,)* }

        impl Icon {
            const ALL: &[Icon] = &[$(Icon::$name,)*];

            fn path(self) -> &'static str {
                match self { $(Icon::$name => concat!("icons/", $file, ".svg"),)* }
            }

            fn data(self) -> &'static [u8] {
                match self {
                    $(Icon::$name => concat!(
                        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none" stroke="#000" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"##,
                        $body,
                        "</svg>"
                    ).as_bytes(),)*
                }
            }
        }
    };
}

icons! {
    Select => "select", r#"<path d="M4 8V5a1 1 0 0 1 1-1h3M16 4h3a1 1 0 0 1 1 1v3M20 16v3a1 1 0 0 1-1 1h-3M8 20H5a1 1 0 0 1-1-1v-3"/><path d="M12 9v6M9 12h6"/>"#;
    Rect => "rect", r#"<rect x="3.5" y="5" width="17" height="14" rx="2"/>"#;
    Ellipse => "ellipse", r#"<circle cx="12" cy="12" r="8.5"/>"#;
    Arrow => "arrow", r#"<path d="M5 19 19 5M10 5h9v9"/>"#;
    Line => "line", r#"<path d="M4 20 20 4"/><path d="M4 14v6h6" stroke-dasharray="2 3"/>"#;
    Pen => "pen", r#"<path d="M16.5 3.5a2.1 2.1 0 0 1 3 3L8 18l-4 1 1-4z"/>"#;
    Highlighter => "highlighter", r#"<path d="m9 11-5 5v3h3l5-5"/><path d="m14 4 6 6-7 7-6-6z"/><path d="M3 22h8" stroke-width="3"/>"#;
    Text => "text", r#"<path d="M5 6V4h14v2M12 4v16M9 20h6"/>"#;
    Sticker => "sticker", r#"<circle cx="12" cy="12" r="9"/><path d="M8.5 14.5a4.5 4.5 0 0 0 7 0M9 9.5h.01M15 9.5h.01"/>"#;
    BlackBar => "black-bar", r##"<rect x="3" y="8.5" width="18" height="7" rx="1.5" fill="#000"/>"##;
    WhiteBar => "white-bar", r#"<rect x="3" y="8.5" width="18" height="7" rx="1.5"/>"#;
    Blur => "blur", r##"<rect x="3.5" y="3.5" width="17" height="17" rx="2"/><path d="M8 8h2v2H8zM14 8h2v2h-2zM11 11h2v2h-2zM8 14h2v2H8zM14 14h2v2h-2z" fill="#000" stroke="none"/>"##;
    Eraser => "eraser", r#"<path d="m7 21-4-4 10-10 6 6-8 8z"/><path d="M11 21h10M8 12l6 6"/>"#;
    Picker => "picker", r#"<path d="m14 7 3 3M5 19l1.5-.5L17 8a2.1 2.1 0 0 0-3-3L3.5 15.5 3 17z"/><path d="m15 4 5 5"/>"#;
    Spotlight => "spotlight", r#"<circle cx="12" cy="12" r="3.5"/><path d="M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2"/>"#;
    Fill => "fill", r##"<rect x="4" y="4" width="16" height="16" rx="2"/><path d="M4 14 14 4M4 20 20 4M10 20 20 10" stroke-width="1.5"/>"##;
    Shadow => "shadow", r##"<rect x="3.5" y="3.5" width="13" height="13" rx="2"/><path d="M20.5 8v10.5a2 2 0 0 1-2 2H8" stroke-width="3" opacity=".5"/>"##;
    Loupe => "loupe", r#"<circle cx="10.5" cy="10.5" r="6.5"/><path d="m20 20-4.5-4.5M8 10.5h5M10.5 8v5"/>"#;
    Minus => "minus", r#"<path d="M5 12h14"/>"#;
    Plus => "plus", r#"<path d="M5 12h14M12 5v14"/>"#;
    Undo => "undo", r#"<path d="M9 14 4 9l5-5"/><path d="M4 9h10.5a5.5 5.5 0 0 1 0 11H11"/>"#;
    Redo => "redo", r#"<path d="m15 14 5-5-5-5"/><path d="M20 9H9.5a5.5 5.5 0 0 0 0 11H13"/>"#;
    Copy => "copy", r#"<rect x="8" y="8" width="13" height="13" rx="2"/><path d="M4 16V6a2 2 0 0 1 2-2h10"/>"#;
    Save => "save", r#"<path d="M12 3v12M7 10l5 5 5-5M5 21h14"/>"#;
    More => "more", r##"<circle cx="5" cy="12" r="1.5" fill="#000"/><circle cx="12" cy="12" r="1.5" fill="#000"/><circle cx="19" cy="12" r="1.5" fill="#000"/>"##;
    Help => "help", r#"<circle cx="12" cy="12" r="9"/><path d="M9.1 9a3 3 0 0 1 5.8 1c0 2-3 3-3 3M12 17h.01"/>"#;
    Close => "close", r#"<path d="M18 6 6 18M6 6l12 12"/>"#;
    Theme => "theme", r##"<circle cx="12" cy="12" r="9"/><path d="M12 3a9 9 0 0 1 0 18z" fill="#000"/>"##;
    Font => "font", r#"<path d="M4 7V4h16v3M9 20h6M12 4v16"/>"#;
    Checked => "checked", r#"<rect x="3.5" y="3.5" width="17" height="17" rx="3"/><path d="m8 12 3 3 5-6"/>"#;
    Unchecked => "unchecked", r#"<rect x="3.5" y="3.5" width="17" height="17" rx="3"/>"#;
    ModeRegion => "mode-region", r#"<rect x="3.5" y="5" width="17" height="14" rx="1.5" stroke-dasharray="3 3"/>"#;
    ModeFreeform => "mode-freeform", r#"<path d="M7 5c4-3 12-1 12 5s-6 4-8 7-6 3-7 0 0-9 3-12z" stroke-dasharray="3 3"/>"#;
    ModeWindow => "mode-window", r#"<rect x="3" y="4.5" width="18" height="15" rx="2"/><path d="M3 9h18M6.5 6.8h.01M9 6.8h.01"/>"#;
    ModeScreen => "mode-screen", r#"<rect x="2.5" y="4" width="19" height="13" rx="2"/><path d="M8 21h8M12 17v4"/>"#;
    Timer => "timer", r#"<circle cx="12" cy="13" r="8"/><path d="M12 9v4l2.5 2.5M9 2h6"/>"#;
    Record => "record", r##"<circle cx="12" cy="12" r="9"/><circle cx="12" cy="12" r="4" fill="#000"/>"##;
    Stop => "stop", r##"<rect x="6" y="6" width="12" height="12" rx="2" fill="#000"/>"##;
    CopyText => "copy-text", r#"<path d="M4 7V5a1 1 0 0 1 1-1h2M17 4h2a1 1 0 0 1 1 1v2M20 17v2a1 1 0 0 1-1 1h-2M7 20H5a1 1 0 0 1-1-1v-2M8 9h8M12 9v7"/>"#;
    Redact => "redact", r##"<path d="M4 7h16M4 12h6M4 17h16"/><rect x="12" y="10" width="8" height="4" rx="1" fill="#000"/>"##;
    Qr => "qr", r##"<rect x="3.5" y="3.5" width="6" height="6" rx="1"/><rect x="14.5" y="3.5" width="6" height="6" rx="1"/><rect x="3.5" y="14.5" width="6" height="6" rx="1"/><path d="M14 14h3v3h-3zM18 18h2.5v2.5H18zM14 20.5h2" /><path d="M6 6h1v1H6zM17 6h1v1h-1zM6 17h1v1H6z" fill="#000"/>"##;
    Crop => "crop", r#"<path d="M6 2v14a2 2 0 0 0 2 2h14M2 6h14a2 2 0 0 1 2 2v14"/>"#;
    Pin => "pin", r#"<path d="M12 17v5M9 3h6l-1 6 3 3v2H7v-2l3-3z"/>"#;
    Paint => "paint", r#"<path d="M12 21a9 9 0 1 1 9-9c0 2-1.5 3-3.5 3H16a2 2 0 0 0-1.5 3.3A1.5 1.5 0 0 1 13 21z"/><path d="M7.5 11h.01M10 7h.01M14.5 7h.01"/>"#;
    Share => "share", r#"<circle cx="18" cy="5" r="2.5"/><circle cx="6" cy="12" r="2.5"/><circle cx="18" cy="19" r="2.5"/><path d="m8.2 10.8 7.6-4.6M8.2 13.2l7.6 4.6"/>"#;
    Folder => "folder", r#"<path d="M3 6a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"/>"#;
    Link => "link", r#"<path d="M10 14a4 4 0 0 0 5.7 0l3-3a4 4 0 0 0-5.7-5.7l-1 1M14 10a4 4 0 0 0-5.7 0l-3 3a4 4 0 0 0 5.7 5.7l1-1"/>"#;
}

/// A 16px icon tinted with `color`.
pub fn icon(i: Icon, color: Hsla) -> Svg {
    svg().path(i.path()).size(px(16.)).flex_none().text_color(color)
}

/// Serves the embedded icons to GPUI (`Application::with_assets`).
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(Icon::ALL.iter().find(|i| i.path() == path).map(|i| Cow::Borrowed(i.data())))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Icon::ALL
            .iter()
            .map(|i| i.path())
            .filter(|p| p.starts_with(path))
            .map(SharedString::new_static)
            .collect())
    }
}

/// Hover label: a name plus an optional shortcut, e.g. "Box  r".
pub struct Tooltip {
    label: SharedString,
    key: Option<SharedString>,
    theme: &'static Theme,
}

impl Tooltip {
    /// A builder for `.tooltip(...)`.
    pub fn text(
        label: impl Into<SharedString>,
        key: Option<&'static str>,
        theme: &'static Theme,
    ) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
        let label = label.into();
        move |_, cx| {
            let label = label.clone();
            cx.new(|_: &mut Context<Tooltip>| Tooltip { label, key: key.map(Into::into), theme })
                .into()
        }
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let c = |rgb| crate::overlay::hsla(rgb, 1.0);
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(c(t.raised))
            .border_1()
            .border_color(c(t.border))
            .text_xs()
            .text_color(c(t.text))
            .child(self.label.clone())
            .children(self.key.clone().map(|k| div().text_color(c(t.muted)).child(k)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_is_served_and_parses_as_svg() {
        let mut paths = std::collections::HashSet::new();
        for &i in Icon::ALL {
            assert!(paths.insert(i.path()), "duplicate path for {i:?}");
            let data = Assets.load(i.path()).unwrap().expect("icon served");
            let text = std::str::from_utf8(&data).unwrap();
            assert!(text.starts_with("<svg") && text.ends_with("</svg>"), "{i:?}");
            // Must parse as SVG (catches typos in the inline markup).
            resvg::usvg::Tree::from_data(&data, &resvg::usvg::Options::default())
                .unwrap_or_else(|e| panic!("{i:?}: {e}"));
        }
        assert!(Assets.load("icons/nope.svg").unwrap().is_none());
    }
}
