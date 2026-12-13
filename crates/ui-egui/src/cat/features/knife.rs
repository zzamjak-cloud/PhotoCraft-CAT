//! Knife 도구의 지오메트리 (Illustrator Knife 대응): 자유 드래그 선으로 셰이프를 자른다.
//! 선을 아주 얇은 띠로 만들어 Divide 한 뒤 띠를 버리고 남은 면을 조각 레이어로 만든다.

use photocraft_doc::LayerId;
use vectorcraft_geom::{FillRule, PathData, Point, SubPath};
use vectorcraft_pathops::{Cap, Join, PathfinderOp, Shape, outline_stroke, pathfinder};

use super::shape_tools::{fill_options, is_substantial};
use crate::PhotocraftApp;
use crate::cat::lib::CatResult;
use crate::cat::lib::core::with_history;
use crate::cat::lib::layer::{LayerInfo, LayerKind, all_layers, delete_layer, select_layer, select_layers, selected_layers};
use crate::cat::lib::shape::{self, ShapeOptions};

/// 칼 띠의 폭 (문서 px). 면 분할의 정밀도(0.01)보다 두꺼워야 틈이 사라지지 않는다.
const KNIFE_WIDTH: f64 = 0.02;
/// 같은 점이 이어질 때 합치는 거리 (문서 px)
const MIN_STEP: f64 = 1e-6;

/// 드래그 폴리라인 → 칼 띠 영역 (점이 2개 미만이거나 길이가 0이면 빈 영역)
fn knife_band(stroke: &[[f64; 2]]) -> PathData {
    let mut pts: Vec<Point> = Vec::with_capacity(stroke.len());
    for p in stroke.iter().filter(|p| p[0].is_finite() && p[1].is_finite()) {
        if pts.last().is_none_or(|q| (q.x - p[0]).hypot(q.y - p[1]) > MIN_STEP) {
            pts.push(Point::new(p[0], p[1]));
        }
    }
    if pts.len() < 2 {
        return PathData::default();
    }
    outline_stroke(&PathData::new(vec![SubPath::polyline(&pts, false)]), KNIFE_WIDTH, Cap::Butt, Join::Round, 4.0)
}

/// 자를 셰이프 (아래→위): 선택한 셰이프 레이어, 없으면 보이는 모든 셰이프 레이어
fn targets(app: &PhotocraftApp) -> CatResult<Vec<LayerInfo>> {
    let mut v: Vec<LayerInfo> = selected_layers(app)?.into_iter().filter(|l| l.kind == LayerKind::Shape).collect();
    // selected_layers 는 패널 순서(위→아래)
    v.reverse();
    if v.is_empty() {
        v = all_layers(app)?.into_iter().filter(|l| l.kind == LayerKind::Shape && l.visible && !l.locked).collect();
        v.reverse();
    }
    Ok(v)
}

/// Knife: `stroke`(문서 px 폴리라인)가 완전히 가로지르는 셰이프를 조각으로 자른다 → 만든 레이어 ID.
/// 조각마다 "<이름> N" 레이어(채우기·스트로크 유지)가 되고 원본은 삭제된다. 자를 게 없으면 아무것도 바꾸지 않는다. Undo 1단계.
pub fn run_knife(app: &mut PhotocraftApp, stroke: &[[f64; 2]]) -> CatResult<Vec<LayerId>> {
    let band = knife_band(stroke);
    if band.is_empty() {
        return Ok(Vec::new());
    }
    // (원본, 조각 패스들, 원본 옵션)
    let mut jobs: Vec<(LayerInfo, Vec<PathData>, ShapeOptions)> = Vec::new();
    for l in targets(app)? {
        let region = shape::get_shape_region(app, l.id)?;
        let pair = [Shape::new(region, FillRule::NonZero, 0), Shape::new(band.clone(), FillRule::NonZero, 1)];
        let pieces: Vec<PathData> = pathfinder(PathfinderOp::Divide, &pair).into_iter().filter(|s| s.key == 0).map(|s| s.path).filter(is_substantial).collect();
        // 조각이 하나뿐 = 선이 셰이프를 끝까지 가르지 못함
        if pieces.len() < 2 {
            continue;
        }
        let opt = fill_options(app, l.id, None)?;
        jobs.push((l, pieces, opt));
    }
    if jobs.is_empty() {
        return Ok(Vec::new());
    }
    with_history(app, |app| {
        let mut ids = Vec::new();
        for (l, pieces, opt) in &jobs {
            select_layer(app, l.id, false)?;
            for (i, p) in pieces.iter().enumerate() {
                let o = ShapeOptions { name: Some(format!("{} {}", l.name, i + 1)), ..opt.clone() };
                ids.push(shape::create_shape_from_path_data(app, p, &o)?);
            }
            delete_layer(app, l.id)?;
        }
        select_layers(app, &ids)?;
        Ok(ids)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use vectorcraft_pathops::area;

    use super::*;
    use crate::cat::lib::core::exec;
    use crate::cat::lib::layer::layer_id_of;
    use crate::cat::tests::{new_doc, test_app};

    fn rect(app: &mut PhotocraftApp, r: [f64; 4], color: &str) -> LayerId {
        let res = exec(app, "shape.create", json!({"kind": "rect", "rect": r, "fill": color})).unwrap();
        layer_id_of(&res).unwrap()
    }

    fn region_area(app: &PhotocraftApp, id: LayerId) -> f64 {
        area(&shape::get_shape_region(app, id).unwrap(), FillRule::NonZero)
    }

    #[test]
    fn a_stroke_across_a_rect_makes_two_layers() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let a = rect(&mut app, [10.0, 10.0, 40.0, 40.0], "#ff0000");
        select_layers(&mut app, &[a]).unwrap();
        let before = app.session.active().unwrap().history.past_len();
        let ids = run_knife(&mut app, &[[30.0, 0.0], [30.0, 60.0]]).unwrap();
        assert_eq!(ids.len(), 2);
        let total: f64 = ids.iter().map(|&i| region_area(&app, i)).sum();
        assert!((total - 1600.0).abs() < 2.0, "{total}");
        assert!(ids.iter().all(|&i| region_area(&app, i) > 100.0));
        assert!(layer_gone(&app, a));
        assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
    }

    fn layer_gone(app: &PhotocraftApp, id: LayerId) -> bool {
        crate::cat::lib::layer::layer_by_id(app, id).is_none()
    }

    #[test]
    fn a_stroke_that_stops_inside_changes_nothing() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let a = rect(&mut app, [10.0, 10.0, 40.0, 40.0], "#ff0000");
        select_layers(&mut app, &[a]).unwrap();
        let before = app.session.active().unwrap().history.past_len();
        let ids = run_knife(&mut app, &[[30.0, 0.0], [30.0, 30.0]]).unwrap();
        assert!(ids.is_empty());
        assert!(!layer_gone(&app, a));
        assert_eq!(app.session.active().unwrap().history.past_len(), before);
    }

    #[test]
    fn without_a_selection_every_crossed_shape_is_cut() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let a = rect(&mut app, [10.0, 10.0, 20.0, 20.0], "#ff0000");
        let b = rect(&mut app, [60.0, 60.0, 20.0, 20.0], "#0000ff");
        crate::cat::lib::layer::select_no_layers(&mut app).unwrap();
        let ids = run_knife(&mut app, &[[0.0, 20.0], [40.0, 20.0]]).unwrap();
        assert_eq!(ids.len(), 2);
        assert!(layer_gone(&app, a));
        assert!(!layer_gone(&app, b));
    }
}
