//! VECTOR 섹션 (CAT 에 없던 신설 섹션): Pathfinder · Path · Simplify · Smooth · Offset path · Image Trace 창.
//! 엔진은 벤더링한 VectorCraft(`vectorcraft_pathops`, `vectorcraft_trace`). 아이콘은 egui painter 로 그린다.

use egui::{Color32, Rect, Sense, Stroke, pos2, vec2};
use vectorcraft_geom::shapes::CornerKind;
use vectorcraft_pathops::PathfinderOp;

use super::{BUTTON, section};
use crate::PhotocraftApp;
use crate::cat::features::image_trace::{self, Method, Mode, Palette, TraceParams, TraceSettings};
use crate::cat::features::path_effects::{self, WIDTH_PROFILES};
use crate::cat::features::path_tools::{self, AverageAxis};
use crate::cat::features::shape_tools::{self, AlignEdge, Axis, Origin, TransformEach};
use crate::cat::features::vector_ops::{self, OFFSET_JOINS, PATHFINDER_OPS};
use crate::cat::lib::core::{notify, run_safe};

/// Corners 종류 (표시 이름, 엔진 값)
const CORNER_KINDS: &[(&str, CornerKind)] = &[("Round", CornerKind::Round), ("Inverted", CornerKind::InvertedRound), ("Chamfer", CornerKind::Chamfer)];

/// Image Trace 창 프리셋 (표시 이름, VectorCraft 프리셋 이름)
const TRACE_PRESETS: &[(&str, &str)] = &[
    ("Default (B&W)", "Default"),
    ("Logo", "Flat Logo"),
    ("B&W Logo", "Black and White Logo"),
    ("Line Art", "Line Art"),
    ("Outline", "Outline"),
    ("3 Colors", "3 Colors"),
    ("6 Colors", "6 Colors"),
    ("16 Colors", "16 Colors"),
    ("Auto Color", "Auto Color"),
    ("Shades of Gray", "Shades of Gray"),
];

/// Image Trace 창 상태
#[derive(Clone, Debug, PartialEq)]
pub struct TraceWindow {
    pub open: bool,
    /// CAT 원본 알고리즘 사용
    pub classic: bool,
    /// 선택한 프리셋 표시 이름 (값을 바꾸면 "Custom")
    pub preset: String,
    pub params: TraceParams,
    pub classic_settings: TraceSettings,
}

impl Default for TraceWindow {
    fn default() -> Self {
        Self { open: false, classic: false, preset: "Default (B&W)".into(), params: TraceParams::default(), classic_settings: TraceSettings::default() }
    }
}

/// VECTOR 섹션 상태 (저장하지 않는다)
#[derive(Clone, Debug, PartialEq)]
pub struct VectorState {
    /// Simplify 레벨 0(가장 적은 점)..100(원본에 가깝게)
    pub simplify_level: f64,
    /// Smooth 레벨 0..100
    pub smooth_level: f64,
    /// Offset 거리 (px, 음수면 안쪽)
    pub offset: f64,
    /// `OFFSET_JOINS` 인덱스
    pub offset_join: usize,
    /// Join 끝점 거리 (px)
    pub join_gap: f64,
    /// Extend 길이 (px, 음수면 줄임)
    pub extend: f64,
    /// Corners 반경 (px)
    pub corner_radius: f64,
    /// `CORNER_KINDS` 인덱스
    pub corner_kind: usize,
    /// Blend 중간 단계 수
    pub blend_steps: usize,
    pub transform_each: TransformEach,
    /// Distribute 간격 (px)
    pub distribute_gap: f64,
    /// Zig Zag 크기 (px) · 세그먼트당 굴곡 수 · 부드럽게
    pub zig_size: f64,
    pub zig_ridges: u32,
    pub zig_smooth: bool,
    /// Roughen 크기 (px) · 100px 당 디테일 · 부드럽게 · 시드
    pub rough_size: f64,
    pub rough_detail: f64,
    pub rough_smooth: bool,
    pub rough_seed: u64,
    /// Pucker & Bloat % (-200..200)
    pub pucker_pct: f64,
    /// Twist 각도 (도)
    pub twist_deg: f64,
    /// `WIDTH_PROFILES` 인덱스
    pub width_profile: usize,
    pub trace: TraceWindow,
}

impl Default for VectorState {
    fn default() -> Self {
        Self { simplify_level: 50.0, smooth_level: 50.0, offset: 4.0, offset_join: 0, join_gap: 1.0,
            extend: 10.0,
            corner_radius: 10.0,
            corner_kind: 0,
            blend_steps: 5,
            transform_each: TransformEach::default(),
            distribute_gap: 10.0,
            zig_size: 5.0,
            zig_ridges: 4,
            zig_smooth: false,
            rough_size: 3.0,
            rough_detail: 20.0,
            rough_smooth: false,
            rough_seed: 1,
            pucker_pct: 30.0,
            twist_deg: 90.0,
            width_profile: 1,
            trace: TraceWindow::default() }
    }
}

