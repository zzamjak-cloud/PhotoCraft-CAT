//! VECTOR 섹션 (CAT 에 없던 신설 섹션): Pathfinder · Path · Adjust · Shape · Effects · Trace.
//! 엔진은 벤더링한 VectorCraft(`vectorcraft_pathops`, `vectorcraft_trace`). 즉시 실행 기능은 정사각 아이콘 버튼,
//! 값이 있는 기능은 그룹마다 한 Grid 의 파라미터 행으로 배치한다 (아이콘은 SVG 또는 `vector_icons` painter 글리프).

use egui::{Color32, Rect, Sense, Stroke, pos2, vec2};
use vectorcraft_geom::shapes::CornerKind;
use vectorcraft_pathops::PathfinderOp;

use super::vector_icons::{self, Glyph, Icon};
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

/// 이름 열 너비 · 숫자칸 너비 · 선택 토글 크기 (모든 파라미터 행이 같은 값을 써 열이 맞는다)
const NAME_W: f32 = 80.0;
const FIELD_W: f32 = 60.0;
/// 값 위젯 열 너비 (숫자칸 + 토글 하나가 한 줄에 들어간다)
const PARAM_W: f32 = 90.0;
const SEG: f32 = 24.0;
const ROW_ICON: f32 = 16.0;

/// 실행할 기능과 인자 (UI 클로저 밖에서 실행해 `app` 빌림을 피한다)
enum Action {
    Join(f64),
    Extend(f64),
    Simplify(f64),
    Smooth(f64),
    Offset(f64, usize),
    Corners(f64, usize),
    Blend(usize),
    Transform(TransformEach),
    Zig(f64, u32, bool),
    Rough(f64, f64, bool, u64),
    Pucker(f64),
    Twist(f64),
    Profile(usize),
    Average(AverageAxis),
    Align(AlignEdge),
    Distribute(Axis, f64),
}

pub fn show(app: &mut PhotocraftApp, ui: &mut egui::Ui) {
    // 트레이스 창은 섹션이 접혀 있어도 그린다
    trace_window(app, ui.ctx());
    section(app, ui, "VECTOR", |app, ui| {
        let mut action: Option<Action> = None;
        group(ui, "pathfinder", "Pathfinder", Icon::Svg("squares-subtract"), true, |ui| {
            ui.horizontal_wrapped(|ui| {
                for (op, label, tooltip) in PATHFINDER_OPS {
                    if pathfinder_button(ui, *op, label, tooltip).clicked() {
                        run_safe(app, label, |app| vector_ops::run_pathfinder(app, *op));
                    }
                }
            });
        });
        group(ui, "path", "Path", Icon::Svg("pen-tool"), false, |ui| path_group(app, ui, &mut action));
        group(ui, "adjust", "Adjust", Icon::Svg("spline"), false, |ui| adjust_group(app, ui, &mut action));
        group(ui, "shape", "Shape", Icon::Svg("vector-shape"), false, |ui| shape_group(app, ui, &mut action));
        group(ui, "effects", "Effects", Icon::Svg("sparkles"), false, |ui| effects_group(app, ui, &mut action));
        group(ui, "trace", "Trace", Icon::Svg("scan-line"), true, |ui| {
            ui.horizontal(|ui| {
                if super::icon_button(ui, "imagetracing", "Image trace").clicked() {
                    open_trace_window(app);
                }
            });
        });
        if let Some(a) = action {
            run_action(app, a);
        }
    });
}

/// 하위 그룹의 펼침 상태 id (테스트가 같은 id 로 펼칠 수 있게 노출)
pub(crate) fn vector_group_id(salt: &str) -> egui::Id {
    egui::Id::unique(("cat-vector", salt))
}

