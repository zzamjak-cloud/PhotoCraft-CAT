//! CAT 기능을 `cat.*` 명령으로 노출한다: 컨트롤 채널의 `engine.execute` / MCP `command_run` 이
//! `menus::invoke` 를 거쳐 [`invoke`] 로 온다. 목록은 [`list`] 가 `engine.commands` 뒤에 붙인다.
//!
//! 파일을 읽고 쓰는 명령은 [`McpSettings`] 의 허용 폴더 안에서만 동작한다. 경로는 절대 경로.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use vectorcraft_geom::shapes::CornerKind;
use vectorcraft_pathops::{Join, PathfinderOp};

use super::{McpSettings, resolve_under};
use crate::PhotocraftApp;
use crate::cat::features::add_guide::{self, EdgeDirection};
use crate::cat::features::export_selected_layers::LayerFileType;
use crate::cat::features::export_speed_save::SpeedFormat;
use crate::cat::features::image_trace::TraceSettings;
use crate::cat::features::import_files::ImportKind;
use crate::cat::features::nine_slice_resize::NineSliceParams;
use crate::cat::features::path_effects::{self, WidthProfile};
use crate::cat::features::path_tools::{self, AverageAxis};
use crate::cat::features::renamer_layers::RenameType;
use crate::cat::features::shape_tools::{self, AlignEdge, Axis, Origin, TransformEach};
use crate::cat::features::size_presets::Size;
use crate::cat::features::{
    app_icon_maker, apply_grid_layout, clean_psd, clear_empty_layers, clear_hidden_effects, export_market_screenshot, export_selected_and_link,
    export_selected_layers, export_speed_save, image_trace, import_files, knife, nine_slice_resize, outline_stroke, patch_maker, renamer_layers,
    shape_builder, sorting_layer, split_to_layers, svg_to_shape_layer, vector_ops,
};
use crate::cat::lib::{CatResult, doc};