/// Image Trace 창 열기 (EXPORT 의 Image trace 버튼도 이것을 쓴다)
pub fn open_trace_window(app: &mut PhotocraftApp) {
    app.cat.vector.trace.open = true;
}

pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    // 트레이스 창은 섹션이 접혀 있어도 그린다
    trace_window(app, ui.ctx());
    section(app, ui, "VECTOR", |app, ui| {
        // 좁은 도크에서도 Apply 버튼이 보이도록 슬라이더를 줄인다
        ui.spacing_mut().slider_width = 90.0;
        egui::CollapsingHeader::new("Pathfinder").id_salt("cat-vector-pathfinder").default_open(true).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (op, label, tooltip) in PATHFINDER_OPS {
                    if pathfinder_button(ui, *op, label, tooltip).clicked() {
                        run_safe(app, label, |app| vector_ops::run_pathfinder(app, *op));
                    }
                }
            });
        });
        egui::CollapsingHeader::new("Path").id_salt("cat-vector-path").default_open(false).show(ui, |ui| path_group(app, ui));
        egui::CollapsingHeader::new("Shape").id_salt("cat-vector-shape").default_open(false).show(ui, |ui| shape_group(app, ui));
        egui::CollapsingHeader::new("Effects").id_salt("cat-vector-effects").default_open(false).show(ui, |ui| effects_group(app, ui));
        let mut action: Option<Action> = None;
        egui::CollapsingHeader::new("Adjust").id_salt("cat-vector-adjust").default_open(false).show(ui, |ui| {
            let v = &mut app.cat.vector;
            egui::Grid::new("cat-vector-grid").num_columns(3).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
                ui.label("Simplify");
                ui.add(egui::Slider::new(&mut v.simplify_level, 0.0..=100.0).max_decimals(0))
                    .on_hover_text("0 = 기준점 최소, 100 = 원본에 가깝게 (50 = 1px 허용 오차)");
                if text_action(ui, "Apply", "Simplify").clicked() {
                    action = Some(Action::Simplify(v.simplify_level));
                }
                ui.end_row();
                ui.label("Smooth");
                ui.add(egui::Slider::new(&mut v.smooth_level, 0.0..=100.0).max_decimals(0)).on_hover_text("0 = 거의 그대로, 100 = 가장 부드럽게");
                if text_action(ui, "Apply", "Smooth").clicked() {
                    action = Some(Action::Smooth(v.smooth_level));
                }
                ui.end_row();
                ui.label("Offset");
                ui.horizontal(|ui| {
                    ui.add(egui::DragValue::new(&mut v.offset).speed(0.5).range(-500.0..=500.0).suffix(" px")).on_hover_text("오프셋 거리 (음수면 안쪽)");
                    let join = OFFSET_JOINS.get(v.offset_join).map_or("Miter", |(n, _)| *n);
                    craft_ui::ComboBox::from_id_salt("cat-offset-join").selected_text(join).width(64.0).show_ui(ui, |ui| {
                        for (i, (name, _)) in OFFSET_JOINS.iter().enumerate() {
                            ui.selectable_value(&mut v.offset_join, i, *name);
                        }
                    });
                });
                if text_action(ui, "Apply", "Offset path").clicked() {
                    action = Some(Action::Offset(v.offset, v.offset_join));
                }
                ui.end_row();
            });
        });
        egui::CollapsingHeader::new("Trace").id_salt("cat-vector-trace").default_open(true).show(ui, |ui| {
            ui.horizontal(|ui| {
                if super::icon_button(ui, "imagetracing", "Image trace").clicked() {
                    open_trace_window(app);
                }
            });
        });
        match action {
            Some(Action::Simplify(level)) => {
                run_safe(app, "Simplify", |app| vector_ops::run_simplify(app, level));
            }
            Some(Action::Smooth(level)) => {
                run_safe(app, "Smooth", |app| vector_ops::run_smooth(app, level));
            }
            Some(Action::Offset(d, j)) => {
                let join = OFFSET_JOINS.get(j).map_or(vectorcraft_pathops::Join::Miter, |(_, j)| *j);
                run_safe(app, "Offset path", |app| vector_ops::run_offset(app, d, join));
            }
            None => {}
        }
    });
}

