//! VECTOR › Path 기능: Clean Up · Add Anchor Points · Join · Average · Close · Extend · Split Dashes.
//! 계산은 `vectorcraft_pathops::addons` 가 맡고, 셰이프 읽기/쓰기는 `lib::shape` 로만 한다.

use photocraft_doc::LayerId;
use vectorcraft_geom::SubPath;
use vectorcraft_pathops::addons::cleanup;
use vectorcraft_pathops::addons::pathtools::{self, CloseMode, DashSpec, ExtendMode, Piece};

use crate::PhotocraftApp;
use crate::cat::lib::CatResult;
use crate::cat::lib::core::with_history;
use crate::cat::lib::layer::{LayerInfo, LayerKind, delete_layer, select_layer, selected_layers};
use crate::cat::lib::shape::{self, ShapePath, Subpath, subpath_from_vc, subpath_to_vc};

/// 같은 위치로 보는 거리 (px)
const MERGE_DISTANCE: f64 = 0.5;
/// 일직선으로 보는 허용치 (인접 두 방향 벡터의 sin)
const COLLINEAR_SINE: f64 = 1e-3;
/// 너무 짧아 없애는 핸들 길이 (px)
const TINY_HANDLE: f64 = 0.5;
/// 대시 조각 수 상한 (엔진 보호)
const MAX_DASH_PIECES: usize = 5000;

/// Clean Up 결과 (항목별 정리한 개수)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CleanUpReport {
    pub merged: usize,
    pub collinear: usize,
    pub handles: usize,
    pub closed: usize,
}

impl CleanUpReport {
    pub fn total(&self) -> usize {
        self.merged + self.collinear + self.handles + self.closed
    }
}

/// Average 축. Illustrator 와 같게 Horizontal = 같은 가로선에 정렬(y 평균), Vertical = 같은 세로선에 정렬(x 평균)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AverageAxis {
    Horizontal,
    Vertical,
    Both,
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

/// 선택한 셰이프마다 `f` 로 새 패스를 계산하고(None 이면 그대로), 바뀐 레이어만 한 단계로 적용 → 바뀐 레이어 수
pub(super) fn edit_layers(app: &mut PhotocraftApp, mut f: impl FnMut(&ShapePath) -> Option<ShapePath>) -> CatResult<usize> {
    let layers = selected_shapes(app)?;
    let mut changes: Vec<(LayerId, ShapePath)> = Vec::new();
    for l in &layers {
        if let Some(p) = f(&shape::get_shape_path(app, l.id)?) {
            changes.push((l.id, p));
        }
    }
    if changes.is_empty() {
        return Ok(0);
    }
    with_history(app, |app| {
        for (id, p) in &changes {
            shape::set_shape_path(app, *id, p)?;
        }
        Ok(changes.len())
    })
}

/// 서브패스마다 `f` 를 적용 (None 이면 원본 유지). 하나라도 바뀌었을 때만 Some
pub(super) fn map_each(path: &ShapePath, mut f: impl FnMut(&SubPath) -> Option<SubPath>) -> Option<ShapePath> {
    let mut changed = false;
    let subpaths = path
        .subpaths
        .iter()
        .map(|sp| {
            if sp.knots.len() < 2 {
                return sp.clone();
            }
            match f(&subpath_to_vc(sp)) {
                Some(n) if !n.anchors.is_empty() => {
                    changed = true;
                    subpath_from_vc(&n, sp.op)
                }
                _ => sp.clone(),
            }
        })
        .collect();
    changed.then_some(ShapePath { subpaths, even_odd: path.even_odd })
}

/// Clean Up: 겹친 정점 · 일직선 위 정점 · 짧은 핸들 정리, 거의 닫힌 패스 닫기
pub fn run_clean_up(app: &mut PhotocraftApp) -> CatResult<CleanUpReport> {
    let mut r = CleanUpReport::default();
    edit_layers(app, |p| {
        map_each(p, |sp| {
            let mut s = sp.clone();
            let before = r;
            r.merged += cleanup::merge_duplicate_anchors(&mut s, MERGE_DISTANCE);
            r.collinear += cleanup::remove_collinear_anchors(&mut s, COLLINEAR_SINE);
            r.handles += cleanup::retract_tiny_handles(&mut s, TINY_HANDLE);
            if cleanup::close_nearly_closed(&mut s, MERGE_DISTANCE) {
                r.closed += 1;
            }
            // 정리 결과가 선 이하로 줄면 원본 유지 (되돌린 개수도 함께 취소)
            if s.anchors.len() < 2 {
                r = before;
                return None;
            }
            (r != before).then_some(s)
        })
    })?;
    Ok(r)
}

