//! VECTOR › Effects 기능: Zig Zag · Roughen · Pucker & Bloat · Twist · Recognize Shape · Width Profile.
//! 계산은 `vectorcraft_*` 와 kurbo 가 맡고, 셰이프·레이어 읽기/쓰기는 `cat::lib` 로만 한다.

use kurbo::{ParamCurve, ParamCurveArclen, ParamCurveDeriv};
use photocraft_doc::LayerId;
use vectorcraft_geom::recognize::{Recognized, recognize};
use vectorcraft_geom::{Affine, Anchor, AnchorKind, FillRule, PathData, Point, SubPath, Vec2, shapes};
use vectorcraft_pathops::addons::pathtools::add_points;
use vectorcraft_pathops::{SimplifyOptions, normalize, simplify_with};

use super::outline_stroke::replace_stroke_with_fill;
use super::path_tools::{edit_layers, map_each, selected_shapes};
use crate::PhotocraftApp;
use crate::cat::lib::CatResult;
use crate::cat::lib::core::with_history;
use crate::cat::lib::layer::select_layers;
use crate::cat::lib::shape::{self, ShapePath, subpath_from_vc, subpath_to_vc};

/// 호장 계산 정확도 (px)
const ACCURACY: f64 = 1e-3;
/// 결과 정점 수 상한 (엔진 보호)
const MAX_POINTS: usize = 20_000;
/// 세그먼트당 굴곡 수 상한
pub const MAX_RIDGES: u32 = 64;
/// Width Profile 스파인 샘플 수 상한
const MAX_PROFILE_SAMPLES: usize = 2_000;
/// Width Profile 곡선 맞춤 허용 오차 (px)
const PROFILE_TOLERANCE: f64 = 0.25;
/// Recognize 용 세그먼트당 샘플 수
const RECOGNIZE_SAMPLES: usize = 16;

/// Width Profile 종류
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WidthProfile {
    Uniform,
    TaperBoth,
    TaperStart,
    TaperEnd,
    Bulge,
}

pub const WIDTH_PROFILES: &[(WidthProfile, &str)] = &[
    (WidthProfile::Uniform, "Uniform"),
    (WidthProfile::TaperBoth, "Taper Both"),
    (WidthProfile::TaperStart, "Taper Start"),
    (WidthProfile::TaperEnd, "Taper End"),
    (WidthProfile::Bulge, "Bulge"),
];

impl WidthProfile {
    /// 스파인 위치 `t`(0..1)에서의 폭 배율
    fn factor(self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Uniform => 1.0,
            Self::TaperBoth => (std::f64::consts::PI * t).sin().max(0.0).sqrt(),
            Self::TaperStart => t,
            Self::TaperEnd => 1.0 - t,
            Self::Bulge => 0.35 + 0.65 * (std::f64::consts::PI * t).sin(),
        }
    }
}

// ==================== 공용 ====================

/// 세그먼트의 `t` 에서 진행 방향 단위 벡터 (퇴화한 제어점이면 현 방향)
fn tangent_at(c: &kurbo::CubicBez, t: f64) -> Vec2 {
    let d = c.deriv().eval(t).to_vec2();
    let d = if d.hypot() > 1e-9 { d } else { c.p3 - c.p0 };
    let len = d.hypot();
    if len > 1e-12 { d / len } else { Vec2::new(1.0, 0.0) }
}

/// 점열 → 서브패스. smooth 면 Catmull-Rom 식 핸들(이웃 점 차이의 1/6), 아니면 코너.
fn from_points(pts: &[Point], closed: bool, smooth: bool) -> SubPath {
    if !smooth {
        return SubPath::polyline(pts, closed);
    }
    let n = pts.len();
    let at = |i: isize| -> Option<Point> {
        if closed { pts.get(i.rem_euclid(n as isize) as usize).copied() } else { pts.get(usize::try_from(i).ok()?).copied() }
    };
    let anchors = pts
        .iter()
        .enumerate()
        .map(|(i, &p)| {
            let (prev, next) = (at(i as isize - 1), at(i as isize + 1));
            match (prev, next) {
                (Some(a), Some(b)) => {
                    let d = (b - a) / 6.0;
                    Anchor { p, h_in: p - d, h_out: p + d, kind: AnchorKind::Smooth }
                }
                // 열린 패스의 끝점은 이웃 방향으로만 핸들 (직선 구간의 1/3)
                (None, Some(b)) => Anchor { p, h_in: p, h_out: p + (b - p) / 3.0, kind: AnchorKind::Corner },
                (Some(a), None) => Anchor { p, h_in: p + (a - p) / 3.0, h_out: p, kind: AnchorKind::Corner },
                (None, None) => Anchor::corner(p),
            }
        })
        .collect();
    SubPath::new(anchors, closed)
}

