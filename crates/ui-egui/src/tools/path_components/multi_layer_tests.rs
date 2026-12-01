//! 여러 셰이프 레이어에 걸친 Path Selection 컴포넌트 선택(Photoshop): ⇧-클릭·마키로 고르고, 드래그·
//! ⌥ 드래그·방향키·Delete·⌘C/⌘V·⌘J 가 모두에 한 단계로 듣는다.

use egui::{Key, Modifiers};
use photocraft_doc::{LayerContent, LayerId, Path};
use serde_json::json;

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, tool_event};
use crate::direct_select::PathRef;
use crate::state::Tool;

const SHIFT: Modifiers = Modifiers::SHIFT;
const NONE: Modifiers = Modifiers::NONE;

/// 셰이프 레이어 두 개(A 아래, B 위), 각각 정사각형 컴포넌트 둘: A 는 (10,10)·(10,100), B 는
/// (100,10)·(100,100), 한 변 40. B 가 활성, 도구는 Path Selection.
fn two_layers() -> (PhotocraftApp, u64, u64) {
    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let mut layer = |x: f64| {
        let id = app.run("shape.create", json!({"kind": "rect", "rect": [x, 10, 40, 40], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
        let sq = |x: f64, y: f64| json!({"closed": true, "knots": [[x, y], [x + 40.0, y], [x + 40.0, y + 40.0], [x, y + 40.0]]});
        app.run("shape.edit", json!({"layer": id, "path": {"subpaths": [sq(x, 10.0), sq(x, 100.0)]}})).unwrap();
        id
    };
    let a = layer(10.0);
    let b = layer(100.0);
    app.ui.tool = Tool::PathSelection;
    (app, a, b)
}

fn path(app: &PhotocraftApp, id: u64) -> Path {
    match &app.session.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
        LayerContent::Shape(sh) => sh.path.clone(),
        _ => panic!("not a shape layer"),
    }
}

fn first(app: &PhotocraftApp, id: u64, s: usize) -> (f64, f64) {
    let a = path(app, id).subpaths[s].knots[0].anchor;
    (a.x, a.y)
}

fn history(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().history.past_len()
}

fn layers(app: &PhotocraftApp) -> usize {
    app.session.active().unwrap().doc.layers.len()
}

fn targeted(app: &PhotocraftApp) -> Vec<u64> {
    app.session.active().unwrap().selected_layers().into_iter().map(|l| l.0).collect()
}

fn active(app: &PhotocraftApp) -> u64 {
    app.session.active().unwrap().active_layer.unwrap().0
}

/// 레이어별로 고른 컴포넌트(레이어 id 순).
fn picked(app: &PhotocraftApp) -> Vec<(u64, Vec<usize>)> {
    let mut out: Vec<(u64, Vec<usize>)> =
        super::entries(app).into_iter().map(|(r, _, h)| (if let PathRef::Layer(id) = r { id } else { u64::MAX }, h)).collect();
    out.sort_unstable();
    out
}

fn click(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: at[0], y: at[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: at[0], y: at[1] }, mods);
}

fn drag(app: &mut PhotocraftApp, from: [f64; 2], to: [f64; 2], mods: Modifiers) {
    tool_event(app, ToolEvent::Down { x: from[0], y: from[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Move { x: to[0], y: to[1], pressure: 1.0 }, mods);
    tool_event(app, ToolEvent::Up { x: to[0], y: to[1] }, mods);
}

fn key(app: &mut PhotocraftApp, ctx: &egui::Context, key: Key, modifiers: Modifiers) {
    let raw = egui::RawInput {
        events: vec![egui::Event::ModifiersChanged(modifiers), egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers }],
        ..Default::default()
    };
    ctx.begin_pass(raw);
    crate::shortcuts::handle(app, ctx);
    ctx.end_pass().textures_delta.clear();
}

/// A 의 첫 컴포넌트를 클릭하고 B 의 첫 컴포넌트를 ⇧-클릭.
fn pick_both(app: &mut PhotocraftApp) {
    click(app, [30.0, 30.0], NONE);
    click(app, [120.0, 30.0], SHIFT);
}

/// ⇧-클릭이 다른 레이어의 컴포넌트를 더하고(그 레이어도 레이어 패널에서 함께 선택), 다시 ⇧-클릭하면 뺀다.
/// 고른 것이 아닌 컴포넌트를 그냥 클릭하면 그 레이어 하나만 남는다.
#[test]
fn shift_click_selects_components_on_two_layers() {
    let (mut app, a, b) = two_layers();
    click(&mut app, [30.0, 30.0], NONE);
    assert_eq!((picked(&app), targeted(&app)), (vec![(a, vec![0])], vec![a]));
    click(&mut app, [120.0, 30.0], SHIFT);
    assert_eq!(picked(&app), vec![(a, vec![0]), (b, vec![0])]);
    assert_eq!((targeted(&app), active(&app)), (vec![a, b], b), "B is added to the Layers panel selection and active");
    click(&mut app, [30.0, 120.0], SHIFT);
    assert_eq!(picked(&app), vec![(a, vec![0, 1]), (b, vec![0])]);
    click(&mut app, [30.0, 30.0], SHIFT);
    assert_eq!(picked(&app), vec![(a, vec![1]), (b, vec![0])], "⇧-click on a selected component removes it");
    click(&mut app, [120.0, 120.0], NONE);
    assert_eq!((picked(&app), targeted(&app)), (vec![(b, vec![1])], vec![b]), "a plain click starts over");
}

/// 드래그는 두 레이어의 고른 컴포넌트를 함께 옮긴다(한 단계). 다른 레이어의 고른 컴포넌트를 눌러도 같다.
#[test]
fn drag_moves_components_on_every_layer_in_one_step() {
    let (mut app, a, b) = two_layers();
    pick_both(&mut app);
    let (pa, pb, steps) = (path(&app, a), path(&app, b), history(&app));
    drag(&mut app, [120.0, 30.0], [125.0, 35.0], NONE);
    assert_eq!((first(&app, a, 0), first(&app, a, 1)), ((15.0, 15.0), (10.0, 100.0)));
    assert_eq!((first(&app, b, 0), first(&app, b, 1)), ((105.0, 15.0), (100.0, 100.0)));
    assert_eq!(history(&app), steps + 1);
    assert_eq!(picked(&app), vec![(a, vec![0]), (b, vec![0])], "the selection follows the move");
    // A(활성 아님)의 고른 컴포넌트에서 시작해도 둘 다.
    drag(&mut app, [35.0, 35.0], [40.0, 35.0], NONE);
    assert_eq!((first(&app, a, 0), first(&app, b, 0)), ((20.0, 15.0), (110.0, 15.0)));
    assert_eq!((history(&app), active(&app), targeted(&app)), (steps + 2, a, vec![a, b]));
    assert!(app.session.undo() && app.session.undo());
    assert_eq!((path(&app, a), path(&app, b)), (pa, pb));
}

/// ⌥ 드래그는 각 레이어에 사본을 만들고 사본을 고른다(한 단계).
#[test]
fn alt_drag_duplicates_on_every_layer_in_one_step() {
    let (mut app, a, b) = two_layers();
    pick_both(&mut app);
    let steps = history(&app);
    let copies = {
        tool_event(&mut app, ToolEvent::Down { x: 120.0, y: 30.0, pressure: 1.0 }, Modifiers::ALT);
        tool_event(&mut app, ToolEvent::Move { x: 120.0, y: 60.0, pressure: 1.0 }, Modifiers::ALT);
        super::duplicate_preview(&app, [0.0, 30.0]).expect("the copies are previewed")
    };
    assert_eq!(copies.subpaths.len(), 2, "both layers' copies show");
    tool_event(&mut app, ToolEvent::Up { x: 120.0, y: 60.0 }, Modifiers::ALT);
    assert_eq!((path(&app, a).subpaths.len(), path(&app, b).subpaths.len()), (3, 3));
    assert_eq!((first(&app, a, 0), first(&app, a, 2), first(&app, b, 2)), ((10.0, 10.0), (10.0, 40.0), (100.0, 40.0)));
    assert_eq!(history(&app), steps + 1);
    assert_eq!(picked(&app), vec![(a, vec![2]), (b, vec![2])]);
}

/// Delete 는 각 레이어의 고른 컴포넌트를 지운다(한 단계). 모든 컴포넌트를 고른 레이어는 레이어째.
#[test]
fn delete_removes_components_on_every_layer_and_emptied_layers() {
    let ctx = egui::Context::default();
    let (mut app, a, b) = two_layers();
    pick_both(&mut app);
    let (steps, n) = (history(&app), layers(&app));
    key(&mut app, &ctx, Key::Delete, NONE);
    assert_eq!((path(&app, a).subpaths.len(), path(&app, b).subpaths.len(), history(&app), layers(&app)), (1, 1, steps + 1, n));
    assert!(picked(&app).is_empty());
    assert!(app.session.undo());

    pick_both(&mut app);
    click(&mut app, [30.0, 120.0], SHIFT);
    assert_eq!(picked(&app), vec![(a, vec![0, 1]), (b, vec![0])]);
    key(&mut app, &ctx, Key::Backspace, NONE);
    let st = app.session.active().unwrap();
    assert!(st.doc.layer(LayerId(a)).is_none(), "every component of A: the layer goes");
    assert_eq!((path(&app, b).subpaths.len(), history(&app), layers(&app)), (1, steps + 1, n - 1));
    assert!(app.session.undo());
    assert_eq!((path(&app, a).subpaths.len(), path(&app, b).subpaths.len(), layers(&app)), (2, 2, n));
}

/// ⌘C / ⌘V: 각 원본 레이어에 제자리로 붙인다(한 단계). 원본 레이어가 없어졌으면 활성 셰이프 레이어로.
#[test]
fn copy_and_paste_go_back_into_their_own_layers() {
    let ctx = egui::Context::default();
    let (mut app, a, b) = two_layers();
    pick_both(&mut app);
    key(&mut app, &ctx, Key::C, Modifiers::COMMAND);
    assert!(app.ui.path_component_clipboard.is_some());
    let steps = history(&app);
    key(&mut app, &ctx, Key::V, Modifiers::COMMAND);
    assert_eq!((path(&app, a).subpaths.len(), path(&app, b).subpaths.len(), history(&app)), (3, 3, steps + 1));
    assert_eq!((first(&app, a, 2), first(&app, b, 2)), ((10.0, 10.0), (100.0, 10.0)), "in place");
    assert_eq!(picked(&app), vec![(a, vec![2]), (b, vec![2])]);

    app.run("layer.delete", json!({"layer": a})).unwrap();
    app.run("layer.select", json!({"layer": b})).unwrap();
    key(&mut app, &ctx, Key::V, Modifiers::COMMAND);
    assert_eq!(path(&app, b).subpaths.len(), 5, "A is gone: both copies land on the active shape layer");
}

/// ⌘J: 원본 레이어마다 고른 컴포넌트만 담은 새 레이어를 바로 위에(한 단계), 새 레이어들이 선택된다.
#[test]
fn command_j_makes_one_new_layer_per_source() {
    let ctx = egui::Context::default();
    let (mut app, a, b) = two_layers();
    pick_both(&mut app);
    let (steps, n) = (history(&app), layers(&app));
    key(&mut app, &ctx, Key::J, Modifiers::COMMAND);
    assert_eq!((layers(&app), history(&app)), (n + 2, steps + 1));
    let ids: Vec<u64> = app.session.active().unwrap().doc.layers.iter().map(|l| l.id.0).collect();
    let above = |id: u64| ids[ids.iter().position(|i| *i == id).unwrap() + 1];
    let (na, nb) = (above(a), above(b));
    assert_eq!((path(&app, na).subpaths.len(), first(&app, na, 0)), (1, (10.0, 10.0)));
    assert_eq!((path(&app, nb).subpaths.len(), first(&app, nb, 0)), (1, (100.0, 10.0)));
    assert_eq!((path(&app, a).subpaths.len(), path(&app, b).subpaths.len()), (2, 2), "the sources are unchanged");
    assert_eq!(targeted(&app), vec![na, nb]);
    let mut want = vec![(na, vec![0]), (nb, vec![0])];
    want.sort_unstable();
    assert_eq!(picked(&app), want);
}

/// 빈 곳에서 시작한 드래그는 마키: 닿은 컴포넌트를 레이어에 걸쳐 고르고 그 레이어들을 선택한다(옮기지 않음).
/// ⇧-마키는 더한다.
#[test]
fn a_marquee_selects_components_across_layers() {
    let (mut app, a, b) = two_layers();
    let (pa, pb, steps) = (path(&app, a), path(&app, b), history(&app));
    drag(&mut app, [5.0, 5.0], [145.0, 30.0], NONE);
    assert_eq!((path(&app, a), path(&app, b), history(&app)), (pa, pb, steps), "nothing moves");
    assert_eq!(picked(&app), vec![(a, vec![0]), (b, vec![0])]);
    assert_eq!(targeted(&app), vec![a, b]);
    // 선택한 레이어들의 셰이프 테두리 상자 핸들을 피해 안쪽 빈 곳에서.
    drag(&mut app, [70.0, 95.0], [5.0, 130.0], SHIFT);
    assert_eq!(picked(&app), vec![(a, vec![0, 1]), (b, vec![0])]);
    drag(&mut app, [170.0, 170.0], [180.0, 180.0], NONE);
    assert!(picked(&app).is_empty(), "a marquee touching nothing deselects");
    // 활성 레이어(배경)가 함께 선택돼 있어도 닿은 셰이프 레이어 중 하나가 활성이 된다.
    let bg = app.session.active().unwrap().doc.layers[0].id.0;
    app.run("layer.select", json!({"layer": a, "mode": "add"})).unwrap();
    app.run("layer.select", json!({"layer": b, "mode": "add"})).unwrap();
    app.run("layer.select", json!({"layer": bg, "mode": "add"})).unwrap();
    assert_eq!(active(&app), bg);
    drag(&mut app, [5.0, 5.0], [145.0, 30.0], NONE);
    assert_eq!(picked(&app), vec![(a, vec![0]), (b, vec![0])]);
    assert_ne!(active(&app), bg);
}

/// 방향키는 고른 컴포넌트를 모두 옮긴다(누를 때마다 한 단계, ⇧ 10 px).
#[test]
fn arrow_keys_nudge_every_selected_component() {
    let ctx = egui::Context::default();
    let (mut app, a, b) = two_layers();
    pick_both(&mut app);
    let steps = history(&app);
    key(&mut app, &ctx, Key::ArrowRight, NONE);
    key(&mut app, &ctx, Key::ArrowDown, SHIFT);
    assert_eq!((first(&app, a, 0), first(&app, b, 0), first(&app, b, 1)), ((11.0, 20.0), (101.0, 20.0), (100.0, 100.0)));
    assert_eq!(history(&app), steps + 2);
    assert_eq!(picked(&app), vec![(a, vec![0]), (b, vec![0])]);
}

/// 셰이프 도구 + ⌘(임시 Path Selection)로 ⇧-클릭해 두 레이어에서 고르고, ⌘ 를 뗀 뒤 ⌘J.
#[test]
fn command_shift_click_with_a_shape_tool_then_command_j() {
    let ctx = egui::Context::default();
    let (mut app, a, b) = two_layers();
    app.ui.tool = Tool::Rectangle;
    let cmd = Modifiers::COMMAND;
    let (steps, n) = (history(&app), layers(&app));
    click(&mut app, [30.0, 30.0], cmd);
    click(&mut app, [120.0, 30.0], cmd | SHIFT);
    assert_eq!((layers(&app), history(&app)), (n, steps), "⌘-clicks draw no shape");
    assert_eq!(picked(&app), vec![(a, vec![0]), (b, vec![0])]);
    assert_eq!(app.ui.tool, Tool::Rectangle);
    key(&mut app, &ctx, Key::J, cmd);
    assert_eq!((layers(&app), history(&app)), (n + 2, steps + 1));
}

/// 레이어 패널에서 레이어를 빼면 그 레이어의 몫이 빠지고, 다시 선택해도 되살아나지 않는다. 바깥에서
/// 그 레이어의 구조가 바뀌어도 그 몫만 빠진다.
#[test]
fn a_layer_left_out_of_the_panel_selection_drops_its_components() {
    let (mut app, a, b) = two_layers();
    pick_both(&mut app);
    app.run("layer.select", json!({"layer": a, "mode": "remove"})).unwrap();
    assert_eq!(picked(&app), vec![(b, vec![0])]);
    super::multi::prune(&mut app);
    app.run("layer.select", json!({"layer": a, "mode": "add"})).unwrap();
    app.run("layer.select", json!({"layer": b, "mode": "add"})).unwrap();
    assert_eq!(picked(&app), vec![(b, vec![0])], "re-selecting A does not bring its components back");

    let (mut app, a, b) = two_layers();
    pick_both(&mut app);
    let sq = json!({"subpaths": [{"closed": true, "knots": [[0, 0], [5, 0], [5, 5]]}]});
    app.run("shape.edit", json!({"layer": a, "path": sq})).unwrap();
    assert_eq!(picked(&app), vec![(b, vec![0])], "A changed outside: only its share goes");
}

/// 한 레이어의 선택은 기존대로: 방향키도 그 컴포넌트만, 모두 고른 라이브 셰이프는 라이브로 남는다.
#[test]
fn single_layer_arrows_move_the_selection() {
    let ctx = egui::Context::default();
    let (mut app, _, b) = two_layers();
    click(&mut app, [120.0, 30.0], NONE);
    key(&mut app, &ctx, Key::ArrowLeft, NONE);
    assert_eq!((first(&app, b, 0), first(&app, b, 1)), ((99.0, 10.0), (100.0, 100.0)));

    let mut app = PhotocraftApp::new(photocraft_engine::Session::new(), crate::Services::default());
    app.run("file.new", json!({"width": 200, "height": 200})).unwrap();
    let id = app.run("shape.create", json!({"kind": "rect", "rect": [20, 20, 40, 40], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
    app.ui.tool = Tool::PathSelection;
    click(&mut app, [40.0, 40.0], NONE);
    key(&mut app, &ctx, Key::ArrowRight, NONE);
    assert_eq!(first(&app, id, 0).0, 21.0);
    let st = app.session.active().unwrap();
    assert!(matches!(&st.doc.layer(LayerId(id)).unwrap().content, LayerContent::Shape(sh) if sh.live.is_some()), "a live rectangle stays live");
}