/// Path 그룹: 선택한 셰이프의 패스를 고치는 기능들
fn path_group(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    ui.horizontal_wrapped(|ui| {
        if text_action(ui, "Clean Up", "Clean Up").on_hover_text("겹친 정점·일직선 위 정점·짧은 핸들을 정리하고 거의 닫힌 패스를 닫는다").clicked() {
            if let Some(r) = run_safe(app, "Clean Up", path_tools::run_clean_up) {
                notify(app, format!("Clean Up: 겹침 {} · 일직선 {} · 핸들 {} · 닫음 {}", r.merged, r.collinear, r.handles, r.closed));
            }
        }
        if text_action(ui, "Add Anchors", "Add Anchor Points").on_hover_text("모든 세그먼트 중간에 정점을 추가한다 (모양 불변)").clicked() {
            if let Some(n) = run_safe(app, "Add Anchor Points", path_tools::run_add_anchor_points) {
                notify(app, format!("Add Anchor Points: 레이어 {n}개"));
            }
        }
        if text_action(ui, "Close", "Close Path").on_hover_text("열린 서브패스를 직선으로 닫는다").clicked() {
            if let Some(n) = run_safe(app, "Close Path", path_tools::run_close_paths) {
                notify(app, format!("Close Path: {n}개"));
            }
        }
        if text_action(ui, "Split Dashes", "Split Dashes").on_hover_text("대시 스트로크를 대시마다 독립된 열린 패스(실선)로 나눈다").clicked() {
            if let Some(n) = run_safe(app, "Split Dashes", path_tools::run_split_dashes) {
                notify(app, format!("Split Dashes: 조각 {n}개"));
            }
        }
    });
    let gap = &mut app.cat.vector.join_gap;
    let join_gap = {
        let mut clicked = false;
        ui.horizontal(|ui| {
            ui.label("Join");
            ui.add(egui::DragValue::new(gap).speed(0.1).range(0.0..=100.0).suffix(" px")).on_hover_text("이 거리 안의 열린 끝점끼리 잇는다");
            clicked = text_action(ui, "Apply", "Join").on_hover_text("선택한 셰이프의 열린 끝점을 잇는다. 이을 게 없고 열린 패스가 둘이면 직선으로 연결, 하나면 닫는다. 여러 레이어는 맨 위 레이어로 합친다").clicked();
        });
        clicked.then_some(*gap)
    };
    if let Some(g) = join_gap {
        run_safe(app, "Join", |app| path_tools::run_join(app, g));
    }
    let mut average: Option<AverageAxis> = None;
    ui.horizontal(|ui| {
        ui.label("Average");
        for (text, axis, tip) in [
            ("H", AverageAxis::Horizontal, "Direct Selection 으로 고른 정점을 같은 가로선(평균 y)에 모은다"),
            ("V", AverageAxis::Vertical, "Direct Selection 으로 고른 정점을 같은 세로선(평균 x)에 모은다"),
            ("Both", AverageAxis::Both, "Direct Selection 으로 고른 정점을 평균 위치 한 점에 모은다"),
        ] {
            if text_action(ui, text, "Average").on_hover_text(tip).clicked() {
                average = Some(axis);
            }
        }
    });
    if let Some(axis) = average {
        run_safe(app, "Average", |app| path_tools::run_average(app, axis));
    }
    let extend = &mut app.cat.vector.extend;
    let extend_len = {
        let mut clicked = false;
        ui.horizontal(|ui| {
            ui.label("Extend");
            ui.add(egui::DragValue::new(extend).speed(0.5).range(-1000.0..=1000.0).suffix(" px")).on_hover_text("열린 패스 양끝을 연장할 길이 (음수면 줄임)");
            clicked = text_action(ui, "Apply", "Extend").on_hover_text("열린 서브패스 양끝을 직선으로 연장한다").clicked();
        });
        clicked.then_some(*extend)
    };
    if let Some(len) = extend_len {
        if let Some(n) = run_safe(app, "Extend", |app| path_tools::run_extend(app, len)) {
            notify(app, format!("Extend: {n}개"));
        }
    }
}

