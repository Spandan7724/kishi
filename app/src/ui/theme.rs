//! The popup's visual values: sizes, type and colors.

use gpui::{Rgba, rgba};

pub const UI_FONT: &str = "Inter";
pub const MONO_FONT: &str = "JetBrains Mono";

pub const CARD_WIDTH: f32 = 440.;
pub const RADIUS: f32 = 12.;
/// Transparent space around the card inside the surface, so the shadow has room.
pub const SHADOW_PAD: f32 = 24.;
/// Minimum distance between the card and the monitor edge.
pub const EDGE_GAP: f32 = 12.;
/// Distance between the pointer and the card.
pub const POINTER_GAP: f32 = 14.;
/// Flip above the pointer when less room than this is left below.
pub const FLIP_BELOW: f32 = 300.;
/// The card grows with its content up to `min(MAX_HEIGHT, 62% of the monitor height)`.
pub const MAX_HEIGHT_FRACTION: f32 = 0.62;
pub const MAX_HEIGHT: f32 = 460.;
pub const MIN_CARD: f32 = 120.;

pub const PAD_X: f32 = 16.;
pub const TEXT_SIZE: f32 = 13.5;
pub const TEXT_LINE: f32 = 21.6; // 13.5 * 1.6
pub const SMALL_SIZE: f32 = 12.5;
pub const SMALL_LINE: f32 = 20.;
pub const CODE_SIZE: f32 = 12.;
pub const CODE_LINE: f32 = 19.2; // 12 * 1.6
pub const QUOTE_TOP: f32 = 13.;
pub const QUOTE_MAX_LINES: usize = 3;
pub const INPUT_PAD_TOP: f32 = 11.;
pub const INPUT_PAD_BOTTOM: f32 = 13.;

/// 90% opaque on Linux, where the compositor blurs what's behind the card. Elsewhere
/// nothing blurs it yet, and the text behind showed through the answer, so it's opaque.
pub fn card_bg() -> Rgba {
    if cfg!(target_os = "linux") { rgba(0x16171be6) } else { rgba(0x16171bff) }
}
pub fn hairline() -> Rgba {
    rgba(0xffffff17) // white 9%
}
pub fn divider() -> Rgba {
    rgba(0xffffff14) // white 8%
}
pub fn quote_rule() -> Rgba {
    rgba(0xffffff24) // white 14%
}
pub fn text_1() -> Rgba {
    rgba(0xffffffe0) // white 88%
}
pub fn text_2() -> Rgba {
    rgba(0xffffff8c) // white 55%
}
pub fn text_3() -> Rgba {
    rgba(0xffffff52) // white 32%
}
pub fn code_inline_bg() -> Rgba {
    rgba(0xffffff12) // white 7%
}
pub fn code_block_bg() -> Rgba {
    rgba(0x00000047) // black 28%
}
pub fn code_block_text() -> Rgba {
    rgba(0xe3e6ebff)
}
pub fn selection_bg() -> Rgba {
    rgba(0x7896ff52) // rgba(120,150,255,.32)
}
pub fn kbd_bg() -> Rgba {
    rgba(0xffffff12)
}
pub fn row_active() -> Rgba {
    rgba(0xffffff0f) // white 6%, the hover/selected row
}
