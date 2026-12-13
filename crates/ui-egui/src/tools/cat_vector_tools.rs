//! CAT VECTOR 캔버스 도구: Shape Builder · Knife.
//! 입력·오버레이만 다룬다. 지오메트리는 `cat::features::{shape_builder, knife}` 가 맡는다.
//! Shape Builder: 선택한 셰이프의 면 위에서 드래그 → 지난 면을 합침(⌥ 면 지움). Knife: 드래그한 선으로 셰이프를 자름.

use egui::{Color32, Painter, Pos2, Stroke};
use kurbo::PathEl;
use photocraft_doc::{DocId, LayerId};

use crate::PhotocraftApp;
use crate::canvas::{ToolEvent, ViewXform};
use crate::cat::features::shape_builder::FaceSet;
use crate::cat::features::{knife, shape_builder};
use crate::cat::lib::layer::{LayerKind, selected_layers};
use crate::state::Tool;

/// 면을 칠하는 가로줄 간격 (화면 pt). 오목·구멍 있는 면도 even-odd 로 채우려고 줄 단위로 칠한다.
const FILL_STEP: f32 = 2.0;
/// 곡선을 펴는 허용 오차 (화면 pt)
const FLATTEN_TOL: f64 = 0.25;
const ACCENT: Color32 = Color32::from_rgb(0, 150, 255);
const ERASE: Color32 = Color32::from_rgb(235, 70, 70);

pub fn is_cat_vector_tool(tool: Tool) -> bool {
    matches!(tool, Tool::ShapeBuilder | Tool::Knife)
}

/// 진행 중인 드래그. 문서·리비전·도구가 바뀌면 버린다.
#[derive(Clone, Debug, PartialEq)]
struct Drag {
    doc: DocId,
    revision: u64,
    tool: Tool,
    points: Vec<[f64; 2]>,
    /// Shape Builder: 지금까지 선이 지난 면
    picked: Vec<usize>,
    erase: bool,
}

/// 면 계산 캐시: 문서 리비전과 선택이 같으면 호버마다 다시 나누지 않는다.
#[derive(Clone, Debug, PartialEq)]
struct Cache {
    doc: DocId,
    revision: u64,
    layers: Vec<LayerId>,
    faces: FaceSet,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    drag: Option<Drag>,
    cache: Option<Cache>,
}

impl State {
    pub fn dragging(&self) -> bool {
        self.drag.is_some()
    }
}

fn selected_shape_ids(app: &PhotocraftApp) -> Vec<LayerId> {
    selected_layers(app).map(|v| v.into_iter().filter(|l| l.kind == LayerKind::Shape).map(|l| l.id).collect()).unwrap_or_default()
}

/// Shape Builder 의 면 캐시를 현재 문서·선택에 맞춘다. 실패하면 사유를 돌려준다.
pub fn refresh(app: &mut PhotocraftApp) -> Result<(), String> {
    if app.ui.tool != Tool::ShapeBuilder {
        return Ok(());
    }
    let Some((doc, revision)) = app.session.active().map(|st| (st.doc.id, st.revision)) else {
        app.ui.cat_vector.cache = None;
        return Err("열린 문서가 없습니다.".into());
    };
    let layers = selected_shape_ids(app);
    if app.ui.cat_vector.cache.as_ref().is_some_and(|c| c.doc == doc && c.revision == revision && c.layers == layers) {
        return Ok(());
    }
    app.ui.cat_vector.cache = None;
    let faces = FaceSet::load(app)?;
    app.ui.cat_vector.cache = Some(Cache { doc, revision, layers, faces });
    Ok(())
}

/// 드래그를 버린다 (Esc, 문서·도구 전환). 이어지는 move/up 은 도구로 새지 않는다.
pub fn cancel(app: &mut PhotocraftApp) {
    if app.ui.cat_vector.drag.take().is_some() {
        app.cancelled_vector_drag = true;
    }
}

/// 시작한 문서·리비전·도구가 아니면 드래그를 버린다. 프레임마다 `sync_views` 에서 부른다.
pub fn cancel_stale(app: &mut PhotocraftApp) {
    let Some(d) = app.ui.cat_vector.drag.as_ref() else { return };
    let current = app.session.active().is_some_and(|st| st.doc.id == d.doc && st.revision == d.revision);
    if !current || app.ui.tool != d.tool {
        cancel(app);
    }
}

fn report(app: &mut PhotocraftApp, e: String) {
    app.ui.status = e;
    app.ui.status_error = true;
}

/// 캔버스 포인터 이벤트. 이 도구의 이벤트가 아니면 false.
pub fn pointer(app: &mut PhotocraftApp, ev: ToolEvent, mods: egui::Modifiers) -> bool {
    let tool = app.ui.tool;
    if !is_cat_vector_tool(tool) {
        return false;
    }
    match ev {
        ToolEvent::Down { x, y, .. } => {
            let Some((doc, revision)) = app.session.active().map(|st| (st.doc.id, st.revision)) else { return false };
            if let Err(e) = refresh(app) {
                report(app, e);
                return true;
            }
            let picked = app.ui.cat_vector.cache.as_ref().map(|c| c.faces.crossed(&[[x, y]])).unwrap_or_default();
            app.ui.cat_vector.drag = Some(Drag { doc, revision, tool, points: vec![[x, y]], picked, erase: mods.alt });
            true
        }
        ToolEvent::Move { x, y, .. } => {
            let st = &mut app.ui.cat_vector;
            let Some(d) = st.drag.as_mut() else { return false };
            extend(d, st.cache.as_ref(), [x, y], mods.alt);
            true
        }
        ToolEvent::Up { x, y } => {
            let had = app.ui.cat_vector.drag.is_some();
            cancel_stale(app);
            let Some(mut d) = app.ui.cat_vector.drag.take() else { return had };
            extend(&mut d, app.ui.cat_vector.cache.as_ref(), [x, y], mods.alt);
            let result = match d.tool {
                Tool::ShapeBuilder => match app.ui.cat_vector.cache.clone() {
                    Some(c) => shape_builder::apply(app, &c.faces, &d.picked, d.erase),
                    None => Ok(Vec::new()),
                },
                _ => knife::run_knife(app, &d.points),
            };
            if let Err(e) = result {
                report(app, e);
            }
            true
        }
    }
}

