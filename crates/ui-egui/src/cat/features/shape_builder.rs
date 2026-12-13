//! Shape Builder 도구의 지오메트리 (Illustrator Shape Builder 대응).
//! 선택한 셰이프 레이어들을 면(face)으로 나눈 뒤, 드래그가 지난 면을 하나로 합치거나(⌥ 면 지움) 한다.
//! 캔버스 입력은 `tools::cat_vector_tools` 가 맡고, 여기서는 면 계산과 레이어 생성/삭제만 다룬다.

use photocraft_doc::LayerId;
use vectorcraft_geom::{FillRule, Point};
use vectorcraft_pathops::{FaceMerger, Region, Shape, regions};

use super::shape_tools::{fill_options, is_substantial, selected_shapes};
use crate::PhotocraftApp;
use crate::cat::lib::CatResult;
use crate::cat::lib::core::with_history;
use crate::cat::lib::layer::{LayerInfo, delete_layer, select_layer, select_layers};
use crate::cat::lib::shape::{self, ShapeOptions};

/// 드래그 선을 따라 면을 찾는 표본 간격 (문서 px)
const SAMPLE_STEP: f64 = 0.5;

/// 선택한 셰이프들의 평면 분할 결과 (아래→위 순서의 `layers` 와 `shapes` 가 같은 인덱스)
#[derive(Clone, Debug, PartialEq)]
pub struct FaceSet {
    pub layers: Vec<LayerInfo>,
    shapes: Vec<Shape>,
    pub regions: Vec<Region>,
}

impl FaceSet {
    /// 선택한 셰이프 레이어를 면으로 나눈다. 셰이프가 없으면 오류.
    pub fn load(app: &PhotocraftApp) -> CatResult<FaceSet> {
        let layers = selected_shapes(app)?;
        let mut shapes = Vec::with_capacity(layers.len());
        for (i, l) in layers.iter().enumerate() {
            shapes.push(Shape::new(shape::get_shape_region(app, l.id)?, FillRule::NonZero, i as u64));
        }
        let regions = regions(&shapes).into_iter().filter(|r| is_substantial(&r.path)).collect();
        Ok(FaceSet { layers, shapes, regions })
    }

    /// 점 아래의 면 인덱스
    pub fn at(&self, p: [f64; 2]) -> Option<usize> {
        let pt = Point::new(p[0], p[1]);
        self.regions.iter().position(|r| r.contains(pt))
    }

    /// 선(폴리라인)이 지나가는 면 인덱스 (처음 만난 순서, 중복 없음)
    pub fn crossed(&self, stroke: &[[f64; 2]]) -> Vec<usize> {
        let mut out: Vec<usize> = Vec::new();
        let mut visit = |p: [f64; 2]| {
            if let Some(i) = self.at(p)
                && !out.contains(&i)
            {
                out.push(i);
            }
        };
        let mut prev: Option<[f64; 2]> = None;
        for &p in stroke {
            if let Some(a) = prev {
                let len = (p[0] - a[0]).hypot(p[1] - a[1]);
                let n = (len / SAMPLE_STEP).ceil().max(1.0) as usize;
                for k in 1..=n {
                    let t = k as f64 / n as f64;
                    visit([a[0] + (p[0] - a[0]) * t, a[1] + (p[1] - a[1]) * t]);
                }
            } else {
                visit(p);
            }
            prev = Some(p);
        }
        out
    }

    /// 면의 맨 위 원본 셰이프 인덱스
    fn top_layer(&self, region: usize) -> Option<&LayerInfo> {
        self.layers.get(self.regions.get(region)?.top()?)
    }
}

/// `picked` 면을 하나로 합치고(`erase` 면 지우고) 나머지 면은 각각 셰이프 레이어로 남긴다.
/// 원본 레이어는 삭제 → 만든 레이어 ID. Undo 1단계.
pub fn apply(app: &mut PhotocraftApp, faces: &FaceSet, picked: &[usize], erase: bool) -> CatResult<Vec<LayerId>> {
    if picked.is_empty() {
        return Ok(Vec::new());
    }
    // 면마다 맨 위 원본의 채우기·스트로크를 그대로 쓴다
    let mut options: Vec<Option<ShapeOptions>> = Vec::with_capacity(faces.regions.len());
    for i in 0..faces.regions.len() {
        options.push(match faces.top_layer(i) {
            Some(l) => Some(fill_options(app, l.id, Some(l.name.clone()))?),
            None => None,
        });
    }
    let merged = if erase {
        None
    } else {
        let regs: Vec<&Region> = picked.iter().filter_map(|&i| faces.regions.get(i)).collect();
        let path = FaceMerger::new(&faces.shapes).merge(&regs);
        let opt = picked.first().and_then(|&i| options.get(i).cloned().flatten());
        opt.filter(|_| is_substantial(&path)).map(|o| (path, o))
    };
    let top = faces.layers.last().map(|l| l.id).ok_or("셰이프 레이어를 선택해주세요.")?;
    with_history(app, |app| {
        // 새 레이어는 활성 레이어 위에 생기므로 맨 위 원본을 활성으로
        select_layer(app, top, false)?;
        let mut ids = Vec::new();
        for (i, r) in faces.regions.iter().enumerate() {
            if picked.contains(&i) {
                continue;
            }
            if let Some(Some(o)) = options.get(i) {
                ids.push(shape::create_shape_from_path_data(app, &r.path, o)?);
            }
        }
        if let Some((path, o)) = &merged {
            ids.push(shape::create_shape_from_path_data(app, path, o)?);
        }
        for l in &faces.layers {
            delete_layer(app, l.id)?;
        }
        select_layers(app, &ids)?;
        Ok(ids)
    })
}

