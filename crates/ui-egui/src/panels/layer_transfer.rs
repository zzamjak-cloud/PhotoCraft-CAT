//! Dragging layers to another document (#589), as in Photoshop: drag layers from the Layers panel,
//! or with the Move tool from the canvas, onto another document's tab. The tab shows its document
//! while the pointer is over it (spring-loaded), and releasing over that document's canvas copies
//! the layers there with `layer.copyToDocument` (one history step in the destination).
//!
//! Where the copies land: a Move-tool drag puts the pixel that was grabbed under the pointer, and
//! a Layers panel drag centres the layers on it. With ⇧, or when released on the tab itself, they
//! keep their place when both documents have the same pixel size and are centred otherwise
//! (Photoshop's ⇧-drag). With Window › Arrange tiling several documents, releasing over another
//! document's tile drops there.
//!
//! A Move drag with a pixel selection copies only those pixels into a new layer.
//!
//! 레이어 효과(fx 배지·효과 행) 드래그도 같은 길을 쓴다: 다른 문서의 탭 위에 머물면 그 문서가
//! 보이고, 그 문서의 레이어 패널 행이나 캔버스(포인터 아래 레이어, 없으면 활성 레이어)에 놓으면
//! 효과가 복사된다(`layer.layerStyle.transferEffects` 의 `source`).

use photocraft_doc::{DocId, LayerId};
use serde_json::json;

use crate::PhotocraftApp;
use crate::state::Tool;

/// The layers being dragged and where from.
#[derive(Clone, Debug)]
struct Transfer {
    source: DocId,
    layers: Vec<u64>,
    /// The document point a Move-tool drag grabbed (`None` for a Layers panel drag).
    grab: Option<[f64; 2]>,
    /// What the ghost by the pointer says.
    label: String,
    selection_only: bool,
}

fn key() -> egui::Id {
    egui::Id::unique("pc-layer-transfer")
}

/// 끌고 있는 레이어 효과와 그 출처.
#[derive(Clone, Debug)]
struct FxTransfer {
    source: DocId,
    layer: u64,
    effect: Option<usize>,
    label: String,
}

fn fx_key() -> egui::Id {
    egui::Id::unique("pc-fx-transfer")
}

fn get_fx(ctx: &egui::Context) -> Option<FxTransfer> {
    ctx.data(|d| d.get_temp::<FxTransfer>(fx_key()))
}

/// 레이어 패널에서 효과 드래그가 시작됐다: 다른 문서에도 놓을 수 있다.
pub fn begin_fx(ctx: &egui::Context, source: DocId, layer: LayerId, effect: Option<usize>, label: String) {
    ctx.data_mut(|d| d.insert_temp(fx_key(), FxTransfer { source, layer: layer.0, effect, label }));
}

/// 레이어 패널 행이 효과를 받았다: 캔버스 쪽에서 다시 놓지 않는다.
pub fn clear_fx(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<FxTransfer>(fx_key()));
}

fn get(ctx: &egui::Context) -> Option<Transfer> {
    ctx.data(|d| d.get_temp::<Transfer>(key()))
}

fn clear(ctx: &egui::Context) {
    ctx.data_mut(|d| d.remove::<Transfer>(key()));
}

/// The layers `id` stands for: the selection when it is one of the selected layers, else itself.
fn begin(app: &PhotocraftApp, ctx: &egui::Context, id: LayerId, grab: Option<[f64; 2]>) -> bool {
    let Some(st) = app.session.active() else { return false };
    let layers = if st.is_layer_selected(id) { st.selected_layers() } else { vec![id] };
    let label = match layers.as_slice() {
        [one] => st.doc.layer(*one).map_or_else(String::new, |l| l.name.clone()),
        many => crate::i18n::trn(crate::i18n::current(), many.len() as u64, "{n} layer", "{n} layers"),
    };
    // Several selected layers move whole; the engine's selected-pixel copy intentionally accepts
    // exactly one raster layer.
    let selection_only = grab.is_some() && layers.len() == 1 && st.doc.selection.is_some();
    let t = Transfer { source: st.doc.id, layers: layers.iter().map(|l| l.0).collect(), grab, label, selection_only };
    ctx.data_mut(|d| d.insert_temp(key(), t));
    true
}

/// A Layers panel row drag began on `layer`: it can be dropped on another document.
pub fn begin_from_panel(app: &PhotocraftApp, ctx: &egui::Context, layer: LayerId) {
    begin(app, ctx, layer, None);
}

