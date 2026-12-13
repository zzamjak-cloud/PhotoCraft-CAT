//! Outline stroke / Expand path (CAT outlineStroke.js 대응).
//! VectorCraft 패스 연산(`vectorcraft_pathops::{outline_stroke, offset_path}`)으로 계산하고, 셰이프 조작은 `lib::shape` 로 한다.
//! 결과는 겹침이 정리된(normalize) 단일 셰이프 레이어다.

use photocraft_doc::LayerId;
use kurbo::{BezPath, ParamCurve, Shape};
use vectorcraft_geom::{FillRule, PathData};
use vectorcraft_pathops::{BoolOp, Cap, Join, boolean, offset_path, outline_stroke, stroke_region};

use crate::PhotocraftApp;
use crate::cat::lib::CatResult;
use crate::cat::lib::core::with_history;
use crate::cat::lib::layer::{active_layer, delete_layer, select_layer, select_layers, selected_layers};
use crate::cat::lib::shape::{self, ShapeOptions, StrokeSettings};

/// 마이터 한계 (Photoshop 스트로크 기본값)
pub const MITER_LIMIT: f64 = 4.0;

/// 스트로크 캡 문자열 → kurbo 캡
pub fn cap_of(cap: &str) -> Cap {
    match cap {
        "round" => Cap::Round,
        "square" => Cap::Square,
        _ => Cap::Butt,
    }
}

/// 스트로크 조인 문자열 → kurbo 조인
pub fn join_of(join: &str) -> Join {
    match join {
        "round" => Join::Round,
        "bevel" => Join::Bevel,
        _ => Join::Miter,
    }
}

/// 대시 패턴(px)으로 자른 스파인. 패턴이 비었거나 잘못되면 None (실선).
fn dashed_spine(spine: &PathData, stroke: &StrokeSettings) -> Option<PathData> {
    let pattern: Vec<f64> = stroke.dashes.iter().map(|d| d * stroke.width).collect();
    if pattern.is_empty() || pattern.iter().any(|d| !d.is_finite() || *d < 0.0) || pattern.iter().sum::<f64>() <= 1e-6 {
        return None;
    }
    let bp = spine.to_bezpath();
    let dashed: BezPath = kurbo::dash(bp.iter(), stroke.dash_offset * stroke.width, &pattern).collect();
    Some(PathData::from_bezpath(&dashed))
}

/// 각 대시 끝의 캡 모양을 경로 양쪽으로 `hw` 떨어진 곳에 둔 영역 (안/밖 정렬용, 렌더러와 같은 규칙).
/// 영역으로 자르면 반대쪽은 지워지고 보이는 쪽은 가운데 정렬 때처럼 온전한 캡이 된다.
fn side_caps(dashed: &PathData, hw: f64, cap: Cap) -> Vec<BezPath> {
    let mut out = Vec::new();
    let bp = dashed.to_bezpath();
    let segs: Vec<kurbo::PathSeg> = bp.segments().collect();
    // 서브패스(대시)마다 첫 세그먼트의 시작과 마지막 세그먼트의 끝
    let mut ends: Vec<(kurbo::Point, kurbo::Vec2)> = Vec::new();
    let mut first: Option<kurbo::PathSeg> = None;
    let mut last: Option<kurbo::PathSeg> = None;
    let flush = |first: &mut Option<kurbo::PathSeg>, last: &mut Option<kurbo::PathSeg>, ends: &mut Vec<(kurbo::Point, kurbo::Vec2)>| {
        if let (Some(f), Some(l)) = (first.take(), last.take()) {
            ends.push((f.start(), -seg_tangent(&f, 0.0)));
            ends.push((l.end(), seg_tangent(&l, 1.0)));
        }
    };
    let mut seg_i = 0usize;
    for el in bp.elements() {
        match el {
            kurbo::PathEl::MoveTo(_) => flush(&mut first, &mut last, &mut ends),
            kurbo::PathEl::ClosePath => {
                // 닫힌 대시(패턴이 전체를 덮음)는 끝이 없다
                first = None;
                last = None;
            }
            _ => {
                if let Some(sg) = segs.get(seg_i) {
                    if first.is_none() {
                        first = Some(*sg);
                    }
                    last = Some(*sg);
                }
                seg_i += 1;
            }
        }
    }
    flush(&mut first, &mut last, &mut ends);
    for (p, d) in ends {
        let len = d.hypot();
        if !(len > 1e-12) {
            continue;
        }
        let d = d / len;
        let n = kurbo::Vec2::new(-d.y, d.x) * hw;
        for c in [p + n, p - n] {
            match cap {
                Cap::Round => out.push(kurbo::Circle::new(c, hw).to_path(0.01)),
                Cap::Square => {
                    let (a, b, e) = (c + n, c - n, d * hw);
                    let mut sq = BezPath::new();
                    sq.move_to(a);
                    sq.line_to(a + e);
                    sq.line_to(b + e);
                    sq.line_to(b);
                    sq.close_path();
                    out.push(sq);
                }
                Cap::Butt => {}
            }
        }
    }
    out
}

