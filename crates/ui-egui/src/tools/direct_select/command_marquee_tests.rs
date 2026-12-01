//! 펜 + ⌘(임시 Direct Selection): 빈 캔버스에서 마키로 셰이프 레이어의 앵커를 고르고, 고른 앵커 하나를
//! ⌘-드래그하면 고른 앵커가 모두 함께 움직인다(한 History 단계). 둥근 사각형도 같다.

use egui::Modifiers;
use photocraft_doc::{LayerContent, Path};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::state::Tool;

fn app(shape: serde_json::Value) -> PhotocraftApp {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.session.execute("file.new", json!({"width": 200, "height": 200})).unwrap();
    app.session.execute("shape.create", shape).unwrap();
    app.sync_views();
    app.ui.tool = Tool::Pen;
    app
}

fn path(app: &PhotocraftApp) -> Path {
    let st = app.session.active().unwrap();
    match &st.doc.layer(st.active_layer.unwrap()).unwrap().content {
        LayerContent::Shape(sh) => sh.path.clone(),
        _ => panic!("shape"),
    }
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], m: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
}

#[test]
fn pen_command_marquee_then_drag_moves_every_selected_anchor() {
    for shape in [
        json!({"kind": "rect", "rect": [20, 20, 60, 60], "fill": "#ff0000"}),
        json!({"kind": "rect", "rect": [20, 20, 60, 60], "radius": 10, "fill": "#ff0000"}),
    ] {
        let mut app = app(shape.clone());
        let cmd = Modifiers::COMMAND;
        let before = path(&app);
        let left: Vec<[usize; 2]> = before.subpaths[0].knots.iter().enumerate().filter(|(_, k)| k.anchor.x < 40.0).map(|(i, _)| [0, i]).collect();
        assert!(left.len() >= 2, "{shape}");
        drag(&mut app, [5.0, 5.0], [35.0, 95.0], cmd);
        let mut picked = app.ui.direct_selection.anchors.clone();
        picked.sort_unstable();
        assert_eq!(picked, left, "{shape}: the marquee selects the left anchors");
        let steps = app.session.active().unwrap().history.past_len();
        let grab = before.subpaths[0].knots[left[0][1]].anchor;
        drag(&mut app, [grab.x, grab.y], [grab.x + 5.0, grab.y + 10.0], cmd);
        let after = path(&app);
        for (i, (a, b)) in before.subpaths[0].knots.iter().zip(&after.subpaths[0].knots).enumerate() {
            let d = if left.contains(&[0, i]) { (5.0, 10.0) } else { (0.0, 0.0) };
            assert_eq!((b.anchor.x - a.anchor.x, b.anchor.y - a.anchor.y), d, "{shape}: knot {i}");
        }
        assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1, "{shape}: one step");
        assert!(app.session.undo());
        assert_eq!(path(&app), before, "{shape}");
    }
}
