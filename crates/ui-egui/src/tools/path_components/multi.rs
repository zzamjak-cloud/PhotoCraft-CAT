//! 여러 셰이프 레이어에 걸친 Path Selection 컴포넌트 선택(Photoshop): ⇧-클릭·마키로 다른 레이어의
//! 컴포넌트를 더하면 그 레이어도 레이어 패널에서 함께 선택되고, 드래그·⌥ 드래그·방향키·Delete·
//! ⌘C/⌘V·⌘J 가 고른 것 모두에 한 History 단계로 듣는다.
//!
//! 주 대상(`DirectSelection::target`)은 늘 활성 레이어의 패스이고, 다른 레이어의 몫은 `extra` 와
//! `extra_signatures` 에 둔다. 한 몫은 그 레이어가 레이어 패널에서 빠지거나, 지워지거나, 구조가
//! 바뀌면(서명 불일치) 빠진다.

use egui::{Key, Modifiers};
use photocraft_doc::{LayerContent, Path};
use serde_json::{Value, json};

use super::{SelectionSignature, anchors_of, component_at, heads_of, selected_subpaths, selection_signature};
use crate::PhotocraftApp;
use crate::direct_select::{DirectSelection, PathRef, Owner, path_of, still_valid, targeted_layer_ids, writable};
use crate::state::Tool;

/// 고른 컴포넌트가 있는 패스 하나: 그 패스, 지금 패스, 고른 컴포넌트의 첫 서브패스들.
pub(crate) type Entry = (PathRef, Path, Vec<usize>);

/// 셰이프 레이어 `id` 의 패스(벡터 마스크·다른 레이어는 `None`).
fn shape_path(app: &PhotocraftApp, id: u64) -> Option<Path> {
    match &app.session.active()?.doc.layer(photocraft_doc::LayerId(id))?.content {
        LayerContent::Shape(sh) => Some(sh.path.clone()),
        _ => None,
    }
}

fn is_shape(app: &PhotocraftApp, r: &PathRef) -> bool {
    matches!(r, PathRef::Layer(id) if shape_path(app, *id).is_some())
}

/// 고른 컴포넌트 전부: 주 대상(있으면 맨 앞)과, 아직 유효한 다른 셰이프 레이어의 몫.
pub(crate) fn entries(app: &PhotocraftApp) -> Vec<Entry> {
    let mut out: Vec<Entry> = super::selected(app).into_iter().collect();
    let sel = &app.ui.direct_selection;
    if sel.extra.is_empty() || sel.signature.is_none() || !super::component_tool(app.ui.tool) || !still_valid(app, sel) {
        return out;
    }
    let targeted = targeted_layer_ids(app);
    for (r, anchors) in &sel.extra {
        let PathRef::Layer(id) = r else { continue };
        if !targeted.contains(id) || out.iter().any(|(o, ..)| o == r) || !writable(app, r) {
            continue;
        }
        let Some(sig) = sel.extra_signatures.iter().find(|(o, _)| o == r).map(|(_, s)| s) else { continue };
        let Some(path) = shape_path(app, *id) else { continue };
        if selection_signature(&path) != *sig {
            continue;
        }
        let heads = heads_of(&path, anchors);
        if !heads.is_empty() {
            out.push((*r, path, heads));
        }
    }
    out
}

/// 여러 패스에 걸친 선택이면 그 전부(한 패스의 선택은 기존 단일 경로가 다룬다).
pub(crate) fn multi(app: &PhotocraftApp) -> Option<Vec<Entry>> {
    let all = entries(app);
    let single = all.len() == 1 && super::selected(app).is_some();
    (!all.is_empty() && !single).then_some(all)
}

/// 주 대상 `r` 을 뺀, 지금 유효한 다른 레이어의 몫(앵커와 서명).
pub(super) fn kept_extras(app: &PhotocraftApp, r: PathRef) -> Vec<(PathRef, Vec<[usize; 2]>, SelectionSignature)> {
    if app.ui.direct_selection.extra.is_empty() {
        return Vec::new();
    }
    entries(app).into_iter().filter(|(o, ..)| *o != r).map(|(o, p, h)| (o, anchors_of(&p, &h), selection_signature(&p))).collect()
}