fn extend(d: &mut Drag, cache: Option<&Cache>, p: [f64; 2], alt: bool) {
    d.erase = alt;
    let Some(&last) = d.points.last() else { return };
    if last == p {
        return;
    }
    if d.tool == Tool::ShapeBuilder
        && let Some(c) = cache
    {
        for i in c.faces.crossed(&[last, p]) {
            if !d.picked.contains(&i) {
                d.picked.push(i);
            }
        }
    }
    d.points.push(p);
}

/// 곡선을 편 화면 좌표 서브패스들
fn screen_loops(path: &vectorcraft_geom::PathData, xf: &ViewXform) -> Vec<Vec<Pos2>> {
    let mut loops: Vec<Vec<Pos2>> = Vec::new();
    let mut cur: Vec<Pos2> = Vec::new();
    let to_s = |p: kurbo::Point| xf.to_screen(p.x as f32, p.y as f32);
    // 화면 허용 오차를 문서 단위로 (확대할수록 촘촘하게)
    let tol = FLATTEN_TOL / f64::from(xf.zoom.max(1e-3));
    kurbo::flatten(path.to_bezpath().iter(), tol, |el| match el {
        PathEl::MoveTo(p) => {
            if cur.len() > 1 {
                loops.push(std::mem::take(&mut cur));
            }
            cur.clear();
            cur.push(to_s(p));
        }
        PathEl::LineTo(p) => cur.push(to_s(p)),
        PathEl::ClosePath => {
            if cur.len() > 1 {
                loops.push(std::mem::take(&mut cur));
            }
        }
        _ => {}
    });
    if cur.len() > 1 {
        loops.push(cur);
    }
    loops
}

/// 면을 반투명으로 칠하고 윤곽을 그린다
fn paint_face(painter: &Painter, loops: &[Vec<Pos2>], color: Color32) {
    let clip = painter.clip_rect();
    let (mut y0, mut y1) = (f32::MAX, f32::MIN);
    for p in loops.iter().flatten() {
        y0 = y0.min(p.y);
        y1 = y1.max(p.y);
    }
    if y0 > y1 {
        return;
    }
    let fill = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 70);
    let mut y = y0.max(clip.top()).floor();
    let end = y1.min(clip.bottom());
    let mut xs: Vec<f32> = Vec::new();
    while y <= end {
        let ym = y + FILL_STEP / 2.0;
        xs.clear();
        for lp in loops {
            for (i, a) in lp.iter().enumerate() {
                let b = lp.get((i + 1) % lp.len()).copied().unwrap_or(*a);
                if (a.y <= ym) != (b.y <= ym) {
                    xs.push(a.x + (ym - a.y) / (b.y - a.y) * (b.x - a.x));
                }
            }
        }
        xs.sort_by(f32::total_cmp);
        for pair in xs.chunks_exact(2) {
            if let [x0, x1] = pair {
                painter.rect_filled(egui::Rect::from_min_max(Pos2::new(*x0, y), Pos2::new(*x1, y + FILL_STEP)), 0.0, fill);
            }
        }
        y += FILL_STEP;
    }
    for lp in loops {
        painter.add(egui::Shape::closed_line(lp.clone(), Stroke::new(1.5, color)));
    }
}

/// 호버 면·드래그가 지난 면·칼 선을 그린다. `hover` 는 화면 좌표.
pub fn draw(app: &PhotocraftApp, painter: &Painter, xf: &ViewXform, hover: Option<Pos2>) {
    let tool = app.ui.tool;
    if !is_cat_vector_tool(tool) {
        return;
    }
    let st = &app.ui.cat_vector;
    let faces = st.cache.as_ref().map(|c| &c.faces);
    match (tool, st.drag.as_ref()) {
        (Tool::ShapeBuilder, Some(d)) => {
            let Some(f) = faces else { return };
            let color = if d.erase { ERASE } else { ACCENT };
            for i in &d.picked {
                if let Some(r) = f.regions.get(*i) {
                    paint_face(painter, &screen_loops(&r.path, xf), color);
                }
            }
            draw_trail(painter, xf, &d.points, color);
        }
        (Tool::ShapeBuilder, None) => {
            let (Some(f), Some(h)) = (faces, hover) else { return };
            if let Some(r) = f.at(xf.to_doc(h)).and_then(|i| f.regions.get(i)) {
                paint_face(painter, &screen_loops(&r.path, xf), ACCENT);
            }
        }
        (_, Some(d)) => draw_trail(painter, xf, &d.points, ACCENT),
        _ => {}
    }
}

/// 드래그 궤적: 어두운 바탕 위에 밝은 선
fn draw_trail(painter: &Painter, xf: &ViewXform, points: &[[f64; 2]], color: Color32) {
    let pts: Vec<Pos2> = points.iter().map(|p| xf.to_screen(p[0] as f32, p[1] as f32)).collect();
    if pts.len() < 2 {
        return;
    }
    painter.add(egui::Shape::line(pts.clone(), Stroke::new(3.0, Color32::from_black_alpha(140))));
    painter.add(egui::Shape::line(pts, Stroke::new(1.5, color)));
}
