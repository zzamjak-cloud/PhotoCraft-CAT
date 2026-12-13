//! VECTOR › Shape 기능: Divide Below · Corners · Blend · Transform Each · Align to Key · Distribute Spacing.
//! 계산은 `vectorcraft_*` 가 맡고, 셰이프·레이어 읽기/쓰기는 `cat::lib` 로만 한다.

use std::collections::BTreeSet;

use photocraft_doc::LayerId;
use vectorcraft_geom::shapes::CornerKind;
use vectorcraft_geom::{Affine, FillRule, PathData, Point, Rect, SubPath, corners, rotate_deg};
use vectorcraft_pathops::addons::pathtools::add_points;
use vectorcraft_pathops::{PathfinderOp, Shape, area, pathfinder};

use crate::PhotocraftApp;
use crate::cat::lib::CatResult;
use crate::cat::lib::core::with_history;
use crate::cat::lib::layer::{
    Bounds, LayerInfo, LayerKind, active_layer, delete_layer, duplicate_layer, group_selected_layers, move_layer_offset, select_layer, select_layers, selected_layers,
};
use crate::cat::lib::shape::{self, Knot, ShapeOptions, ShapePath, Subpath, subpath_from_vc, subpath_to_vc};

/// 이보다 작은 면적(px²)의 조각은 없는 것으로 본다
const MIN_PIECE_AREA: f64 = 0.01;
/// Blend 단계 수 상한
const MAX_BLEND_STEPS: usize = 256;
/// 정점 수 맞추기 반복 상한 (너무 짧은 세그먼트는 추가가 건너뛰어질 수 있다)
const MAX_EQUALIZE_PASSES: usize = 8;

/// Transform Each 의 기준점
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Origin {
    /// 레이어마다 자기 패스 중심
    #[default]
    EachCenter,
    /// 선택한 모든 셰이프의 합친 중심
    SelectionCenter,
}

/// Transform Each 설정. 회전은 화면에서 시계 방향이 양수 (y 아래 좌표계)
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TransformEach {
    pub scale_x_pct: f64,
    pub scale_y_pct: f64,
    pub rotate_deg: f64,
    pub move_x: f64,
    pub move_y: f64,
    pub origin: Origin,
    /// 0 = 제자리 변형, N = 누적 변형 복제 N개 (원본 유지)
    pub copies: usize,
}

impl Default for TransformEach {
    fn default() -> Self {
        Self { scale_x_pct: 100.0, scale_y_pct: 100.0, rotate_deg: 0.0, move_x: 0.0, move_y: 0.0, origin: Origin::EachCenter, copies: 0 }
    }
}

/// Align to Key 기준 변
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignEdge {
    Left,
    HCenter,
    Right,
    Top,
    VCenter,
    Bottom,
}

/// Distribute 축
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// 선택한 셰이프 레이어 (아래→위). 하나도 없으면 오류.
pub(super) fn selected_shapes(app: &PhotocraftApp) -> CatResult<Vec<LayerInfo>> {
    let mut v: Vec<LayerInfo> = selected_layers(app)?.into_iter().filter(|l| l.kind == LayerKind::Shape).collect();
    // selected_layers 는 패널 순서(위→아래)
    v.reverse();
    if v.is_empty() {
        return Err("셰이프 레이어를 선택해주세요.".into());
    }
    Ok(v)
}

pub(super) fn fill_options(app: &PhotocraftApp, id: LayerId, name: Option<String>) -> CatResult<ShapeOptions> {
    Ok(ShapeOptions {
        name,
        fill: shape::get_shape_fill_color(app, id).ok(),
        no_fill: !shape::shape_has_fill(app, id)?,
        stroke: shape::get_stroke_settings(app, id)?.filter(|s| s.enabled),
    })
}

pub(super) fn is_substantial(path: &PathData) -> bool {
    !path.is_empty() && area(path, FillRule::NonZero) > MIN_PIECE_AREA
}

// ==================== Divide Below ====================

