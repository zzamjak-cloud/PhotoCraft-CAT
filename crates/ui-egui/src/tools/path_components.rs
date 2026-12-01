//! Selected path components and their Path Operations, as in Photoshop. Path Selection (A) clicks a
//! component to select it (⇧ adds or removes one, a click off every component deselects) and drags
//! the selected components. With components selected, Path Selection's Path Operations menu and
//! its keys (`+` Combine Shapes, `-` Subtract Front Shape) change their operation through
//! `path.setOperation`, one History step; with none selected, and always with the Pen tools (which
//! show no component selection), they set how the next path is added. The first component always
//! combines, so it keeps its operation. The selection is Direct Selection's: every anchor of a
//! selected component.

use egui::{Event, Key};
use photocraft_doc::{Path, PathOp};
use photocraft_geom::Point;
use serde_json::json;

use crate::PhotocraftApp;
use crate::direct_select::{DirectSelection, PathRef, active_paths};
use crate::state::Tool;

/// The `pen_path_op` value of an operation (`Join` belongs to its component's first subpath).
fn op_value(op: PathOp) -> &'static str {
    match op {
        PathOp::Combine | PathOp::Join => "combine",
        PathOp::Subtract => "subtract",
        PathOp::Intersect => "intersect",
        PathOp::Exclude => "exclude",
    }
}

/// The path Path Selection selects in: the targeted vector mask or the active shape layer's
/// path, else the Work Path (`active_paths`, front first).
fn target(app: &PhotocraftApp) -> Option<(PathRef, Path)> {
    active_paths(app).into_iter().next()
}

/// The selected components: their path and the first subpath of each, in order. `None` with
/// nothing selected, a selection on a path that is not an active one any more, or a tool other
/// than Path Selection (the only one that shows it, so the only one that acts on it).
pub(crate) fn selected(app: &PhotocraftApp) -> Option<(PathRef, Path, Vec<usize>)> {
    if !component_tool(app.ui.tool) {
        return None;
    }
    let sel = &app.ui.direct_selection;
    // 서명은 `select_components`(Path Selection)만 남긴다. Direct Selection 이 고른 앵커는 서명이 없어
    // ⌘ 를 떼고 도구가 셰이프 도구로 돌아와도 컴포넌트 선택으로 취급하지 않는다.
    if sel.signature.is_none() || !crate::direct_select::still_valid(app, sel) {
        return None;
    }
    let r = sel.target.filter(|r| *r != PathRef::Pen)?;
    let (_, path) = active_paths(app).into_iter().find(|(p, _)| *p == r)?;
    let heads = heads_of(&path, &sel.anchors);
    (!heads.is_empty()).then_some((r, path, heads))
}

/// `anchors` 가 속한 컴포넌트의 첫 서브패스들(오름차순, 중복 없음).
fn heads_of(path: &Path, anchors: &[[usize; 2]]) -> Vec<usize> {
    let components = path.components();
    let mut heads: Vec<usize> = anchors.iter().filter_map(|[s, _]| components.iter().find(|c| c.contains(s)).map(|c| c.start)).collect();
    heads.sort_unstable();
    heads.dedup();
    heads
}

/// 첫 서브패스가 `heads` 인 컴포넌트들의 모든 앵커.
fn anchors_of(path: &Path, heads: &[usize]) -> Vec<[usize; 2]> {
    path.components()
        .iter()
        .filter(|c| heads.contains(&c.start))
        .flat_map(|c| c.clone())
        .flat_map(|s| (0..path.subpaths.get(s).map_or(0, |sp| sp.knots.len())).map(move |k| [s, k]))
        .collect()
}

/// 컴포넌트 선택을 보여 주고 다루는 도구: Path Selection, 그리고 ⌘ 를 누르면 Path Selection 이 되는
/// 셰이프 도구(⌘ 를 떼도 그 선택이 남아 ⌘J·Delete·⌘C 가 듣는다, Photoshop).
pub(crate) fn component_tool(tool: Tool) -> bool {
    tool == Tool::PathSelection || crate::vector_ui::is_shape_tool(tool)
}