/// 접이식 하위 그룹: 화살표 + 14px 아이콘 + 굵은 제목. 펼침 상태는 `vector_group_id` 로 egui 메모리에 둔다.
fn group(ui: &mut egui::Ui, salt: &str, title: &str, icon: Icon, default_open: bool, body: impl FnOnce(&mut egui::Ui)) {
    let id = vector_group_id(salt);
    let mut state = egui::collapsing_header::CollapsingState::load_with_default_open(ui.ctx(), id, default_open);
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&resp);
        if resp.hovered() {
            ui.painter().rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
        }
        let color = ui.visuals().strong_text_color();
        // 접힘 ▶ / 펼침 ▼
        let c = pos2(rect.min.x + 8.0, rect.center().y);
        let tri = if state.is_open() { [c + vec2(-3.5, -2.0), c + vec2(3.5, -2.0), c + vec2(0.0, 3.0)] } else { [c + vec2(-2.0, -3.5), c + vec2(3.0, 0.0), c + vec2(-2.0, 3.5)] };
        ui.painter().add(egui::Shape::convex_polygon(tri.to_vec(), color, Stroke::NONE));
        vector_icons::paint_icon(ui, Rect::from_center_size(pos2(rect.min.x + 25.0, rect.center().y), vec2(14.0, 14.0)), icon, color);
        ui.painter().text(pos2(rect.min.x + 38.0, rect.center().y), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(13.0), color);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), title));
    if resp.clicked() {
        state.toggle(ui);
    }
    state.show_body_unindented(ui, |ui| {
        ui.add_space(2.0);
        body(ui);
    });
    ui.add_space(4.0);
}

/// 파라미터 행의 이름 (접근성 노드를 만들지 않도록 painter 로 그린다: 실행 버튼 라벨과 겹치지 않게)
fn name_label(ui: &mut egui::Ui, text: &str, tip: &str) {
    let (rect, resp) = ui.allocate_exact_size(vec2(NAME_W, 20.0), Sense::hover());
    let color = ui.visuals().weak_text_color();
    ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(12.0), color);
    resp.on_hover_text(tip);
}

/// 파라미터 행: [아이콘] [이름] [값 위젯들] [▶ 실행]. 한 그룹의 모든 행이 같은 Grid 안에 있어야 열이 맞는다.
fn param_row(ui: &mut egui::Ui, icon: Icon, name: &str, tip: &str, params: impl FnOnce(&mut egui::Ui)) -> bool {
    let (rect, _) = ui.allocate_exact_size(vec2(ROW_ICON, 20.0), Sense::hover());
    let fg = ui.visuals().widgets.inactive.fg_stroke.color;
    vector_icons::paint_icon(ui, Rect::from_center_size(rect.center(), vec2(ROW_ICON, ROW_ICON)), icon, fg);
    name_label(ui, name, tip);
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
        // 값 열 너비를 고정해 그룹이 달라도 실행 버튼 열이 같은 x 에 선다
        ui.set_min_width(PARAM_W);
        params(ui);
    });
    let clicked = vector_icons::square_button(ui, Icon::Svg("play"), BUTTON, false, name, &format!("Apply — {tip}")).clicked();
    ui.end_row();
    clicked
}

fn param_grid(ui: &mut egui::Ui, id: &str, add: impl FnOnce(&mut egui::Ui)) {
    egui::Grid::new(id).num_columns(4).spacing(vec2(6.0, 6.0)).min_col_width(0.0).show(ui, add);
}

/// 한 줄 (값 위젯 가로 배치)
fn line(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        add(ui);
    });
}

/// 고정 너비 숫자칸
fn field<N: egui::emath::Numeric>(ui: &mut egui::Ui, value: &mut N, speed: f64, range: std::ops::RangeInclusive<N>, suffix: &str, tip: &str) {
    ui.add_sized([FIELD_W, 20.0], egui::DragValue::new(value).speed(speed).range(range).suffix(suffix)).on_hover_text(tip);
}

/// 아이콘 토글 묶음 (하나만 선택). 값이 바뀌면 true.
fn segmented<T: Copy + PartialEq>(ui: &mut egui::Ui, value: &mut T, items: &[(T, Icon, &str, &str)], per_line: usize) -> bool {
    let mut changed = false;
    for chunk in items.chunks(per_line.max(1)) {
        line(ui, |ui| {
            for (v, icon, label, tip) in chunk {
                if vector_icons::square_button(ui, *icon, SEG, *value == *v, label, tip).clicked() && *value != *v {
                    *value = *v;
                    changed = true;
                }
            }
        });
    }
    changed
}

/// 파라미터 없는 즉시 실행 아이콘 버튼
fn quick(ui: &mut egui::Ui, icon: Icon, label: &str, desc: &str) -> bool {
    vector_icons::square_button(ui, icon, BUTTON, false, label, &format!("{label} — {desc}")).clicked()
}