/// 서브패스의 세그먼트를 `parts` 등분(호장)한 점열. 각 세그먼트의 시작점(원래 정점)을 포함하고,
/// 열린 패스는 마지막 정점을 더한다. 각 점은 (위치, 진행 방향 법선, 세그먼트 안 순번 k).
fn split_points(sp: &SubPath, parts: impl Fn(f64) -> usize) -> Vec<(Point, Vec2, usize)> {
    let mut out = Vec::new();
    for i in 0..sp.segment_count() {
        let c = sp.segment(i);
        let len = c.arclen(ACCURACY);
        let n = if len.is_finite() && len > 1e-6 { parts(len).max(1) } else { 1 };
        for k in 0..n {
            let t = if k == 0 { 0.0 } else { c.inv_arclen(len * k as f64 / n as f64, ACCURACY) };
            let tg = tangent_at(&c, t);
            out.push((c.eval(t), Vec2::new(-tg.y, tg.x), k));
        }
    }
    if !sp.closed {
        if let Some(last) = sp.anchors.last() {
            let tg = (sp.segment_count() > 0).then(|| tangent_at(&sp.segment(sp.segment_count() - 1), 1.0)).unwrap_or(Vec2::new(1.0, 0.0));
            out.push((last.p, Vec2::new(-tg.y, tg.x), 0));
        }
    }
    out
}

// ==================== Zig Zag ====================

/// Zig Zag: 세그먼트를 `2*ridges` 등분하고 사이 점을 법선 방향으로 ±`size` px 번갈아 민다.
/// 원래 정점은 제자리에 둔다(Illustrator 와 같음). smooth 면 곡선, 아니면 모서리 → 바뀐 레이어 수
pub fn run_zig_zag(app: &mut PhotocraftApp, size_px: f64, ridges_per_segment: u32, smooth: bool) -> CatResult<usize> {
    if !size_px.is_finite() || size_px <= 0.0 {
        return Err("크기를 0보다 큰 값으로 입력해주세요.".into());
    }
    if !(1..=MAX_RIDGES).contains(&ridges_per_segment) {
        return Err(format!("굴곡 수는 1~{MAX_RIDGES} 사이여야 합니다.").into());
    }
    let parts = 2 * ridges_per_segment as usize;
    edit_layers(app, |p| {
        map_each(p, |sp| {
            if sp.segment_count() * parts > MAX_POINTS {
                return None;
            }
            let pts: Vec<Point> = split_points(sp, |_| parts)
                .into_iter()
                .map(|(pt, n, k)| {
                    // k 가 0 이면 원래 정점. 홀수 k 는 +, 짝수 k 는 − 로 번갈아 민다
                    if k == 0 { pt } else { pt + n * if k % 2 == 1 { size_px } else { -size_px } }
                })
                .collect();
            Some(from_points(&pts, sp.closed, smooth))
        })
    })
}

// ==================== Roughen ====================

/// splitmix64 (결정적 난수, 외부 크레이트 없음)
struct Rng(u64);

impl Rng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// 0..1
    fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Roughen: 패스를 100px 당 `detail_per_100px` 개 비율로 샘플링해 각 점을 반지름 `size_px` 안의 무작위 벡터로 민다.