/// Path Selection 이 지금 포인터를 받는가: 그 도구, 또는 셰이프 도구 + ⌘ 의 임시 Path Selection.
pub(crate) fn path_selecting(app: &PhotocraftApp, mods: egui::Modifiers) -> bool {
    app.ui.tool == Tool::PathSelection || crate::hold_keys::shape_command_tool(app, mods) == Some(Tool::PathSelection)
}

/// 포인터 아래 컴포넌트(Photoshop 의 호버 윤곽): 누르면 선택될 셰이프 레이어의 컴포넌트, 없으면
/// 대상 패스의 것. 그 서브패스만 담은 패스.
pub(crate) fn hovered(app: &PhotocraftApp, at: [f64; 2]) -> Option<Path> {
    let tol = 6.0 / f64::from(app.point_zoom().max(0.01));
    let st = app.session.active()?;
    let picked = crate::vector_ui::pick_shape_at(&st.doc, at, tol).and_then(|id| match &st.doc.layer(id)?.content {
        photocraft_doc::LayerContent::Shape(sh) => Some(sh.path.clone()),
        _ => None,
    });
    let path = picked.or_else(|| target(app).map(|(_, p)| p))?;
    let c = component_at(&path, at, tol)?;
    let mut out = Path::new(path.subpaths.get(c).map(<[_]>::to_vec).unwrap_or_default());
    out.fill_rule = path.fill_rule;
    Some(out)
}

/// The operation every selected component has, for the menu's icon; `None` when they differ.
pub(crate) fn selected_op(app: &PhotocraftApp) -> Option<&'static str> {
    let (_, path, heads) = selected(app)?;
    let mut ops = heads.iter().filter(|h| **h < path.subpaths.len()).map(|h| op_value(path.effective_op(*h)));
    let first = ops.next()?;
    ops.all(|o| o == first).then_some(first)
}

/// A Path Operations pick (menu or key): the selected components take `op`, and the tool keeps it
/// for the next path. New Layer is not an operation a component can have: it only sets the tool.
/// The first component always combines (it is what the others act on), so it keeps its operation.
pub(crate) fn set_op(app: &mut PhotocraftApp, op: &str) -> Result<(), String> {
    app.ui.tool_options.pen_path_op = op.into();
    if op == "newLayer" {
        return Ok(());
    }
    let Some((r, path, heads)) = selected(app) else { return Ok(()) };
    let heads: Vec<usize> = heads.into_iter().filter(|h| *h != 0).collect();
    if heads.iter().all(|h| path.subpaths.get(*h).is_some_and(|s| op_value(s.op) == op)) {
        return Ok(());
    }
    let mut params = r.params(app);
    params["subpaths"] = json!(heads);
    params["op"] = json!(op);
    run_selected_command(app, "path.setOperation", params)
}

fn run_selected_command(app: &mut PhotocraftApp, id: &str, params: serde_json::Value) -> Result<(), String> {
    let selection = std::mem::take(&mut app.ui.direct_selection);
    let result = app.run(id, params);
    if result.is_ok() || crate::direct_select::still_valid(app, &selection) {
        crate::direct_select::keep_after_command(app, selection);
    }
    result.map(|_| ())
}

/// The component of `path` under `at`: on its outline within `tol`, else inside it. The frontmost
/// (last) component wins.
fn component_at(path: &Path, at: [f64; 2], tol: f64) -> Option<std::ops::Range<usize>> {
    let components = path.components();
    if let Some(hit) = photocraft_vector::edit::hit(path, Point::new(at[0], at[1]), tol, &[]) {
        let s = match hit {
            photocraft_vector::edit::Hit::Anchor([s, _])
            | photocraft_vector::edit::Hit::Handle([s, _], _)
            | photocraft_vector::edit::Hit::Segment([s, _], _) => s,
        };
        return components.into_iter().find(|c| c.contains(&s));
    }
    components.into_iter().rev().find(|c| {
        // Even-odd over the component's flattened subpaths: a hole in it is not inside.
        let crossings: usize = path
            .subpaths
            .get(c.clone())
            .unwrap_or_default()
            .iter()
            .filter(|s| s.closed)
            .map(|s| crossings(&photocraft_vector::flatten::flatten_subpath(s, 0.25).pts, at))
            .sum();
        crossings % 2 == 1
    })
}