/// Path 그룹: 선택한 셰이프의 패스를 고치는 기능들
fn path_group(app: &mut PhotocraftApp, ui: &mut egui::Ui, action: &mut Option<Action>) {
    ui.horizontal_wrapped(|ui| {
        if quick(ui, Icon::Svg("brush-cleaning"), "Clean Up", "겹친 정점·일직선 위 정점·짧은 핸들을 정리하고 거의 닫힌 패스를 닫는다") {
            if let Some(r) = run_safe(app, "Clean Up", path_tools::run_clean_up) {
                notify(app, format!("Clean Up: 겹침 {} · 일직선 {} · 핸들 {} · 닫음 {}", r.merged, r.collinear, r.handles, r.closed));
            }
        }
        if quick(ui, Icon::Svg("pen-add-anchor"), "Add Anchor Points", "모든 세그먼트 중간에 정점을 추가한다 (모양 불변)") {
            if let Some(n) = run_safe(app, "Add Anchor Points", path_tools::run_add_anchor_points) {
                notify(app, format!("Add Anchor Points: 레이어 {n}개"));
            }
        }
        if quick(ui, Icon::Glyph(Glyph::ClosePath), "Close Path", "열린 서브패스를 직선으로 닫는다") {
            if let Some(n) = run_safe(app, "Close Path", path_tools::run_close_paths) {
                notify(app, format!("Close Path: {n}개"));
            }
        }
        if quick(ui, Icon::Svg("ellipse-dashed"), "Split Dashes", "대시 스트로크를 대시마다 독립된 열린 패스(실선)로 나눈다") {
            if let Some(n) = run_safe(app, "Split Dashes", path_tools::run_split_dashes) {
                notify(app, format!("Split Dashes: 조각 {n}개"));
            }
        }
        for (glyph, axis, label, desc) in [
            (Glyph::AverageH, AverageAxis::Horizontal, "Average Horizontal", "Direct Selection 으로 고른 정점을 같은 가로선(평균 y)에 모은다"),
            (Glyph::AverageV, AverageAxis::Vertical, "Average Vertical", "Direct Selection 으로 고른 정점을 같은 세로선(평균 x)에 모은다"),
            (Glyph::AverageBoth, AverageAxis::Both, "Average Both", "Direct Selection 으로 고른 정점을 평균 위치 한 점에 모은다"),
        ] {
            if quick(ui, Icon::Glyph(glyph), label, desc) {
                *action = Some(Action::Average(axis));
            }
        }
    });
    ui.add_space(2.0);
    param_grid(ui, "cat-vector-path-grid", |ui| {
        let v = &mut app.cat.vector;
        if param_row(ui, Icon::Svg("link"), "Join", "선택한 셰이프의 열린 끝점을 잇는다. 이을 게 없고 열린 패스가 둘이면 직선으로 연결, 하나면 닫는다. 여러 레이어는 맨 위 레이어로 합친다", |ui| {
            line(ui, |ui| field(ui, &mut v.join_gap, 0.1, 0.0..=100.0, " px", "이 거리 안의 열린 끝점끼리 잇는다"));
        }) {
            *action = Some(Action::Join(v.join_gap));
        }
        if param_row(ui, Icon::Svg("arrow-left-right"), "Extend", "열린 서브패스 양끝을 직선으로 연장한다", |ui| {
            line(ui, |ui| field(ui, &mut v.extend, 0.5, -1000.0..=1000.0, " px", "열린 패스 양끝을 연장할 길이 (음수면 줄임)"));
        }) {
            *action = Some(Action::Extend(v.extend));
        }
    });
}

