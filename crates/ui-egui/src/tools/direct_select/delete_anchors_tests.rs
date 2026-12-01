//! ⌫/Delete 에 Direct Selection 으로 고른 앵커(도구, 또는 셰이프 도구의 ⌘)는 그 앵커만 지우고
//! 레이어는 남긴다. 선택이 없으면 레이어 삭제 그대로.

use egui::Modifiers;
use photocraft_doc::{LayerContent, LayerId, Path};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

/// 셰이프 레이어 A(20..60)와 B(120..160)를 함께 선택.
fn app(tool: Tool) -> (PhotocraftApp, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    let a = app.session.execute("shape.create", json!({"kind": "rect", "rect": [20, 20, 40, 40], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    let b = app.session.execute("shape.create", json!({"kind": "rect", "rect": [120, 120, 40, 40], "fill": "#00ff00"})).unwrap()["layer"].as_u64().unwrap();
    app.session.execute("layer.select", json!({"layer": a, "mode": "add"})).unwrap();
    app.sync_views();
    app.ui.tool = tool;
    (app, a, b)
}

fn path(app: &PhotocraftApp, id: u64) -> Path {
    match &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Shape(sh) => sh.path.clone(),
        _ => panic!("shape"),
    }
}

fn knots(app: &PhotocraftApp, id: u64) -> usize {
    path(app, id).subpaths.iter().map(|sp| sp.knots.len()).sum()
}

fn click(app: &mut PhotocraftApp, at: [f64; 2], m: Modifiers) {
    tool_event(app, ToolEvent::Down { x: at[0], y: at[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: at[0], y: at[1] }, m);
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], m: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
}

fn press(app: &mut PhotocraftApp, key: egui::Key) {
    let ctx = egui::Context::default();
    let m = Modifiers::NONE;
    let raw = egui::RawInput {
        events: vec![egui::Event::ModifiersChanged(m), egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: m }],
        ..Default::default()
    };
    ctx.begin_pass(raw);
    crate::shortcuts::handle(app, &ctx);
    ctx.end_pass().textures_delta.clear();
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn layer_count(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

#[test]
fn a_shape_tools_command_selection_deletes_only_those_anchors_after_the_key_is_released() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let (mut app, a, _) = app(Tool::Rectangle);
        app.ui.group_tools = vec![Tool::DirectSelection];
        let (before, layers, n) = (path(&app, a), layer_count(&app), steps(&app));
        // ⌘-클릭(임시 Direct Selection)으로 한 모서리를 고르고 ⌘ 를 뗀다.
        click(&mut app, [20.0, 20.0], Modifiers::COMMAND);
        assert_eq!(app.ui.direct_selection.anchors.len(), 1, "{key:?}");
        press(&mut app, key);
        assert_eq!(layer_count(&app), layers, "{key:?}: the layer stays");
        assert_eq!(knots(&app, a), 3, "{key:?}: one anchor fewer");
        assert_eq!(steps(&app), n + 1, "{key:?}");
        assert!(app.session.undo());
        assert_eq!(path(&app, a), before, "{key:?}: one undo restores it");
    }
}

#[test]
fn without_an_anchor_selection_a_shape_tools_delete_still_deletes_the_layer() {
    let (mut app, _, _) = app(Tool::Rectangle);
    app.ui.group_tools = vec![Tool::DirectSelection];
    let layers = layer_count(&app);
    press(&mut app, egui::Key::Delete);
    assert!(layer_count(&app) < layers);
}

#[test]
fn the_direct_selection_tool_deletes_the_selected_anchors_of_every_selected_layer_in_one_step() {
    let (mut app, a, b) = app(Tool::DirectSelection);
    let (pa, pb, layers) = (path(&app, a), path(&app, b), layer_count(&app));
    click(&mut app, [20.0, 20.0], Modifiers::NONE);
    click(&mut app, [160.0, 160.0], Modifiers::SHIFT);
    let n = steps(&app);
    press(&mut app, egui::Key::Delete);
    assert_eq!((layer_count(&app), knots(&app, a), knots(&app, b)), (layers, 3, 3));
    assert_eq!(steps(&app), n + 1);
    assert!(app.ui.direct_selection.anchors.is_empty());
    assert!(app.session.undo());
    assert_eq!((path(&app, a), path(&app, b)), (pa, pb));
}

#[test]
fn selecting_every_anchor_falls_back_to_the_layer_delete() {
    let (mut app, _, _) = app(Tool::DirectSelection);
    drag(&mut app, [10.0, 10.0], [70.0, 70.0], Modifiers::NONE);
    assert_eq!(app.ui.direct_selection.anchors.len(), 4);
    let layers = layer_count(&app);
    press(&mut app, egui::Key::Delete);
    assert!(layer_count(&app) < layers, "deleting every anchor would empty the shape: the layer goes");
}