/// Shape 그룹: Divide Below · Corners · Blend · Transform Each · Align to Key · Distribute
fn effects_group(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    let mut zig: Option<(f64, u32, bool)> = None;
    ui.horizontal_wrapped(|ui| {
        let v = &mut app.cat.vector;
        ui.label("Zig Zag");
        ui.add(egui::DragValue::new(&mut v.zig_size).speed(0.2).range(0.1..=500.0).suffix(" px")).on_hover_text("굴곡 크기 (경로에서 한쪽으로 밀리는 거리)");
        ui.add(egui::DragValue::new(&mut v.zig_ridges).speed(0.1).range(1..=path_effects::MAX_RIDGES).suffix(" ridges")).on_hover_text("세그먼트당 굴곡 수");
        ui.checkbox(&mut v.zig_smooth, "Smooth").on_hover_text("켜면 물결(곡선), 끄면 뾰족한 지그재그");
        if text_action(ui, "Apply", "Zig Zag").on_hover_text("선택한 셰이프의 패스에 지그재그를 적용한다").clicked() {
            zig = Some((v.zig_size, v.zig_ridges, v.zig_smooth));
        }
    });
    if let Some((size, ridges, smooth)) = zig {
        if let Some(n) = run_safe(app, "Zig Zag", |app| path_effects::run_zig_zag(app, size, ridges, smooth)) {
            notify(app, format!("Zig Zag: 레이어 {n}개"));
        }
    }
    let mut rough: Option<(f64, f64, bool, u64)> = None;
    ui.horizontal_wrapped(|ui| {
        let v = &mut app.cat.vector;
        ui.label("Roughen");
        ui.add(egui::DragValue::new(&mut v.rough_size).speed(0.2).range(0.1..=500.0).suffix(" px")).on_hover_text("점을 흔드는 최대 거리");
        ui.add(egui::DragValue::new(&mut v.rough_detail).speed(0.2).range(0.5..=200.0).suffix(" /100px")).on_hover_text("디테일: 100px 길이당 점 개수");
        ui.checkbox(&mut v.rough_smooth, "Smooth").on_hover_text("켜면 곡선, 끄면 모서리");
        ui.add(egui::DragValue::new(&mut v.rough_seed).speed(1.0).prefix("seed ")).on_hover_text("같은 시드면 같은 결과");
        if text_action(ui, "Apply", "Roughen").on_hover_text("선택한 셰이프의 패스를 거칠게 흔든다 (시드로 결정적)").clicked() {
            rough = Some((v.rough_size, v.rough_detail, v.rough_smooth, v.rough_seed));
        }
    });
    if let Some((size, detail, smooth, seed)) = rough {
        if let Some(n) = run_safe(app, "Roughen", |app| path_effects::run_roughen(app, size, detail, smooth, seed)) {
            notify(app, format!("Roughen: 레이어 {n}개"));
        }
    }
    let mut pucker: Option<f64> = None;
    ui.horizontal(|ui| {
        let v = &mut app.cat.vector;
        ui.label("Pucker & Bloat");
        ui.add(egui::Slider::new(&mut v.pucker_pct, -200.0..=200.0).max_decimals(0).suffix(" %")).on_hover_text("음수 = Pucker(안으로 오목), 양수 = Bloat(밖으로 볼록)");
        if text_action(ui, "Apply", "Pucker & Bloat").on_hover_text("정점은 두고 핸들을 중심에서 멀리(Bloat)/가까이(Pucker) 옮긴다").clicked() {
            pucker = Some(v.pucker_pct);
        }
    });
    if let Some(pct) = pucker {
        if let Some(n) = run_safe(app, "Pucker & Bloat", |app| path_effects::run_pucker_bloat(app, pct)) {
            notify(app, format!("Pucker & Bloat: 레이어 {n}개"));
        }
    }
    let mut twist: Option<f64> = None;
    ui.horizontal(|ui| {
        let v = &mut app.cat.vector;
        ui.label("Twist");
        ui.add(egui::DragValue::new(&mut v.twist_deg).speed(0.5).range(-3600.0..=3600.0).suffix(" °")).on_hover_text("중심에서 가장 먼 점이 도는 각도 (가까울수록 덜 돈다)");
        if text_action(ui, "Apply", "Twist").on_hover_text("선택한 셰이프를 중심 둘레로 비틀어 소용돌이 모양으로 만든다").clicked() {
            twist = Some(v.twist_deg);
        }
    });
    if let Some(deg) = twist {
        if let Some(n) = run_safe(app, "Twist", |app| path_effects::run_twist(app, deg)) {
            notify(app, format!("Twist: 레이어 {n}개"));
        }
    }
    if text_action(ui, "Recognize Shape", "Recognize Shape").on_hover_text("손으로 그린 패스를 사각형·타원·정다각형·선으로 바꾼다 (채우기·스트로크 유지)").clicked() {
        if let Some(n) = run_safe(app, "Recognize Shape", path_effects::run_recognize) {
            notify(app, format!("Recognize Shape: 레이어 {n}개"));
        }
    }
    let mut profile: Option<path_effects::WidthProfile> = None;
    ui.horizontal(|ui| {
        let v = &mut app.cat.vector;
        ui.label("Width Profile");
        let name = WIDTH_PROFILES.get(v.width_profile).map_or("Uniform", |(_, n)| *n);
        craft_ui::ComboBox::from_id_salt("cat-width-profile").selected_text(name).width(90.0).show_ui(ui, |ui| {
            for (i, (_, n)) in WIDTH_PROFILES.iter().enumerate() {
                ui.selectable_value(&mut v.width_profile, i, *n);
            }
        });
        if text_action(ui, "Apply", "Width Profile").on_hover_text("스트로크를 폭 프로필이 적용된 채우기 셰이프로 바꾼다 (Outline Stroke 와 같은 규칙)").clicked() {
            profile = WIDTH_PROFILES.get(v.width_profile).map(|(p, _)| *p);
        }
    });
    if let Some(p) = profile {
        if let Some(ids) = run_safe(app, "Width Profile", |app| path_effects::run_width_profile(app, p)) {
            notify(app, format!("Width Profile: 셰이프 {}개", ids.len()));
        }
    }
}