/// Adjust 그룹: Simplify · Smooth · Offset path
fn adjust_group(app: &mut PhotocraftApp, ui: &mut egui::Ui, action: &mut Option<Action>) {
    param_grid(ui, "cat-vector-adjust-grid", |ui| {
        let v = &mut app.cat.vector;
        if param_row(ui, Icon::Svg("spline"), "Simplify", "기준점을 줄여 단순하게 만든다", |ui| {
            line(ui, |ui| field(ui, &mut v.simplify_level, 0.5, 0.0..=100.0, "", "0 = 기준점 최소, 100 = 원본에 가깝게 (50 = 1px 허용 오차)"));
        }) {
            *action = Some(Action::Simplify(v.simplify_level));
        }
        if param_row(ui, Icon::Svg("pen-curvature"), "Smooth", "꺾인 곳을 부드러운 곡선으로 만든다", |ui| {
            line(ui, |ui| field(ui, &mut v.smooth_level, 0.5, 0.0..=100.0, "", "0 = 거의 그대로, 100 = 가장 부드럽게"));
        }) {
            *action = Some(Action::Smooth(v.smooth_level));
        }
        if param_row(ui, Icon::Glyph(Glyph::Offset), "Offset path", "선택한 패스를 바깥(+)/안쪽(-)으로 일정 거리만큼 넓힌다", |ui| {
            line(ui, |ui| field(ui, &mut v.offset, 0.5, -500.0..=500.0, " px", "오프셋 거리 (음수면 안쪽)"));
            line(ui, |ui| {
                let join = OFFSET_JOINS.get(v.offset_join).map_or("Miter", |(n, _)| *n);
                craft_ui::ComboBox::from_id_salt("cat-offset-join").selected_text(join).width(FIELD_W + 10.0).show_ui(ui, |ui| {
                    for (i, (name, _)) in OFFSET_JOINS.iter().enumerate() {
                        ui.selectable_value(&mut v.offset_join, i, *name);
                    }
                });
            });
        }) {
            *action = Some(Action::Offset(v.offset, v.offset_join));
        }
    });
}

/// Shape 그룹: Divide Below · Corners · Blend · Transform Each · Align to Key · Distribute
fn shape_group(app: &mut PhotocraftApp, ui: &mut egui::Ui, action: &mut Option<Action>) {
    ui.horizontal_wrapped(|ui| {
        if quick(ui, Icon::Svg("slice-knife"), "Divide Below", "맨 위 선택 셰이프를 칼로 삼아 아래 선택 셰이프들을 안/밖 조각으로 나눈다 (칼은 삭제)") {
            if let Some(ids) = run_safe(app, "Divide Below", shape_tools::run_divide_below) {
                notify(app, format!("Divide Below: 조각 {}개", ids.len()));
            }
        }
    });
    ui.add_space(2.0);
    param_grid(ui, "cat-vector-shape-grid", |ui| {
        let v = &mut app.cat.vector;
        if param_row(ui, Icon::Glyph(Glyph::CornerRound), "Corners", "Direct Selection 으로 고른 정점이 있으면 그 모서리만, 없으면 선택한 셰이프의 모든 모서리를 깎는다", |ui| {
            line(ui, |ui| field(ui, &mut v.corner_radius, 0.5, 0.0..=2000.0, " px", "모서리 반경"));
            let items = [
                (0, Icon::Glyph(Glyph::CornerRound), "Corner Round", "Round — 둥글게"),
                (1, Icon::Glyph(Glyph::CornerInverted), "Corner Inverted", "Inverted — 안으로 파인 둥근 모서리"),
                (2, Icon::Glyph(Glyph::CornerChamfer), "Corner Chamfer", "Chamfer — 사선으로 깎기"),
            ];
            segmented(ui, &mut v.corner_kind, &items, 3);
        }) {
            *action = Some(Action::Corners(v.corner_radius, v.corner_kind));
        }
        if param_row(ui, Icon::Svg("blend"), "Blend", "선택한 두 셰이프(아래→위) 사이에 패스·색을 보간한 셰이프를 만들어 Blend 그룹으로 묶는다", |ui| {
            line(ui, |ui| field(ui, &mut v.blend_steps, 0.2, 1..=256, " 단계", "두 셰이프 사이에 만들 중간 셰이프 수"));
        }) {
            *action = Some(Action::Blend(v.blend_steps));
        }
    });
    ui.add_space(4.0);
    transform_each(app, ui, action);
    ui.add_space(4.0);
    let sub = |ui: &mut egui::Ui, text: &str| {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
        ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, text, egui::FontId::proportional(12.0), ui.visuals().weak_text_color());
    };
    sub(ui, "Align to Key");
    ui.horizontal_wrapped(|ui| {
        for (name, edge, desc) in [
            ("align-edge-left", AlignEdge::Left, "활성 레이어 기준 왼쪽 정렬"),
            ("align-edge-hcenter", AlignEdge::HCenter, "활성 레이어 기준 가로 가운데 정렬"),
            ("align-edge-right", AlignEdge::Right, "활성 레이어 기준 오른쪽 정렬"),
            ("align-edge-top", AlignEdge::Top, "활성 레이어 기준 위쪽 정렬"),
            ("align-edge-vcenter", AlignEdge::VCenter, "활성 레이어 기준 세로 가운데 정렬"),
            ("align-edge-bottom", AlignEdge::Bottom, "활성 레이어 기준 아래쪽 정렬"),
        ] {
            if quick(ui, Icon::Svg(name), "Align to Key", desc) {
                *action = Some(Action::Align(edge));
            }
        }
    });
    ui.add_space(2.0);
    sub(ui, "Distribute");
    ui.horizontal(|ui| {
        let gap = &mut app.cat.vector.distribute_gap;
        ui.add_sized([FIELD_W + 8.0, BUTTON], egui::DragValue::new(gap).speed(0.5).range(-10000.0..=10000.0).suffix(" px")).on_hover_text("레이어 사이 간격");
        for (name, axis, desc) in [
            ("distribute-horizontal", Axis::Horizontal, "왼쪽 레이어를 고정하고 가로 간격을 맞춘다"),
            ("distribute-vertical", Axis::Vertical, "위쪽 레이어를 고정하고 세로 간격을 맞춘다"),
        ] {
            if quick(ui, Icon::Svg(name), "Distribute Spacing", desc) {
                *action = Some(Action::Distribute(axis, *gap));
            }
        }
    });
}

