//! VECTOR 섹션 전용 아이콘: SVG 가 없는 기능은 20 단위 상자에 egui painter 로 그린다 (선 두께 1.5).
//! 정사각 아이콘 버튼도 여기서 만든다 (Pathfinder 버튼과 같은 모양).

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use egui::{Color32, Painter, Pos2, Rect, Sense, Shape, Stroke, pos2, vec2};

/// painter 로 그리는 글리프
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Glyph {
    ClosePath,
    AverageH,
    AverageV,
    AverageBoth,
    Offset,
    CornerRound,
    CornerInverted,
    CornerChamfer,
    ZigZag,
    Wave,
    Roughen,
    PuckerBloat,
    Twist,
    WidthUniform,
    WidthTaperBoth,
    WidthTaperStart,
    WidthTaperEnd,
    WidthBulge,
    OriginEach,
    OriginSelection,
}

/// 버튼·행 머리에 쓰는 아이콘: 내장 SVG 이름 또는 painter 글리프
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    Svg(&'static str),
    Glyph(Glyph),
}

/// `rect` 에 아이콘을 `fg` 색으로 그린다 (SVG 도 같은 색으로 틴트해 라이트/다크에서 글리프와 맞춘다)
pub fn paint_icon(ui: &egui::Ui, rect: Rect, icon: Icon, fg: Color32) {
    match icon {
        Icon::Svg(name) => crate::icons::paint(ui, rect, name, rect.width().min(rect.height()), fg),
        Icon::Glyph(g) => paint_glyph(ui.painter(), rect, g, fg),
    }
}

/// 정사각 아이콘 버튼. `selected` 면 토글 켜짐 모양. `label` 은 접근성 라벨, `tooltip` 은 호버 설명.
pub fn square_button(ui: &mut egui::Ui, icon: Icon, size: f32, selected: bool, label: &str, tooltip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(vec2(size, size), Sense::click());
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&resp);
        let (fill, stroke, fg) = if selected {
            let sel = ui.visuals().selection;
            (sel.bg_fill, sel.stroke, sel.stroke.color)
        } else {
            (visuals.bg_fill, visuals.bg_stroke, visuals.fg_stroke.color)
        };
        ui.painter().rect(rect, visuals.corner_radius, fill, stroke, egui::StrokeKind::Inside);
        // 30px 버튼이면 20px 상자 (Pathfinder 와 같은 여백)
        paint_icon(ui, rect.shrink((size / 6.0).round()), icon, fg);
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), label));
    resp.on_hover_text(tooltip)
}

/// 20 단위 상자 좌표계로 그리는 펜
struct Pen<'a> {
    p: &'a Painter,
    o: Pos2,
    u: f32,
    fg: Color32,
}

type Pt = (f32, f32);

impl Pen<'_> {
    fn pt(&self, (x, y): Pt) -> Pos2 {
        pos2(self.o.x + x * self.u, self.o.y + y * self.u)
    }
    fn stroke(&self, color: Color32) -> Stroke {
        Stroke::new(1.5 * self.u, color)
    }
    fn line(&self, pts: &[Pt], color: Color32) {
        self.p.add(Shape::line(pts.iter().map(|&q| self.pt(q)).collect(), self.stroke(color)));
    }
    fn closed(&self, pts: &[Pt], color: Color32) {
        self.p.add(Shape::closed_line(pts.iter().map(|&q| self.pt(q)).collect(), self.stroke(color)));
    }
    fn dot(&self, q: Pt, r: f32, color: Color32) {
        self.p.circle_filled(self.pt(q), r * self.u, color);
    }
    fn fill(&self, pts: &[Pt]) {
        self.p.add(Shape::convex_polygon(pts.iter().map(|&q| self.pt(q)).collect(), self.fg, Stroke::NONE));
    }
    fn rect(&self, a: Pt, b: Pt, color: Color32) {
        let r = Rect::from_min_max(self.pt(a), self.pt(b));
        self.p.rect_stroke(r, 0.0, self.stroke(color), egui::StrokeKind::Middle);
    }
}

fn arc(cx: f32, cy: f32, r: f32, t0: f32, t1: f32) -> Vec<Pt> {
    (0..=10).map(|i| t0 + (t1 - t0) * i as f32 / 10.0).map(|t| (cx + r * t.cos(), cy + r * t.sin())).collect()
}