fn shape_group(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    if text_action(ui, "Divide Below", "Divide Below")
        .on_hover_text("맨 위 선택 셰이프를 칼로 삼아 아래 선택 셰이프들을 안/밖 조각으로 나눈다 (칼은 삭제)")
        .clicked()
    {
        if let Some(ids) = run_safe(app, "Divide Below", shape_tools::run_divide_below) {
            notify(app, format!("Divide Below: 조각 {}개", ids.len()));
        }
    }
    let mut corners: Option<(f64, CornerKind)> = None;
    ui.horizontal(|ui| {
        let v = &mut app.cat.vector;
        ui.label("Corners");
        ui.add(egui::DragValue::new(&mut v.corner_radius).speed(0.5).range(0.0..=2000.0).suffix(" px")).on_hover_text("모서리 반경");
        let name = CORNER_KINDS.get(v.corner_kind).map_or("Round", |(n, _)| *n);
        craft_ui::ComboBox::from_id_salt("cat-corner-kind").selected_text(name).width(70.0).show_ui(ui, |ui| {
            for (i, (n, _)) in CORNER_KINDS.iter().enumerate() {
                ui.selectable_value(&mut v.corner_kind, i, *n);
            }
        });
        if text_action(ui, "Apply", "Corners").on_hover_text("Direct Selection 으로 고른 정점이 있으면 그 모서리만, 없으면 선택한 셰이프의 모든 모서리를 깎는다").clicked() {
            corners = Some((v.corner_radius, CORNER_KINDS.get(v.corner_kind).map_or(CornerKind::Round, |(_, k)| *k)));
        }
    });
    if let Some((r, k)) = corners {
        if let Some(n) = run_safe(app, "Corners", |app| shape_tools::run_corners(app, r, k)) {
            notify(app, format!("Corners: 모서리 {n}개"));
        }
    }
    let mut blend: Option<usize> = None;
    ui.horizontal(|ui| {
        let v = &mut app.cat.vector;
        ui.label("Blend");
        ui.add(egui::DragValue::new(&mut v.blend_steps).speed(0.2).range(1..=256).suffix(" steps")).on_hover_text("두 셰이프 사이에 만들 중간 셰이프 수");
        if text_action(ui, "Apply", "Blend").on_hover_text("선택한 두 셰이프(아래→위) 사이에 패스·색을 보간한 셰이프를 만들어 Blend 그룹으로 묶는다").clicked() {
            blend = Some(v.blend_steps);
        }
    });
    if let Some(n) = blend {
        if run_safe(app, "Blend", |app| shape_tools::run_blend(app, n)).is_some() {
            notify(app, format!("Blend: {n}단계"));
        }
    }
    let mut transform: Option<TransformEach> = None;
    ui.label("Transform Each");
    egui::Grid::new("cat-vector-transform-each").num_columns(4).spacing(vec2(6.0, 4.0)).show(ui, |ui| {
        let t = &mut app.cat.vector.transform_each;
        ui.label("Scale X/Y");
        ui.add(egui::DragValue::new(&mut t.scale_x_pct).speed(0.5).range(-1000.0..=1000.0).suffix(" %"));
        ui.add(egui::DragValue::new(&mut t.scale_y_pct).speed(0.5).range(-1000.0..=1000.0).suffix(" %"));
        ui.end_row();
        ui.label("Rotate");
        ui.add(egui::DragValue::new(&mut t.rotate_deg).speed(0.5).range(-3600.0..=3600.0).suffix(" °")).on_hover_text("양수 = 화면에서 시계 방향");
        ui.end_row();
        ui.label("Move X/Y");
        ui.add(egui::DragValue::new(&mut t.move_x).speed(0.5).range(-10000.0..=10000.0).suffix(" px"));
        ui.add(egui::DragValue::new(&mut t.move_y).speed(0.5).range(-10000.0..=10000.0).suffix(" px"));
        ui.end_row();
        ui.label("Origin");
        let name = if t.origin == Origin::EachCenter { "Each" } else { "Selection" };
        craft_ui::ComboBox::from_id_salt("cat-transform-origin").selected_text(name).width(70.0).show_ui(ui, |ui| {
            ui.selectable_value(&mut t.origin, Origin::EachCenter, "Each").on_hover_text("레이어마다 자기 중심");
            ui.selectable_value(&mut t.origin, Origin::SelectionCenter, "Selection").on_hover_text("선택한 모든 셰이프의 합친 중심");
        });
        ui.end_row();
        ui.label("Copies");
        let mut copies = t.copies as u32;
        ui.add(egui::DragValue::new(&mut copies).speed(0.2).range(0..=500)).on_hover_text("0 = 제자리 변형, N = 변형을 누적한 복제 N개 (원형·선형 배열)");
        t.copies = copies as usize;
        if text_action(ui, "Apply", "Transform Each").on_hover_text("선택한 셰이프마다 기준점 둘레로 크기·회전(시계 방향이 +)·이동을 적용한다").clicked() {
            transform = Some(*t);
        }
        ui.end_row();
    });
    if let Some(t) = transform {
        if let Some(ids) = run_safe(app, "Transform Each", |app| shape_tools::run_transform_each(app, t)) {
            notify(app, format!("Transform Each: 레이어 {}개", ids.len()));
        }
    }
    let mut align: Option<AlignEdge> = None;
    ui.horizontal(|ui| {
        ui.label("Align to Key");
        for (text, edge, tip) in [
            ("L", AlignEdge::Left, "활성 레이어 기준 왼쪽 정렬"),
            ("C", AlignEdge::HCenter, "활성 레이어 기준 가로 가운데 정렬"),
            ("R", AlignEdge::Right, "활성 레이어 기준 오른쪽 정렬"),
            ("T", AlignEdge::Top, "활성 레이어 기준 위쪽 정렬"),
            ("M", AlignEdge::VCenter, "활성 레이어 기준 세로 가운데 정렬"),
            ("B", AlignEdge::Bottom, "활성 레이어 기준 아래쪽 정렬"),
        ] {
            if text_action(ui, text, "Align to Key").on_hover_text(tip).clicked() {
                align = Some(edge);
            }
        }
    });
    if let Some(edge) = align {
        run_safe(app, "Align to Key", |app| shape_tools::run_align_to_key(app, edge));
    }
    let mut distribute: Option<(Axis, f64)> = None;
    ui.horizontal(|ui| {
        let gap = &mut app.cat.vector.distribute_gap;
        ui.label("Distribute");
        ui.add(egui::DragValue::new(gap).speed(0.5).range(-10000.0..=10000.0).suffix(" px")).on_hover_text("레이어 사이 간격");
        for (text, axis, tip) in [("H", Axis::Horizontal, "왼쪽 레이어를 고정하고 가로 간격을 맞춘다"), ("V", Axis::Vertical, "위쪽 레이어를 고정하고 세로 간격을 맞춘다")] {
            if text_action(ui, text, "Distribute Spacing").on_hover_text(tip).clicked() {
                distribute = Some((axis, *gap));
            }
        }
    });
    if let Some((axis, gap)) = distribute {
        run_safe(app, "Distribute Spacing", |app| shape_tools::run_distribute_spacing(app, axis, gap));
    }
}