/// Transform Each: 아이콘이 앞선 필드 3행 + 기준점 토글 + 실행
fn transform_each(app: &mut PhotocraftApp, ui: &mut egui::Ui, action: &mut Option<Action>) {
    let t = &mut app.cat.vector.transform_each;
    let tip = "선택한 셰이프마다 기준점 둘레로 크기·회전(시계 방향이 +)·이동을 적용한다";
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(ROW_ICON, 20.0), Sense::hover());
        vector_icons::paint_icon(ui, Rect::from_center_size(rect.center(), vec2(ROW_ICON, ROW_ICON)), Icon::Svg("scaling"), ui.visuals().widgets.inactive.fg_stroke.color);
        name_label(ui, "Transform Each", tip);
    });
    let field_row = |ui: &mut egui::Ui, icon: &'static str, tip: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
        let (rect, resp) = ui.allocate_exact_size(vec2(ROW_ICON, 20.0), Sense::hover());
        vector_icons::paint_icon(ui, Rect::from_center_size(rect.center(), vec2(ROW_ICON, ROW_ICON)), Icon::Svg(icon), ui.visuals().widgets.inactive.fg_stroke.color);
        resp.on_hover_text(tip);
        add(ui);
        ui.end_row();
    };
    egui::Grid::new("cat-vector-transform-each").num_columns(3).spacing(vec2(6.0, 4.0)).min_col_width(0.0).show(ui, |ui| {
        field_row(ui, "scaling", "크기 X / Y", &mut |ui| {
            field(ui, &mut t.scale_x_pct, 0.5, -1000.0..=1000.0, " %", "가로 크기 (%)");
            field(ui, &mut t.scale_y_pct, 0.5, -1000.0..=1000.0, " %", "세로 크기 (%)");
        });
        field_row(ui, "rotate-cw", "회전 · 복제 수", &mut |ui| {
            field(ui, &mut t.rotate_deg, 0.5, -3600.0..=3600.0, " °", "양수 = 화면에서 시계 방향");
            field(ui, &mut t.copies, 0.2, 0..=500, " 개", "0 = 제자리 변형, N = 변형을 누적한 복제 N개 (원형·선형 배열)");
        });
        field_row(ui, "move", "이동 X / Y", &mut |ui| {
            field(ui, &mut t.move_x, 0.5, -10000.0..=10000.0, " px", "가로 이동");
            field(ui, &mut t.move_y, 0.5, -10000.0..=10000.0, " px", "세로 이동");
        });
    });
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let items = [
            (Origin::EachCenter, Icon::Glyph(Glyph::OriginEach), "Origin Each", "Each — 레이어마다 자기 중심"),
            (Origin::SelectionCenter, Icon::Glyph(Glyph::OriginSelection), "Origin Selection", "Selection — 선택한 모든 셰이프의 합친 중심"),
        ];
        segmented(ui, &mut t.origin, &items, 2);
        // 다른 그룹의 실행 버튼과 같은 x 에 서도록 파라미터 행 전체 너비에 맞춘다
        let grid_w = ROW_ICON + NAME_W + PARAM_W + BUTTON + 18.0;
        ui.add_space((grid_w - (SEG * 2.0 + 4.0) - BUTTON - 4.0).max(0.0));
        if vector_icons::square_button(ui, Icon::Svg("play"), BUTTON, false, "Transform Each", &format!("Apply — {tip}")).clicked() {
            *action = Some(Action::Transform(*t));
        }
    });
}