/// 주 대상 `r`(`path` 의 `heads`)과 다른 레이어의 몫 `extras` 를 선택으로 둔다. 모두 비면 선택 해제.
pub(super) fn select_with(app: &mut PhotocraftApp, r: PathRef, path: &Path, heads: &[usize], extras: Vec<(PathRef, Vec<[usize; 2]>, SelectionSignature)>) {
    let anchors = anchors_of(path, heads);
    let extras: Vec<_> = extras.into_iter().filter(|(o, a, _)| *o != r && !a.is_empty()).collect();
    if anchors.is_empty() && extras.is_empty() {
        app.ui.direct_selection = DirectSelection::default();
        return;
    }
    let (extra, extra_signatures) = extras.into_iter().map(|(o, a, s)| ((o, a), (o, s))).unzip();
    app.ui.direct_selection = DirectSelection {
        target: Some(r),
        anchors,
        owner: Owner::current(app),
        signature: Some(selection_signature(path)),
        extra,
        extra_signatures,
        ..Default::default()
    };
}

/// `list` 를 선택으로 둔다: 지금 편집 대상(활성 레이어의 패스)이 주 대상, 나머지는 다른 레이어의 몫.
fn select_set(app: &mut PhotocraftApp, mut list: Vec<Entry>) {
    let Some((t, tpath)) = super::target(app) else {
        app.ui.direct_selection = DirectSelection::default();
        return;
    };
    let heads = list.iter().position(|(r, ..)| *r == t).map(|i| list.remove(i).2).unwrap_or_default();
    let extras = list.into_iter().map(|(r, p, h)| (r, anchors_of(&p, &h), selection_signature(&p))).collect();
    select_with(app, t, &tpath, &heads, extras);
}

/// 명령 뒤: 같은 컴포넌트(`refs`)를 바뀐 패스에서 다시 고른다.
fn reselect(app: &mut PhotocraftApp, refs: Vec<(PathRef, Vec<usize>)>) {
    let list = refs.into_iter().filter_map(|(r, h)| path_of(app, &r).map(|p| (r, p.into_owned(), h))).collect();
    select_set(app, list);
}

/// 명령 뒤: 각 패스에서 `before` 개 서브패스 뒤에 새로 생긴 컴포넌트(사본·붙여넣은 것)를 고른다.
fn select_added(app: &mut PhotocraftApp, befores: &[(PathRef, usize)]) {
    let refs = befores
        .iter()
        .filter_map(|(r, before)| {
            let path = path_of(app, r)?;
            Some((*r, path.components().into_iter().map(|c| c.start).filter(|h| h >= before).collect()))
        })
        .collect();
    reselect(app, refs);
}

/// 레이어 패널에서 `ids` 를 모두 선택한다(이미 그렇다면 그대로). 활성은 지금 것이 그 안에 있으면
/// 유지하고, 아니면 맨 위 것.
fn target_layers(app: &mut PhotocraftApp, ids: &[u64]) {
    let targeted = targeted_layer_ids(app);
    let Some(st) = app.session.active() else { return };
    // 이미 모두 선택돼 있고 활성도 그 안이면 그대로(활성이 밖이면 주 대상이 될 수 없다).
    if ids.iter().all(|id| targeted.contains(id)) && st.active_layer.is_some_and(|l| ids.contains(&l.0)) {
        return;
    }
    let order: Vec<u64> = st.doc.walk().iter().map(|(_, _, l)| l.id.0).filter(|id| ids.contains(id)).collect();
    let active = st.active_layer.map(|l| l.0).filter(|a| ids.contains(a)).or_else(|| order.last().copied());
    let Some(active) = active else { return };
    let _ = app.run("layer.select", json!({"layer": active}));
    for id in order.iter().filter(|id| **id != active) {
        let _ = app.run("layer.select", json!({"layer": id, "mode": "add"}));
    }
    // "add" 는 더한 레이어를 활성으로 하므로 마지막에 활성으로 둘 것을 다시 더한다.
    let _ = app.run("layer.select", json!({"layer": active, "mode": "add"}));
}