/// Divide Below: 맨 위 선택 셰이프를 칼로, 나머지 선택 셰이프를 칼 안/밖 조각으로 나눈다 (칼은 삭제) → 만든 조각 레이어
pub fn run_divide_below(app: &mut PhotocraftApp) -> CatResult<Vec<LayerId>> {
    let layers = selected_shapes(app)?;
    if layers.len() < 2 {
        return Err("셰이프 레이어를 2개 이상 선택해주세요.".into());
    }
    let knife = layers.last().ok_or("셰이프 레이어를 선택해주세요.")?;
    let knife_region = shape::get_shape_region(app, knife.id)?;
    if !is_substantial(&knife_region) {
        return Err("칼 셰이프의 영역이 비어 있습니다.".into());
    }
    // (원본, 조각 패스들)
    let mut jobs: Vec<(&LayerInfo, Vec<PathData>)> = Vec::new();
    for l in layers.iter().take(layers.len() - 1) {
        let region = shape::get_shape_region(app, l.id)?;
        let pair = [Shape::new(region, FillRule::NonZero, 0), Shape::new(knife_region.clone(), FillRule::NonZero, 1)];
        let inside: Vec<PathData> = pathfinder(PathfinderOp::Intersect, &pair).into_iter().map(|r| r.path).filter(is_substantial).collect();
        // 칼과 겹치지 않으면 나눌 게 없으므로 원본을 그대로 둔다
        if inside.is_empty() {
            continue;
        }
        let outside = pathfinder(PathfinderOp::MinusFront, &pair).into_iter().map(|r| r.path).filter(is_substantial);
        jobs.push((l, inside.into_iter().chain(outside).collect()));
    }
    if jobs.is_empty() {
        return Err("칼과 겹치는 셰이프가 없습니다.".into());
    }
    let mut options = Vec::with_capacity(jobs.len());
    for (l, _) in &jobs {
        options.push(fill_options(app, l.id, None)?);
    }
    let knife_id = knife.id;
    with_history(app, |app| {
        let mut ids = Vec::new();
        for ((l, pieces), opt) in jobs.iter().zip(&options) {
            select_layer(app, l.id, false)?;
            for (i, p) in pieces.iter().enumerate() {
                let o = ShapeOptions { name: Some(format!("{} {}", l.name, i + 1)), ..opt.clone() };
                ids.push(shape::create_shape_from_path_data(app, p, &o)?);
            }
            delete_layer(app, l.id)?;
        }
        delete_layer(app, knife_id)?;
        select_layers(app, &ids)?;
        Ok(ids)
    })
}

// ==================== Corners ====================

/// Corners: 모서리를 반경 `radius` px 로 깎는다. Direct Selection 으로 고른 정점이 있으면 그것만, 없으면 선택한 셰이프의 모든 모서리 → 깎은 모서리 수
pub fn run_corners(app: &mut PhotocraftApp, radius: f64, kind: CornerKind) -> CatResult<usize> {
    if !radius.is_finite() || radius <= 0.0 {
        return Err("반경을 0보다 큰 값으로 입력해주세요.".into());
    }
    let layers = selected_shapes(app)?;
    let picked = shape::selected_anchors(app).filter(|(id, _)| layers.iter().any(|l| l.id == *id));
    let targets: Vec<&LayerInfo> = match &picked {
        Some((id, _)) => layers.iter().filter(|l| l.id == *id).collect(),
        None => layers.iter().collect(),
    };
    let mut changes: Vec<(LayerId, ShapePath)> = Vec::new();
    let mut cut_total = 0;
    for l in targets {
        let path = shape::get_shape_path(app, l.id)?;
        let total: usize = path.subpaths.iter().map(|s| s.knots.len()).sum();
        let mut radii = vec![0.0; total];
        let mut offsets = Vec::with_capacity(path.subpaths.len());
        let mut acc = 0;
        for sp in &path.subpaths {
            offsets.push(acc);
            acc += sp.knots.len();
        }
        match &picked {
            Some((_, anchors)) => {
                for [s, k] in anchors {
                    if let Some(off) = offsets.get(*s)
                        && let Some(r) = radii.get_mut(off + k)
                    {
                        *r = radius;
                    }
                }
            }
            None => radii.fill(radius),
        }
        let data = PathData::new(path.subpaths.iter().map(subpath_to_vc).collect());
        let cuttable: usize = corners::path_corners(&data).iter().filter(|c| radii.get(c.index).is_some_and(|r| *r > 0.0)).count();
        if cuttable == 0 {
            continue;
        }
        let (cut, _) = corners::cut_corners(&data, &radii, &vec![kind; total]);
        let new_path = if cut.subpaths.len() == path.subpaths.len() {
            // 서브패스 수가 같으면 각자의 op 를 유지
            ShapePath { subpaths: cut.subpaths.iter().zip(&path.subpaths).map(|(n, old)| subpath_from_vc(n, old.op)).collect(), even_odd: path.even_odd }
        } else {
            shape::path_data_to_shape_path(&cut, if path.even_odd { FillRule::EvenOdd } else { FillRule::NonZero })
        };
        cut_total += cuttable;
        changes.push((l.id, new_path));
    }
    if changes.is_empty() {
        return Err("깎을 수 있는 모서리가 없습니다.".into());
    }
    with_history(app, |app| {
        for (id, p) in &changes {
            shape::set_shape_path(app, *id, p)?;
        }
        Ok(cut_total)
    })
}