/// Effects 그룹: Zig Zag · Roughen · Pucker & Bloat · Twist · Width Profile · Recognize Shape
fn effects_group(app: &mut PhotocraftApp, ui: &mut egui::Ui, action: &mut Option<Action>) {
    ui.horizontal_wrapped(|ui| {
        if quick(ui, Icon::Svg("wand-sparkles"), "Recognize Shape", "손으로 그린 패스를 사각형·타원·정다각형·선으로 바꾼다 (채우기·스트로크 유지)") {
            if let Some(n) = run_safe(app, "Recognize Shape", path_effects::run_recognize) {
                notify(app, format!("Recognize Shape: 레이어 {n}개"));
            }
        }
    });
    ui.add_space(2.0);
    param_grid(ui, "cat-vector-effects-grid", |ui| {
        let v = &mut app.cat.vector;
        if param_row(ui, Icon::Glyph(Glyph::ZigZag), "Zig Zag", "선택한 셰이프의 패스에 지그재그를 적용한다", |ui| {
            line(ui, |ui| field(ui, &mut v.zig_size, 0.2, 0.1..=500.0, " px", "굴곡 크기 (경로에서 한쪽으로 밀리는 거리)"));
            line(ui, |ui| {
                field(ui, &mut v.zig_ridges, 0.1, 1..=path_effects::MAX_RIDGES, "/seg", "세그먼트당 굴곡 수");
                smooth_toggle(ui, &mut v.zig_smooth);
            });
        }) {
            *action = Some(Action::Zig(v.zig_size, v.zig_ridges, v.zig_smooth));
        }
        if param_row(ui, Icon::Glyph(Glyph::Roughen), "Roughen", "선택한 셰이프의 패스를 거칠게 흔든다 (시드로 결정적)", |ui| {
            line(ui, |ui| field(ui, &mut v.rough_size, 0.2, 0.1..=500.0, " px", "점을 흔드는 최대 거리"));
            line(ui, |ui| {
                ui.add_sized([FIELD_W, 20.0], egui::DragValue::new(&mut v.rough_detail).speed(0.2).range(0.5..=200.0).max_decimals(0).suffix("/100")).on_hover_text("디테일: 100px 길이당 점 개수");
                smooth_toggle(ui, &mut v.rough_smooth);
            });
            line(ui, |ui| {
                ui.add_sized([FIELD_W, 20.0], egui::DragValue::new(&mut v.rough_seed).speed(1.0).prefix("seed ")).on_hover_text("시드: 같은 시드면 같은 결과");
            });
        }) {
            *action = Some(Action::Rough(v.rough_size, v.rough_detail, v.rough_smooth, v.rough_seed));
        }
        if param_row(ui, Icon::Glyph(Glyph::PuckerBloat), "Pucker & Bloat", "정점은 두고 핸들을 중심에서 멀리(Bloat)/가까이(Pucker) 옮긴다", |ui| {
            line(ui, |ui| field(ui, &mut v.pucker_pct, 1.0, -200.0..=200.0, " %", "음수 = Pucker(안으로 오목), 양수 = Bloat(밖으로 볼록)"));
        }) {
            *action = Some(Action::Pucker(v.pucker_pct));
        }
        if param_row(ui, Icon::Glyph(Glyph::Twist), "Twist", "선택한 셰이프를 중심 둘레로 비틀어 소용돌이 모양으로 만든다", |ui| {
            line(ui, |ui| field(ui, &mut v.twist_deg, 0.5, -3600.0..=3600.0, " °", "중심에서 가장 먼 점이 도는 각도 (가까울수록 덜 돈다)"));
        }) {
            *action = Some(Action::Twist(v.twist_deg));
        }
        if param_row(ui, Icon::Glyph(Glyph::WidthBulge), "Width Profile", "스트로크를 폭 프로필이 적용된 채우기 셰이프로 바꾼다 (Outline Stroke 와 같은 규칙)", |ui| {
            let items = [
                (0, Icon::Glyph(Glyph::WidthUniform), "Width Uniform", "Uniform — 균일"),
                (1, Icon::Glyph(Glyph::WidthTaperBoth), "Width Taper Both", "Taper Both — 양끝이 뾰족"),
                (2, Icon::Glyph(Glyph::WidthTaperStart), "Width Taper Start", "Taper Start — 시작이 뾰족"),
                (3, Icon::Glyph(Glyph::WidthTaperEnd), "Width Taper End", "Taper End — 끝이 뾰족"),
                (4, Icon::Glyph(Glyph::WidthBulge), "Width Bulge", "Bulge — 가운데가 볼록"),
            ];
            segmented(ui, &mut v.width_profile, &items, 3);
        }) {
            *action = Some(Action::Profile(v.width_profile));
        }
    });
}