/// 레이어 패널에서 빠진 레이어의 몫을 버린다(다시 선택해도 되살아나지 않게).
pub(crate) fn prune(app: &mut PhotocraftApp) {
    let ds = &app.ui.direct_selection;
    if ds.extra.is_empty() || ds.signature.is_none() {
        return;
    }
    let targeted = targeted_layer_ids(app);
    let keep = |r: &PathRef| matches!(r, PathRef::Layer(id) if targeted.contains(id));
    if ds.extra.iter().all(|(r, _)| keep(r)) {
        return;
    }
    let ds = &mut app.ui.direct_selection;
    ds.extra.retain(|(r, _)| keep(r));
    ds.extra_signatures.retain(|(r, _)| keep(r));
}

/// Path Selection 의 누르기(도구, 셰이프 도구 + ⌘): 포인터 아래 셰이프 레이어를 고르고 그 컴포넌트를
/// 선택한다. ⇧ 로 다른 레이어의 컴포넌트를 더하거나, 이미 고른 컴포넌트를 누르면 레이어 패널 선택을
/// 유지한 채(`add`) 고른 것을 모두 둔다. 아무것도 없는 곳은 마키를 시작한다. ⌥ 는 사본 드래그.
pub(crate) fn press_at(app: &mut PhotocraftApp, at: [f64; 2], mods: Modifiers) {
    let tol = 6.0 / f64::from(app.point_zoom().max(0.01));
    let prior = entries(app);
    let picked = app.session.active().and_then(|st| crate::vector_ui::pick_shape_at(&st.doc, at, tol)).map(|l| l.0);
    let on_selected = picked.is_some_and(|id| {
        prior.iter().any(|(r, path, heads)| *r == PathRef::Layer(id) && component_at(path, at, tol).is_some_and(|c| heads.contains(&c.start)))
    });
    let keep = picked.is_some() && !prior.is_empty() && prior.iter().all(|(r, ..)| is_shape(app, r)) && (mods.shift || on_selected);
    if let Some(id) = picked {
        let active = app.session.active().and_then(|st| st.active_layer).map(|l| l.0);
        if !keep {
            let _ = app.run("layer.select", json!({"layer": id}));
        } else if active != Some(id) {
            // 고른 것을 그대로 둔 채 그 레이어를 활성으로: 그 레이어가 주 대상이 된다.
            let _ = app.run("layer.select", json!({"layer": id, "mode": "add"}));
            select_set(app, prior);
        }
    }
    let missed = picked.is_none() && super::target(app).is_none_or(|(_, p)| component_at(&p, at, tol).is_none());
    super::press(app, at, mods.shift);
    let ds = &mut app.ui.direct_selection;
    ds.keep_layers = keep;
    ds.marquee = missed.then_some(mods.shift);
    // ⌥: 놓을 때 옮기지 않고 사본을 만든다(누른 컴포넌트가 선택된 뒤).
    ds.duplicate = mods.alt && !missed;
}

/// 드래그 중인 Path Selection 마키(시작, 끝).
pub(crate) fn marquee_rect(app: &PhotocraftApp) -> Option<([f64; 2], [f64; 2])> {
    app.ui.direct_selection.marquee?;
    let d = app.drag.as_ref().filter(|d| d.tool == Tool::PathSelection)?;
    let end = d.points.last().map_or(d.start, |p| [p[0], p[1]]);
    Some((d.start, end))
}

/// 마키를 놓을 때: 닿은 컴포넌트를 고른다(⇧ 는 더한다). Work Path·저장된 패스·벡터 마스크가 편집
/// 대상이면 그 패스에서, 아니면(또는 그 패스에 닿은 것이 없으면) 보이는 모든 셰이프 레이어에서 고르고
/// 그 레이어들을 레이어 패널에서 선택한다. 마키 드래그가 아니면 false.
pub(crate) fn marquee_finish(app: &mut PhotocraftApp, start: [f64; 2], end: [f64; 2]) -> bool {
    let Some(add) = app.ui.direct_selection.marquee.take() else { return false };
    let rect = [start[0].min(end[0]), start[1].min(end[1]), start[0].max(end[0]), start[1].max(end[1])];
    if let Some((r, path)) = super::target(app).filter(|(r, _)| !is_shape(app, r)) {
        let mut heads = touched(&path, rect);
        if !heads.is_empty() {
            if add {
                heads.extend(super::selected(app).filter(|(o, ..)| *o == r).map(|(.., h)| h).unwrap_or_default());
                heads.sort_unstable();
                heads.dedup();
            }
            super::select_components(app, r, &path, &heads);
            return true;
        }
    }
    let mut list: Vec<Entry> = if add { entries(app).into_iter().filter(|(r, ..)| is_shape(app, r)).collect() } else { Vec::new() };
    for (id, path) in visible_shape_layers(app) {
        let heads = touched(&path, rect);
        if heads.is_empty() {
            continue;
        }
        let r = PathRef::Layer(id);
        match list.iter_mut().find(|(o, ..)| *o == r) {
            Some((_, _, h)) => {
                h.extend(heads);
                h.sort_unstable();
                h.dedup();
            }
            None => list.push((r, path, heads)),
        }
    }
    if list.is_empty() {
        if !add {
            app.ui.direct_selection = DirectSelection::default();
        }
        return true;
    }
    let ids: Vec<u64> = list.iter().filter_map(|(r, ..)| if let PathRef::Layer(id) = r { Some(*id) } else { None }).collect();
    target_layers(app, &ids);
    select_set(app, list);
    true
}