enum Action {
    Simplify(f64),
    Smooth(f64),
    Offset(f64, usize),
}

/// 글자 버튼 (보이는 글자와 접근성 라벨·툴팁이 다를 수 있다)
fn text_action(ui: &mut egui::Ui, text: &str, label: &str) -> egui::Response {
    let resp = ui.add(egui::Button::new(text));
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    resp.on_hover_text(label)
}

/// Pathfinder 버튼: 두 사각형(뒤=왼쪽 위, 앞=오른쪽 아래)의 결과 영역을 칠한 아이콘
fn pathfinder_button(ui: &mut egui::Ui, op: PathfinderOp, label: &str, tooltip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(BUTTON, BUTTON), Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&resp);
        ui.painter().rect(rect, visuals.corner_radius, visuals.bg_fill, visuals.bg_stroke, egui::StrokeKind::Inside);
        paint_pathfinder_icon(ui.painter(), rect.shrink(5.0), op, visuals.fg_stroke.color);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    resp.on_hover_text(tooltip)
}

fn paint_pathfinder_icon(p: &egui::Painter, r: Rect, op: PathfinderOp, fg: Color32) {
    let u = r.width() / 20.0;
    let at = |x0: f32, y0: f32, x1: f32, y1: f32| Rect::from_min_max(pos2(r.min.x + x0 * u, r.min.y + y0 * u), pos2(r.min.x + x1 * u, r.min.y + y1 * u));
    // 뒤 A = (0,0)-(13,13), 앞 B = (7,7)-(20,20), 겹침 = (7,7)-(13,13)
    let a_only = [at(0.0, 0.0, 13.0, 7.0), at(0.0, 7.0, 7.0, 13.0)];
    let b_only = [at(13.0, 7.0, 20.0, 20.0), at(7.0, 13.0, 13.0, 20.0)];
    let overlap = at(7.0, 7.0, 13.0, 13.0);
    let (full, dim) = (fg, fg.gamma_multiply(0.45));
    let none = Color32::TRANSPARENT;
    // (A 만, 겹침, B 만) 색
    let (ca, co, cb) = match op {
        PathfinderOp::Unite => (full, full, full),
        PathfinderOp::MinusFront => (full, none, none),
        PathfinderOp::Intersect => (none, full, none),
        PathfinderOp::Exclude => (full, none, full),
        PathfinderOp::MinusBack => (none, none, full),
        PathfinderOp::Crop => (none, full, none),
        PathfinderOp::Trim | PathfinderOp::Merge => (dim, full, full),
        _ => (dim, full, dim),
    };
    for (rects, c) in [(&a_only[..], ca), (std::slice::from_ref(&overlap), co), (&b_only[..], cb)] {
        for q in rects {
            p.rect_filled(*q, 0.0, c);
        }
    }
    let thin = Stroke::new(1.0, fg);
    let outline = |q: Rect| {
        p.rect_stroke(q, 0.0, thin, egui::StrokeKind::Inside);
    };
    match op {
        // 나뉜 조각 경계선
        PathfinderOp::Divide | PathfinderOp::Trim => {
            outline(at(0.0, 0.0, 13.0, 13.0));
            outline(at(7.0, 7.0, 20.0, 20.0));
        }
        // 잘라내는 쪽(앞) 윤곽만
        PathfinderOp::MinusFront | PathfinderOp::Crop => outline(at(7.0, 7.0, 20.0, 20.0)),
        PathfinderOp::MinusBack => outline(at(0.0, 0.0, 13.0, 13.0)),
        PathfinderOp::Intersect | PathfinderOp::Exclude => {
            outline(at(0.0, 0.0, 13.0, 13.0));
            outline(at(7.0, 7.0, 20.0, 20.0));
        }
        _ => {}
    }
}