/// 세그먼트의 `t` 에서 진행 방향 (퇴화한 제어점은 건너뛴다)
fn seg_tangent(s: &kurbo::PathSeg, t: f64) -> kurbo::Vec2 {
    use kurbo::ParamCurveDeriv;
    let d = match s {
        kurbo::PathSeg::Line(l) => l.deriv().eval(t).to_vec2(),
        kurbo::PathSeg::Quad(q) => q.deriv().eval(t).to_vec2(),
        kurbo::PathSeg::Cubic(c) => c.deriv().eval(t).to_vec2(),
    };
    if d.hypot() > 1e-9 { d } else { s.end() - s.start() }
}

/// 스트로크가 칠하는 영역 (Illustrator Outline Stroke 와 같은 모양: 대시·캡·조인·정렬 반영).
/// 안/밖 정렬은 두 배 폭(맞댐 캡)을 채우기 영역과 교차/차집합하고, 대시 캡은 원래 폭으로 따로 붙인다.
pub fn stroke_area(path: &shape::ShapePath, stroke: &StrokeSettings) -> PathData {
    let spine = shape::shape_path_to_path_data(path);
    let (cap, join) = (cap_of(&stroke.cap), join_of(&stroke.join));
    let dashed = dashed_spine(&spine, stroke);
    let line = dashed.as_ref().unwrap_or(&spine);
    let aligned = matches!(stroke.alignment.as_str(), "inside" | "inner" | "outside" | "outer");
    // 열린 패스가 섞이면 엔진처럼 가운데 정렬로 그린다
    let all_closed = path.subpaths.iter().all(|s| s.closed);
    let region = if aligned && all_closed { shape::shape_path_region(path) } else { PathData::default() };
    if region.is_empty() {
        return outline_stroke(line, stroke.width, cap, join, MITER_LIMIT);
    }
    let body = if dashed.is_some() { Cap::Butt } else { cap };
    let mut wide = outline_stroke(line, stroke.width * 2.0, body, join, MITER_LIMIT);
    if let Some(d) = &dashed {
        let caps = side_caps(d, stroke.width * 0.5, cap);
        if !caps.is_empty() {
            let mut all = vec![wide.to_bezpath()];
            all.extend(caps);
            wide = stroke_region(&all);
        }
    }
    let op = if stroke.alignment.starts_with("in") { BoolOp::Intersect } else { BoolOp::Difference };
    boolean(&wide, FillRule::NonZero, &region, FillRule::NonZero, op)
}

/// 스트로크 면 `out` 을 `color` 채우기 셰이프로 원본 바로 위에 만든다.
/// 원본에 채우기가 있으면 스트로크만 끄고("<name> Stroke"), 없으면 원본을 지워 이름을 물려받는다.
pub fn replace_stroke_with_fill(app: &mut PhotocraftApp, id: LayerId, name: &str, out: &PathData, color: [u8; 3]) -> CatResult<LayerId> {
    // 새 셰이프는 활성 레이어 위에 생긴다
    select_layer(app, id, false)?;
    let keep_fill = shape::shape_has_fill(app, id)?;
    let new_name = if keep_fill { format!("{name} Stroke") } else { name.to_string() };
    let new_id = shape::create_shape_from_path_data(app, out, &ShapeOptions { name: Some(new_name), fill: Some(color), ..Default::default() })?;
    if keep_fill {
        shape::remove_stroke(app, id)?;
    } else {
        delete_layer(app, id)?;
    }
    Ok(new_id)
}