/// (id, 라벨, 파라미터 설명). 설명은 에이전트가 읽는다.
pub const COMMANDS: &[(&str, &str, &str)] = &[
    ("cat.export.speedSave", "CAT: Speed Save", r#"{"format":"png|jpg|gif","folder"?:path} saves the document next to its file (or into folder when it is unsaved)"#),
    ("cat.export.selectedLayers", "CAT: Export Selected Layers", r#"{"type":"png|psd","folder":path,"keepDocSize"?:bool} one file per selected layer"#),
    ("cat.export.selectedAndLink", "CAT: Export Selected Layers as Linked PSD", r#"{"folder":path,"keepDocSize"?:bool}"#),
    ("cat.export.marketScreenshot", "CAT: Export Market Screenshots", r#"{"folder"?:path} one JPG per country-code layer"#),
    ("cat.export.appIcons", "CAT: App Icon Maker", r#"{"folder":path}"#),
    ("cat.export.cleanPsd", "CAT: Clean PSD", r#"{"allowUnsaved"?:bool} rebuilds the saved document at its own path and closes it; true also proceeds with unsaved changes"#),
    ("cat.import.files", "CAT: Import Files as Linked Layers", r#"{"kind":"psd|png","folder":path,"width":u32,"height":u32} into a new document"#),
    ("cat.import.svg", "CAT: SVG to Shape Layers", r#"{"path":path}"#),
    ("cat.layers.arrangeGrid", "CAT: Arrange Selected Layers in Grid", r#"{"cellWidth":u32,"cellHeight":u32,"columns":u32}"#),
    (
        "cat.layers.rename",
        "CAT: Rename Selected Layers",
        r#"{"type":"prefix|suffix|rename|replace|number|reverseNumber|remove","text"?:string,"replace"?:string,"digits"?:1..6}"#,
    ),
    ("cat.layers.sortAll", "CAT: Sort All Layers by Name", "{}"),
    ("cat.layers.sortSelected", "CAT: Sort Selected Layers by Name", "{}"),
    ("cat.layers.clearEmpty", "CAT: Clear Empty Layers", "{}"),
    ("cat.layers.clearHiddenEffects", "CAT: Clear Hidden Effects", "{}"),
    ("cat.layers.splitToLayers", "CAT: Split Active Layer into Layers by Region", "{}"),
    ("cat.guides.addAll", "CAT: Add Grid Guides", r#"{"rows":u32,"cols":u32,"numbers"?:bool}"#),
    ("cat.guides.addFromEdge", "CAT: Add Guide from Edge", r#"{"edge":"top|bottom|left|right","value":px,"layerBound"?:bool}"#),
    ("cat.guides.clear", "CAT: Clear Guides", "{}"),
    ("cat.nineSlice.resize", "CAT: Place 9-Slice Resized Image", r#"{"source":path,"top":u32,"bottom":u32,"left":u32,"right":u32,"x"?:i32,"y"?:i32,"width":u32,"height":u32,"name"?:string}"#),
    ("cat.nineSlice.patchMaker", "CAT: 9-Patch from Guides", "{}"),
    ("cat.vector.pathfinder", "CAT: Pathfinder", r#"{"op":"unite|minusFront|intersect|exclude|divide|trim|merge|crop|minusBack"} on the selected shape layers"#),
    ("cat.vector.simplify", "CAT: Simplify Path", r#"{"level":0..100}"#),
    ("cat.vector.smooth", "CAT: Smooth Path", r#"{"level":0..100}"#),
    ("cat.vector.offsetPath", "CAT: Offset Path", r#"{"distance":px,"join"?:"miter|round|bevel"}"#),
    ("cat.vector.outlineStroke", "CAT: Outline Stroke", "{}"),
    ("cat.vector.expand", "CAT: Expand Path", r#"{"amount":px}"#),
    ("cat.vector.imageTrace", "CAT: Image Trace", r#"{"mode"?:"blackAndWhite|grayscale|color|flatLogo","threshold"?:0..255,"colors"?:u32,"paths"?:0..100,"corners"?:0..100,"noise"?:u32,…} active pixel layer to shape layers"#),
    ("cat.vector.imageTraceClassic", "CAT: Image Trace (Classic)", r#"{"colorTolerance"?:f64,"pathTolerance"?:f64}"#),
    ("cat.vector.cleanUp", "CAT: Clean Up Paths", "{}"),
    ("cat.vector.addAnchorPoints", "CAT: Add Anchor Points", "{}"),
    ("cat.vector.closePaths", "CAT: Close Paths", "{}"),
    ("cat.vector.extend", "CAT: Extend Open Paths", r#"{"length":px}"#),
    ("cat.vector.splitDashes", "CAT: Split Dashes", "{}"),
    ("cat.vector.join", "CAT: Join Paths", r#"{"gap":px}"#),
    ("cat.vector.average", "CAT: Average Anchors", r#"{"axis":"horizontal|vertical|both"}"#),
    ("cat.vector.divideBelow", "CAT: Divide Objects Below", "{}"),
    ("cat.vector.corners", "CAT: Corners", r#"{"radius":px,"kind"?:"round|invertedRound|chamfer"}"#),
    ("cat.vector.blend", "CAT: Blend Shapes", r#"{"steps":usize}"#),
    (
        "cat.vector.transformEach",
        "CAT: Transform Each",
        r#"{"scaleX"?:pct,"scaleY"?:pct,"rotate"?:deg,"moveX"?:px,"moveY"?:px,"origin"?:"eachCenter|selectionCenter","copies"?:usize}"#,
    ),
    ("cat.vector.alignToKey", "CAT: Align to Key Object", r#"{"edge":"left|hCenter|right|top|vCenter|bottom"}"#),
    ("cat.vector.distributeSpacing", "CAT: Distribute Spacing", r#"{"axis":"horizontal|vertical","gap":px}"#),
    ("cat.vector.zigZag", "CAT: Zig Zag", r#"{"size":px,"ridges":u32,"smooth"?:bool}"#),
    ("cat.vector.roughen", "CAT: Roughen", r#"{"size":px,"detail":f64,"smooth"?:bool,"seed"?:u64}"#),
    ("cat.vector.puckerBloat", "CAT: Pucker & Bloat", r#"{"amount":-100..100}"#),
    ("cat.vector.twist", "CAT: Twist", r#"{"angle":deg}"#),
    ("cat.vector.recognizeShape", "CAT: Recognize Shape", "{}"),
    ("cat.vector.widthProfile", "CAT: Width Profile", r#"{"profile":"uniform|taperBoth|taperStart|taperEnd|bulge"}"#),
    ("cat.vector.knife", "CAT: Knife", r#"{"stroke":[[x,y],…]} cuts the selected shapes along the stroke (document px)"#),
    ("cat.vector.shapeBuilder", "CAT: Shape Builder", r#"{"stroke":[[x,y],…],"erase"?:bool} merges (or erases) the regions the stroke crosses"#),
];

/// `engine.commands` 응답에 붙일 항목 (엔진 `list_entry` 와 같은 모양)
pub fn list(app: &PhotocraftApp) -> Vec<Value> {
    let reason = app.session.active().is_none().then_some("no document");
    COMMANDS
        .iter()
        .map(|(id, label, params)| {
            json!({
                "id": id, "label": label, "menu": ["Window", "CAT"], "shortcut": null, "params": params,
                "enabled": reason.is_none(), "disabledReason": reason, "needsDocument": reason.is_some(),
            })
        })
        .collect()
}

/// `cat.*` 명령 실행. 다른 id 면 None.
pub fn invoke(app: &mut PhotocraftApp, id: &str, params: &Value) -> Option<Result<Value, String>> {
    if !id.starts_with("cat.") {
        return None;
    }
    if !COMMANDS.iter().any(|c| c.0 == id) {
        return Some(Err(format!("unknown command: {id}")));
    }
    // 결과가 바로 필요하다: 백그라운드 잡으로 넘기지 않는다 (`run_safe` 와 같음)
    let background = std::mem::replace(&mut app.background_jobs, false);
    let result = run(app, id, &Params(params));
    app.background_jobs = background;
    Some(result)
}

fn run(app: &mut PhotocraftApp, id: &str, p: &Params) -> CatResult<Value> {
    let ids = |v: Vec<photocraft_doc::LayerId>| json!({"layers": v.iter().map(|l| l.0).collect::<Vec<_>>()});
    let count = |n: usize| json!({"count": n});
    let paths = |v: Vec<PathBuf>| json!({"files": v.iter().map(|f| f.display().to_string()).collect::<Vec<_>>()});
    Ok(match id {
        "cat.export.speedSave" => {
            let format = p.choice("format", &[("png", SpeedFormat::Png), ("jpg", SpeedFormat::Jpg), ("gif", SpeedFormat::Gif)])?;
            let folder = doc_or_folder(app, p)?;
            json!({"path": export_speed_save::run(app, format, folder.as_deref())?.display().to_string()})
        }
        "cat.export.selectedLayers" => {
            let kind = p.choice("type", &[("png", LayerFileType::Png), ("psd", LayerFileType::Psd)])?;
            let folder = write_path(app, p, "folder")?;
            let r = export_selected_layers::run(app, kind, &folder, p.bool("keepDocSize"))?;
            json!({"success": r.success, "failed": r.failed.iter().map(|(name, error)| json!({"layer": name, "error": error})).collect::<Vec<_>>()})
        }
        "cat.export.selectedAndLink" => {
            let folder = write_path(app, p, "folder")?;
            paths(export_selected_and_link::run(app, &folder, p.bool("keepDocSize"))?)
        }
        "cat.export.marketScreenshot" => {
            let folder = doc_or_folder(app, p)?;
            count(export_market_screenshot::run(app, folder.as_deref())?)
        }
        "cat.export.appIcons" => count(app_icon_maker::run(app, &write_path(app, p, "folder")?)?),
        "cat.export.cleanPsd" => {
            doc_or_folder(app, p)?;
            json!({"path": clean_psd::run(app, p.bool("allowUnsaved"))?.display().to_string()})
        }
        "cat.import.files" => {
            let kind = p.choice("kind", &[("psd", ImportKind::Psd), ("png", ImportKind::Png)])?;
            let folder = read_path(app, p, "folder")?;
            let size = Size { width: p.u32("width")?, height: p.u32("height")? };
            json!({"document": import_files::run(app, kind, &folder, size)?.map(|d| d.0)})
        }
        "cat.import.svg" => ids(svg_to_shape_layer::run(app, &read_path(app, p, "path")?)?),
        "cat.layers.arrangeGrid" => {
            apply_grid_layout::run(app, Size { width: p.u32("cellWidth")?, height: p.u32("cellHeight")? }, p.u32("columns")?.max(1))?;
            Value::Null
        }
        "cat.layers.rename" => {
            let kind = p.choice(
                "type",
                &[
                    ("prefix", RenameType::Prefix),
                    ("suffix", RenameType::Suffix),
                    ("rename", RenameType::Rename),
                    ("replace", RenameType::Replace),
                    ("number", RenameType::Number),
                    ("reverseNumber", RenameType::ReverseNumber),
                    ("remove", RenameType::Remove),
                ],
            )?;
            renamer_layers::run(app, kind, p.str_or("text", ""), p.str_or("replace", ""), p.u32_or("digits", 2)?.clamp(1, 6))?;
            Value::Null
        }
        "cat.layers.sortAll" => sorting_layer::run_all(app).map(|()| Value::Null)?,
        "cat.layers.sortSelected" => sorting_layer::run_selected(app).map(|()| Value::Null)?,
        "cat.layers.clearEmpty" => count(clear_empty_layers::run(app)?),
        "cat.layers.clearHiddenEffects" => count(clear_hidden_effects::run(app)?),
        "cat.layers.splitToLayers" => ids(split_to_layers::run(app)?),
        "cat.guides.addAll" => add_guide::add_all_guides(app, p.bool("numbers"), p.u32("rows")?, p.u32("cols")?).map(|()| Value::Null)?,
        "cat.guides.addFromEdge" => {
            let edge = p.choice(
                "edge",
                &[("top", EdgeDirection::Top), ("bottom", EdgeDirection::Bottom), ("left", EdgeDirection::Left), ("right", EdgeDirection::Right)],
            )?;
            add_guide::add_guide_from_edge(app, edge, p.f64("value")?, p.bool("layerBound")).map(|()| Value::Null)?
        }
        "cat.guides.clear" => add_guide::clear_guides(app).map(|()| Value::Null)?,
        "cat.nineSlice.resize" => {
            let params = NineSliceParams {
                source: read_path(app, p, "source")?,
                top: p.u32("top")?,
                bottom: p.u32("bottom")?,
                left: p.u32("left")?,
                right: p.u32("right")?,
                x: p.i32_or("x", 0)?,
                y: p.i32_or("y", 0)?,
                width: p.u32("width")?,
                height: p.u32("height")?,
                name: p.str_or("name", "").to_string(),
            };
            json!({"layer": nine_slice_resize::run(app, &params)?.map(|l| l.0)})
        }
        "cat.nineSlice.patchMaker" => patch_maker::run(app).map(|()| Value::Null)?,
        "cat.vector.pathfinder" => {
            let op = p.choice(
                "op",
                &[
                    ("unite", PathfinderOp::Unite),
                    ("minusFront", PathfinderOp::MinusFront),
                    ("intersect", PathfinderOp::Intersect),
                    ("exclude", PathfinderOp::Exclude),
                    ("divide", PathfinderOp::Divide),
                    ("trim", PathfinderOp::Trim),
                    ("merge", PathfinderOp::Merge),
                    ("crop", PathfinderOp::Crop),
                    ("minusBack", PathfinderOp::MinusBack),
                ],
            )?;
            ids(vector_ops::run_pathfinder(app, op)?)
        }
        "cat.vector.simplify" => count(vector_ops::run_simplify(app, p.f64("level")?)?),
        "cat.vector.smooth" => count(vector_ops::run_smooth(app, p.f64("level")?)?),
        "cat.vector.offsetPath" => json!({"layer": vector_ops::run_offset(app, p.f64("distance")?, p.join()?)?.0}),
        "cat.vector.outlineStroke" => json!({"layer": outline_stroke::run_outline(app)?.0}),
        "cat.vector.expand" => json!({"layer": outline_stroke::run_expand(app, p.f64("amount")?)?.0}),
        "cat.vector.imageTrace" => {
            let params = serde_json::from_value(p.0.clone()).map_err(|e| format!("bad parameters: {e}"))?;
            ids(image_trace::run_vector(app, &params)?)
        }
        "cat.vector.imageTraceClassic" => {
            let d = TraceSettings::default();
            let settings =
                TraceSettings { color_tolerance: p.f64_or("colorTolerance", d.color_tolerance)?, path_tolerance: p.f64_or("pathTolerance", d.path_tolerance)? };
            ids(image_trace::run(app, settings)?)
        }
        "cat.vector.cleanUp" => {
            let r = path_tools::run_clean_up(app)?;
            json!({"merged": r.merged, "collinear": r.collinear, "handles": r.handles, "closed": r.closed})
        }
        "cat.vector.addAnchorPoints" => count(path_tools::run_add_anchor_points(app)?),
        "cat.vector.closePaths" => count(path_tools::run_close_paths(app)?),
        "cat.vector.extend" => count(path_tools::run_extend(app, p.f64("length")?)?),
        "cat.vector.splitDashes" => count(path_tools::run_split_dashes(app)?),
        "cat.vector.join" => json!({"layer": path_tools::run_join(app, p.f64("gap")?)?.0}),
        "cat.vector.average" => {
            let axis = p.choice("axis", &[("horizontal", AverageAxis::Horizontal), ("vertical", AverageAxis::Vertical), ("both", AverageAxis::Both)])?;
            count(path_tools::run_average(app, axis)?)
        }
        "cat.vector.divideBelow" => ids(shape_tools::run_divide_below(app)?),
        "cat.vector.corners" => {
            let kind = p.choice_or(
                "kind",
                &[("round", CornerKind::Round), ("invertedRound", CornerKind::InvertedRound), ("chamfer", CornerKind::Chamfer)],
                CornerKind::Round,
            )?;
            count(shape_tools::run_corners(app, p.f64("radius")?, kind)?)
        }
        "cat.vector.blend" => json!({"layer": shape_tools::run_blend(app, p.u32("steps")? as usize)?.0}),
        "cat.vector.transformEach" => {
            let d = TransformEach::default();
            let params = TransformEach {
                scale_x_pct: p.f64_or("scaleX", d.scale_x_pct)?,
                scale_y_pct: p.f64_or("scaleY", d.scale_y_pct)?,
                rotate_deg: p.f64_or("rotate", d.rotate_deg)?,
                move_x: p.f64_or("moveX", d.move_x)?,
                move_y: p.f64_or("moveY", d.move_y)?,
                origin: p.choice_or("origin", &[("eachCenter", Origin::EachCenter), ("selectionCenter", Origin::SelectionCenter)], d.origin)?,
                copies: p.u32_or("copies", 0)? as usize,
            };
            ids(shape_tools::run_transform_each(app, params)?)
        }
        "cat.vector.alignToKey" => {
            let edge = p.choice(
                "edge",
                &[
                    ("left", AlignEdge::Left),
                    ("hCenter", AlignEdge::HCenter),
                    ("right", AlignEdge::Right),
                    ("top", AlignEdge::Top),
                    ("vCenter", AlignEdge::VCenter),
                    ("bottom", AlignEdge::Bottom),
                ],
            )?;
            count(shape_tools::run_align_to_key(app, edge)?)
        }
        "cat.vector.distributeSpacing" => {
            let axis = p.choice("axis", &[("horizontal", Axis::Horizontal), ("vertical", Axis::Vertical)])?;
            count(shape_tools::run_distribute_spacing(app, axis, p.f64("gap")?)?)
        }
        "cat.vector.zigZag" => count(path_effects::run_zig_zag(app, p.f64("size")?, p.u32("ridges")?, p.bool("smooth"))?),
        "cat.vector.roughen" => {
            let seed = p.0.get("seed").and_then(Value::as_u64).unwrap_or(1);
            count(path_effects::run_roughen(app, p.f64("size")?, p.f64("detail")?, p.bool("smooth"), seed)?)
        }
        "cat.vector.puckerBloat" => count(path_effects::run_pucker_bloat(app, p.f64("amount")?)?),
        "cat.vector.twist" => count(path_effects::run_twist(app, p.f64("angle")?)?),
        "cat.vector.recognizeShape" => count(path_effects::run_recognize(app)?),
        "cat.vector.widthProfile" => {
            let profile = p.choice(
                "profile",
                &[
                    ("uniform", WidthProfile::Uniform),
                    ("taperBoth", WidthProfile::TaperBoth),
                    ("taperStart", WidthProfile::TaperStart),
                    ("taperEnd", WidthProfile::TaperEnd),
                    ("bulge", WidthProfile::Bulge),
                ],
            )?;
            ids(path_effects::run_width_profile(app, profile)?)
        }
        "cat.vector.knife" => ids(knife::run_knife(app, &p.stroke()?)?),
        "cat.vector.shapeBuilder" => ids(shape_builder::run_shape_builder(app, &p.stroke()?, p.bool("erase"))?),
        _ => return Err(format!("unknown command: {id}")),
    })
}

// ---- 허용 폴더 ----

const NO_WORK_FOLDER: &str = "no work folder is set: choose one in CAT Tools › AI AGENT";

fn settings(app: &PhotocraftApp) -> McpSettings {
    McpSettings::load(app.cat.data_dir.as_deref())
}

/// 쓰기 대상 경로 파라미터: 작업 폴더 안이어야 한다.
fn write_path(app: &PhotocraftApp, p: &Params, key: &str) -> CatResult<PathBuf> {
    let path = PathBuf::from(p.str(key)?);
    let root = settings(app).write_root().ok_or(NO_WORK_FOLDER)?;
    resolve_under(&path, &[root]).ok_or_else(|| format!("`{key}` must be an absolute path inside the work folder: {}", path.display()))
}

/// 읽기 대상 경로 파라미터: 허용 폴더 안이어야 한다.
fn read_path(app: &PhotocraftApp, p: &Params, key: &str) -> CatResult<PathBuf> {
    let path = PathBuf::from(p.str(key)?);
    resolve_under(&path, &settings(app).read_roots()).ok_or_else(|| format!("`{key}` must be an absolute path inside an allowed folder: {}", path.display()))
}

/// 문서 옆에 저장하는 기능의 대상 폴더 검사. 저장된 문서는 기능이 문서 파일의 폴더에 쓰므로 그 폴더를,
/// 미저장 문서는 `folder` 를 작업 폴더와 대조한다 (`folder` 도 없으면 None: 기능이 자기 오류를 낸다).
fn doc_or_folder(app: &PhotocraftApp, p: &Params) -> CatResult<Option<PathBuf>> {
    let Some(path) = doc::require_doc(app)?.path else {
        return if p.0.get("folder").is_some() { write_path(app, p, "folder").map(Some) } else { Ok(None) };
    };
    let root = settings(app).write_root().ok_or(NO_WORK_FOLDER)?;
    let folder: &Path = path.parent().unwrap_or(Path::new(""));
    resolve_under(folder, &[root]).map(|_| None).ok_or_else(|| format!("the document is outside the work folder: {}", path.display()))
}

// ---- 파라미터 ----

struct Params<'a>(&'a Value);

impl Params<'_> {
    fn f64(&self, key: &str) -> CatResult<f64> {
        self.0.get(key).and_then(Value::as_f64).filter(|v| v.is_finite()).ok_or_else(|| format!("missing or bad `{key}` (number)"))
    }

    fn f64_or(&self, key: &str, default: f64) -> CatResult<f64> {
        if self.0.get(key).is_none() { Ok(default) } else { self.f64(key) }
    }

    fn u32(&self, key: &str) -> CatResult<u32> {
        self.0.get(key).and_then(Value::as_u64).and_then(|v| u32::try_from(v).ok()).ok_or_else(|| format!("missing or bad `{key}` (non-negative integer)"))
    }

    fn u32_or(&self, key: &str, default: u32) -> CatResult<u32> {
        if self.0.get(key).is_none() { Ok(default) } else { self.u32(key) }
    }

    fn i32_or(&self, key: &str, default: i32) -> CatResult<i32> {
        match self.0.get(key) {
            None => Ok(default),
            Some(v) => v.as_i64().and_then(|v| i32::try_from(v).ok()).ok_or_else(|| format!("bad `{key}` (integer)")),
        }
    }

    fn bool(&self, key: &str) -> bool {
        self.0.get(key).and_then(Value::as_bool).unwrap_or(false)
    }

    fn str(&self, key: &str) -> CatResult<&str> {
        self.0.get(key).and_then(Value::as_str).ok_or_else(|| format!("missing `{key}` (string)"))
    }

    fn str_or<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.0.get(key).and_then(Value::as_str).unwrap_or(default)
    }

    fn choice<T: Copy>(&self, key: &str, choices: &[(&str, T)]) -> CatResult<T> {
        let name = self.str(key)?;
        choices
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, v)| *v)
            .ok_or_else(|| format!("bad `{key}`: {name} (expected {})", choices.iter().map(|c| c.0).collect::<Vec<_>>().join("|")))
    }

    fn choice_or<T: Copy>(&self, key: &str, choices: &[(&str, T)], default: T) -> CatResult<T> {
        if self.0.get(key).is_none() { Ok(default) } else { self.choice(key, choices) }
    }

    fn join(&self) -> CatResult<Join> {
        self.choice_or("join", &[("miter", Join::Miter), ("round", Join::Round), ("bevel", Join::Bevel)], Join::Miter)
    }

    fn stroke(&self) -> CatResult<Vec<[f64; 2]>> {
        let bad = || "missing or bad `stroke` ([[x,y],…] with at least two points)".to_string();
        let points: Vec<[f64; 2]> = serde_json::from_value(self.0.get("stroke").cloned().ok_or_else(bad)?).map_err(|_| bad())?;
        if points.len() < 2 || points.iter().flatten().any(|v| !v.is_finite()) {
            return Err(bad());
        }
        Ok(points)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cat::lib::guide::get_guides;
    use crate::cat::tests::{new_doc, rect_layer, test_app};
    use crate::control::{ControlRequest, Outcome, handle};

    fn call(app: &mut PhotocraftApp, method: &str, params: Value) -> Value {
        let (req, _rx) = ControlRequest::new(method, params);
        match handle(app, &egui::Context::default(), &req) {
            Outcome::Done(v) => v,
            _ => panic!("{method}: expected an immediate reply"),
        }
    }

    fn execute(app: &mut PhotocraftApp, command: &str, params: Value) -> Value {
        call(app, "engine.execute", json!({"command": command, "params": params}))
    }

    #[test]
    fn every_listed_command_is_dispatched_and_listed_for_agents() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "a", 64, 64);
        for (id, _, _) in COMMANDS {
            // 파라미터 없이 부르면 대부분 오류지만, 명령을 모른다는 오류여서는 안 된다.
            if let Some(Err(e)) = invoke(&mut app, id, &json!({})) {
                assert!(!e.starts_with("unknown command"), "{id}: {e}");
            }
        }
        let list = call(&mut app, "engine.commands", json!({}));
        let listed: Vec<&str> = list["result"].as_array().unwrap().iter().filter_map(|c| c["id"].as_str()).collect();
        assert!(listed.contains(&"edit.fill") && COMMANDS.iter().all(|c| listed.contains(&c.0)));
    }

    #[test]
    fn a_control_request_runs_a_cat_command_as_one_undo_step() {
        let (mut app, _dir) = test_app();
        new_doc(&mut app, "a", 200, 100);
        let before = app.session.active().unwrap().history.past_len();
        let r = execute(&mut app, "cat.guides.addFromEdge", json!({"edge": "left", "value": 30}));
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(get_guides(&app).unwrap().len(), 1);
        assert_eq!(app.session.active().unwrap().history.past_len(), before + 1);
        let r = execute(&mut app, "cat.guides.addFromEdge", json!({"edge": "diagonal", "value": 30}));
        assert!(r["error"].as_str().unwrap().contains("expected top|bottom|left|right"), "{r}");
        let r = execute(&mut app, "cat.nope", json!({}));
        assert!(r["error"].as_str().unwrap().contains("unknown command"), "{r}");
    }

    #[test]
    fn file_commands_stay_inside_the_allowed_folders() {
        let (mut app, dir) = test_app();
        let (work, outside) = (dir.path().join("work"), dir.path().join("outside"));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        new_doc(&mut app, "icon", 32, 32);
        rect_layer(&mut app, "box", 4, 4, 16, 16, "#ff0000");
        let save = |app: &mut PhotocraftApp, folder: &Path| execute(app, "cat.export.speedSave", json!({"format": "png", "folder": folder}));

        // 작업 폴더를 정하기 전에는 어디에도 쓰지 못한다.
        let r = save(&mut app, &work);
        assert!(r["error"].as_str().unwrap().contains("no work folder"), "{r}");

        McpSettings { work_folder: Some(work.clone()), ..Default::default() }.save(app.cat.data_dir.as_deref()).unwrap();
        let r = save(&mut app, &outside);
        assert!(r["error"].as_str().unwrap().contains("inside the work folder"), "{r}");
        let r = save(&mut app, &work.join("..").join("outside"));
        assert!(r["error"].as_str().unwrap().contains("inside the work folder"), "{r}");
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);

        let r = save(&mut app, &work);
        assert_eq!(r["ok"], true, "{r}");
        assert!(Path::new(r["result"]["path"].as_str().unwrap()).is_file());

        // 읽기도 허용 폴더 안에서만.
        std::fs::write(outside.join("a.svg"), "<svg/>").unwrap();
        let r = execute(&mut app, "cat.import.svg", json!({"path": outside.join("a.svg")}));
        assert!(r["error"].as_str().unwrap().contains("inside an allowed folder"), "{r}");
    }
}