/// 같은 seed 면 같은 결과 → 바뀐 레이어 수
pub fn run_roughen(app: &mut PhotocraftApp, size_px: f64, detail_per_100px: f64, smooth: bool, seed: u64) -> CatResult<usize> {
    if !size_px.is_finite() || size_px <= 0.0 {
        return Err("크기를 0보다 큰 값으로 입력해주세요.".into());
    }
    if !detail_per_100px.is_finite() || detail_per_100px <= 0.0 {
        return Err("디테일을 0보다 큰 값으로 입력해주세요.".into());
    }
    let mut rng = Rng(seed);
    edit_layers(app, |p| {
        map_each(p, |sp| {
            let per_px = detail_per_100px / 100.0;
            let total: f64 = (0..sp.segment_count()).map(|i| sp.segment(i).arclen(ACCURACY)).sum();
            if !total.is_finite() || total * per_px > MAX_POINTS as f64 {
                return None;
            }
            let pts: Vec<Point> = split_points(sp, |len| (len * per_px).round() as usize)
                .into_iter()
                .map(|(pt, _, _)| {
                    // 반지름은 √u 로 뽑아 원판 안에서 고르게 퍼지게 한다
                    let (a, r) = (rng.unit() * std::f64::consts::TAU, rng.unit().sqrt() * size_px);
                    pt + Vec2::new(a.cos() * r, a.sin() * r)
                })
                .collect();
            Some(from_points(&pts, sp.closed, smooth))
        })
    })
}

// ==================== Pucker & Bloat ====================