// ==================== Blend ====================

/// 서브패스의 부호 있는 면적 (정점만 이은 다각형, 방향 비교용)
fn winding(sp: &SubPath) -> f64 {
    let n = sp.anchors.len();
    (0..n)
        .filter_map(|i| {
            let a = sp.anchors.get(i)?.p;
            let b = sp.anchors.get((i + 1) % n)?.p;
            Some(a.x * b.y - b.x * a.y)
        })
        .sum()
}

fn reversed(sp: &SubPath) -> SubPath {
    let anchors = sp.anchors.iter().rev().map(|a| vectorcraft_geom::Anchor { h_in: a.h_out, h_out: a.h_in, ..*a }).collect();
    SubPath::new(anchors, sp.closed)
}

/// 정점을 `target` 개로 늘린다 (모양 불변). 세그먼트마다 고르게 나누고 나머지는 균등 간격 세그먼트에 하나씩 얹는다.
fn grow_to(sp: &SubPath, target: usize) -> CatResult<SubPath> {
    let mut cur = sp.clone();
    for _ in 0..MAX_EQUALIZE_PASSES {
        let have = cur.anchors.len();
        if have >= target {
            break;
        }
        let segs = cur.segment_count();
        if segs == 0 {
            return Err("정점이 하나뿐인 패스는 블렌드할 수 없습니다.".into());
        }
        let extra = target - have;
        let base = extra / segs;
        if base > 0 {
            cur = add_points(&cur, None, base).0;
        } else {
            let pick: BTreeSet<usize> = (0..extra).map(|i| i * segs / extra).collect();
            cur = add_points(&cur, Some(&pick), 1).0;
        }
    }
    if cur.anchors.len() == target { Ok(cur) } else { Err("정점 수를 맞추지 못했습니다 (세그먼트가 너무 짧음).".into()) }
}

/// 서브패스 쌍의 정점 수·방향·시작점을 맞춘다
fn match_pair(a: &SubPath, b: &SubPath) -> CatResult<(SubPath, SubPath)> {
    let n = a.anchors.len().max(b.anchors.len());
    let a = grow_to(a, n)?;
    let mut b = grow_to(b, n)?;
    if a.closed && b.closed {
        if winding(&a) * winding(&b) < 0.0 {
            b = reversed(&b);
        }
        if let Some(first) = a.anchors.first() {
            let j = b.anchors.iter().enumerate().min_by(|(_, x), (_, y)| x.p.distance(first.p).total_cmp(&y.p.distance(first.p))).map_or(0, |(i, _)| i);
            b.anchors.rotate_left(j);
        }
    }
    Ok((a, b))
}

fn lerp_anchor(a: &vectorcraft_geom::Anchor, b: &vectorcraft_geom::Anchor, t: f64) -> vectorcraft_geom::Anchor {
    vectorcraft_geom::Anchor { p: a.p.lerp(b.p, t), h_in: a.h_in.lerp(b.h_in, t), h_out: a.h_out.lerp(b.h_out, t), kind: a.kind }
}