/// Outline Stroke (Illustrator Object › Path › Outline Stroke): 선택한 셰이프 레이어마다 스트로크를
/// 같은 색의 채우기 셰이프로 바꿔 바로 위에 둔다. 채우기가 있으면 원본은 채우기만 남기고(스트로크 끔),
/// 없으면 원본을 지운다. 스트로크 없는 레이어는 건너뛴다. 만든 레이어들을 선택하고 마지막 것의 ID 를 돌려준다.
pub fn run_outline(app: &mut PhotocraftApp) -> CatResult<LayerId> {
    let mut targets: Vec<_> = selected_layers(app)?.into_iter().map(|l| (l.id, l.name)).collect();
    if targets.is_empty() {
        let layer = active_layer(app).ok_or("선택된 레이어가 없습니다.")?;
        targets.push((layer.id, layer.name));
    }
    with_history(app, |app| {
        let mut made = Vec::new();
        for (id, name) in &targets {
            let Ok(path) = shape::get_shape_path(app, *id) else { continue };
            let Some(stroke) = shape::get_stroke_settings(app, *id)?.filter(|s| s.enabled && s.width > 0.0) else { continue };
            let out = stroke_area(&path, &stroke);
            if out.is_empty() {
                continue;
            }
            let new_id = replace_stroke_with_fill(app, *id, name, &out, stroke.color)?;
            made.push(new_id);
        }
        let last = *made.last().ok_or("Stroke가 활성화된 셰이프 레이어가 없습니다.")?;
        select_layers(app, &made)?;
        Ok(last)
    })
}

/// 패스를 `amount` px 만큼 확장(음수면 축소)한 새 셰이프 레이어 → 레이어 ID. 원본 레이어는 유지한다.
pub fn run_expand(app: &mut PhotocraftApp, amount: f64) -> CatResult<LayerId> {
    run_offset(app, amount, Join::Miter)
}