/// 보이는(조상까지), 고칠 수 있는 셰이프 레이어와 그 패스.
fn visible_shape_layers(app: &PhotocraftApp) -> Vec<(u64, Path)> {
    let Some(st) = app.session.active() else { return Vec::new() };
    let doc = &st.doc;
    doc.walk()
        .iter()
        .filter(|(path, _, l)| l.visible && (1..=path.len()).all(|n| doc.layer_at(&path[..n]).is_some_and(|a| a.visible)))
        .filter_map(|(_, _, l)| match &l.content {
            LayerContent::Shape(sh) if writable(app, &PathRef::Layer(l.id.0)) => Some((l.id.0, sh.path.clone())),
            _ => None,
        })
        .collect()
}

/// `rect`([x0, y0, x1, y1])에 닿은 컴포넌트의 첫 서브패스들: 윤곽이 지나가거나 마키를 품은 것.
fn touched(path: &Path, rect: [f64; 4]) -> Vec<usize> {
    let center = [(rect[0] + rect[2]) / 2.0, (rect[1] + rect[3]) / 2.0];
    path.components()
        .into_iter()
        .filter(|c| {
            let subpaths = path.subpaths.get(c.clone()).unwrap_or_default();
            let crosses = subpaths.iter().any(|sp| {
                let pts = photocraft_vector::flatten::flatten_subpath(sp, 0.25).pts;
                let n = pts.len();
                let wrap = if sp.closed { n } else { n.saturating_sub(1) };
                (0..wrap.max(1)).any(|i| {
                    let a = pts.get(i).copied();
                    let b = pts.get((i + 1) % n.max(1)).copied().or(a);
                    a.zip(b).is_some_and(|(a, b)| segment_hits_rect(a, b, rect))
                })
            });
            crosses || subpaths.iter().filter(|s| s.closed).map(|s| super::crossings(&photocraft_vector::flatten::flatten_subpath(s, 0.25).pts, center)).sum::<usize>() % 2 == 1
        })
        .map(|c| c.start)
        .collect()
}

/// 선분 `a`–`b` 가 `r`([x0, y0, x1, y1])에 닿는가(Liang–Barsky).
fn segment_hits_rect(a: (f64, f64), b: (f64, f64), r: [f64; 4]) -> bool {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let (mut t0, mut t1) = (0.0f64, 1.0f64);
    for (p, q) in [(-dx, a.0 - r[0]), (dx, r[2] - a.0), (-dy, a.1 - r[1]), (dy, r[3] - a.1)] {
        if p.abs() < f64::EPSILON {
            if q < 0.0 {
                return false;
            }
        } else {
            let t = q / p;
            if p < 0.0 {
                t0 = t0.max(t);
            } else {
                t1 = t1.min(t);
            }
            if t0 > t1 {
                return false;
            }
        }
    }
    true
}