/// A Move-tool drag of whole layers or of the selected pixels under way; also a selection tool's
/// ⌘-drag of the selected pixels (⌘ is the Move tool there, as in Photoshop).
fn move_drag(app: &PhotocraftApp) -> Option<[f64; 2]> {
    let d = app.drag.as_ref().filter(|d| (d.tool == Tool::Move && d.sel_move != Some(false)) || d.sel_move == Some(true))?;
    let st = app.session.active()?;
    let plain = app.ui.transform.is_none() && app.guide_drag.is_none() && ((st.doc.selection.is_none() && st.floating.is_none()) || d.sel_move == Some(true));
    plain.then_some(d.start)
}

/// 잠긴 레이어를 Move 툴로 끄는 중이면 누른 자리 (`PhotocraftApp::locked_move`).
fn locked_drag(app: &PhotocraftApp) -> Option<[f64; 2]> {
    app.locked_move.map(|(grab, _, _)| grab)
}

/// The pointer, while layers are dragged (or a Move drag could become a transfer): tabs only
/// hit-test it then.
pub fn pointer_if_armed(app: &PhotocraftApp, ctx: &egui::Context) -> Option<egui::Pos2> {
    if get(ctx).is_none() && get_fx(ctx).is_none() && move_drag(app).is_none() && locked_drag(app).is_none() {
        return None;
    }
    ctx.input(|i| i.pointer.latest_pos())
}

/// The pointer is over document tab `index` while layers are dragged: a Move drag becomes a
/// transfer (the source layers stay where they were), the tab's document is shown, and a release
/// right here drops the layers into it.
fn arm_move_transfer(app: &mut PhotocraftApp, ctx: &egui::Context, index: usize) -> bool {
    // 잠긴 레이어(배경)의 Move 끌기: 원본은 움직인 적이 없으니 그대로 전송이 된다.
    if get(ctx).is_none()
        && app.session.active_index() != Some(index)
        && let Some(grab) = locked_drag(app)
    {
        let layer = app.locked_move.and_then(|(_, _, l)| l).map(LayerId).or_else(|| app.session.active().and_then(|st| st.active_layer));
        let Some(layer) = layer else { return false };
        app.locked_move = None;
        app.move_blocked = false;
        // Auto-Select 의 레이어 선택 상자는 다른 문서로 넘어가면 끝난다.
        app.layer_box = None;
        return begin(app, ctx, layer, Some(grab));
    }
    if get(ctx).is_none() {
        let Some(grab) = move_drag(app) else { return false };
        let Some(active) = app.session.active().and_then(|st| st.active_layer) else { return false };
        if app.session.active_index() == Some(index) {
            return false;
        }
        let Some(previous) = app.drag.as_ref().map(|d| d.transfer_floating_before.clone()) else { return false };
        // An Option-drag of an existing float first drops it and floats a copy. Take that
        // compound start back before restoring the captured float, so document, history and
        // floating revision remain one consistent source state.
        if previous.as_ref().is_some_and(|before| app.session.active().is_some_and(|st| st.revision != before.revision)) {
            // The drag's own float is gone or stale: another edit (an opacity key, say) came
            // after the drag started, and a rollback would take that edit back instead. The
            // drag stays a move in its own document.
            if app.session.active().and_then(photocraft_engine::float_cmds::floating).is_none() {
                return false;
            }
            // Nothing is taken from the drag before this can fail (a background job holds the
            // history): it goes on as it was, with its ⇧ lock and offset (`move_mods`).
            if !app.session.rollback() {
                return false;
            }
        }
        // The Move drag ends without moving anything; an ⌥-drag's copy is taken back.
        app.drag = None;
        app.move_preview = None;
        crate::move_mods::abandon(app);
        // The rollback raised the revision; the restored document is the one the float was
        // over, so it floats over the new revision (else `floating()` drops it as stale).
        if let Some(st) = app.session.active_mut() {
            st.floating = previous.map(|f| photocraft_engine::float_cmds::Floating { revision: st.revision, ..f });
        }
        let active = app.session.active().and_then(|st| st.active_layer).unwrap_or(active);
        if !begin(app, ctx, active, Some(grab)) {
            return false;
        }
    }
    true
}

