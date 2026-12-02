//! ⌘+ / ⌘− / ⌘0 (Ctrl on Linux): zooms the whole window, text, spacing and images alike,
//! through `Window::set_zoom` (Acorn's GPUI patch). Remembered across launches.

use std::sync::atomic::{AtomicU32, Ordering};

use gpui_kit::*;

actions!(zoom, [ZoomIn, ZoomOut, ActualSize]);

const STEPS: [f32; 8] = [0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5];

static ZOOM: AtomicU32 = AtomicU32::new(0x3f80_0000); // 1.0

/// The window's zoom, 1 for actual size.
pub fn current() -> f32 {
    f32::from_bits(ZOOM.load(Ordering::Relaxed))
}

pub fn init(cx: &mut App) {
    let saved = crate::settings::handle(cx).read(cx).layer(&crate::settings::Scope::App).zoom.unwrap_or(1.);
    ZOOM.store(saved.clamp(STEPS[0], STEPS[STEPS.len() - 1]).to_bits(), Ordering::Relaxed);
    cx.bind_keys([
        KeyBinding::new(acorn_app::chord!("="), ZoomIn, None),
        KeyBinding::new(acorn_app::chord!("+"), ZoomIn, None),
        KeyBinding::new(acorn_app::chord!("shift-="), ZoomIn, None),
        KeyBinding::new(acorn_app::chord!("-"), ZoomOut, None),
        KeyBinding::new(acorn_app::chord!("0"), ActualSize, None),
    ]);
    cx.on_action(|_: &ZoomIn, cx| set(STEPS.iter().copied().find(|s| *s > current() + 0.001), cx));
    cx.on_action(|_: &ZoomOut, cx| set(STEPS.iter().rev().copied().find(|s| *s < current() - 0.001), cx));
    cx.on_action(|_: &ActualSize, cx| set(Some(1.), cx));
}

fn set(zoom: Option<f32>, cx: &mut App) {
    let Some(zoom) = zoom.filter(|z| *z != current()) else { return };
    ZOOM.store(zoom.to_bits(), Ordering::Relaxed);
    crate::settings::handle(cx).update(cx, |s, cx| {
        s.update(&crate::settings::Scope::App, |p| p.zoom = (zoom != 1.).then_some(zoom), cx)
    });
    // After the dispatch that asked for it: the window is busy until then.
    cx.defer(|cx| {
        for w in cx.windows() {
            let _ = w.update(cx, |_, window, cx| apply(window, cx));
        }
    });
}

/// Puts the window at the current zoom. The traffic lights are the system's and don't
/// zoom, so they move to stay centred in the (zoomed) 48px header.
pub fn apply(window: &mut Window, cx: &mut App) {
    let z = current();
    window.set_zoom(z, cx);
    #[cfg(target_os = "macos")]
    window.set_traffic_light_position(point(
        px(crate::theme::TRAFFIC_LIGHTS_AT.0),
        px(crate::theme::TRAFFIC_LIGHTS_AT.1 + 24. * (z - 1.)),
    ));
}

/// The left inset that clears the traffic lights, in the zoomed window's pixels.
pub fn lights_inset() -> f32 {
    if cfg!(target_os = "macos") { crate::theme::TRAFFIC_LIGHTS_WIDTH / current() } else { crate::theme::TRAFFIC_LIGHTS_WIDTH }
}