/// 콤보 박스 (값 목록) → 바뀌었으면 true
fn combo<T: PartialEq + Copy>(ui: &mut egui::Ui, id: &str, value: &mut T, items: &[(T, &str)]) -> bool {
    let before = *value;
    let text = items.iter().find(|(v, _)| v == value).map_or("", |(_, n)| *n);
    craft_ui::ComboBox::from_id_salt(("cat-trace", id)).selected_text(text).width(130.0).show_ui(ui, |ui| {
        for (v, n) in items {
            ui.selectable_value(value, *v, *n);
        }
    });
    *value != before
}

/// Image Trace 설정 창
fn trace_window(app: &mut PhotocraftApp, ctx: &egui::Context) {
    if !app.cat.vector.trace.open {
        return;
    }
    let mut open = true;
    let mut run = false;
    let w = &mut app.cat.vector.trace;
    egui::Window::new("Image Trace").id(egui::Id::unique("cat-image-trace")).open(&mut open).resizable(false).collapsible(false).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label("Engine");
            ui.radio_value(&mut w.classic, false, "VectorCraft").on_hover_text("VectorCraft Image Trace (기본)");
            ui.radio_value(&mut w.classic, true, "Classic").on_hover_text("CAT 원본 알고리즘");
        });
        ui.separator();
        if w.classic {
            egui::Grid::new("cat-trace-classic").num_columns(2).show(ui, |ui| {
                ui.label("Color Tolerance");
                ui.add(egui::Slider::new(&mut w.classic_settings.color_tolerance, 0.0..=100.0).max_decimals(0));
                ui.end_row();
                ui.label("Path Smoothness");
                ui.add(egui::Slider::new(&mut w.classic_settings.path_tolerance, 0.0..=5.0).max_decimals(1));
                ui.end_row();
            });
        } else if trace_params_ui(ui, &mut w.preset, &mut w.params) {
            w.preset = "Custom".into();
        }
        ui.separator();
        ui.horizontal(|ui| {
            if ui.button("Trace").on_hover_text("활성 레이어를 트레이스해 색별 셰이프 레이어를 만든다").clicked() {
                run = true;
            }
        });
    });
    let w = app.cat.vector.trace.clone();
    app.cat.vector.trace.open = open;
    if run {
        let r = if w.classic {
            run_safe(app, "Image trace", |app| image_trace::run(app, w.classic_settings))
        } else {
            run_safe(app, "Image trace", |app| image_trace::run_vector(app, &w.params))
        };
        if let Some(ids) = r {
            notify(app, format!("셰이프 레이어 {}개를 만들었습니다.", ids.len()));
        }
    }
}