/// How many edges of the closed polygon `pts` a ray from `at` to the right crosses.
fn crossings(pts: &[(f64, f64)], at: [f64; 2]) -> usize {
    let n = pts.len();
    (0..n)
        .filter(|&i| {
            let (Some(&(xi, yi)), Some(&(xj, yj))) = (pts.get(i), pts.get((i + 1) % n)) else { return false };
            (yi > at[1]) != (yj > at[1]) && at[0] < (xj - xi) * (at[1] - yi) / (yj - yi) + xi
        })
        .count()
}

/// The structure a component selection's indices address: per-subpath identity (knot count and
/// geometry, in order — a reorder or a same-count swap is a structural change) plus the component
/// partition ([`photocraft_doc::Path::components`] ranges), so a same-count edit that merges
/// components with `PathOp::Join` clears the selection too. Operation-only edits that leave both
/// untouched (e.g. `path.setOperation` with subtract) keep it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SelectionSignature {
    /// Per-subpath identity: knot count and geometry, in order.
    subpaths: Vec<u64>,
    /// The component partition as `(start, end)` subpath ranges.
    components: Vec<(usize, usize)>,
}

/// The signature of `path` that a component selection binds to.
pub(crate) fn selection_signature(path: &photocraft_doc::Path) -> SelectionSignature {
    SelectionSignature {
        subpaths: path.subpaths.iter().map(subpath_id).collect(),
        components: path.components().into_iter().map(|c| (c.start, c.end)).collect(),
    }
}