pub fn over_tab(app: &mut PhotocraftApp, ctx: &egui::Context, index: usize) {
    // 효과 드래그: 탭의 문서를 보여 주기만 한다(놓을 곳은 그 문서의 레이어 행이나 캔버스).
    if get_fx(ctx).is_some() {
        if app.session.active_index() != Some(index) {
            app.session.set_active(index);
            app.jobs.focus = None;
        }
        return;
    }
    if !arm_move_transfer(app, ctx, index) {
        return;
    }
    if app.session.active_index() != Some(index) {
        app.session.set_active(index);
        app.jobs.focus = None;
        // The Layers panel now lists the other document: its rows don't take the drag.
        ctx.data_mut(|d| d.remove::<u64>(egui::Id::unique("layer-drag")));
    }
    if ctx.input(|i| i.pointer.any_released()) {
        drop(app, ctx, index, None);
    }
}

/// Every frame after the document area: a release over another document's canvas drops the
/// layers there; while the button is held a ghost follows the pointer.
pub fn finish(app: &mut PhotocraftApp, ctx: &egui::Context) {
    finish_fx(app, ctx);
    let Some(t) = get(ctx) else { return };
    let (pos, released, down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.any_released(), i.pointer.primary_down()));
    let target = pos.and_then(|p| target_at(app, p));
    if !released {
        if !down {
            clear(ctx);
        } else if let Some(p) = pos
            && (app.session.active().is_some_and(|st| st.doc.id != t.source) || target.is_some_and(|(d, _)| !is_source(app, d, t.source)))
        {
            ghost(ctx, p, &t.label);
            if target.is_some() {
                ctx.set_cursor_icon(egui::CursorIcon::Copy);
            }
        }
        return;
    }
    if let Some((dest, at)) = target {
        drop(app, ctx, dest, at);
    }
    clear(ctx);
}

