//! 오버레이는 대상 패스만 보인다(Photoshop): 레이어 패널에서 선택한 셰이프 레이어의 윤곽·앵커만 그리고,
//! 선택하지 않은 셰이프 레이어는 포인터가 올라갔을 때 윤곽만 그린다. 누르면 대상이 되어 앵커가 보인다.

use egui::{Modifiers, Pos2, Shape};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// 셰이프 레이어 A(20..60, 활성)와 B(120..160).
fn app(tool: Tool) -> (PhotocraftApp, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    let b = app.session.execute("shape.create", json!({"kind": "rect", "rect": [120, 120, 40, 40], "fill": "#00ff00"})).unwrap()["layer"].as_u64().unwrap();
    let a = app.session.execute("shape.create", json!({"kind": "rect", "rect": [20, 20, 40, 40], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.sync_views();
    app.ui.tool = tool;
    (app, a, b)
}

/// 그린 앵커 사각형의 중심과 윤곽선의 점(문서 좌표 = 화면 좌표).
fn painted(app: &PhotocraftApp, direct: bool, mods: Modifiers) -> (Vec<Pos2>, Vec<Pos2>) {
    let ctx = egui::Context::default();
    let mut raw = egui::RawInput::default();
    raw.events.push(egui::Event::ModifiersChanged(mods));
    let mut out = ctx.run_ui(raw, |ui| {
        let painter = ui.painter().clone();
        let accent = egui::Color32::RED;
        if direct {
            super::draw_overlay(app, &painter, &|p| Pos2::new(p[0] as f32, p[1] as f32), accent, true);
        } else {
            let xf = crate::canvas::ViewXform {
                rect: egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(200.0, 200.0)),
                zoom: 1.0,
                center: [100.0, 100.0],
                flip: false,
                rotation: 0.0,
                aspect: 1.0,
            };
            let doc = app.session.active().unwrap().doc.clone();
            crate::vector_ui::draw_overlay(app, &painter, &xf, &doc);
        }
    });
    out.textures_delta.clear();
    let (mut anchors, mut lines) = (Vec::new(), Vec::new());
    for c in out.shapes {
        match c.shape {
            Shape::Rect(r) if (r.rect.width() - 6.0).abs() < 0.01 => anchors.push(r.rect.center()),
            Shape::Path(p) => lines.extend(p.points),
            _ => {}
        }
    }
    (anchors, lines)
}

fn near(pts: &[Pos2], at: [f32; 2]) -> bool {
    pts.iter().any(|p| (p.x - at[0]).abs() < 0.6 && (p.y - at[1]).abs() < 0.6)
}

#[test]
fn only_targeted_shape_layers_show_their_anchors() {
    for (tool, mods, direct) in [
        (Tool::DirectSelection, Modifiers::NONE, true),
        (Tool::Pen, Modifiers::COMMAND, true),
        (Tool::PathSelection, Modifiers::NONE, false),
        (Tool::Rectangle, Modifiers::COMMAND, false),
    ] {
        let (mut app, _a, b) = app(tool);
        let (anchors, lines) = painted(&app, direct, mods);
        assert!(near(&anchors, [20.0, 20.0]), "{tool:?}: the active layer's anchors");
        assert!(!near(&anchors, [120.0, 120.0]) && !near(&lines, [160.0, 120.0]), "{tool:?}: an unselected layer is not drawn");
        // 포인터가 올라가면 윤곽만.
        app.hover_doc = Some([140.0, 140.0]);
        let (anchors, lines) = painted(&app, direct, mods);
        assert!(near(&lines, [160.0, 120.0]), "{tool:?}: the hover outline");
        assert!(!near(&anchors, [120.0, 120.0]), "{tool:?}: no anchors on hover");
        app.hover_doc = None;
        // 레이어 패널에서 함께 선택하면 앵커가 보인다.
        app.run("layer.select", json!({"layer": b, "mode": "add"})).unwrap();
        let (anchors, _) = painted(&app, direct, mods);
        assert!(near(&anchors, [120.0, 120.0]) && near(&anchors, [20.0, 20.0]), "{tool:?}: both selected layers");
    }
}

/// 선택하지 않은 셰이프 레이어도 누르면 대상이 된다(Direct Selection).
#[test]
fn pressing_an_unselected_shape_layer_targets_it() {
    let (mut app, _a, b) = app(Tool::DirectSelection);
    tool_event(&mut app, ToolEvent::Down { x: 120.0, y: 120.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Up { x: 120.0, y: 120.0 }, Modifiers::NONE);
    assert_eq!(app.session.active().unwrap().active_layer.map(|l| l.0), Some(b));
    let (anchors, _) = painted(&app, true, Modifiers::NONE);
    assert!(near(&anchors, [120.0, 120.0]));
}