/// Offset path: 채우기 영역을 `amount` px 오프셋(조인 지정)한 새 셰이프 레이어 → 레이어 ID. 원본은 유지한다.
pub fn run_offset(app: &mut PhotocraftApp, amount: f64, join: Join) -> CatResult<LayerId> {
    if !amount.is_finite() || amount == 0.0 {
        return Err("올바른 숫자를 입력해주세요.".into());
    }
    let layer = active_layer(app).ok_or("선택된 레이어가 없습니다.")?;
    with_history(app, |app| {
        let color = shape::get_shape_fill_color(app, layer.id).unwrap_or([0, 0, 0]);
        let region = shape::get_shape_region(app, layer.id)?;
        let out = offset_path(&region, amount, join, MITER_LIMIT);
        if out.is_empty() {
            return Err("오프셋 결과가 없습니다.".into());
        }
        shape::create_shape_from_path_data(app, &out, &ShapeOptions { fill: Some(color), ..Default::default() })
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::cat::lib::core::exec;
    use crate::cat::lib::layer::{all_layers, layer_id_of};
    use crate::cat::lib::shape::{PathOp, ShapePath, Subpath};
    use crate::cat::tests::{new_doc, test_app};

    type V = [f64; 2];

    /// 사각 셰이프 (스트로크 옵션)
    fn rect_shape(app: &mut PhotocraftApp, stroke: Option<serde_json::Value>) -> LayerId {
        let r = exec(app, "shape.create", json!({"kind": "rect", "rect": [20, 20, 60, 40], "fill": "#00ff00", "stroke": stroke})).unwrap();
        layer_id_of(&r).unwrap()
    }

    fn bounds_of(app: &PhotocraftApp, id: LayerId) -> [f64; 4] {
        // 정점만이 아니라 곡선 위 점까지 샘플링한 bounds
        let p = shape::get_shape_path(app, id).unwrap();
        let mut pts: Vec<V> = Vec::new();
        for s in &p.subpaths {
            let n = s.knots.len();
            for i in 0..n {
                let (a, b) = (s.knots[i], s.knots[(i + 1) % n]);
                let seg = [a.anchor, a.forward, b.backward, b.anchor];
                pts.extend((0..=20).map(|t| super::super::curve_fit::eval_bezier(&seg, f64::from(t) / 20.0)));
            }
        }
        let f = |i: usize, max: bool| pts.iter().map(|p| p[i]).fold(if max { f64::MIN } else { f64::MAX }, |a, b| if max { a.max(b) } else { a.min(b) });
        [f(0, false), f(1, false), f(0, true), f(1, true)]
    }

    #[test]
    fn outline_stroke_makes_ring_shape_and_keeps_the_fill() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let src = rect_shape(&mut app, Some(json!({"width": 4, "color": "#ff0000", "align": "center", "join": "miter"})));
        let before = all_layers(&app).unwrap().len();
        let id = run_outline(&mut app).unwrap();
        // Illustrator 처럼 채우기는 남고 스트로크만 면이 된다
        assert!(all_layers(&app).unwrap().iter().any(|l| l.id == src), "채우기 레이어 유지");
        assert!(!shape::get_stroke_settings(&app, src).unwrap().unwrap().enabled, "원본 스트로크 끔");
        assert_eq!(all_layers(&app).unwrap().len(), before + 1);
        let names: Vec<_> = all_layers(&app).unwrap().into_iter().map(|l| (l.id, l.name)).collect();
        let pos = |want: LayerId| names.iter().position(|(i, _)| *i == want).unwrap();
        assert_eq!(pos(id) + 1, pos(src), "스트로크 면은 원본 바로 위: {names:?}");
        assert_eq!(shape::get_shape_fill_color(&app, id).unwrap(), [255, 0, 0]);
        let p = shape::get_shape_path(&app, id).unwrap();
        // 바깥 사각 + 안쪽 구멍 (같은 컴포넌트)
        assert_eq!(p.subpaths.len(), 2);
        assert_eq!(p.subpaths[1].op, PathOp::Join);
        assert!(p.subpaths.iter().all(|s| s.closed && (4..=8).contains(&s.knots.len())), "{p:?}");
        // 링 면적 = 64x44 - 56x36
        let area = vectorcraft_pathops::area(&shape::shape_path_region(&p), FillRule::NonZero);
        assert!((area - 800.0).abs() < 1.0, "{area}");
        let b = bounds_of(&app, id);
        for (v, e) in b.iter().zip([18.0, 18.0, 82.0, 62.0]) {
            assert!((v - e).abs() < 0.01, "{b:?}");
        }
        // Undo 한 단계
        exec(&mut app, "edit.undo", json!({})).unwrap();
        assert!(all_layers(&app).unwrap().iter().any(|l| l.id == src));
    }

    #[test]
    fn outline_inside_aligned_stroke_stays_inside() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        rect_shape(&mut app, Some(json!({"width": 4, "color": "#ff0000", "align": "inside", "join": "miter"})));
        let id = run_outline(&mut app).unwrap();
        let p = shape::get_shape_path(&app, id).unwrap();
        let region = shape::shape_path_region(&p);
        let b = region.bounds().unwrap();
        assert!((b.x0 - 20.0).abs() < 0.01 && (b.x1 - 80.0).abs() < 0.01, "{b:?}");
        // 60x40 - 52x32
        let area = vectorcraft_pathops::area(&region, FillRule::NonZero);
        assert!((area - 736.0).abs() < 1.0, "{area}");
    }

    #[test]
    fn outline_requires_stroke() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        rect_shape(&mut app, None);
        assert!(run_outline(&mut app).unwrap_err().contains("Stroke"));
    }

    #[test]
    fn expand_path_grows_rect_and_keeps_original() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let src = rect_shape(&mut app, None);
        let id = run_expand(&mut app, 4.0).unwrap();
        assert!(all_layers(&app).unwrap().iter().any(|l| l.id == src));
        assert_eq!(shape::get_shape_fill_color(&app, id).unwrap(), [0, 255, 0]);
        let b = bounds_of(&app, id);
        for (v, e) in b.iter().zip([16.0, 16.0, 84.0, 64.0]) {
            assert!((v - e).abs() < 0.2, "{b:?}");
        }
        // 축소
        exec(&mut app, "layer.select", json!({"layer": src.0})).unwrap();
        let id = run_expand(&mut app, -4.0).unwrap();
        let b = bounds_of(&app, id);
        for (v, e) in b.iter().zip([24.0, 24.0, 76.0, 56.0]) {
            assert!((v - e).abs() < 0.2, "{b:?}");
        }
    }

    /// 채우기 없는 셰이프는 원본을 지우고 이름을 물려받는다
    #[test]
    fn stroke_only_shape_is_replaced() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let r = exec(&mut app, "shape.create", json!({"kind": "rect", "rect": [20, 20, 60, 40], "fill": null, "stroke": {"width": 4}, "name": "Box"})).unwrap();
        let src = layer_id_of(&r).unwrap();
        let before = all_layers(&app).unwrap().len();
        let id = run_outline(&mut app).unwrap();
        let layers = all_layers(&app).unwrap();
        assert!(layers.iter().all(|l| l.id != src));
        assert_eq!(layers.len(), before);
        assert_eq!(layers.iter().find(|l| l.id == id).map(|l| l.name.as_str()), Some("Box"));
    }

    /// 대시는 대시마다 조각이 되고, 선택한 여러 셰이프를 한 번에(한 단계로) 바꾼다
    #[test]
    fn dashes_and_several_layers() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 200, 100);
        let line = |y: f64| ShapePath {
            subpaths: vec![Subpath { closed: false, knots: vec![shape::Knot::corner(20.0, y), shape::Knot::corner(180.0, y)], op: PathOp::Combine }],
            even_odd: false,
        };
        // 폭 4, 대시 4×폭 on / 4×폭 off → 160px 에 16px 대시 5개
        let dashed = StrokeSettings { enabled: true, width: 4.0, alignment: "center".into(), cap: "butt".into(), join: "miter".into(), color: [0, 0, 255], dashes: vec![4.0, 4.0], dash_offset: 0.0 };
        let a = shape::create_shape_from_path(&mut app, &line(30.0), &ShapeOptions { no_fill: true, stroke: Some(dashed.clone()), ..Default::default() }).unwrap();
        let b = shape::create_shape_from_path(&mut app, &line(70.0), &ShapeOptions { no_fill: true, stroke: Some(StrokeSettings { dashes: Vec::new(), ..dashed }), ..Default::default() }).unwrap();
        exec(&mut app, "layer.select", json!({"layer": a.0})).unwrap();
        exec(&mut app, "layer.select", json!({"layer": b.0, "mode": "add"})).unwrap();
        let steps = app.session.active().unwrap().history.past_len();
        run_outline(&mut app).unwrap();
        assert_eq!(app.session.active().unwrap().history.past_len(), steps + 1);
        let made: Vec<_> = crate::cat::lib::layer::selected_layers(&app).unwrap();
        assert_eq!(made.len(), 2);
        let counts: Vec<usize> = made.iter().map(|l| shape::get_shape_path(&app, l.id).unwrap().subpaths.len()).collect();
        assert!(counts.contains(&5) && counts.contains(&1), "{counts:?}");
        let area: f64 = made.iter().map(|l| vectorcraft_pathops::area(&shape::get_shape_region(&app, l.id).unwrap(), FillRule::NonZero)).sum();
        assert!((area - (5.0 * 16.0 * 4.0 + 160.0 * 4.0)).abs() < 2.0, "{area}");
    }

    /// 바깥 정렬의 둥근 대시 캡은 반쪽이 아니라 온전한 반원 (렌더러와 같은 모양)
    #[test]
    fn outside_round_dash_caps_are_whole() {
        let sq = ShapePath {
            subpaths: vec![Subpath {
                closed: true,
                knots: vec![shape::Knot::corner(10.0, 10.0), shape::Knot::corner(90.0, 10.0), shape::Knot::corner(90.0, 90.0), shape::Knot::corner(10.0, 90.0)],
                op: PathOp::Combine,
            }],
            even_odd: false,
        };
        let st = StrokeSettings { enabled: true, width: 4.0, alignment: "outside".into(), cap: "round".into(), join: "miter".into(), color: [0, 0, 0], dashes: vec![4.0, 4.0], dash_offset: 0.0 };
        let out = stroke_area(&sq, &st).to_bezpath();
        let inside = |x: f64, y: f64| vectorcraft_geom::hit::fill_contains(&out, FillRule::NonZero, kurbo::Point::new(x, y));
        // 위 변의 둘째 대시 x 42..58, 바깥 띠 y 6..10, 끝 캡 중심 (58, 8) 반지름 2
        assert!(inside(59.5, 8.0), "캡이 대시 끝을 넘는다");
        assert!(!inside(60.5, 8.0), "반 폭까지만");
        assert!(!inside(61.0, 9.5), "두 배 폭 캡의 반쪽이 아니다");
        assert!(!inside(50.0, 11.0), "안쪽은 비어 있다");
    }

    #[test]
    fn open_path_round_cap_outline() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let path = ShapePath {
            subpaths: vec![Subpath { closed: false, knots: vec![shape::Knot::corner(20.0, 50.0), shape::Knot::corner(80.0, 50.0)], op: PathOp::Combine }],
            even_odd: false,
        };
        let stroke = StrokeSettings { enabled: true, width: 10.0, alignment: "center".into(), cap: "round".into(), join: "round".into(), color: [0, 0, 255], ..Default::default() };
        shape::create_shape_from_path(&mut app, &path, &ShapeOptions { no_fill: true, stroke: Some(stroke), ..Default::default() }).unwrap();
        let id = run_outline(&mut app).unwrap();
        let b = bounds_of(&app, id);
        for (v, e) in b.iter().zip([15.0, 45.0, 85.0, 55.0]) {
            assert!((v - e).abs() < 0.3, "{b:?}");
        }
        let p = shape::get_shape_path(&app, id).unwrap();
        assert_eq!(p.subpaths.len(), 1);
        assert!(p.subpaths[0].closed);
    }
}