/// 효과 드래그의 끝: 다른 문서의 캔버스에 놓이면 포인터 아래 레이어(없으면 그 문서의 활성
/// 레이어)에 효과를 복사한다.
fn finish_fx(app: &mut PhotocraftApp, ctx: &egui::Context) {
    let Some(t) = get_fx(ctx) else { return };
    let (pos, released, down) = ctx.input(|i| (i.pointer.latest_pos(), i.pointer.any_released(), i.pointer.primary_down()));
    let target = pos.and_then(|p| target_at(app, p));
    if !released {
        if !down {
            clear_fx(ctx);
            return;
        }
        if let Some(p) = pos
            && app.session.active().is_some_and(|st| st.doc.id != t.source)
        {
            ghost(ctx, p, &t.label);
        }
        if target.is_some_and(|(d, _)| !is_source(app, d, t.source)) {
            ctx.set_cursor_icon(egui::CursorIcon::Copy);
        }
        return;
    }
    clear_fx(ctx);
    let Some((dest, at)) = target else { return };
    let docs = app.session.documents();
    let Some(src) = docs.iter().position(|d| d.doc.id == t.source) else { return };
    let Some(to) = docs.get(dest) else { return };
    // 같은 문서의 캔버스에 놓은 것은 아무 일도 하지 않는다(레이어 패널 행으로 옮긴다).
    if dest == src {
        return;
    }
    let under = at.and_then(|at| photocraft_engine::pick_cmds::auto_select_target(&to.doc, at[0].floor() as i32, at[1].floor() as i32, false));
    let Some(layer) = under.or(to.active_layer) else { return };
    let source = Some(src);
    if app.session.active_index() != Some(dest) {
        app.session.set_active(dest);
        app.jobs.focus = None;
    }
    let (cmd, p) = super::layer_drag::fx_drop_action(t.layer, t.effect, layer, ctx.input(|i| i.modifiers.alt), source);
    if let Err(e) = app.run(&cmd, p) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// Is document `index` the drag's source? (2-up 타일에서는 원본 타일 위가 아닌 곳에서만 고스트를 띄운다.)
fn is_source(app: &PhotocraftApp, index: usize, source: DocId) -> bool {
    app.session.documents().get(index).is_some_and(|d| d.doc.id == source)
}

/// Run before canvases process release: a tiled destination must take over the
/// drag before the source can commit it as an ordinary move.
pub(crate) fn prepare(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if get(ctx).is_some() {
        return;
    }
    // 놓임을 못 본 잠긴 끌기(창 밖에서 놓음)는 다음 누름에 남지 않는다.
    if app.locked_move.is_some() && !ctx.input(|i| i.pointer.primary_down() || i.pointer.any_released()) {
        app.locked_move = None;
    }
    // Do not consume a source drag merely because it passes over another tile. On release this
    // runs before canvas input, so a destination can take ownership without the source committing;
    // returning to the source still releases as the original move.
    if !ctx.input(|i| i.pointer.any_released()) {
        return;
    }
    let Some(pos) = pointer_if_armed(app, ctx) else { return };
    let Some((dest, _)) = target_at(app, pos) else { return };
    if app.session.active_index() != Some(dest) && arm_move_transfer(app, ctx, dest) {
        app.session.set_active(dest);
        app.jobs.focus = None;
    }
}

/// The document under screen point `p` and the document point there. Arranged tiles use their
/// own view transform, so selected pixels and plain layers both land at the visible drop point.
fn target_at(app: &PhotocraftApp, p: egui::Pos2) -> Option<(usize, Option<[f64; 2]>)> {
    if !app.last_canvas_rect.contains(p) {
        return None;
    }
    match crate::canvas::arranged_cells(app, app.last_canvas_rect) {
        Some(cells) => cells.into_iter().find(|(_, r)| r.contains(p)).and_then(|(d, r)| {
            let view = app.ui.views.get(d)?;
            let ppp = app.canvas_ppp();
            let xf = crate::canvas::ViewXform {
                rect: crate::rulers::content_rect(app, r.shrink(1.0)),
                zoom: view.zoom / ppp,
                center: view.center,
                flip: app.ui.view.flip_horizontal,
                rotation: view.rotation,
                aspect: app.ui.view.display_aspect(),
            }
            .pixel_aligned_for(app, ppp);
            Some((d, Some(xf.to_doc(p))))
        }),
        None => Some((app.session.active_index()?, crate::canvas::ViewXform::active(app).map(|xf| xf.to_doc(p)))),
    }
}

/// Copy the dragged layers into document `dest`, at document point `at` (see the module docs).
fn drop(app: &mut PhotocraftApp, ctx: &egui::Context, dest: usize, at: Option<[f64; 2]>) {
    let Some(t) = get(ctx) else { return };
    clear(ctx);
    let docs = app.session.documents();
    let Some(src) = docs.iter().position(|d| d.doc.id == t.source) else { return };
    if dest == src
        && let Some(at) = at
    {
        if let Some(frame) = crate::frame_tool::frame_at(app, at)
            && let [source] = t.layers.as_slice()
        {
            let r = app.run("layer.frame.setContent", json!({"layer":frame.0,"content":source}));
            if let Err(e) = r {
                app.ui.status = e;
                app.ui.status_error = true;
            }
        }
        return;
    }
    let Some(to) = docs.get(dest).filter(|_| dest != src) else { return };
    let same_size = to.doc.size == docs[src].doc.size;
    let mut p = json!({"document": dest, "source": src, "layers": t.layers});
    p["selectionOnly"] = json!(t.selection_only);
    match at.filter(|_| !ctx.input(|i| i.modifiers.shift)) {
        Some(at) => match t.grab {
            Some(g) => p["offset"] = json!([(at[0] - g[0]).round(), (at[1] - g[1]).round()]),
            None => p["at"] = json!(at),
        },
        None => p["center"] = json!(!same_size),
    }
    if let Err(e) = app.run("layer.copyToDocument", p) {
        app.ui.status = e;
        app.ui.status_error = true;
    }
}

/// The dragged layers' name next to the pointer (also the Layers panel's reorder drag).
pub fn ghost(ctx: &egui::Context, p: egui::Pos2, label: &str) {
    let t = crate::theme::Tokens::get(ctx);
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("layer-transfer-ghost")));
    let g = painter.layout_no_wrap(label.to_string(), egui::FontId::proportional(12.0), t.text);
    let r = egui::Rect::from_min_size(p + egui::vec2(12.0, -10.0), g.size() + egui::vec2(16.0, 8.0));
    painter.rect_filled(r, t.radius_sm, t.card.gamma_multiply(0.95));
    painter.rect_stroke(r, t.radius_sm, egui::Stroke::new(1.0, t.accent), egui::StrokeKind::Inside);
    painter.galley(r.min + egui::vec2(8.0, 4.0), g, t.text);
}

#[cfg(test)]
mod tests;