/// 부드럽게 토글 (켜면 물결, 끄면 뾰족한 모서리)
fn smooth_toggle(ui: &mut egui::Ui, on: &mut bool) {
    if vector_icons::square_button(ui, Icon::Glyph(Glyph::Wave), SEG, *on, "Smooth", "Smooth — 켜면 물결(곡선), 끄면 뾰족한 모서리").clicked() {
        *on = !*on;
    }
}

fn run_action(app: &mut PhotocraftApp, action: Action) {
    match action {
        Action::Join(g) => {
            run_safe(app, "Join", |app| path_tools::run_join(app, g));
        }
        Action::Extend(len) => {
            if let Some(n) = run_safe(app, "Extend", |app| path_tools::run_extend(app, len)) {
                notify(app, format!("Extend: {n}개"));
            }
        }
        Action::Simplify(level) => {
            run_safe(app, "Simplify", |app| vector_ops::run_simplify(app, level));
        }
        Action::Smooth(level) => {
            run_safe(app, "Smooth", |app| vector_ops::run_smooth(app, level));
        }
        Action::Offset(d, j) => {
            let join = OFFSET_JOINS.get(j).map_or(vectorcraft_pathops::Join::Miter, |(_, j)| *j);
            run_safe(app, "Offset path", |app| vector_ops::run_offset(app, d, join));
        }
        Action::Corners(r, k) => {
            let kind = CORNER_KINDS.get(k).map_or(CornerKind::Round, |(_, k)| *k);
            if let Some(n) = run_safe(app, "Corners", |app| shape_tools::run_corners(app, r, kind)) {
                notify(app, format!("Corners: 모서리 {n}개"));
            }
        }
        Action::Blend(n) => {
            if run_safe(app, "Blend", |app| shape_tools::run_blend(app, n)).is_some() {
                notify(app, format!("Blend: {n}단계"));
            }
        }
        Action::Transform(t) => {
            if let Some(ids) = run_safe(app, "Transform Each", |app| shape_tools::run_transform_each(app, t)) {
                notify(app, format!("Transform Each: 레이어 {}개", ids.len()));
            }
        }
        Action::Zig(size, ridges, smooth) => {
            if let Some(n) = run_safe(app, "Zig Zag", |app| path_effects::run_zig_zag(app, size, ridges, smooth)) {
                notify(app, format!("Zig Zag: 레이어 {n}개"));
            }
        }
        Action::Rough(size, detail, smooth, seed) => {
            if let Some(n) = run_safe(app, "Roughen", |app| path_effects::run_roughen(app, size, detail, smooth, seed)) {
                notify(app, format!("Roughen: 레이어 {n}개"));
            }
        }
        Action::Pucker(pct) => {
            if let Some(n) = run_safe(app, "Pucker & Bloat", |app| path_effects::run_pucker_bloat(app, pct)) {
                notify(app, format!("Pucker & Bloat: 레이어 {n}개"));
            }
        }
        Action::Twist(deg) => {
            if let Some(n) = run_safe(app, "Twist", |app| path_effects::run_twist(app, deg)) {
                notify(app, format!("Twist: 레이어 {n}개"));
            }
        }
        Action::Profile(i) => {
            if let Some(p) = WIDTH_PROFILES.get(i).map(|(p, _)| *p)
                && let Some(ids) = run_safe(app, "Width Profile", |app| path_effects::run_width_profile(app, p))
            {
                notify(app, format!("Width Profile: 셰이프 {}개", ids.len()));
            }
        }
        Action::Average(axis) => {
            run_safe(app, "Average", |app| path_tools::run_average(app, axis));
        }
        Action::Align(edge) => {
            run_safe(app, "Align to Key", |app| shape_tools::run_align_to_key(app, edge));
        }
        Action::Distribute(axis, gap) => {
            run_safe(app, "Distribute Spacing", |app| shape_tools::run_distribute_spacing(app, axis, gap));
        }
    }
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