/// 레이어 패스 정점들의 bounds 중심
fn anchor_center(path: &ShapePath) -> Option<Point> {
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for k in path.subpaths.iter().flat_map(|s| &s.knots) {
        for i in 0..2 {
            lo[i] = lo[i].min(k.anchor[i]);
            hi[i] = hi[i].max(k.anchor[i]);
        }
    }
    (lo[0] <= hi[0]).then(|| Point::new((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0))
}

/// Pucker & Bloat: 정점은 제자리, 핸들만 `h' = h + (h - c) * k` 로 옮긴다 (c = 패스 bounds 중심, k = amount/200).
/// 양수(Bloat)는 핸들이 중심에서 멀어져 세그먼트가 바깥으로 볼록해지고, 음수(Pucker)는 중심 쪽으로 당겨져 안으로 오목해진다.
/// 핸들 없는 모서리 정점은 h = 정점이므로 이 식이 곧 새 핸들을 만든다. ±200% 에서 k = ±1 → 레이어 수
pub fn run_pucker_bloat(app: &mut PhotocraftApp, amount_pct: f64) -> CatResult<usize> {
    if !amount_pct.is_finite() || amount_pct == 0.0 {
        return Err("양을 0이 아닌 값으로 입력해주세요 (-200~200).".into());
    }
    let k = amount_pct.clamp(-200.0, 200.0) / 200.0;
    edit_layers(app, |p| {
        let c = anchor_center(p)?;
        map_each(p, |sp| {
            let mut s = sp.clone();
            for a in &mut s.anchors {
                let mv = |h: Point| h + (h - c) * k;
                (a.h_in, a.h_out) = (mv(a.h_in), mv(a.h_out));
            }
            Some(s)
        })
    })
}

// ==================== Twist ====================

/// Twist: 선택한 셰이프 전체 bounds 중심에서 가장 먼 정점이 `angle_deg` 만큼, 가까울수록 비례해 덜 회전한다.
/// 곡선이 부드럽게 휘도록 세그먼트마다 정점 4개를 먼저 추가한다 → 바뀐 레이어 수
pub fn run_twist(app: &mut PhotocraftApp, angle_deg: f64) -> CatResult<usize> {
    if !angle_deg.is_finite() || angle_deg == 0.0 {
        return Err("각도를 0이 아닌 값으로 입력해주세요.".into());
    }
    let layers = selected_shapes(app)?;
    let mut paths = Vec::with_capacity(layers.len());
    for l in &layers {
        paths.push(shape::get_shape_path(app, l.id)?);
    }
    let all = || paths.iter().flat_map(|p| p.subpaths.iter().flat_map(|s| s.knots.iter().map(|k| k.anchor)));
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for a in all() {
        for i in 0..2 {
            lo[i] = lo[i].min(a[i]);
            hi[i] = hi[i].max(a[i]);
        }
    }
    if lo[0] > hi[0] {
        return Err("패스가 비어 있습니다.".into());
    }
    let c = Point::new((lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0);
    let max_d = all().map(|a| Point::new(a[0], a[1]).distance(c)).fold(0.0, f64::max);
    if !(max_d > 1e-9) {
        return Err("회전할 거리가 없습니다.".into());
    }
    let twist = |p: Point| {
        let ratio = (p.distance(c) / max_d).min(1.0);
        Affine::rotate_about(angle_deg.to_radians() * ratio, c) * p
    };
    edit_layers(app, |p| {
        map_each(p, |sp| {
            if sp.segment_count() * 5 > MAX_POINTS {
                return None;
            }
            let (mut s, _) = add_points(sp, None, 4);
            for a in &mut s.anchors {
                let was_corner = a.h_in == a.p && a.h_out == a.p;
                let (h_in, h_out) = (twist(a.h_in), twist(a.h_out));
                a.p = twist(a.p);
                // 핸들 없는 정점은 계속 핸들 없음 (부동소수 오차로 어긋나지 않게)
                (a.h_in, a.h_out) = if was_corner { (a.p, a.p) } else { (h_in, h_out) };
            }
            Some(s)
        })
    })
}

// ==================== Recognize Shape ====================

/// 서브패스를 점열로 편다 (세그먼트당 샘플링, 닫힌 패스는 시작점으로 닫는다)
fn flatten_points(sp: &SubPath) -> Vec<Point> {
    let mut pts = Vec::new();
    for i in 0..sp.segment_count() {
        let c = sp.segment(i);
        pts.extend((0..RECOGNIZE_SAMPLES).map(|k| c.eval(k as f64 / RECOGNIZE_SAMPLES as f64)));
    }
    if let Some(last) = sp.anchors.last() {
        pts.push(if sp.closed { sp.anchors.first().map_or(last.p, |a| a.p) } else { last.p });
    }
    pts
}

/// 인식 결과 → 깨끗한 패스 (회전은 도 단위, 시계 방향 양수)
fn recognized_path(r: &Recognized) -> Option<PathData> {
    Some(match r {
        Recognized::Line { a, b } => shapes::line(*a, *b),
        Recognized::Rectangle { rect, rotation } => shapes::rectangle(*rect).transformed(Affine::rotate_about(rotation.to_radians(), rect.center())),
        Recognized::Ellipse { rect, rotation } => shapes::ellipse(*rect).transformed(Affine::rotate_about(rotation.to_radians(), rect.center())),
        Recognized::Polygon { center, radius, sides, rotation } => shapes::polygon(*center, *radius, *sides, *rotation),
        Recognized::Scribble(_) => return None,
    })
}

/// Recognize Shape: 선택한 셰이프 레이어의 첫 서브패스(손으로 그린 패스)를 사각형·타원·정다각형·선으로 바꾼다.
/// 채우기·스트로크·이름은 그대로 두고 패스만 교체한다 (엔진 live 도형은 임의 회전을 지원하지 않으므로 일반 패스) → 바뀐 레이어 수
pub fn run_recognize(app: &mut PhotocraftApp) -> CatResult<usize> {
    let layers = selected_shapes(app)?;
    let mut jobs: Vec<(LayerId, ShapePath)> = Vec::new();
    for l in &layers {
        let path = shape::get_shape_path(app, l.id)?;
        let Some(first) = path.subpaths.iter().find(|s| s.knots.len() >= 2) else { continue };
        let Some(rec) = recognize(&flatten_points(&subpath_to_vc(first))) else { continue };
        let Some(clean) = recognized_path(&rec).and_then(|d| d.subpaths.into_iter().next()) else { continue };
        let mut out = path.clone();
        if let Some(slot) = out.subpaths.iter_mut().find(|s| s.knots.len() >= 2) {
            *slot = subpath_from_vc(&clean, slot.op);
        }
        jobs.push((l.id, out));
    }
    if jobs.is_empty() {
        return Err("인식할 수 있는 도형이 없습니다.".into());
    }
    with_history(app, |app| {
        for (id, p) in &jobs {
            shape::set_shape_path(app, *id, p)?;
        }
        Ok(jobs.len())
    })
}

// ==================== Width Profile ====================

/// 스파인(서브패스)을 호장 간격 `step` 로 샘플링한 (점, 법선) 열. 닫힌 패스는 시작점을 반복하지 않는다.
fn spine_samples(sp: &SubPath, step: f64) -> Vec<(Point, Vec2)> {
    let len: f64 = (0..sp.segment_count()).map(|i| sp.segment(i).arclen(ACCURACY)).sum();
    if !(len > 1e-6) || !len.is_finite() {
        return Vec::new();
    }
    let n = ((len / step).ceil() as usize).clamp(8, MAX_PROFILE_SAMPLES);
    // 전체를 n 등분 (세그먼트별 길이 비율로 나눈다)
    let segs: Vec<(kurbo::CubicBez, f64)> = (0..sp.segment_count()).map(|i| (sp.segment(i), sp.segment(i).arclen(ACCURACY))).collect();
    let count = if sp.closed { n } else { n + 1 };
    (0..count)
        .filter_map(|j| {
            let mut s = len * j as f64 / n as f64;
            for (c, l) in &segs {
                if s <= *l + 1e-9 || std::ptr::eq(c, &segs[segs.len() - 1].0) {
                    let t = if *l > 1e-9 { c.inv_arclen(s.clamp(0.0, *l), ACCURACY) } else { 0.0 };
                    let tg = tangent_at(c, t);
                    return Some((c.eval(t), Vec2::new(-tg.y, tg.x)));
                }
                s -= l;
            }
            None
        })
        .collect()
}

/// 폭 프로필이 적용된 스트로크 면 (중앙 정렬 가정, 대시 무시). 곡선으로 맞춘 뒤 겹침을 정리한다.
fn profile_area(path: &ShapePath, width: f64, profile: WidthProfile) -> PathData {
    let step = (width / 4.0).min(2.0).max(0.5);
    let opts = SimplifyOptions { tolerance: PROFILE_TOLERANCE, ..Default::default() };
    let mut loops: Vec<SubPath> = Vec::new();
    for sp in path.subpaths.iter().filter(|s| s.knots.len() >= 2) {
        let samples = spine_samples(&subpath_to_vc(sp), step);
        let n = samples.len();
        if n < 2 {
            continue;
        }
        let denom = if sp.closed { n as f64 } else { (n - 1) as f64 };
        let side = |sign: f64| -> Vec<Point> {
            samples.iter().enumerate().map(|(i, (p, nrm))| *p + *nrm * (sign * width * profile.factor(i as f64 / denom) / 2.0)).collect()
        };
        let (left, mut right) = (side(1.0), side(-1.0));
        if sp.closed {
            // 바깥/안쪽 고리를 서로 반대 방향으로 두면 nonzero 에서 링이 된다
            right.reverse();
            loops.push(SubPath::polyline(&left, true));
            loops.push(SubPath::polyline(&right, true));
        } else {
            // 한 바퀴 돌아 닫힌 외곽: 왼쪽 정방향 → 오른쪽 역방향. 폭 0 인 끝점의 중복점은 건너뛴다
            let mut ring = left;
            for p in right.into_iter().rev() {
                if ring.last().is_none_or(|q| q.distance(p) > 1e-6) {
                    ring.push(p);
                }
            }
            if ring.first().zip(ring.last()).is_some_and(|(a, b)| a.distance(*b) <= 1e-6) {
                ring.pop();
            }
            loops.push(SubPath::polyline(&ring, true));
        }
    }
    if loops.is_empty() {
        return PathData::default();
    }
    let fitted = simplify_with(&PathData::new(loops), &opts);
    normalize(&fitted, FillRule::NonZero)
}

/// Width Profile: 스트로크가 있는 선택 셰이프를 폭 프로필이 적용된 채우기 셰이프(스트로크 색)로 바꾼다.
/// Outline Stroke 와 같은 규칙: 채우기가 있으면 원본은 스트로크만 끄고, 없으면 원본을 지운다 → 만든 레이어 ID
pub fn run_width_profile(app: &mut PhotocraftApp, profile: WidthProfile) -> CatResult<Vec<LayerId>> {
    let layers = selected_shapes(app)?;
    let mut jobs = Vec::new();
    for l in &layers {
        let Some(stroke) = shape::get_stroke_settings(app, l.id)?.filter(|s| s.enabled && s.width > 0.0) else { continue };
        let area = profile_area(&shape::get_shape_path(app, l.id)?, stroke.width, profile);
        if !area.is_empty() {
            jobs.push((l.id, l.name.clone(), area, stroke.color));
        }
    }
    if jobs.is_empty() {
        return Err("Stroke가 활성화된 셰이프 레이어를 선택해주세요.".into());
    }
    with_history(app, |app| {
        let mut made = Vec::with_capacity(jobs.len());
        for (id, name, area, color) in &jobs {
            made.push(replace_stroke_with_fill(app, *id, name, area, *color)?);
        }
        select_layers(app, &made)?;
        Ok(made)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use vectorcraft_pathops::area;

    use super::*;
    use crate::cat::lib::core::exec;
    use crate::cat::lib::layer::{all_layers, layer_id_of};
    use crate::cat::lib::shape::{Knot, PathOp, ShapeOptions, StrokeSettings, Subpath};
    use crate::cat::tests::{new_doc, test_app};

    fn steps(app: &PhotocraftApp) -> usize {
        app.session.active().unwrap().history.past_len()
    }

    fn poly_layer(app: &mut PhotocraftApp, pts: &[[f64; 2]], closed: bool, stroke: Option<StrokeSettings>) -> LayerId {
        let path = ShapePath {
            subpaths: vec![Subpath { closed, knots: pts.iter().map(|p| Knot::corner(p[0], p[1])).collect(), op: PathOp::Combine }],
            even_odd: false,
        };
        let opts = ShapeOptions { no_fill: stroke.is_some(), stroke, ..Default::default() };
        shape::create_shape_from_path(app, &path, &opts).unwrap()
    }

    fn rect_layer(app: &mut PhotocraftApp) -> LayerId {
        // (20,20)-(80,60)
        poly_layer(app, &[[20.0, 20.0], [80.0, 20.0], [80.0, 60.0], [20.0, 60.0]], true, None)
    }

    fn select(app: &mut PhotocraftApp, id: LayerId) {
        exec(app, "layer.select", json!({"layer": id.0})).unwrap();
    }

    fn region_of(app: &PhotocraftApp, id: LayerId) -> PathData {
        shape::get_shape_region(app, id).unwrap()
    }

    fn knots(app: &PhotocraftApp, id: LayerId) -> Vec<Knot> {
        shape::get_shape_path(app, id).unwrap().subpaths.into_iter().flat_map(|s| s.knots).collect()
    }

    #[test]
    fn zig_zag_adds_anchors_and_stays_within_size() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let id = rect_layer(&mut app);
        let before = steps(&app);
        assert_eq!(run_zig_zag(&mut app, 4.0, 2, false).unwrap(), 1);
        assert_eq!(steps(&app), before + 1);
        // 4 정점 + 세그먼트당 (4 등분 - 1) 개
        assert_eq!(knots(&app, id).len(), 4 + 4 * 3);
        let b = region_of(&app, id).bounds().unwrap();
        assert!(b.x0 >= 20.0 - 4.0 - 1e-6 && b.x1 <= 80.0 + 4.0 + 1e-6 && b.y0 >= 20.0 - 4.0 - 1e-6 && b.y1 <= 60.0 + 4.0 + 1e-6, "{b:?}");
        assert!(b.x0 < 20.0 - 3.0 || b.y0 < 20.0 - 3.0 || b.x1 > 83.0 || b.y1 > 63.0, "굴곡이 실제로 생겨야 한다: {b:?}");
        // 부드러운 모드는 핸들이 생긴다
        exec(&mut app, "edit.undo", json!({})).unwrap();
        run_zig_zag(&mut app, 4.0, 1, true).unwrap();
        assert!(knots(&app, id).iter().any(|k| k.forward != k.anchor));
        assert!(run_zig_zag(&mut app, 0.0, 1, false).is_err());
    }

    #[test]
    fn roughen_is_deterministic_per_seed() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let id = rect_layer(&mut app);
        run_roughen(&mut app, 3.0, 10.0, false, 7).unwrap();
        let a = knots(&app, id);
        exec(&mut app, "edit.undo", json!({})).unwrap();
        run_roughen(&mut app, 3.0, 10.0, false, 7).unwrap();
        assert_eq!(a, knots(&app, id));
        exec(&mut app, "edit.undo", json!({})).unwrap();
        run_roughen(&mut app, 3.0, 10.0, false, 8).unwrap();
        assert_ne!(a, knots(&app, id));
        assert!(a.len() > 4);
        // 변위는 size 이내 (원래 정점 기준 bounds 가 크게 벗어나지 않음)
        let b = region_of(&app, id).bounds().unwrap();
        assert!(b.x0 >= 16.9 && b.x1 <= 83.1, "{b:?}");
    }

    #[test]
    fn pucker_shrinks_and_bloat_grows_area() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let id = rect_layer(&mut app);
        let base = area(&region_of(&app, id), FillRule::NonZero);
        let before = steps(&app);
        run_pucker_bloat(&mut app, 100.0).unwrap();
        assert_eq!(steps(&app), before + 1);
        let bloat = area(&region_of(&app, id), FillRule::NonZero);
        assert!(bloat > base + 1.0, "{bloat} <= {base}");
        exec(&mut app, "edit.undo", json!({})).unwrap();
        run_pucker_bloat(&mut app, -100.0).unwrap();
        let pucker = area(&region_of(&app, id), FillRule::NonZero);
        assert!(pucker < base - 1.0, "{pucker} >= {base}");
        assert!(run_pucker_bloat(&mut app, 0.0).is_err());
    }

    #[test]
    fn twist_subdivides_and_moves_far_points_more() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let id = poly_layer(&mut app, &[[0.0, 50.0], [100.0, 50.0]], false, Some(StrokeSettings { enabled: true, width: 2.0, alignment: "center".into(), cap: "butt".into(), join: "miter".into(), color: [0, 0, 0], ..Default::default() }));
        let before = steps(&app);
        run_twist(&mut app, 90.0).unwrap();
        assert_eq!(steps(&app), before + 1);
        let k = knots(&app, id);
        assert_eq!(k.len(), 2 + 4);
        let disp = |i: usize, orig: [f64; 2]| ((k[i].anchor[0] - orig[0]).powi(2) + (k[i].anchor[1] - orig[1]).powi(2)).sqrt();
        // 원래 위치: 0, 20, 40, 60, 80, 100 (x). 중심(50)에서 30 떨어진 점 < 50 떨어진 끝점
        let near = disp(1, [20.0, 50.0]);
        let far = disp(0, [0.0, 50.0]);
        let mid = disp(2, [40.0, 50.0]);
        assert!(far > near && near > mid, "{far} {near} {mid}");
        assert!(run_twist(&mut app, 0.0).is_err());
    }

    /// 손으로 그린 듯한 점열 (닫힌 사각형 둘레 + 흔들림)
    fn wobbly_rect() -> Vec<[f64; 2]> {
        let corners: [(f64, f64); 5] = [(20.0, 20.0), (120.0, 20.0), (120.0, 80.0), (20.0, 80.0), (20.0, 20.0)];
        let mut pts = Vec::new();
        let mut j = 0.0_f64;
        for w in corners.windows(2) {
            let ((x0, y0), (x1, y1)) = (w[0], w[1]);
            let n = (((x1 - x0).hypot(y1 - y0)) / 4.0) as usize;
            for i in 0..n {
                let t = i as f64 / n as f64;
                j += 1.0;
                let wob = (j * 1.7).sin() * 0.8;
                pts.push([x0 + (x1 - x0) * t + wob, y0 + (y1 - y0) * t - wob]);
            }
        }
        pts
    }

    fn wobbly_circle() -> Vec<[f64; 2]> {
        (0..72).map(|i| {
            let a = f64::from(i) / 72.0 * std::f64::consts::TAU;
            let r = 40.0 + (f64::from(i) * 2.3).sin() * 0.8;
            [60.0 + r * a.cos(), 60.0 + r * a.sin()]
        }).collect()
    }

    #[test]
    fn recognize_turns_wobbly_drawings_into_clean_shapes() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 200, 200);
        let id = poly_layer(&mut app, &wobbly_rect(), true, None);
        let before = steps(&app);
        assert_eq!(run_recognize(&mut app).unwrap(), 1);
        assert_eq!(steps(&app), before + 1);
        let k = knots(&app, id);
        assert_eq!(k.len(), 4, "{k:?}");
        let b = region_of(&app, id).bounds().unwrap();
        for (v, e) in [b.x0, b.y0, b.x1, b.y1].iter().zip([20.0, 20.0, 120.0, 80.0]) {
            assert!((v - e).abs() < 3.0, "{b:?}");
        }
        let circle = poly_layer(&mut app, &wobbly_circle(), true, None);
        select(&mut app, circle);
        run_recognize(&mut app).unwrap();
        let b = region_of(&app, circle).bounds().unwrap();
        for (v, e) in [b.x0, b.y0, b.x1, b.y1].iter().zip([20.0, 20.0, 100.0, 100.0]) {
            assert!((v - e).abs() < 3.0, "{b:?}");
        }
        assert_eq!(knots(&app, circle).len(), 4, "타원은 정점 4개");
        // 이름·채우기는 그대로, 레이어 수 불변
        assert_eq!(all_layers(&app).unwrap().len(), 3);
    }

    #[test]
    fn recognize_fails_when_nothing_matches() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        // 지그재그 낙서
        let pts: Vec<[f64; 2]> = (0..20).map(|i| [10.0 + f64::from(i) * 3.0, if i % 2 == 0 { 20.0 } else { 70.0 }]).collect();
        poly_layer(&mut app, &pts, false, None);
        let before = steps(&app);
        assert!(run_recognize(&mut app).is_err());
        assert_eq!(steps(&app), before);
    }

    fn stroke(width: f64) -> StrokeSettings {
        StrokeSettings { enabled: true, width, alignment: "center".into(), cap: "butt".into(), join: "miter".into(), color: [255, 0, 0], ..Default::default() }
    }

    #[test]
    fn width_profile_taper_both_makes_thin_ended_outline() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 200, 100);
        let src = poly_layer(&mut app, &[[20.0, 50.0], [180.0, 50.0]], false, Some(stroke(10.0)));
        let layers = all_layers(&app).unwrap().len();
        let before = steps(&app);
        let made = run_width_profile(&mut app, WidthProfile::TaperBoth).unwrap();
        assert_eq!(steps(&app), before + 1);
        assert_eq!(made.len(), 1);
        // 채우기 없는 원본은 지워지고 새 면이 그 자리를 잇는다
        let all = all_layers(&app).unwrap();
        assert_eq!(all.len(), layers);
        assert!(all.iter().all(|l| l.id != src));
        let id = made[0];
        assert_eq!(shape::get_shape_fill_color(&app, id).unwrap(), [255, 0, 0]);
        let p = shape::get_shape_path(&app, id).unwrap();
        assert!(p.subpaths.iter().all(|s| s.closed));
        let region = region_of(&app, id);
        let b = region.bounds().unwrap();
        assert!((b.x0 - 20.0).abs() < 1.0 && (b.x1 - 180.0).abs() < 1.0, "{b:?}");
        assert!(b.height() > 8.5 && b.height() < 10.6, "최대 두께 {}", b.height());
        // 끝은 가늘고 가운데는 두껍다
        let at = |x: f64, y: f64| vectorcraft_geom::hit::fill_contains(&region.to_bezpath(), FillRule::NonZero, kurbo::Point::new(x, y));
        assert!(at(100.0, 54.0) && at(100.0, 46.0));
        assert!(!at(24.0, 53.0) && !at(24.0, 47.0) && at(24.0, 50.0));
    }

    #[test]
    fn width_profile_keeps_fill_and_handles_closed_ring() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 100, 100);
        let r = exec(&mut app, "shape.create", json!({"kind": "rect", "rect": [20, 20, 60, 40], "fill": "#00ff00", "stroke": {"width": 6, "color": "#0000ff"}})).unwrap();
        let src = layer_id_of(&r).unwrap();
        let made = run_width_profile(&mut app, WidthProfile::Uniform).unwrap();
        assert!(all_layers(&app).unwrap().iter().any(|l| l.id == src));
        assert!(!shape::get_stroke_settings(&app, src).unwrap().is_some_and(|s| s.enabled));
        // 링 면적 ≈ 둘레 × 폭 (모서리 근사 허용)
        let a = area(&region_of(&app, made[0]), FillRule::NonZero);
        assert!((a - 200.0 * 6.0).abs() < 60.0, "{a}");
        assert!(run_width_profile(&mut app, WidthProfile::Bulge).is_err(), "스트로크가 꺼진 레이어는 대상이 아니다");
    }
}