fn lerp_color(a: [u8; 3], b: [u8; 3], t: f64) -> [u8; 3] {
    let f = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * t).round().clamp(0.0, 255.0) as u8;
    [f(a[0], b[0]), f(a[1], b[1]), f(a[2], b[2])]
}

/// Blend: 선택한 두 셰이프(아래 A, 위 B) 사이에 `steps` 개의 중간 셰이프(패스·채우기 색 보간)를 만들고 "Blend" 그룹으로 묶는다 → 그룹 ID
pub fn run_blend(app: &mut PhotocraftApp, steps: usize) -> CatResult<LayerId> {
    let layers = selected_shapes(app)?;
    let [a, b] = layers.as_slice() else { return Err("셰이프 레이어를 정확히 2개 선택해주세요.".into()) };
    let steps = steps.clamp(1, MAX_BLEND_STEPS);
    let (pa, pb) = (shape::get_shape_path(app, a.id)?, shape::get_shape_path(app, b.id)?);
    let mut pairs: Vec<(SubPath, SubPath, shape::PathOp)> = Vec::new();
    for (sa, sb) in pa.subpaths.iter().zip(&pb.subpaths) {
        if sa.knots.len() < 2 || sb.knots.len() < 2 {
            continue;
        }
        let (x, y) = match_pair(&subpath_to_vc(sa), &subpath_to_vc(sb))?;
        pairs.push((x, y, sa.op));
    }
    if pairs.is_empty() {
        return Err("블렌드할 수 있는 서브패스가 없습니다.".into());
    }
    let (ca, cb) = (shape::get_shape_fill_color(app, a.id).unwrap_or([0, 0, 0]), shape::get_shape_fill_color(app, b.id).unwrap_or([0, 0, 0]));
    let denom = (steps + 1) as f64;
    let mut step_paths: Vec<(ShapePath, [u8; 3])> = Vec::with_capacity(steps);
    for i in 1..=steps {
        let t = i as f64 / denom;
        let subpaths: Vec<Subpath> = pairs
            .iter()
            .map(|(x, y, op)| {
                let anchors = x.anchors.iter().zip(&y.anchors).map(|(p, q)| lerp_anchor(p, q, t)).collect();
                subpath_from_vc(&SubPath::new(anchors, x.closed && y.closed), *op)
            })
            .collect();
        step_paths.push((ShapePath { subpaths, even_odd: pa.even_odd }, lerp_color(ca, cb, t)));
    }
    let (a_id, b_id) = (a.id, b.id);
    with_history(app, |app| {
        let mut members = vec![a_id];
        let mut prev = a_id;
        for (i, (path, color)) in step_paths.iter().enumerate() {
            select_layer(app, prev, false)?;
            let id = shape::create_shape_from_path(app, path, &ShapeOptions { name: Some(format!("Blend {}", i + 1)), fill: Some(*color), ..Default::default() })?;
            members.push(id);
            prev = id;
        }
        members.push(b_id);
        select_layers(app, &members)?;
        group_selected_layers(app, "Blend")
    })
}

// ==================== Transform Each ====================

fn map_knot(m: Affine, k: &Knot) -> Knot {
    let f = |p: [f64; 2]| {
        let q = m * Point::new(p[0], p[1]);
        [q.x, q.y]
    };
    Knot { anchor: f(k.anchor), backward: f(k.backward), forward: f(k.forward), smooth: k.smooth }
}

fn map_path(m: Affine, path: &ShapePath) -> ShapePath {
    ShapePath {
        subpaths: path.subpaths.iter().map(|s| Subpath { knots: s.knots.iter().map(|k| map_knot(m, k)).collect(), ..s.clone() }).collect(),
        even_odd: path.even_odd,
    }
}

fn control_bounds(path: &ShapePath) -> Option<Rect> {
    PathData::new(path.subpaths.iter().map(subpath_to_vc).collect()).control_bounds()
}

/// 기준점 `c` 를 중심으로 크기 → 회전 → 이동
fn about(c: Point, p: &TransformEach) -> Affine {
    Affine::translate((p.move_x, p.move_y))
        * Affine::translate(c.to_vec2())
        * rotate_deg(p.rotate_deg)
        * Affine::scale_non_uniform(p.scale_x_pct / 100.0, p.scale_y_pct / 100.0)
        * Affine::translate(-c.to_vec2())
}