/// Shape Builder: 선택한 셰이프를 면으로 나누고 `stroke`(문서 px 폴리라인)가 지난 면을 합친다(`erase` 면 지운다).
/// 클릭은 점 하나짜리 stroke. 지난 면이 없으면 아무것도 하지 않는다.
pub fn run_shape_builder(app: &mut PhotocraftApp, stroke: &[[f64; 2]], erase: bool) -> CatResult<Vec<LayerId>> {
    let faces = FaceSet::load(app)?;
    let picked = faces.crossed(stroke);
    apply(app, &faces, &picked, erase)
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use vectorcraft_pathops::area;

    use super::*;
    use crate::cat::lib::core::exec;
    use crate::cat::lib::layer::{all_layers, layer_id_of};
    use crate::cat::tests::{new_doc, test_app};

    fn rect(app: &mut PhotocraftApp, r: [f64; 4], color: &str) -> LayerId {
        let res = exec(app, "shape.create", json!({"kind": "rect", "rect": r, "fill": color})).unwrap();
        layer_id_of(&res).unwrap()
    }

    fn region_area(app: &PhotocraftApp, id: LayerId) -> f64 {
        area(&shape::get_shape_region(app, id).unwrap(), FillRule::NonZero)
    }

    fn shape_count(app: &PhotocraftApp) -> usize {
        all_layers(app).unwrap().iter().filter(|l| l.kind == crate::cat::lib::layer::LayerKind::Shape).count()
    }

    /// A(빨강) 0..40, B(파랑) 20..60 겹침 → 왼쪽 면 1200, 겹침 400, 오른쪽 면 1200
    fn two_rects(app: &mut PhotocraftApp) {
        new_doc(app, "doc", 100, 100);
        let a = rect(app, [0.0, 0.0, 40.0, 40.0], "#ff0000");
        let b = rect(app, [20.0, 20.0, 40.0, 40.0], "#0000ff");
        select_layers(app, &[a, b]).unwrap();
    }

    #[test]
    fn unite_faces_the_stroke_passes_over() {
        let (mut app, _dir) = test_app();
        two_rects(&mut app);
        let before = app.session.active().unwrap().history.past_len();
        // 왼쪽 면(5,5)에서 겹침 면(30,30)까지
        let ids = run_shape_builder(&mut app, &[[5.0, 5.0], [30.0, 30.0]], false).unwrap();
        // 합친 면 1개 + 남은 오른쪽 면 1개
        assert_eq!(ids.len(), 2);
        let areas: Vec<f64> = ids.iter().map(|&i| region_area(&app, i)).collect();
        let merged = areas.iter().cloned().fold(0.0, f64::max);
        assert!((merged - (1200.0 + 400.0)).abs() < 1.0, "{areas:?}");
        assert_eq!(shape_count(&app), 2);
        assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
    }

    #[test]
    fn alt_erase_deletes_the_overlap_face() {
        let (mut app, _dir) = test_app();
        two_rects(&mut app);
        let before = app.session.active().unwrap().history.past_len();
        let ids = run_shape_builder(&mut app, &[[30.0, 30.0]], true).unwrap();
        assert_eq!(ids.len(), 2);
        let total: f64 = ids.iter().map(|&i| region_area(&app, i)).sum();
        // 합집합 1200 + 400 + 1200 에서 겹침 400 이 빠진다
        assert!((total - 2400.0).abs() < 1.0, "{total}");
        assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
    }

    #[test]
    fn stroke_over_nothing_changes_nothing() {
        let (mut app, _dir) = test_app();
        two_rects(&mut app);
        let before = app.session.active().unwrap().history.past_len();
        let ids = run_shape_builder(&mut app, &[[90.0, 90.0], [95.0, 95.0]], false).unwrap();
        assert!(ids.is_empty());
        assert_eq!(app.session.active().unwrap().history.past_len(), before);
        assert_eq!(shape_count(&app), 2);
    }

    #[test]
    fn needs_a_selected_shape() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "doc", 50, 50);
        assert!(run_shape_builder(&mut app, &[[1.0, 1.0]], false).is_err());
    }
}
