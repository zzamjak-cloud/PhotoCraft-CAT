//! 레이어 패널에서 여러 셰이프 레이어를 함께 선택했을 때(⇧): Direct Selection 의 마키·⇧-클릭이 그
//! 레이어들의 앵커를 함께 고르고, 드래그·화살표가 모두를 한 History 단계로 옮긴다(Photoshop).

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

fn knot(p: &Path, at: [f64; 2]) -> usize {
    p.subpaths[0].knots.iter().position(|k| (k.anchor.x - at[0]).abs() < 1e-6 && (k.anchor.y - at[1]).abs() < 1e-6).unwrap()
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], m: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, m);
}

fn click(app: &mut PhotocraftApp, at: [f64; 2], m: Modifiers) {
    tool_event(app, ToolEvent::Down { x: at[0], y: at[1], pressure: 1.0 }, m);
    tool_event(app, ToolEvent::Up { x: at[0], y: at[1] }, m);
}

/// 고른 앵커 전부: (레이어, 앵커) 쌍.
fn picked(app: &PhotocraftApp) -> Vec<(u64, [usize; 2])> {
    let ds = &app.ui.direct_selection;
    let mut out: Vec<(u64, [usize; 2])> = Vec::new();
    for (r, anchors) in ds.target.iter().map(|t| (*t, ds.anchors.clone())).chain(ds.extra.iter().cloned()) {
        if let super::PathRef::Layer(id) = r {
            out.extend(anchors.into_iter().map(|a| (id, a)));
        }
    }
    out.sort_unstable();
    out
}