/// Transform Each: 선택한 셰이프마다 크기·회전·이동을 기준점 둘레로 적용. `copies` 가 0 이면 제자리, 아니면 복제본 k 에 변형을 k번 누적 (원본 유지)
/// → 변형된(또는 복제된) 레이어. 회전은 화면 시계 방향이 양수.
pub fn run_transform_each(app: &mut PhotocraftApp, params: TransformEach) -> CatResult<Vec<LayerId>> {
    let vals = [params.scale_x_pct, params.scale_y_pct, params.rotate_deg, params.move_x, params.move_y];
    if vals.iter().any(|v| !v.is_finite()) || params.scale_x_pct == 0.0 || params.scale_y_pct == 0.0 {
        return Err("크기는 0이 아닌 값이어야 합니다.".into());
    }
    let layers = selected_shapes(app)?;
    let mut items: Vec<(LayerId, ShapePath, Option<Rect>)> = Vec::new();
    for l in &layers {
        let path = shape::get_shape_path(app, l.id)?;
        let b = control_bounds(&path);
        items.push((l.id, path, b));
    }
    let union = items.iter().filter_map(|(_, _, b)| *b).reduce(|a, b| a.union(b));
    with_history(app, |app| {
        let mut out = Vec::new();
        for (id, path, own) in &items {
            let Some(c) = (match params.origin {
                Origin::EachCenter => *own,
                Origin::SelectionCenter => union,
            })
            .map(|r| r.center()) else {
                continue;
            };
            let m = about(c, &params);
            if params.copies == 0 {
                shape::set_shape_path(app, *id, &map_path(m, path))?;
                out.push(*id);
                continue;
            }
            let (mut cur, mut acc) = (*id, Affine::IDENTITY);
            for _ in 0..params.copies {
                acc = m * acc;
                cur = duplicate_layer(app, cur, None)?;
                shape::set_shape_path(app, cur, &map_path(acc, path))?;
                out.push(cur);
            }
        }
        select_layers(app, &out)?;
        Ok(out)
    })
}

// ==================== Align+ ====================

fn bounds_of(l: &LayerInfo) -> Option<Bounds> {
    l.bounds
}

/// 정수 이동 목록을 한 단계로 적용 → 실제로 움직인 레이어 수 (모두 0 이면 단계 없이 0)
fn apply_moves(app: &mut PhotocraftApp, moves: &[(LayerId, i32, i32)]) -> CatResult<usize> {
    let moving: Vec<&(LayerId, i32, i32)> = moves.iter().filter(|(_, dx, dy)| *dx != 0 || *dy != 0).collect();
    if moving.is_empty() {
        return Ok(0);
    }
    with_history(app, |app| {
        for (id, dx, dy) in &moving {
            move_layer_offset(app, *id, *dx, *dy)?;
        }
        Ok(moving.len())
    })
}

/// Align to Key: 선택한 레이어를 활성 레이어(Key Object, 움직이지 않음)의 `edge` 에 맞춘다 → 움직인 레이어 수
pub fn run_align_to_key(app: &mut PhotocraftApp, edge: AlignEdge) -> CatResult<usize> {
    let key = active_layer(app).ok_or("기준이 될 활성 레이어가 없습니다.")?;
    let kb = bounds_of(&key).ok_or("활성 레이어에 내용이 없습니다.")?;
    let others: Vec<LayerInfo> = selected_layers(app)?.into_iter().filter(|l| l.id != key.id && l.bounds.is_some()).collect();
    if others.is_empty() {
        return Err("활성 레이어 외에 레이어를 하나 이상 더 선택해주세요.".into());
    }
    let mut moves = Vec::with_capacity(others.len());
    for l in &others {
        let Some(b) = bounds_of(l) else { continue };
        let center = |lo: i32, len: i32| f64::from(lo) + f64::from(len) / 2.0;
        let (dx, dy) = match edge {
            AlignEdge::Left => (kb.left() - b.left(), 0),
            AlignEdge::Right => (kb.right() - b.right(), 0),
            AlignEdge::HCenter => ((center(kb.x, kb.w) - center(b.x, b.w)).round() as i32, 0),
            AlignEdge::Top => (0, kb.top() - b.top()),
            AlignEdge::Bottom => (0, kb.bottom() - b.bottom()),
            AlignEdge::VCenter => (0, (center(kb.y, kb.h) - center(b.y, b.h)).round() as i32),
        };
        moves.push((l.id, dx, dy));
    }
    apply_moves(app, &moves)
}