/// 각 패스의 대상 인자에 `key` 값을 붙인 `targets` 목록.
fn targets(app: &PhotocraftApp, entries: &[Entry], f: impl Fn(&Path, &[usize]) -> (&'static str, Value)) -> Vec<Value> {
    entries
        .iter()
        .map(|(r, path, heads)| {
            let mut t = r.params(app);
            let (key, v) = f(path, heads);
            t[key] = v;
            t
        })
        .collect()
}

fn refs(entries: &[Entry]) -> Vec<(PathRef, Vec<usize>)> {
    entries.iter().map(|(r, _, h)| (*r, h.clone())).collect()
}

/// 드래그: 고른 컴포넌트를 모두 `d` 만큼(한 단계).
pub(crate) fn move_all(app: &mut PhotocraftApp, entries: &[Entry], d: [f64; 2]) -> Result<(), String> {
    let targets = targets(app, entries, |p, h| ("anchors", json!(anchors_of(p, h))));
    let moved = super::run_selected_command(app, "path.moveAnchors", json!({"targets": targets, "move": d}));
    if moved.is_ok() {
        reselect(app, refs(entries));
    }
    moved
}

/// ⌥ 드래그를 놓을 때: 각 레이어에 사본을 `d` 만큼 옮겨 붙이고 사본들을 고른다(한 단계).
pub(crate) fn duplicate(app: &mut PhotocraftApp, entries: &[Entry], d: [f64; 2]) -> Result<(), String> {
    let befores: Vec<(PathRef, usize)> = entries.iter().map(|(r, p, _)| (*r, p.subpaths.len())).collect();
    let targets = targets(app, entries, |_, h| ("components", json!(h)));
    app.run("path.duplicateComponents", json!({"targets": targets, "move": d}))?;
    select_added(app, &befores);
    Ok(())
}

/// ⌫/Delete: 각 레이어의 고른 컴포넌트를 지운다. 모든 컴포넌트를 고른 셰이프 레이어는 레이어째
/// (Photoshop). 한 단계.
pub(crate) fn delete(app: &mut PhotocraftApp, entries: &[Entry]) -> Result<(), String> {
    let targets = targets(app, entries, |_, h| ("components", json!(h)));
    app.run("path.deleteComponents", json!({"targets": targets, "deleteEmptyLayers": true}))?;
    app.ui.direct_selection = DirectSelection::default();
    Ok(())
}

/// ⌘C: 고른 컴포넌트 전부와, 셰이프 레이어마다의 몫(⌘V 가 원본 레이어로 돌려 붙인다).
pub(crate) fn copy(app: &mut PhotocraftApp, entries: &[Entry]) {
    let mut all = Path::new(Vec::new());
    let mut sources = Vec::new();
    for (r, path, heads) in entries {
        let part = selected_subpaths(path, heads);
        all.fill_rule = part.fill_rule;
        all.subpaths.extend(part.subpaths.iter().cloned());
        if let PathRef::Layer(id) = r {
            sources.push((*id, part));
        }
    }
    app.ui.path_component_clipboard = Some(all);
    app.ui.path_component_sources = sources;
}

/// ⌘V 가 붙일 곳: 원본 레이어가 남아 있으면 그 레이어, 아니면 활성 셰이프 레이어(같은 곳은 합친다).
fn paste_plan(app: &PhotocraftApp) -> Vec<(u64, Path)> {
    if !super::component_tool(app.ui.tool) || app.ui.path_component_clipboard.is_none() {
        return Vec::new();
    }
    let active = crate::vector_ui::active_shape_path(app).map(|(id, _)| id);
    let mut plan: Vec<(u64, Path)> = Vec::new();
    for (id, clip) in &app.ui.path_component_sources {
        let Some(dest) = Some(*id).filter(|id| shape_path(app, *id).is_some()).or(active) else { continue };
        if !writable(app, &PathRef::Layer(dest)) {
            continue;
        }
        match plan.iter_mut().find(|(d, _)| *d == dest) {
            Some((_, p)) => p.subpaths.extend(clip.subpaths.iter().cloned()),
            None => plan.push((dest, clip.clone())),
        }
    }
    plan
}

/// 여러 레이어에서 복사한 컴포넌트를 붙일 수 있는가.
pub(crate) fn paste_ready(app: &PhotocraftApp) -> bool {
    !app.ui.path_component_sources.is_empty() && !paste_plan(app).is_empty()
}

/// ⌘V: 각 원본 레이어에 제자리로 붙이고(한 단계), 그 레이어들을 선택해 붙인 것을 고른다.
pub(crate) fn paste(app: &mut PhotocraftApp) -> Option<Result<(), String>> {
    let plan = paste_plan(app);
    if plan.is_empty() {
        return None;
    }
    let befores: Vec<(PathRef, usize)> = plan.iter().filter_map(|(id, _)| shape_path(app, *id).map(|p| (PathRef::Layer(*id), p.subpaths.len()))).collect();
    let targets: Vec<Value> =
        plan.iter().map(|(id, clip)| json!({"name": "layer", "layer": id, "path": photocraft_engine::vector_cmds::path_json(clip)})).collect();
    if let Err(e) = app.run("path.pasteComponents", json!({"targets": targets})) {
        return Some(Err(e));
    }
    let ids: Vec<u64> = plan.iter().map(|(id, _)| *id).collect();
    target_layers(app, &ids);
    select_added(app, &befores);
    Some(Ok(()))
}

/// ⌘J 가 새 레이어로 옮길 선택: 여러 셰이프 레이어에 걸친 것만.
pub(crate) fn via_copy_entries(app: &PhotocraftApp) -> Option<Vec<Entry>> {
    multi(app).filter(|e| e.iter().all(|(r, ..)| is_shape(app, r)))
}

/// ⌘J: 원본 레이어마다 고른 컴포넌트만 담은 새 셰이프 레이어를 바로 위에 만들고(한 단계), 새 레이어를
/// 모두 선택해 그 컴포넌트를 고른다.
pub(crate) fn to_new_layers(app: &mut PhotocraftApp, entries: &[Entry]) -> Result<(), String> {
    let targets: Vec<Value> = entries
        .iter()
        .filter_map(|(r, _, h)| if let PathRef::Layer(id) = r { Some(json!({"layer": id, "components": h})) } else { None })
        .collect();
    let r = app.run("path.componentsToNewLayer", json!({"targets": targets}))?;
    let ids: Vec<u64> = r["targets"].as_array().map(|a| a.iter().filter_map(|t| t["layer"].as_u64()).collect()).unwrap_or_default();
    let list = ids
        .into_iter()
        .filter_map(|id| shape_path(app, id).map(|p| (PathRef::Layer(id), p.components().into_iter().map(|c| c.start).collect(), p)))
        .map(|(r, h, p)| (r, p, h))
        .collect();
    select_set(app, list);
    Ok(())
}

/// Path Selection 의 방향키: 고른 컴포넌트를 모두 1 px(⇧ 10 px) 옮긴다(누를 때마다 한 단계). 셰이프
/// 레이어 하나의 컴포넌트를 모두 골랐으면 레이어째 옮겨 라이브 셰이프를 지킨다. 썼으면 true.
pub(crate) fn arrow_keys(app: &mut PhotocraftApp, ctx: &egui::Context) -> bool {
    if app.ui.tool != Tool::PathSelection || app.drag.is_some() || app.ui.transform.is_some() {
        return false;
    }
    let keys = [(Key::ArrowLeft, -1.0, 0.0), (Key::ArrowRight, 1.0, 0.0), (Key::ArrowUp, 0.0, -1.0), (Key::ArrowDown, 0.0, 1.0)];
    if !ctx.input(|i| keys.iter().any(|(k, ..)| i.key_pressed(*k))) {
        return false;
    }
    let list = entries(app);
    if list.is_empty() {
        return false;
    }
    for (key, ux, uy) in keys {
        // ⇧ 먼저: `consume_key` 는 남는 ⇧ 를 무시한다.
        for mods in [Modifiers::SHIFT, Modifiers::NONE] {
            if ctx.input_mut(|i| i.consume_key(mods, key)) {
                let k = if mods.shift { 10.0 } else { 1.0 };
                let d = [ux * k, uy * k];
                let result = match list.as_slice() {
                    [(PathRef::Layer(id), path, heads)] if is_shape(app, &PathRef::Layer(*id)) && heads.len() >= path.components().len() => {
                        let r = list.first().map(|(r, _, h)| vec![(*r, h.clone())]).unwrap_or_default();
                        let moved = super::run_selected_command(app, "shape.edit", json!({"layer": id, "move": d}));
                        if moved.is_ok() {
                            reselect(app, r);
                        }
                        moved
                    }
                    _ => move_all(app, &list, d),
                };
                if let Err(e) = result {
                    app.ui.status = e;
                    app.ui.status_error = true;
                }
                return true;
            }
        }
    }
    false
}