/// VectorCraft 트레이스 설정 UI → 사용자가 값을 바꿨으면 true (프리셋 선택은 false)
fn trace_params_ui(ui: &mut egui::Ui, preset: &mut String, p: &mut TraceParams) -> bool {
    let mut changed = false;
    egui::Grid::new("cat-trace-params").num_columns(2).spacing(vec2(8.0, 4.0)).show(ui, |ui| {
        ui.label("Preset");
        craft_ui::ComboBox::from_id_salt("cat-trace-preset").selected_text(preset.as_str()).width(130.0).show_ui(ui, |ui| {
            for (label, name) in TRACE_PRESETS {
                if ui.selectable_label(preset == label, *label).clicked()
                    && let Some(params) = vectorcraft_trace::preset(name)
                {
                    *p = params;
                    *preset = (*label).into();
                }
            }
        });
        ui.end_row();
        ui.label("Mode");
        changed |= combo(
            ui,
            "mode",
            &mut p.mode,
            &[(Mode::BlackAndWhite, "Black and White"), (Mode::Grayscale, "Grayscale"), (Mode::Color, "Color"), (Mode::Logo, "Logo")],
        );
        ui.end_row();
        match p.mode {
            Mode::BlackAndWhite => {
                ui.label("Threshold");
                changed |= ui.add(egui::Slider::new(&mut p.threshold, 0..=255)).on_hover_text("이 밝기보다 어두운 픽셀이 검정").changed();
                ui.end_row();
            }
            Mode::Grayscale => {
                ui.label("Grays");
                changed |= ui.add(egui::Slider::new(&mut p.colors, 2..=64)).changed();
                ui.end_row();
            }
            Mode::Color => {
                ui.label("Palette");
                changed |=
                    combo(ui, "palette", &mut p.palette, &[(Palette::Limited, "Limited"), (Palette::FullTone, "Full Tone"), (Palette::Automatic, "Automatic")]);
                ui.end_row();
                if p.palette == Palette::Limited {
                    ui.label("Colors");
                    changed |= ui.add(egui::Slider::new(&mut p.colors, 2..=30)).changed();
                } else {
                    ui.label("Color Detail");
                    changed |= ui.add(egui::Slider::new(&mut p.color_detail, 0.0..=100.0).max_decimals(0)).changed();
                }
                ui.end_row();
            }
            Mode::Logo => {}
        }
        ui.label("Paths");
        changed |= ui.add(egui::Slider::new(&mut p.paths, 0.0..=100.0).max_decimals(0)).on_hover_text("높을수록 픽셀을 더 정확히 따른다").changed();
        ui.end_row();
        ui.label("Corners");
        changed |= ui.add(egui::Slider::new(&mut p.corners, 0.0..=100.0).max_decimals(0)).on_hover_text("높을수록 모서리를 더 많이 유지").changed();
        ui.end_row();
        ui.label("Noise");
        changed |= ui.add(egui::Slider::new(&mut p.noise, 1..=500).logarithmic(true).suffix(" px")).on_hover_text("이보다 작은 영역은 무시").changed();
        ui.end_row();
        ui.label("Method");
        changed |= combo(ui, "method", &mut p.method, &[(Method::Abutting, "Abutting"), (Method::Overlapping, "Overlapping")]);
        ui.end_row();
        ui.label("Create");
        ui.horizontal(|ui| {
            changed |= ui.checkbox(&mut p.fills, "Fills").changed();
            changed |= ui.checkbox(&mut p.strokes, "Strokes").changed();
        });
        ui.end_row();
        if p.strokes {
            ui.label("Stroke");
            changed |=
                ui.add(egui::Slider::new(&mut p.stroke_width, 1.0..=100.0).max_decimals(1).suffix(" px")).on_hover_text("이보다 가는 부분을 선으로").changed();
            ui.end_row();
        }
        ui.label("Options");
        ui.horizontal(|ui| {
            changed |= ui.checkbox(&mut p.ignore_white, "Ignore White").changed();
            changed |= ui.checkbox(&mut p.snap_curves_to_lines, "Snap Lines").on_hover_text("거의 직선인 곡선을 직선으로").changed();
        });
        ui.end_row();
    });
    // Fills/Strokes 둘 다 끄면 결과가 없다
    if !p.fills && !p.strokes {
        p.fills = true;
    }
    changed
}