/// Add Anchor Points: 모든 세그먼트 중간에 정점 추가 (모양 불변) → 바뀐 레이어 수
pub fn run_add_anchor_points(app: &mut PhotocraftApp) -> CatResult<usize> {
    edit_layers(app, |p| {
        map_each(p, |sp| {
            let (out, _) = pathtools::add_points(sp, None, 1);
            (out.anchors.len() > sp.anchors.len()).then_some(out)
        })
    })
}

/// Close Path: 열린 서브패스를 직선으로 닫기 → 닫은 서브패스 수
pub fn run_close_paths(app: &mut PhotocraftApp) -> CatResult<usize> {
    let mut n = 0;
    edit_layers(app, |p| {
        map_each(p, |sp| {
            let mut s = sp.clone();
            let ok = pathtools::close(&mut s, CloseMode::Straight, 0.0);
            n += usize::from(ok);
            ok.then_some(s)
        })
    })?;
    Ok(n)
}

/// Extend: 열린 서브패스 양끝을 `length` px 직선 연장 (음수면 줄임) → 바뀐 서브패스 수
pub fn run_extend(app: &mut PhotocraftApp, length: f64) -> CatResult<usize> {
    if !length.is_finite() || length == 0.0 {
        return Err("연장 길이를 0이 아닌 값으로 입력해주세요.".into());
    }
    let mut n = 0;
    edit_layers(app, |p| {
        map_each(p, |sp| {
            if sp.closed {
                return None;
            }
            let mut s = sp.clone();
            let mut changed = false;
            for at_start in [true, false] {
                if let Some(e) = pathtools::extend_open(&s, at_start, length, ExtendMode::Straight) {
                    s = e;
                    changed = true;
                }
            }
            n += usize::from(changed);
            changed.then_some(s)
        })
    })?;
    Ok(n)
}

/// 대시 스트로크 → 대시마다 독립된 열린 서브패스. 스트로크 대시는 실선으로 바꾼다 → 만든 조각 수
pub fn run_split_dashes(app: &mut PhotocraftApp) -> CatResult<usize> {
    let layers = selected_shapes(app)?;
    let mut jobs: Vec<(LayerId, ShapePath)> = Vec::new();
    let mut pieces = 0;
    for l in &layers {
        let Some(st) = shape::get_stroke_settings(app, l.id)?.filter(|s| s.enabled && s.width > 0.0 && !s.dashes.is_empty()) else { continue };
        let dash = st.dashes.first().copied().unwrap_or(0.0) * st.width;
        let gap = st.dashes.get(1).copied().map_or(dash, |g| g * st.width);
        if !(dash > 0.0) {
            continue;
        }
        let path = shape::get_shape_path(app, l.id)?;
        let mut out: Vec<Subpath> = Vec::new();
        for sp in path.subpaths.iter().filter(|s| s.knots.len() >= 2) {
            let cut = pathtools::divide_dashes(&subpath_to_vc(sp), None, DashSpec { dash, gap, fit: false }, MAX_DASH_PIECES).ok_or("대시 조각이 너무 많거나 대시 설정이 올바르지 않습니다.")?;
            out.extend(cut.iter().filter(|(_, k)| *k == Piece::Dash).map(|(s, _)| subpath_from_vc(s, shape::PathOp::Combine)));
        }
        if out.is_empty() {
            continue;
        }
        pieces += out.len();
        jobs.push((l.id, ShapePath { subpaths: out, even_odd: path.even_odd }));
    }
    if jobs.is_empty() {
        return Err("대시 스트로크가 있는 셰이프 레이어를 선택해주세요.".into());
    }
    with_history(app, |app| {
        for (id, p) in &jobs {
            shape::set_shape_path(app, *id, p)?;
            shape::set_stroke_dashes(app, *id, &[])?;
        }
        Ok(pieces)
    })
}

/// 열린 서브패스의 방향을 뒤집는다
fn reversed(sp: &SubPath) -> SubPath {
    let anchors = sp.anchors.iter().rev().map(|a| vectorcraft_geom::Anchor { h_in: a.h_out, h_out: a.h_in, ..*a }).collect();
    SubPath::new(anchors, sp.closed)
}