/// A subpath's identity: its knot count and the knot geometry (anchors and handles). Deliberately
/// excludes the operation: `path.setOperation` on a whole component leaves the partition and the
/// geometry alone, and the selection stays meaningful.
fn subpath_id(sp: &photocraft_doc::vector::Subpath) -> u64 {
    let mut h = (sp.knots.len() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for k in &sp.knots {
        for v in [k.anchor.x, k.anchor.y, k.in_ctrl.x, k.in_ctrl.y, k.out_ctrl.x, k.out_ctrl.y] {
            h = (h ^ v.to_bits()).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }
    h
}

/// Path Selection's press at `at`: selects the component there (⇧ adds or removes it). Pressing a
/// selected component keeps the selection, so the drag moves all of it; pressing off every
/// component deselects, unless ⇧ is held.
pub(crate) fn press(app: &mut PhotocraftApp, at: [f64; 2], shift: bool) {
    let tol = 6.0 / f64::from(app.point_zoom().max(0.01));
    let Some((r, path)) = target(app) else {
        app.ui.direct_selection = DirectSelection::default();
        return;
    };
    let current = selected(app).filter(|(sr, ..)| *sr == r).map(|(.., heads)| heads).unwrap_or_default();
    let Some(hit) = component_at(&path, at, tol) else {
        if !shift {
            app.ui.direct_selection = DirectSelection::default();
        }
        return;
    };
    let was_selected = current.contains(&hit.start);
    let heads: Vec<usize> = match (shift, was_selected) {
        (true, true) => current.into_iter().filter(|h| *h != hit.start).collect(),
        (true, false) => current.into_iter().chain([hit.start]).collect(),
        (false, true) => current,
        (false, false) => vec![hit.start],
    };
    if shift || was_selected {
        // 다른 레이어에서 함께 고른 컴포넌트는 그대로 둔다(⇧ 로 더하거나 뺄 때, 고른 것을 누를 때).
        let extras = multi::kept_extras(app, r);
        multi::select_with(app, r, &path, &heads, extras);
    } else {
        select_components(app, r, &path, &heads);
    }
}

/// `path` 에서 첫 서브패스가 `heads` 인 컴포넌트들을 선택한다(그 모든 앵커). 없으면 선택 해제.
fn select_components(app: &mut PhotocraftApp, r: PathRef, path: &Path, heads: &[usize]) {
    multi::select_with(app, r, path, heads, Vec::new());
}

/// ⌥ 를 누르고 시작한 Path Selection 드래그인가: 놓으면 옮기지 않고 사본을 만든다.
pub(crate) fn duplicating(app: &PhotocraftApp) -> bool {
    component_tool(app.ui.tool) && app.ui.direct_selection.duplicate
}

/// 편집 대상 패스에서 선택한 컴포넌트와 그 첫 서브패스들.
fn selected_on_target(app: &PhotocraftApp) -> Option<(PathRef, Path, Vec<usize>)> {
    selected(app).filter(|(r, ..)| target(app).map(|(t, _)| t) == Some(*r))
}

/// `command` 를 실행하고, 그 뒤 패스에서 `before` 개수 이후에 새로 생긴 컴포넌트를 선택한다
/// (사본·붙여넣은 것이 새 선택). `app.run` 결과의 인덱스 대신 패스를 직접 비교한다.
fn add_and_select(app: &mut PhotocraftApp, r: PathRef, before: usize, command: &str, params: serde_json::Value) -> Result<(), String> {
    app.run(command, params)?;
    let Some(path) = crate::direct_select::path_of(app, &r).map(std::borrow::Cow::into_owned) else { return Ok(()) };
    let heads: Vec<usize> = path.components().into_iter().map(|c| c.start).filter(|h| *h >= before).collect();
    select_components(app, r, &path, &heads);
    Ok(())
}

/// ⌥ 드래그를 놓을 때: 선택한 컴포넌트의 사본을 `d` 만큼 옮겨 같은 패스에 붙이고 사본을 선택한다
/// (한 History 단계). ⌥ 드래그가 아니거나 선택이 없으면 `None`.
pub(crate) fn duplicate_selected(app: &mut PhotocraftApp, d: [f64; 2]) -> Option<Result<(), String>> {
    if !duplicating(app) {
        return None;
    }
    if let Some(entries) = multi::multi(app) {
        return Some(multi::duplicate(app, &entries, d));
    }
    let (r, path, heads) = selected_on_target(app)?;
    let mut params = r.params(app);
    params["components"] = json!(heads);
    params["move"] = json!(d);
    Some(add_and_select(app, r, path.subpaths.len(), "path.duplicateComponents", params))
}

/// 선택한 컴포넌트의 서브패스만 담은 패스(복사·미리보기용). 각 머리의 연산은 그려지던 대로.
fn selected_subpaths(path: &Path, heads: &[usize]) -> Path {
    let mut out = Path::new(Vec::new());
    out.fill_rule = path.fill_rule;
    for c in path.components().into_iter().filter(|c| heads.contains(&c.start)) {
        let op = path.effective_op(c.start);
        for (j, sp) in path.subpaths.get(c).unwrap_or_default().iter().enumerate() {
            let mut sp = sp.clone();
            if j == 0 {
                sp.op = op;
            }
            out.subpaths.push(sp);
        }
    }
    out
}

/// ⌥ 드래그 중 미리보기: `d` 만큼 옮겨진 사본(원본은 제자리).
pub(crate) fn duplicate_preview(app: &PhotocraftApp, d: [f64; 2]) -> Option<Path> {
    if !duplicating(app) {
        return None;
    }
    if let Some(entries) = multi::multi(app) {
        let mut all = Path::new(Vec::new());
        for (_, path, heads) in &entries {
            all.subpaths.extend(selected_subpaths(path, heads).subpaths);
        }
        return Some(all.transform(&photocraft_geom::Affine::translate(d[0], d[1])));
    }
    let (_, path, heads) = selected_on_target(app)?;
    Some(selected_subpaths(&path, &heads).transform(&photocraft_geom::Affine::translate(d[0], d[1])))
}

/// ⌫/Delete: 선택한 컴포넌트를 지우고 선택을 해제한다(한 단계). 모든 컴포넌트가 선택됐으면
/// `None`: 기존 경로(Work Path 삭제, 레이어 삭제)가 처리한다.
pub(crate) fn delete_selected(app: &mut PhotocraftApp) -> Option<Result<(), String>> {
    if let Some(entries) = multi::multi(app) {
        return Some(multi::delete(app, &entries));
    }
    let (r, path, heads) = selected_on_target(app)?;
    if heads.len() >= path.components().len() {
        return None;
    }
    let mut params = r.params(app);
    params["components"] = json!(heads);
    let result = app.run("path.deleteComponents", params).map(|_| ());
    if result.is_ok() {
        app.ui.direct_selection = DirectSelection::default();
    }
    Some(result)
}

/// ⌘C: 선택한 컴포넌트를 앱 안의 컴포넌트 클립보드에 담는다. 선택이 없으면 false(일반 복사).
pub(crate) fn copy_selected(app: &mut PhotocraftApp) -> bool {
    if let Some(entries) = multi::multi(app) {
        let _ = app.import_os_clipboard();
        multi::copy(app, &entries);
        return true;
    }
    let Some((_, path, heads)) = selected_on_target(app) else { return false };
    // 이 복사 전의 OS 클립보드 변화는 먼저 반영해, 붙여넣을 때 "그 뒤의 외부 복사"만 알아본다.
    let _ = app.import_os_clipboard();
    app.ui.path_component_clipboard = Some(selected_subpaths(&path, &heads));
    app.ui.path_component_sources.clear();
    true
}

/// ⌘V: 복사한 컴포넌트를 활성 셰이프 레이어 패스의 같은 자리에 붙이고 선택한다(Photoshop 의
/// 제자리 붙여넣기). Path Selection 이 아니거나 클립보드가 비었거나 대상이 셰이프 레이어가 아니면 `None`.
pub(crate) fn paste(app: &mut PhotocraftApp) -> Option<Result<(), String>> {
    // 컴포넌트 복사 뒤 다른 앱에서 새로 복사했다면 그쪽이 최신이다: 컴포넌트 클립보드를 버리고 일반 붙여넣기로.
    if app.ui.path_component_clipboard.is_some() && matches!(app.import_os_clipboard(), Ok(true)) {
        app.ui.path_component_clipboard = None;
        return None;
    }
    if multi::paste_ready(app) {
        return multi::paste(app);
    }
    let (r, before, clip) = paste_target(app)?;
    let mut params = r.params(app);
    params["path"] = photocraft_engine::vector_cmds::path_json(&clip);
    Some(add_and_select(app, r, before, "path.pasteComponents", params))
}

/// [`paste`] 가 붙일 곳: 셰이프 레이어 패스, 그 서브패스 수, 붙일 컴포넌트.
fn paste_target(app: &PhotocraftApp) -> Option<(PathRef, usize, Path)> {
    if !component_tool(app.ui.tool) {
        return None;
    }
    let clip = app.ui.path_component_clipboard.clone()?;
    let (id, path) = crate::vector_ui::active_shape_path(app)?;
    let r = PathRef::Layer(id);
    (target(app).map(|(t, _)| t) == Some(r)).then_some((r, path.subpaths.len(), clip))
}

/// ⌘J 가 컴포넌트를 새 레이어로 복사할 셰이프 레이어와 선택한 컴포넌트.
fn via_copy_target(app: &PhotocraftApp) -> Option<(u64, Vec<usize>)> {
    let (r, _, heads) = selected_on_target(app)?;
    let (id, _) = crate::vector_ui::active_shape_path(app)?;
    (r == PathRef::Layer(id)).then_some((id, heads))
}

/// ⌘J(Layer Via Copy): 선택한 컴포넌트만 담은 새 셰이프 레이어를 원본 위에 만들고(한 단계), 새
/// 레이어의 컴포넌트를 모두 선택한다. 셰이프 레이어의 컴포넌트 선택이 없으면 `None`(일반 ⌘J).
pub(crate) fn components_to_new_layer(app: &mut PhotocraftApp) -> Option<Result<(), String>> {
    if let Some(entries) = multi::via_copy_entries(app) {
        return Some(multi::to_new_layers(app, &entries));
    }
    let (id, heads) = via_copy_target(app)?;
    if let Err(e) = app.run("path.componentsToNewLayer", json!({"layer": id, "components": heads})) {
        return Some(Err(e));
    }
    match crate::vector_ui::active_shape_path(app) {
        Some((nid, path)) if nid != id => {
            let heads: Vec<usize> = path.components().into_iter().map(|c| c.start).collect();
            select_components(app, PathRef::Layer(nid), &path, &heads);
        }
        _ => app.ui.direct_selection = DirectSelection::default(),
    }
    Some(Ok(()))
}

/// Path Selection 의 편집 키: ⌫/Delete(선택 컴포넌트 삭제), Edit › Copy / Paste 의 단축키(컴포넌트
/// 복사·붙여넣기), Layer Via Copy(⌘J, 컴포넌트를 새 셰이프 레이어로). 처리했으면 true, 아니면 키를 남겨 일반 경로(레이어 삭제, 픽셀 복사)로 보낸다.
pub fn handle_edit_keys(app: &mut PhotocraftApp, ctx: &egui::Context, focus: crate::shortcut_dispatch::Focus) -> bool {
    use crate::shortcut_dispatch::Focus;
    if !component_tool(app.ui.tool) || app.ui.text_edit.is_some() || matches!(focus, Focus::Text | Focus::DeletingWidget) {
        return false;
    }
    // 아래 검사는 패스를 복제하므로 키가 눌린 프레임에만.
    if !ctx.input(|i| i.events.iter().any(|e| matches!(e, Event::Key { pressed: true, .. }))) {
        return false;
    }
    let mods = ctx.input(|i| i.modifiers);
    let plain = !mods.command && !mods.ctrl && !mods.shift && !mods.alt;
    if plain
        && ctx.input(|i| i.key_pressed(Key::Backspace) || i.key_pressed(Key::Delete))
        && let Some(result) = delete_selected(app)
    {
        ctx.input_mut(|i| i.consume_key(mods, Key::Backspace) || i.consume_key(mods, Key::Delete));
        report(app, result);
        return true;
    }
    if focus != Focus::None {
        return false;
    }
    let shortcut = |app: &PhotocraftApp, id: &str| {
        crate::shortcuts::effective_shortcut(app, id, crate::shortcuts::default_shortcut(id).as_deref()).and_then(|k| crate::shortcuts::parse(&k))
    };
    if (selected_on_target(app).is_some() || multi::multi(app).is_some())
        && shortcut(app, "edit.copy").is_some_and(|sc| crate::shortcuts::consume(ctx, &sc))
    {
        copy_selected(app);
        return true;
    }
    if (via_copy_target(app).is_some() || multi::via_copy_entries(app).is_some())
        && shortcut(app, "layer.new.layerViaCopy").is_some_and(|sc| crate::shortcuts::consume(ctx, &sc))
        && let Some(result) = components_to_new_layer(app)
    {
        report(app, result);
        return true;
    }
    if (paste_target(app).is_some() || multi::paste_ready(app))
        && shortcut(app, "edit.paste").is_some_and(|sc| crate::shortcuts::consume(ctx, &sc))
    {
        let result = paste(app).unwrap_or_else(|| crate::menus::invoke(app, ctx, "edit.paste", json!({})).map(|_| ()));
        report(app, result);
        return true;
    }
    false
}

fn report(app: &mut PhotocraftApp, result: Result<(), String>) {
    if let Err(e) = result {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// Path Selection's drag by `d` with components selected on the path it edits: moves those
/// components, one History step. `None` with none or all of them selected: the whole path moves
/// instead, which keeps a live rectangle or ellipse live.
pub(crate) fn move_selected(app: &mut PhotocraftApp, d: [f64; 2]) -> Option<Result<(), String>> {
    if !duplicating(app)
        && let Some(entries) = multi::multi(app)
    {
        return Some(multi::move_all(app, &entries, d));
    }
    let (r, _) = moving_selected(app)?;
    let mut params = r.params(app);
    params["anchors"] = json!(app.ui.direct_selection.anchors);
    params["move"] = json!(d);
    let moved = run_selected_command(app, "path.moveAnchors", params);
    if moved.is_ok() {
        // The geometry changed: re-sign the selection, so later unrelated edits keep it (the
        // signature must hash the moved path, not the press-time one).
        app.ui.direct_selection.signature = crate::direct_select::path_of(app, &r).map(|p| selection_signature(&p));
    }
    Some(moved)
}

/// The path [`move_selected`] moves components of, with some but not all of them selected.
fn moving_selected(app: &PhotocraftApp) -> Option<(PathRef, Path)> {
    // ⌥ 드래그는 원본을 두고 사본을 만든다(`duplicate_selected`).
    if duplicating(app) {
        return None;
    }
    let (r, path, heads) = selected(app)?;
    (target(app).map(|(t, _)| t) == Some(r) && heads.len() < path.components().len()).then_some((r, path))
}

/// The path [`move_selected`] leaves after a drag by `d`, for the drag's live preview: the
/// selected components moved with their handles, as `path.moveAnchors` moves them.
pub(crate) fn moved_selected(app: &PhotocraftApp, d: [f64; 2]) -> Option<(PathRef, Path)> {
    let (r, mut path) = moving_selected(app)?;
    photocraft_vector::edit::move_anchors(&mut path, &app.ui.direct_selection.anchors, d).ok()?;
    Some((r, path))
}

/// Do `+` and `-` pick a Path Operation with `tool`? The tools whose options bar has the menu.
fn has_keys(tool: Tool) -> bool {
    matches!(tool, Tool::Pen | Tool::FreeformPen | Tool::CurvaturePen | Tool::PathSelection)
}

/// Consumes this frame's `+` (Combine Shapes) and `-` (Subtract Front Shape) presses while a tool
/// with the Path Operations menu is active, as in Photoshop. `+` is ⇧= on many layouts and the
/// keypad's key on all, so ⇧ is allowed; with these tools ⇧+ / ⇧− step no blend mode.
pub fn handle_keys(app: &mut PhotocraftApp, ctx: &egui::Context) {
    multi::prune(app);
    if !has_keys(app.ui.tool) {
        return;
    }
    let ops: Vec<&str> = ctx.input_mut(|i| {
        let mut out = Vec::new();
        i.events.retain(|e| match e {
            Event::Key { key, pressed: true, modifiers, .. } if !modifiers.command && !modifiers.ctrl && !modifiers.alt => {
                let op = match key {
                    Key::Plus => "combine",
                    Key::Equals if modifiers.shift => "combine",
                    Key::Minus => "subtract",
                    _ => return true,
                };
                out.push(op);
                false
            }
            _ => true,
        });
        out
    });
    for op in ops {
        if let Err(e) = set_op(app, op) {
            app.ui.status = e;
            app.ui.status_error = true;
        }
    }
}

mod multi;
pub(crate) use multi::{arrow_keys, entries, marquee_finish, marquee_rect, press_at};

#[cfg(test)]
mod tests;

#[cfg(test)]
mod multi_layer_tests;
