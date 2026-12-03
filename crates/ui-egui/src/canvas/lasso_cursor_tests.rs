//! The Lasso's and the Polygonal Lasso's cursors: each its own icon (so the two read apart, as in
//! Photoshop), the crosshair for precise Other Cursors, and Caps Lock swapping the two.

use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

fn app(other: &str, caps_lock: bool) -> PhotocraftApp {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 64, "height": 64})).unwrap();
    app.run("prefs.set", json!({"path": "cursors.other", "value": other})).unwrap();
    app.caps_lock = caps_lock;
    app
}

/// The OS cursor asked for, and whether an icon was painted.
fn drawn(app: &PhotocraftApp, tool: Tool) -> (egui::CursorIcon, bool) {
    let ctx = egui::Context::default();
    ctx.begin_pass(egui::RawInput::default());
    let painter = ctx.layer_painter(egui::LayerId::background());
    let icon = super::lasso_cursor(app, &painter, egui::pos2(100.0, 100.0), tool);
    let mut out = ctx.end_pass();
    out.textures_delta.clear();
    (icon, !out.shapes.is_empty())
}

#[test]
fn standard_cursors_show_the_tool_icon() {
    for tool in [Tool::Lasso, Tool::PolygonLasso] {
        assert_eq!(drawn(&app("standard", false), tool), (egui::CursorIcon::None, true), "{tool:?}");
    }
}

#[test]
fn precise_cursors_and_caps_lock_swap_to_the_crosshair() {
    for tool in [Tool::Lasso, Tool::PolygonLasso] {
        assert_eq!(drawn(&app("precise", false), tool), (egui::CursorIcon::Crosshair, false), "{tool:?}");
        assert_eq!(drawn(&app("standard", true), tool), (egui::CursorIcon::Crosshair, false), "{tool:?}: Caps Lock");
        assert_eq!(drawn(&app("precise", true), tool), (egui::CursorIcon::None, true), "{tool:?}: both swap back");
    }
}