fn steps(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn a_marquee_selects_anchors_on_every_selected_layer_and_a_drag_moves_them_all() {
    for (tool, m) in [(Tool::DirectSelection, Modifiers::NONE), (Tool::Pen, Modifiers::COMMAND)] {
        let (mut app, a, b) = app(tool);
        let (pa, pb) = (path(&app, a), path(&app, b));
        drag(&mut app, [10.0, 10.0], [130.0, 130.0], m);
        let mut want: Vec<(u64, [usize; 2])> = (0..4).map(|k| (a, [0, k])).chain([(b, [0, knot(&pb, [120.0, 120.0])])]).collect();
        want.sort_unstable();
        assert_eq!(picked(&app), want, "{tool:?}: A's four anchors and B's top-left one");
        let n = steps(&app);
        drag(&mut app, [60.0, 60.0], [65.0, 70.0], m);
        let (qa, qb) = (path(&app, a), path(&app, b));
        for k in 0..4 {
            assert_eq!((qa.subpaths[0].knots[k].anchor.x - pa.subpaths[0].knots[k].anchor.x, qa.subpaths[0].knots[k].anchor.y - pa.subpaths[0].knots[k].anchor.y), (5.0, 10.0), "{tool:?}");
        }
        let kb = knot(&pb, [120.0, 120.0]);
        assert_eq!((qb.subpaths[0].knots[kb].anchor.x, qb.subpaths[0].knots[kb].anchor.y), (125.0, 130.0), "{tool:?}: B's anchor moves along");
        let other = knot(&pb, [160.0, 160.0]);
        assert_eq!(qb.subpaths[0].knots[other].anchor, pb.subpaths[0].knots[other].anchor, "{tool:?}: unselected anchors stay");
        assert_eq!(steps(&app), n + 1, "{tool:?}: one step");
        assert_eq!(app.session.active().unwrap().selected_layers().len(), 2, "{tool:?}: both layers stay selected");
        assert!(app.session.undo());
        assert_eq!((path(&app, a), path(&app, b)), (pa, pb), "{tool:?}");
    }
}

#[test]
fn shift_click_adds_an_anchor_of_another_selected_layer_and_arrows_nudge_both() {
    let (mut app, a, b) = app(Tool::DirectSelection);
    let (pa, pb) = (path(&app, a), path(&app, b));
    let (ka, kb) = (knot(&pa, [20.0, 20.0]), knot(&pb, [160.0, 160.0]));
    click(&mut app, [20.0, 20.0], Modifiers::NONE);
    click(&mut app, [160.0, 160.0], Modifiers::SHIFT);
    let mut want = vec![(a, [0, ka]), (b, [0, kb])];
    want.sort_unstable();
    assert_eq!(picked(&app), want);
    // 드래그는 둘 다.
    let n = steps(&app);
    drag(&mut app, [160.0, 160.0], [150.0, 150.0], Modifiers::NONE);
    assert_eq!((path(&app, a).subpaths[0].knots[ka].anchor.x, path(&app, b).subpaths[0].knots[kb].anchor.x), (10.0, 150.0));
    assert_eq!(steps(&app), n + 1);
    // 화살표도 둘 다, 한 단계.
    let ctx = egui::Context::default();
    let raw = egui::RawInput {
        events: vec![egui::Event::Key { key: egui::Key::ArrowRight, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }],
        ..Default::default()
    };
    ctx.begin_pass(raw);
    assert!(super::arrow_keys(&mut app, &ctx));
    ctx.end_pass().textures_delta.clear();
    assert_eq!((path(&app, a).subpaths[0].knots[ka].anchor.x, path(&app, b).subpaths[0].knots[kb].anchor.x), (11.0, 151.0));
    assert_eq!(steps(&app), n + 2);
    // 다른 레이어의 앵커를 ⇧ 없이 누르면 그것 하나만.
    click(&mut app, [61.0, 20.0], Modifiers::NONE);
    assert_eq!(picked(&app), vec![(a, [0, knot(&pa, [60.0, 20.0])])]);
}

/// 레이어 하나만 선택했으면 마키는 예전처럼 그 패스만 고른다.
#[test]
fn a_single_selected_layer_keeps_the_single_target_marquee() {
    let (mut app, a, b) = app(Tool::DirectSelection);
    app.run("layer.select", json!({"layer": b})).unwrap();
    drag(&mut app, [10.0, 10.0], [130.0, 130.0], Modifiers::NONE);
    assert!(app.ui.direct_selection.extra.is_empty());
    assert_eq!(picked(&app).iter().map(|(l, _)| *l).collect::<std::collections::BTreeSet<_>>().len(), 1);
    let _ = a;
}

/// 셰이프 도구 + ⌘ 가 임시 Direct Selection 이어도(툴바에서 마지막으로 고른 것) 같다.
#[test]
fn the_shape_tools_command_direct_selection_marquees_across_selected_layers() {
    let (mut app, a, b) = app(Tool::Rectangle);
    app.ui.remember_group_tool(Tool::DirectSelection);
    let (pa, pb) = (path(&app, a), path(&app, b));
    drag(&mut app, [10.0, 10.0], [130.0, 130.0], Modifiers::COMMAND);
    let mut want: Vec<(u64, [usize; 2])> = (0..4).map(|k| (a, [0, k])).chain([(b, [0, knot(&pb, [120.0, 120.0])])]).collect();
    want.sort_unstable();
    assert_eq!(picked(&app), want);
    let n = steps(&app);
    drag(&mut app, [20.0, 20.0], [22.0, 23.0], Modifiers::COMMAND);
    let kb = knot(&pb, [120.0, 120.0]);
    assert_eq!((path(&app, b).subpaths[0].knots[kb].anchor.x, path(&app, b).subpaths[0].knots[kb].anchor.y), (122.0, 123.0));
    assert_eq!(path(&app, a).subpaths[0].knots[0].anchor.x - pa.subpaths[0].knots[0].anchor.x, 2.0);
    assert_eq!(steps(&app), n + 1);
}

/// 레이어 패널에서 함께 선택한 레이어의 선택을 풀면(새 리비전) 고른 앵커가 풀리고, 이후 드래그는 그
/// 레이어를 건드리지 않는다. 단일 대상에서 레이어 선택이 바뀔 때와 같다.
#[test]
fn deselecting_a_layer_in_the_panel_drops_its_anchors() {
    let (mut app, a, b) = app(Tool::DirectSelection);
    let pb = path(&app, b);
    drag(&mut app, [10.0, 10.0], [130.0, 130.0], Modifiers::NONE);
    assert!(picked(&app).iter().any(|(l, _)| *l == b));
    // 활성(A)은 그대로, B 만 선택 해제(⌘-클릭과 같은 `remove`).
    app.run("layer.select", json!({"layer": b, "mode": "remove"})).unwrap();
    assert_eq!(super::targeted_layer_ids(&app), vec![a, a]);
    tool_event(&mut app, ToolEvent::Move { x: 0.0, y: 0.0, pressure: 1.0 }, Modifiers::NONE);
    assert!(picked(&app).iter().all(|(l, _)| *l == a), "{:?}", picked(&app));
    assert!(app.ui.direct_selection.extra.is_empty());
    drag(&mut app, [60.0, 60.0], [65.0, 60.0], Modifiers::NONE);
    assert_eq!(path(&app, b), pb, "B no longer moves");
    assert_eq!(path(&app, a).subpaths[0].knots[knot(&path(&app, a), [65.0, 60.0])].anchor.x, 65.0);
}
