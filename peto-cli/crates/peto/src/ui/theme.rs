//! Colours of look A. They come from the Python CLI's theme, which adapts OpenCode's (MIT, (c) 2025 opencode) with Peto's
//! pink. The terminal's own background stays; only panels are painted.
use ratatui::{
    style::{Color, Modifier, Style},
    text::Span,
};

const fn rgb(hex: u32) -> Color {
    Color::Rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub primary: Color,
    pub on_primary: Color,
    pub text: Color,
    pub muted: Color,
    pub faint: Color,
    pub panel: Color,
    pub element: Color,
    pub popup: Color,
    pub border: Color,
    pub ok: Color,
    pub warning: Color,
    pub error: Color,
    pub info: Color,
    pub accent: Color,
    pub code: Color,
    pub added: Color,
    pub removed: Color,
    pub added_bg: Color,
    pub removed_bg: Color,
    pub selection: Color,
}

pub const DARK: Theme = Theme {
    primary: rgb(0xee9cad),
    on_primary: rgb(0x0a0a0a),
    text: rgb(0xeeeeee),
    muted: rgb(0x808080),
    faint: rgb(0x5a5a5a),
    panel: rgb(0x141414),
    element: rgb(0x1e1e1e),
    popup: rgb(0x262626),
    border: rgb(0x484848),
    ok: rgb(0x7fd88f),
    warning: rgb(0xf5a742),
    error: rgb(0xe06c75),
    info: rgb(0x56b6c2),
    accent: rgb(0x9d7cd8),
    code: rgb(0x7fd88f),
    added: rgb(0x4fd6be),
    removed: rgb(0xe06c75),
    added_bg: rgb(0x20303b),
    removed_bg: rgb(0x37222c),
    selection: rgb(0x3a4a6b),
};

pub const LIGHT: Theme = Theme {
    primary: rgb(0xb3345b),
    on_primary: rgb(0xffffff),
    text: rgb(0x1a1a1a),
    muted: rgb(0x6a6a6a),
    faint: rgb(0x8a8a8a),
    panel: rgb(0xf4f4f4),
    element: rgb(0xebebeb),
    popup: rgb(0xe2e2e2),
    border: rgb(0xb8b8b8),
    ok: rgb(0x2f7d45),
    warning: rgb(0x9a5b0a),
    error: rgb(0xc0282d),
    info: rgb(0x2a7482),
    accent: rgb(0x7b5bb6),
    code: rgb(0x2f7d45),
    added: rgb(0x1e725c),
    removed: rgb(0xc0282d),
    added_bg: rgb(0xd5ece4),
    removed_bg: rgb(0xf7dde0),
    selection: rgb(0xb9cdf2),
};

impl Theme {
    /// `PETO_THEME=light` or `dark` decides; otherwise the terminal's background does, and dark without an answer.
    pub fn choose(background: Option<[u8; 3]>) -> &'static Theme {
        match std::env::var("PETO_THEME").as_deref() {
            Ok("light") => return &LIGHT,
            Ok("dark") => return &DARK,
            _ => {}
        }
        let light = background.is_some_and(|[red, green, blue]| {
            // Perceived brightness, 0 to 255.
            (u32::from(red) * 299 + u32::from(green) * 587 + u32::from(blue) * 114) / 1000 > 140
        });
        if light { &LIGHT } else { &DARK }
    }
}

pub fn plain(text: impl Into<String>, color: Color) -> Span<'static> {
    Span::styled(text.into(), Style::new().fg(color))
}

pub fn bold(text: impl Into<String>, color: Color) -> Span<'static> {
    Span::styled(text.into(), Style::new().fg(color).add_modifier(Modifier::BOLD))
}

/// A filled label, used for buttons and the selected row.
pub fn label(text: impl Into<String>, color: Color, background: Color) -> Span<'static> {
    Span::styled(text.into(), Style::new().fg(color).bg(background))
}
