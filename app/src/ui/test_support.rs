//! Headless UI tests: GPUI's test platform with real text shaping (cosmic-text, the text
//! system GPUI uses on Linux) and only kishi's bundled fonts, so every OS CI runs on lays out
//! exactly the same. Tests check what a frame actually paints (each glyph and quad, clipped
//! by its content mask), not just layout boxes. The native text systems can't be used here:
//! macOS builds its platform only on the main thread, and Windows paints no glyphs headless.

use gpui::{App, Bounds, Pixels, ScaledPixels, TestApp, Window, point, px, size};

/// Point kishi's data folders at an empty per-process folder and keep keys off the system
/// keyring, so tests never read or write the user's config.
pub fn isolate() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("kishi-ui-test-home-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        unsafe {
            std::env::set_var("KISHI_HOME", &dir);
            std::env::set_var("KISHI_NO_KEYRING", "1");
            std::env::remove_var("KISHI_SCRIPT");
        }
    });
}

pub fn app() -> TestApp {
    isolate();
    let text = gpui_wgpu::CosmicTextSystem::new_without_system_fonts(super::theme::UI_FONT);
    let mut app = TestApp::with_text_system(std::sync::Arc::new(text));
    app.update(|cx: &mut App| {
        crate::load_fonts(cx);
        super::input::bind_keys(cx);
        super::popup::bind_keys(cx);
    });
    app
}

/// The visible part of everything a frame paints, in logical pixels.
#[derive(Debug, Default)]
pub struct Painted {
    pub glyphs: Vec<Bounds<Pixels>>,
    pub quads: Vec<Bounds<Pixels>>,
    /// Glyphs only partly shown: cut off by the edge of whatever clips them.
    pub cut_glyphs: Vec<Bounds<Pixels>>,
}

impl Painted {
    pub fn of(window: &Window) -> Self {
        let scale = window.scale_factor();
        let scene = window.rendered_scene();
        let visible = |b: &Bounds<ScaledPixels>, mask: &Bounds<ScaledPixels>| {
            let v = b.intersect(mask);
            let f = |p: ScaledPixels| px(p.as_f32() / scale);
            (!v.is_empty()).then(|| Bounds::new(point(f(v.origin.x), f(v.origin.y)), size(f(v.size.width), f(v.size.height))))
        };
        let sprites = scene
            .monochrome_sprites
            .iter()
            .map(|s| (&s.bounds, &s.content_mask.bounds))
            .chain(scene.subpixel_sprites.iter().map(|s| (&s.bounds, &s.content_mask.bounds)));
        // A glyph's raster box has a pixel of antialiasing around the ink; less than that cut is nothing.
        let cut = |b: &Bounds<ScaledPixels>, mask: &Bounds<ScaledPixels>| {
            let v = b.intersect(mask);
            !v.is_empty()
                && (b.size.width.as_f32() - v.size.width.as_f32() > 1.5 * scale || b.size.height.as_f32() - v.size.height.as_f32() > 1.5 * scale)
        };
        let cut_glyphs = sprites.filter(|(b, m)| cut(b, m)).filter_map(|(b, m)| visible(b, m)).collect();
        Self {
            cut_glyphs,
            glyphs: scene
                .monochrome_sprites
                .iter()
                .filter_map(|s| visible(&s.bounds, &s.content_mask.bounds))
                .chain(scene.subpixel_sprites.iter().filter_map(|s| visible(&s.bounds, &s.content_mask.bounds)))
                .collect(),
            quads: scene.quads.iter().filter_map(|q| visible(&q.bounds, &q.content_mask.bounds)).collect(),
        }
    }

    /// Everything visible that isn't inside `area` (half a pixel of rounding allowed).
    pub fn outside(&self, area: Bounds<Pixels>) -> Vec<Bounds<Pixels>> {
        let tol = px(0.5);
        let inside = |b: &Bounds<Pixels>| {
            b.left() >= area.left() - tol && b.right() <= area.right() + tol && b.top() >= area.top() - tol && b.bottom() <= area.bottom() + tol
        };
        self.glyphs.iter().chain(&self.quads).filter(|b| !inside(b)).copied().collect()
    }

    /// The rightmost visible pixel of any glyph.
    pub fn glyph_right(&self) -> Pixels {
        self.glyphs.iter().map(|g| g.right()).fold(px(0.), |a, b| if b > a { b } else { a })
    }
}