/// Distribute Spacing: 선택한 레이어를 왼쪽(또는 위) 순으로 늘어놓되 첫 레이어는 고정하고 이웃과의 간격을 `gap_px` 로 맞춘다 → 움직인 레이어 수
pub fn run_distribute_spacing(app: &mut PhotocraftApp, axis: Axis, gap_px: f64) -> CatResult<usize> {
    if !gap_px.is_finite() {
        return Err("간격을 올바른 숫자로 입력해주세요.".into());
    }
    let mut layers: Vec<(LayerId, Bounds)> = selected_layers(app)?.into_iter().filter_map(|l| l.bounds.map(|b| (l.id, b))).collect();
    if layers.len() < 2 {
        return Err("레이어를 2개 이상 선택해주세요.".into());
    }
    let (lo, len): (fn(&Bounds) -> i32, fn(&Bounds) -> i32) = match axis {
        Axis::Horizontal => (|b| b.x, |b| b.w),
        Axis::Vertical => (|b| b.y, |b| b.h),
    };
    layers.sort_by_key(|(_, b)| lo(b));
    let mut moves = Vec::with_capacity(layers.len());
    // 직전 레이어의 (이동 후) 끝 위치
    let mut prev_end: Option<f64> = None;
    for (id, b) in &layers {
        let start = f64::from(lo(b));
        let new_start = match prev_end {
            None => start,
            Some(end) => (end + gap_px).round(),
        };
        let d = (new_start - start).round() as i32;
        prev_end = Some(new_start + f64::from(len(b)));
        moves.push(match axis {
            Axis::Horizontal => (*id, d, 0),
            Axis::Vertical => (*id, 0, d),
        });
    }
    apply_moves(app, &moves)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::cat::lib::core::exec;
    use crate::cat::lib::layer::{all_layers, children_of, layer_by_id, layer_id_of};
    use crate::cat::tests::{new_doc, test_app};
    use crate::tools::direct_select::PathRef;

    fn steps(app: &PhotocraftApp) -> usize {
        app.session.active().map_or(0, |s| s.history.past_len())
    }

    fn rect(app: &mut PhotocraftApp, r: [f64; 4], color: &str) -> LayerId {
        let res = exec(app, "shape.create", json!({"kind": "rect", "rect": r, "fill": color})).unwrap();
        layer_id_of(&res).unwrap()
    }

    fn region_area(app: &PhotocraftApp, id: LayerId) -> f64 {
        area(&shape::get_shape_region(app, id).unwrap(), FillRule::NonZero)
    }

    fn bounds(app: &PhotocraftApp, id: LayerId) -> Bounds {
        layer_by_id(app, id).unwrap().bounds.unwrap()
    }

    #[test]
    fn divide_below_splits_into_inside_and_outside() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let a = rect(&mut app, [0.0, 0.0, 40.0, 40.0], "#ff0000");
        let k = rect(&mut app, [20.0, 0.0, 40.0, 40.0], "#0000ff");
        select_layers(&mut app, &[a, k]).unwrap();
        let before = steps(&app);
        let ids = run_divide_below(&mut app).unwrap();
        assert_eq!(ids.len(), 2);
        let sum: f64 = ids.iter().map(|id| region_area(&app, *id)).sum();
        assert!((sum - 1600.0).abs() < 1.0, "{sum}");
        assert!(layer_by_id(&app, k).is_none() && layer_by_id(&app, a).is_none());
        assert!(ids.iter().all(|id| shape::get_shape_fill_color(&app, *id).unwrap() == [255, 0, 0]));
        assert_eq!(steps(&app), before + 1);
    }

    #[test]
    fn divide_below_needs_overlap_and_two_shapes() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let a = rect(&mut app, [0.0, 0.0, 10.0, 10.0], "#ff0000");
        select_layers(&mut app, &[a]).unwrap();
        assert!(run_divide_below(&mut app).is_err());
        let k = rect(&mut app, [50.0, 50.0, 10.0, 10.0], "#0000ff");
        select_layers(&mut app, &[a, k]).unwrap();
        let before = steps(&app);
        assert!(run_divide_below(&mut app).is_err());
        assert_eq!(steps(&app), before);
    }

    #[test]
    fn corners_round_every_corner_or_only_selected_anchors() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let id = rect(&mut app, [10.0, 10.0, 60.0, 60.0], "#ff0000");
        select_layers(&mut app, &[id]).unwrap();
        let before = steps(&app);
        assert_eq!(run_corners(&mut app, 10.0, CornerKind::Round).unwrap(), 4);
        assert_eq!(steps(&app), before + 1);
        assert_eq!(shape::get_shape_path(&app, id).unwrap().knot_count(), 8);
        let a = region_area(&app, id);
        assert!(a < 3600.0 && a > 3400.0, "{a}");

        let one = rect(&mut app, [10.0, 10.0, 60.0, 60.0], "#00ff00");
        select_layers(&mut app, &[one]).unwrap();
        app.ui.direct_selection.target = Some(PathRef::Layer(one.0));
        app.ui.direct_selection.anchors = vec![[0, 0]];
        assert_eq!(run_corners(&mut app, 10.0, CornerKind::Chamfer).unwrap(), 1);
        assert_eq!(shape::get_shape_path(&app, one).unwrap().knot_count(), 5);
        assert!(run_corners(&mut app, 0.0, CornerKind::Round).is_err());
    }

    #[test]
    fn blend_interpolates_between_two_rects() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 200, 100);
        let a = rect(&mut app, [0.0, 0.0, 20.0, 20.0], "#000000");
        let b = rect(&mut app, [100.0, 0.0, 40.0, 40.0], "#ffffff");
        select_layers(&mut app, &[a, b]).unwrap();
        let before = steps(&app);
        let g = run_blend(&mut app, 3).unwrap();
        assert_eq!(steps(&app), before + 1);
        let kids = children_of(&app, g).unwrap();
        assert_eq!(kids.len(), 5);
        assert!(all_layers(&app).unwrap().iter().any(|l| l.id == g && l.name == "Blend"));
        // 위→아래 순서: B, 3, 2, 1, A → 가운데(2번째 단계)는 t=0.5
        let mid = kids.get(2).unwrap();
        let c = shape::get_shape_fill_color(&app, mid.id).unwrap();
        assert!(c.iter().all(|v| (126..=129).contains(v)), "{c:?}");
        let bb = bounds(&app, mid.id);
        assert_eq!((bb.x, bb.w), (50, 30), "{bb:?}");
        assert!(run_blend(&mut app, 1).is_err(), "그룹 하나만 선택된 상태");
    }

    #[test]
    fn blend_equalizes_anchor_counts() {
        let sq = |n: usize| {
            let pts: Vec<[f64; 2]> = (0..n).map(|i| [10.0 + i as f64 * 10.0, if i % 2 == 0 { 10.0 } else { 40.0 }]).collect();
            ShapePath { subpaths: vec![Subpath { closed: true, knots: pts.iter().map(|p| Knot::corner(p[0], p[1])).collect(), op: shape::PathOp::Combine }], even_odd: false }
        };
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 200, 100);
        let a = shape::create_shape_from_path(&mut app, &sq(3), &ShapeOptions::default()).unwrap();
        let b = shape::create_shape_from_path(&mut app, &sq(6), &ShapeOptions::default()).unwrap();
        select_layers(&mut app, &[a, b]).unwrap();
        let g = run_blend(&mut app, 2).unwrap();
        let kids = children_of(&app, g).unwrap();
        assert_eq!(kids.len(), 4);
        // 양끝은 원본 A·B 이므로 중간 단계만 본다
        for k in kids.iter().skip(1).take(2) {
            assert_eq!(shape::get_shape_path(&app, k.id).unwrap().knot_count(), 6);
        }
    }

    #[test]
    fn transform_each_makes_a_radial_array() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 200, 200);
        let id = rect(&mut app, [100.0, 50.0, 20.0, 20.0], "#ff0000");
        select_layers(&mut app, &[id]).unwrap();
        let p = TransformEach { rotate_deg: 90.0, copies: 3, origin: Origin::SelectionCenter, ..Default::default() };
        // 단일 선택은 제자리 회전이 되므로 별도 셰이프와 함께 선택해 선택 중심을 옮긴다
        let anchor = rect(&mut app, [0.0, 0.0, 20.0, 20.0], "#00ff00");
        select_layers(&mut app, &[id, anchor]).unwrap();
        let before = steps(&app);
        let out = run_transform_each(&mut app, p).unwrap();
        assert_eq!(out.len(), 6);
        assert_eq!(steps(&app), before + 1, "단일 단계");
        // 선택 중심 = (60,35). id 의 중심 (110,60) → 오프셋 (50,25) 을 시계 방향 90° 회전하면 (-25,50) → (35,85)
        let first = bounds(&app, out[0]);
        assert_eq!((first.x + first.w / 2, first.y + first.h / 2), (35, 85), "{first:?}");
        // 원본은 그대로
        assert_eq!(bounds(&app, id), Bounds { x: 100, y: 50, w: 20, h: 20 });
    }

    #[test]
    fn transform_each_in_place_scales_about_own_center() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let id = rect(&mut app, [20.0, 20.0, 20.0, 20.0], "#ff0000");
        select_layers(&mut app, &[id]).unwrap();
        let before = steps(&app);
        run_transform_each(&mut app, TransformEach { scale_x_pct: 200.0, scale_y_pct: 50.0, move_x: 5.0, ..Default::default() }).unwrap();
        assert_eq!(steps(&app), before + 1);
        assert_eq!(bounds(&app, id), Bounds { x: 15, y: 25, w: 40, h: 10 });
    }

    #[test]
    fn align_to_key_and_distribute_spacing() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 300, 200);
        let a = rect(&mut app, [10.0, 10.0, 20.0, 20.0], "#ff0000");
        let b = rect(&mut app, [100.0, 50.0, 40.0, 30.0], "#00ff00");
        let c = rect(&mut app, [200.0, 120.0, 10.0, 10.0], "#0000ff");
        select_layers(&mut app, &[a, b, c]).unwrap();
        select_layer(&mut app, b, true).unwrap();
        assert_eq!(active_layer(&app).map(|l| l.id), Some(b));
        let before = steps(&app);
        assert_eq!(run_align_to_key(&mut app, AlignEdge::Left).unwrap(), 2);
        assert_eq!(steps(&app), before + 1);
        assert_eq!((bounds(&app, a).x, bounds(&app, c).x, bounds(&app, b).x), (100, 100, 100));
        assert_eq!(run_align_to_key(&mut app, AlignEdge::VCenter).unwrap(), 2);
        assert_eq!(bounds(&app, a).y + 10, 65);
        assert_eq!(run_align_to_key(&mut app, AlignEdge::VCenter).unwrap(), 0);

        // 분배: 가로 간격 8 → a, b, c 를 x 순으로
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 300, 200);
        let a = rect(&mut app, [10.0, 10.0, 20.0, 20.0], "#ff0000");
        let b = rect(&mut app, [100.0, 50.0, 40.0, 30.0], "#00ff00");
        let c = rect(&mut app, [200.0, 120.0, 10.0, 10.0], "#0000ff");
        select_layers(&mut app, &[a, b, c]).unwrap();
        let before = steps(&app);
        assert_eq!(run_distribute_spacing(&mut app, Axis::Horizontal, 8.0).unwrap(), 2);
        assert_eq!(steps(&app), before + 1);
        assert_eq!((bounds(&app, a).x, bounds(&app, b).x, bounds(&app, c).x), (10, 38, 86));
        run_distribute_spacing(&mut app, Axis::Vertical, 0.0).unwrap();
        assert_eq!((bounds(&app, a).y, bounds(&app, b).y, bounds(&app, c).y), (10, 30, 60));
    }
}
