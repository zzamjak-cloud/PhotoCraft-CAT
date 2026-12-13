//! Shape Builder · Knife 도구: 툴바 배치와 캔버스 이벤트로 구동한 결과.

use egui::Modifiers;
use photocraft_doc::{LayerContent, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::cat::lib::layer::{LayerKind, all_layers, select_layers};
use crate::panels::toolbar::TOOL_SECTIONS;
use crate::state::Tool;

fn app_with_rects() -> (PhotocraftApp, LayerId, LayerId) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 100, "height": 100})).unwrap();
    app.sync_views();
    let mut mk = |r: [f64; 4], c: &str| crate::cat::lib::layer::layer_id_of(&app.run("shape.create", json!({"kind": "rect", "rect": r, "fill": c})).unwrap()).unwrap();
    let a = mk([0.0, 0.0, 40.0, 40.0], "#ff0000");
    let b = mk([20.0, 20.0, 40.0, 40.0], "#0000ff");
    select_layers(&mut app, &[a, b]).unwrap();
    (app, a, b)
}

fn drag(app: &mut PhotocraftApp, pts: &[[f64; 2]], mods: Modifiers) {
    let Some((first, rest)) = pts.split_first() else { return };
    tool_event(app, ToolEvent::Down { x: first[0], y: first[1], pressure: 1.0 }, mods);
    for p in rest {
        tool_event(app, ToolEvent::Move { x: p[0], y: p[1], pressure: 1.0 }, mods);
    }
    let last = pts.last().copied().unwrap_or(*first);
    tool_event(app, ToolEvent::Up { x: last[0], y: last[1] }, mods);
}

fn shapes(app: &PhotocraftApp) -> Vec<LayerId> {
    all_layers(app).unwrap().into_iter().filter(|l| l.kind == LayerKind::Shape).map(|l| l.id).collect()
}

fn past(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

#[test]
fn both_tools_share_a_slot_after_the_selection_tools() {
    let slots: Vec<&[Tool]> = TOOL_SECTIONS.iter().flat_map(|s| s.iter().copied()).collect();
    let i = slots.iter().position(|s| *s == [Tool::ShapeBuilder, Tool::Knife]).expect("slot");
    assert_eq!(slots.get(i - 1).copied(), Some(&[Tool::PathSelection, Tool::DirectSelection][..]));
    assert_eq!(Tool::ShapeBuilder.key(), '\0');
    assert_eq!(Tool::Knife.label(), "Knife Tool");
}

#[test]
fn shape_builder_drag_unites_the_faces_it_crosses() {
    let (mut app, _a, _b) = app_with_rects();
    app.ui.tool = Tool::ShapeBuilder;
    let before = past(&app);
    drag(&mut app, &[[5.0, 5.0], [15.0, 15.0], [30.0, 30.0]], Modifiers::NONE);
    assert_eq!(shapes(&app).len(), 2, "합친 면 + 남은 오른쪽 면");
    assert_eq!(past(&app), before + 1);
    assert!(!app.ui.cat_vector.dragging());
}

#[test]
fn shape_builder_alt_drag_erases_the_face() {
    let (mut app, _a, _b) = app_with_rects();
    app.ui.tool = Tool::ShapeBuilder;
    drag(&mut app, &[[30.0, 30.0], [31.0, 31.0]], Modifiers::ALT);
    assert_eq!(shapes(&app).len(), 2);
    let st = app.session.active().unwrap();
    let areas: f64 = shapes(&app)
        .iter()
        .filter_map(|id| match &st.doc.layer(*id)?.content {
            LayerContent::Shape(_) => crate::cat::lib::shape::get_shape_region(&app, *id).ok(),
            _ => None,
        })
        .map(|p| vectorcraft_pathops::area(&p, vectorcraft_geom::FillRule::NonZero))
        .sum();
    assert!((areas - 2400.0).abs() < 1.0, "{areas}");
}

#[test]
fn shape_builder_without_a_selected_shape_reports_and_changes_nothing() {
    let (mut app, _a, _b) = app_with_rects();
    crate::cat::lib::layer::select_no_layers(&mut app).unwrap();
    app.ui.tool = Tool::ShapeBuilder;
    let before = past(&app);
    drag(&mut app, &[[5.0, 5.0], [6.0, 6.0]], Modifiers::NONE);
    assert!(app.ui.status_error);
    assert_eq!(past(&app), before);
}

#[test]
fn escape_cancels_an_in_progress_knife_drag() {
    let (mut app, a, _b) = app_with_rects();
    app.ui.tool = Tool::Knife;
    tool_event(&mut app, ToolEvent::Down { x: 10.0, y: -5.0, pressure: 1.0 }, Modifiers::NONE);
    tool_event(&mut app, ToolEvent::Move { x: 10.0, y: 50.0, pressure: 1.0 }, Modifiers::NONE);
    assert!(app.ui.cat_vector.dragging());
    crate::cat_vector_tools::cancel(&mut app);
    tool_event(&mut app, ToolEvent::Up { x: 10.0, y: 50.0 }, Modifiers::NONE);
    assert!(!app.ui.cat_vector.dragging());
    assert!(shapes(&app).contains(&a), "취소하면 자르지 않는다");
}

#[test]
fn knife_drag_cuts_the_selected_shapes_it_crosses() {
    let (mut app, a, b) = app_with_rects();
    app.ui.tool = Tool::Knife;
    let before = past(&app);
    // 왼쪽 위 사각형(0..40)만 가로지르는 세로선
    drag(&mut app, &[[10.0, -5.0], [10.0, 20.0], [10.0, 50.0]], Modifiers::NONE);
    let now = shapes(&app);
    assert!(!now.contains(&a) && now.contains(&b));
    assert_eq!(now.len(), 3);
    assert_eq!(past(&app), before + 1);
}