/// 열린 두 조각의 가장 가까운 끝점끼리 직선으로 이어 하나로
fn connect_nearest(a: &SubPath, b: &SubPath) -> SubPath {
    let end = |s: &SubPath, last: bool| if last { s.anchors.last() } else { s.anchors.first() }.map(|x| x.p);
    let mut best = (f64::MAX, true, false);
    for (a_last, b_last) in [(true, false), (true, true), (false, false), (false, true)] {
        if let Some(d) = end(a, a_last).zip(end(b, b_last)).map(|(p, q)| p.distance(q)) {
            if d < best.0 {
                best = (d, a_last, b_last);
            }
        }
    }
    // a 는 이을 끝이 마지막, b 는 첫 번째가 되게 방향을 맞춘다
    let first = if best.1 { a.clone() } else { reversed(a) };
    let second = if best.2 { reversed(b) } else { b.clone() };
    let mut anchors = first.anchors;
    anchors.extend(second.anchors);
    SubPath::new(anchors, false)
}

/// Join: 선택한 셰이프들의 열린 서브패스를 끝점 거리 `gap` px 안이면 이어 붙인다.
/// 이을 게 없고 열린 조각이 둘이면 가까운 끝끼리 직선 연결, 하나면 닫는다. 결과는 맨 위 선택 레이어로 합치고 나머지는 삭제 → 결과 레이어
pub fn run_join(app: &mut PhotocraftApp, gap: f64) -> CatResult<LayerId> {
    let layers = selected_shapes(app)?;
    let top = layers.last().ok_or("셰이프 레이어를 선택해주세요.")?.id;
    // 맨 위 레이어의 서브패스가 앞에 와서 첫 서브패스의 op 가 유지된다
    let mut kept: Vec<Subpath> = Vec::new();
    let mut open: Vec<SubPath> = Vec::new();
    let mut even_odd = false;
    for l in layers.iter().rev() {
        let path = shape::get_shape_path(app, l.id)?;
        if l.id == top {
            even_odd = path.even_odd;
        }
        // 다른 레이어는 첫 서브패스만 Combine 으로 바꿔 새 컴포넌트로 합치고, 그 뒤 구멍(Subtract 등)은 그대로 둔다
        let mut first = l.id != top;
        for sp in path.subpaths {
            if !sp.closed && sp.knots.len() >= 2 {
                open.push(subpath_to_vc(&sp));
            } else {
                let op = if first { shape::PathOp::Combine } else { sp.op };
                first = false;
                kept.push(Subpath { op, ..sp });
            }
        }
    }
    let welded = cleanup::rejoin(&open, gap.max(0.0));
    let mut result: Vec<SubPath> = Vec::new();
    if welded.is_empty() {
        match open.as_slice() {
            [a, b] => result.push(connect_nearest(a, b)),
            [a] => {
                let mut s = a.clone();
                pathtools::close(&mut s, CloseMode::Straight, 0.0);
                result.push(s);
            }
            _ => return Err("이을 끝점이 없습니다.".into()),
        }
    } else {
        let used: std::collections::HashSet<usize> = welded.iter().flat_map(|w| w.members.iter().copied()).collect();
        result.extend(welded.iter().map(|w| w.path.clone()));
        result.extend(open.iter().enumerate().filter(|(i, _)| !used.contains(i)).map(|(_, s)| s.clone()));
    }
    kept.extend(result.iter().map(|s| subpath_from_vc(s, shape::PathOp::Combine)));
    let path = ShapePath { subpaths: kept, even_odd };
    with_history(app, |app| {
        shape::set_shape_path(app, top, &path)?;
        for l in layers.iter().filter(|l| l.id != top) {
            delete_layer(app, l.id)?;
        }
        select_layer(app, top, false)?;
        Ok(top)
    })
}