pub fn paint_glyph(p: &Painter, rect: Rect, g: Glyph, fg: Color32) {
    let size = rect.width().min(rect.height());
    let pen = Pen { p, o: rect.center() - vec2(size, size) / 2.0, u: size / 20.0, fg };
    let dim = fg.gamma_multiply(0.45);
    match g {
        Glyph::ClosePath => {
            // 세 변은 실선, 끊긴 왼쪽 변은 점선으로 "닫는다"를 보인다
            pen.line(&[(4.0, 5.0), (16.0, 5.0), (16.0, 15.0), (4.0, 15.0)], fg);
            pen.dot((4.0, 5.0), 1.8, fg);
            pen.dot((4.0, 15.0), 1.8, fg);
            pen.line(&[(4.0, 7.5), (4.0, 9.0)], dim);
            pen.line(&[(4.0, 11.0), (4.0, 12.5)], dim);
        }
        Glyph::AverageH | Glyph::AverageV => {
            // 흩어진 점(흐림) → 한 직선 위로 모인 점
            let horizontal = g == Glyph::AverageH;
            let at = |along: f32, across: f32| if horizontal { (along, across) } else { (across, along) };
            pen.line(&[at(1.5, 10.0), at(18.5, 10.0)], fg);
            for (along, across) in [(3.5, 4.0), (8.0, 16.5), (12.5, 5.5), (16.5, 14.5)] {
                pen.line(&[at(along, across), at(along, 10.0)], dim);
                pen.dot(at(along, across), 1.4, dim);
                pen.dot(at(along, 10.0), 1.9, fg);
            }
        }
        Glyph::AverageBoth => {
            for q in [(3.0, 4.0), (16.5, 3.5), (4.0, 16.5), (17.0, 15.0)] {
                pen.line(&[q, (10.0, 10.0)], dim);
                pen.dot(q, 1.4, dim);
            }
            pen.dot((10.0, 10.0), 2.6, fg);
        }
        Glyph::Offset => {
            pen.rect((6.0, 6.0), (14.0, 14.0), fg);
            pen.rect((2.0, 2.0), (18.0, 18.0), dim);
        }
        Glyph::CornerRound | Glyph::CornerInverted | Glyph::CornerChamfer => {
            let r = 8.0;
            let mut pts = vec![(4.0, 17.0)];
            match g {
                Glyph::CornerRound => pts.extend(arc(4.0 + r, 4.0 + r, r, PI, PI + FRAC_PI_2)),
                Glyph::CornerInverted => pts.extend(arc(4.0, 4.0, r, FRAC_PI_2, 0.0)),
                _ => pts.extend([(4.0, 4.0 + r), (4.0 + r, 4.0)]),
            }
            pts.push((17.0, 4.0));
            pen.line(&pts, fg);
            // 깎기 전 모서리 위치
            pen.dot((4.0, 4.0), 1.4, dim);
        }
        Glyph::ZigZag => pen.line(&[(2.0, 13.0), (5.5, 6.5), (9.0, 13.5), (12.5, 6.5), (16.0, 13.5), (18.0, 10.0)], fg),
        Glyph::Wave => {
            let pts: Vec<Pt> = (0..=24).map(|i| i as f32 / 24.0).map(|t| (2.0 + 16.0 * t, 10.0 - 4.5 * (t * 2.0 * TAU).sin())).collect();
            pen.line(&pts, fg);
        }
        Glyph::Roughen => pen.line(&[(2.0, 12.0), (4.0, 8.0), (6.5, 13.5), (8.5, 7.0), (11.0, 12.5), (13.0, 6.0), (15.5, 11.5), (18.0, 8.0)], fg),
        Glyph::PuckerBloat => {
            // 원본 원(흐림) 안쪽으로 오목해진 별
            let circle: Vec<Pt> = (0..24).map(|i| i as f32 / 24.0 * TAU).map(|t| (10.0 + 8.0 * t.cos(), 10.0 + 8.0 * t.sin())).collect();
            pen.closed(&circle, dim);
            let star: Vec<Pt> = (0..32).map(|i| i as f32 / 32.0 * TAU).map(|t| (10.0 + 8.0 * t.cos().powi(3), 10.0 + 8.0 * t.sin().powi(3))).collect();
            pen.closed(&star, fg);
        }
        Glyph::Twist => {
            let pts: Vec<Pt> = (0..=28)
                .map(|i| i as f32 / 28.0)
                .map(|t| {
                    let (a, r) = (t * 2.4 * TAU, 1.0 + t * 8.5);
                    (10.0 + r * a.cos(), 10.0 + r * a.sin())
                })
                .collect();
            pen.line(&pts, fg);
        }
        Glyph::WidthUniform => pen.fill(&[(2.0, 7.5), (18.0, 7.5), (18.0, 12.5), (2.0, 12.5)]),
        Glyph::WidthTaperBoth => pen.fill(&[(2.0, 10.0), (10.0, 5.0), (18.0, 10.0), (10.0, 15.0)]),
        Glyph::WidthTaperStart => pen.fill(&[(2.0, 10.0), (18.0, 5.0), (18.0, 15.0)]),
        Glyph::WidthTaperEnd => pen.fill(&[(2.0, 5.0), (18.0, 10.0), (2.0, 15.0)]),
        Glyph::WidthBulge => {
            // 끝은 얇고 가운데가 둥글게 부푼 모양: 위쪽 변을 따라갔다가 아래쪽 변으로 돌아온다
            let half = |t: f32| 1.5 + 5.0 * (t * PI).sin();
            let ts: Vec<f32> = (0..=12).map(|i| i as f32 / 12.0).collect();
            let upper = ts.iter().map(|&t| (2.0 + 16.0 * t, 10.0 - half(t)));
            let lower = ts.iter().rev().map(|&t| (2.0 + 16.0 * t, 10.0 + half(t)));
            let all: Vec<Pt> = upper.chain(lower).collect();
            pen.fill(&all);
        }
        Glyph::OriginEach => {
            // 셰이프마다 자기 중심점
            for (x, y) in [(2.5, 3.0), (11.5, 10.5)] {
                pen.rect((x, y), (x + 6.0, y + 6.5), dim);
                pen.dot((x + 3.0, y + 3.25), 1.5, fg);
            }
        }
        Glyph::OriginSelection => {
            // 선택 전체를 감싼 상자의 한가운데 한 점
            pen.rect((2.0, 3.0), (18.0, 17.0), dim);
            pen.rect((4.0, 5.0), (9.0, 10.0), dim);
            pen.rect((11.0, 10.0), (16.0, 15.0), dim);
            pen.dot((10.0, 10.0), 2.0, fg);
        }
    }
}