/// Average: Direct Selection 으로 고른 정점을 평균 위치로 모은다 (핸들은 정점과 함께 이동) → 옮긴 정점 수
pub fn run_average(app: &mut PhotocraftApp, axis: AverageAxis) -> CatResult<usize> {
    let (layer, anchors) = shape::selected_anchors(app).filter(|(_, a)| a.len() >= 2).ok_or("Direct Selection 으로 정점을 2개 이상 선택해주세요.")?;
    let mut path = shape::get_shape_path(app, layer)?;
    let pts: Vec<[f64; 2]> = anchors.iter().filter_map(|[s, k]| path.subpaths.get(*s)?.knots.get(*k).map(|n| n.anchor)).collect();
    if pts.len() < 2 {
        return Err("Direct Selection 으로 정점을 2개 이상 선택해주세요.".into());
    }
    let n = pts.len() as f64;
    let mean = [pts.iter().map(|p| p[0]).sum::<f64>() / n, pts.iter().map(|p| p[1]).sum::<f64>() / n];
    for [s, k] in &anchors {
        let Some(knot) = path.subpaths.get_mut(*s).and_then(|sp| sp.knots.get_mut(*k)) else { continue };
        let d = [
            if matches!(axis, AverageAxis::Vertical | AverageAxis::Both) { mean[0] - knot.anchor[0] } else { 0.0 },
            if matches!(axis, AverageAxis::Horizontal | AverageAxis::Both) { mean[1] - knot.anchor[1] } else { 0.0 },
        ];
        for p in [&mut knot.anchor, &mut knot.backward, &mut knot.forward] {
            p[0] += d[0];
            p[1] += d[1];
        }
    }
    with_history(app, |app| shape::set_shape_path(app, layer, &path))?;
    Ok(anchors.len())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::cat::lib::core::exec;
    use crate::cat::lib::layer::{all_layers, layer_id_of, select_layers};
    use crate::cat::lib::shape::{Knot, PathOp, ShapeOptions, StrokeSettings};
    use crate::cat::tests::{new_doc, test_app};
    use crate::tools::direct_select::PathRef;

    fn steps(app: &PhotocraftApp) -> usize {
        app.session.active().map_or(0, |s| s.history.past_len())
    }

    fn open_path(pts: &[[f64; 2]]) -> ShapePath {
        ShapePath { subpaths: vec![Subpath { closed: false, knots: pts.iter().map(|p| Knot::corner(p[0], p[1])).collect(), op: PathOp::Combine }], even_odd: false }
    }

    fn line_layer(app: &mut PhotocraftApp, pts: &[[f64; 2]], dashes: Vec<f64>) -> LayerId {
        let st = StrokeSettings { enabled: true, width: 2.0, alignment: "center".into(), cap: "butt".into(), join: "miter".into(), color: [0, 0, 255], dashes, dash_offset: 0.0 };
        shape::create_shape_from_path(app, &open_path(pts), &ShapeOptions { no_fill: true, stroke: Some(st), ..Default::default() }).unwrap()
    }

    fn knots(app: &PhotocraftApp, id: LayerId) -> usize {
        shape::get_shape_path(app, id).unwrap().knot_count()
    }

    #[test]
    fn clean_up_merges_duplicates_and_collinear_points() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        // (10,10) 중복, (30,10) 은 일직선 위
        let id = line_layer(&mut app, &[[10.0, 10.0], [10.2, 10.0], [30.0, 10.0], [50.0, 10.0], [50.0, 40.0]], vec![]);
        select_layers(&mut app, &[id]).unwrap();
        let before = steps(&app);
        let r = run_clean_up(&mut app).unwrap();
        assert!(r.merged >= 1 && r.collinear >= 1, "{r:?}");
        assert_eq!(knots(&app, id), 3);
        assert_eq!(steps(&app), before + 1);
    }

    #[test]
    fn add_anchor_points_adds_one_per_segment() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let id = line_layer(&mut app, &[[10.0, 10.0], [50.0, 10.0], [50.0, 50.0]], vec![]);
        select_layers(&mut app, &[id]).unwrap();
        assert_eq!(run_add_anchor_points(&mut app).unwrap(), 1);
        assert_eq!(knots(&app, id), 5);
    }

    #[test]
    fn close_and_extend_open_paths() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let id = line_layer(&mut app, &[[10.0, 10.0], [50.0, 10.0], [50.0, 50.0]], vec![]);
        select_layers(&mut app, &[id]).unwrap();
        assert_eq!(run_extend(&mut app, 10.0).unwrap(), 1);
        let k = shape::get_shape_path(&app, id).unwrap().subpaths[0].knots.clone();
        assert_eq!(k.len(), 5);
        assert!((k[0].anchor[0] - 0.0).abs() < 1e-6 && (k[4].anchor[1] - 60.0).abs() < 1e-6, "{k:?}");
        assert_eq!(run_close_paths(&mut app).unwrap(), 1);
        assert!(shape::get_shape_path(&app, id).unwrap().subpaths[0].closed);
    }

    #[test]
    fn join_welds_close_ends_into_one_layer() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let a = line_layer(&mut app, &[[10.0, 10.0], [40.0, 10.0]], vec![]);
        let b = line_layer(&mut app, &[[40.5, 10.0], [70.0, 10.0]], vec![]);
        select_layers(&mut app, &[a, b]).unwrap();
        let layers_before = all_layers(&app).unwrap().len();
        let before = steps(&app);
        let id = run_join(&mut app, 1.0).unwrap();
        assert_eq!(id, b);
        let p = shape::get_shape_path(&app, id).unwrap();
        assert_eq!(p.subpaths.len(), 1);
        assert_eq!(p.knot_count(), 3);
        assert_eq!(all_layers(&app).unwrap().len(), layers_before - 1);
        assert_eq!(steps(&app), before + 1);
    }

    #[test]
    fn join_connects_far_ends_with_a_straight_segment_and_closes_a_single_piece() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let a = line_layer(&mut app, &[[10.0, 10.0], [30.0, 10.0]], vec![]);
        let b = line_layer(&mut app, &[[60.0, 10.0], [80.0, 10.0]], vec![]);
        select_layers(&mut app, &[a, b]).unwrap();
        let id = run_join(&mut app, 1.0).unwrap();
        let p = shape::get_shape_path(&app, id).unwrap();
        assert_eq!(p.subpaths.len(), 1);
        assert!(!p.subpaths[0].closed);
        let mut xs: Vec<f64> = p.subpaths[0].knots.iter().map(|k| k.anchor[0]).collect();
        xs.sort_by(f64::total_cmp);
        assert_eq!(xs, vec![10.0, 30.0, 60.0, 80.0]);
        // 열린 서브패스 하나는 닫는다
        run_join(&mut app, 1.0).unwrap();
        assert!(shape::get_shape_path(&app, id).unwrap().subpaths[0].closed);
        assert!(run_join(&mut app, 1.0).is_err());
    }

    #[test]
    fn average_aligns_selected_anchors() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let id = line_layer(&mut app, &[[10.0, 10.0], [50.0, 30.0], [90.0, 70.0]], vec![]);
        select_layers(&mut app, &[id]).unwrap();
        assert!(run_average(&mut app, AverageAxis::Both).is_err());
        app.ui.direct_selection.target = Some(PathRef::Layer(id.0));
        app.ui.direct_selection.anchors = vec![[0, 0], [0, 2], [3, 9]];
        let before = steps(&app);
        assert_eq!(run_average(&mut app, AverageAxis::Horizontal).unwrap(), 2);
        assert_eq!(steps(&app), before + 1);
        let k = shape::get_shape_path(&app, id).unwrap().subpaths[0].knots.clone();
        assert_eq!((k[0].anchor, k[1].anchor, k[2].anchor), ([10.0, 40.0], [50.0, 30.0], [90.0, 40.0]));
        assert_eq!(k[0].forward, [10.0, 40.0], "핸들도 함께 이동");
        // 편집 뒤에는 Direct Selection 이 풀리므로 다시 지정
        app.ui.direct_selection.target = Some(PathRef::Layer(id.0));
        app.ui.direct_selection.anchors = vec![[0, 0], [0, 2]];
        run_average(&mut app, AverageAxis::Vertical).unwrap();
        let k = shape::get_shape_path(&app, id).unwrap().subpaths[0].knots.clone();
        assert_eq!((k[0].anchor[0], k[2].anchor[0]), (50.0, 50.0));
    }

    #[test]
    fn split_dashes_makes_one_open_subpath_per_dash() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 200, 100);
        // 폭 2, 대시 5×폭 = 10px on / 10px off → 100px 에 5개
        let id = line_layer(&mut app, &[[10.0, 10.0], [110.0, 10.0]], vec![5.0, 5.0]);
        select_layers(&mut app, &[id]).unwrap();
        let before = steps(&app);
        let n = run_split_dashes(&mut app).unwrap();
        assert_eq!(n, 5);
        assert_eq!(steps(&app), before + 1);
        let p = shape::get_shape_path(&app, id).unwrap();
        assert_eq!(p.subpaths.len(), 5);
        assert!(p.subpaths.iter().all(|s| !s.closed));
        assert!(shape::get_stroke_settings(&app, id).unwrap().unwrap().dashes.is_empty());
        assert!(run_split_dashes(&mut app).is_err());
    }

    #[test]
    fn needs_a_shape_selection() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let r = exec(&mut app, "layer.new", json!({})).ok().and_then(|r| layer_id_of(&r));
        if let Some(id) = r {
            select_layers(&mut app, &[id]).unwrap();
        }
        assert!(run_clean_up(&mut app).is_err());
    }
}
