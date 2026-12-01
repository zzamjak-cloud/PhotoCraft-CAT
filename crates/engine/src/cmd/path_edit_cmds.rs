//! Point-level path edits, what Photoshop's Direct Selection (A), Convert Point and Add / Delete
//! Anchor Point tools do on the canvas: move anchors, drag direction handles, bend segments,
//! convert points, and insert or remove anchors. The
//! geometry is `photocraft_vector::edit`; the canvas previews a drag with it and commits the
//! whole drag as one command (one history step).
//!
//! Every command targets a path like `path.transform`: `"name":"work"` (default), a saved path's
//! name, or `"layer"` with `"layer":id?` for a shape layer's path (re-rendered; it stops being a
//! live shape), a layer's vector mask, or type on a path's Type Path (`"typePath":true` when the
//! type layer also has a vector mask). Knots are addressed by `subpath` and `knot` index, as
//! listed by `path.info`, and the result is `{name, path}` in the compact JSON form.

use photocraft_doc::{LayerContent, Path, PathOp};
use photocraft_geom::Point;
use photocraft_vector::edit::{self, Handle};
use serde_json::{Value, json};

use crate::commands::CommandSpec;
use crate::vector_cmds::{bad, has_doc, layer_id, nums, path_json, path_mut, pt, with_shape};
use crate::{Result, Session};

/// Coordinates and offsets beyond this are mistakes (the same bound as `path.transform`).
const MAX: f64 = 1_000_000.0;

fn finite(v: [f64; 2]) -> bool {
    v.iter().all(|c| c.is_finite() && c.abs() <= MAX)
}

fn offset(cmd: &str, p: &Value) -> Result<[f64; 2]> {
    nums::<2>(p, "move").filter(|d| finite(*d)).ok_or_else(|| bad(cmd, "`move` must be [dx, dy] with finite numbers of magnitude at most 1000000"))
}

fn point(cmd: &str, p: &Value, key: &str) -> Result<Option<Point>> {
    p.get(key)
        .map(|v| {
            pt(v).filter(|q| finite([q.x, q.y])).ok_or_else(|| bad(cmd, format!("`{key}` must be [x, y] with finite numbers of magnitude at most 1000000")))
        })
        .transpose()
}

fn index(cmd: &str, p: &Value, key: &str) -> Result<usize> {
    p.get(key).and_then(Value::as_u64).and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, format!("missing `{key}` index")))
}

fn knot(cmd: &str, p: &Value) -> Result<[usize; 2]> {
    Ok([index(cmd, p, "subpath")?, index(cmd, p, "knot")?])
}

/// The History step name: `default`, or `named` when `stepName` asks for it (the Convert Point
/// tool names its steps as the reference does, #12736). Any other value is refused.
fn step_name(cmd: &str, p: &Value, default: &'static str, named: &'static str) -> Result<&'static str> {
    match p.get("stepName") {
        None | Some(Value::Null) => Ok(default),
        Some(Value::String(n)) if n == named => Ok(named),
        Some(_) => Err(bad(cmd, format!("`stepName` must be \"{named}\""))),
    }
}

/// Applies `f` to the targeted path in one undoable step labelled `label`.
fn edit_path(s: &mut Session, cmd: &str, p: &Value, label: &str, f: impl FnOnce(&mut Path) -> std::result::Result<(), String>) -> Result<Value> {
    // A malformed target is an error, never a silent edit of the Work Path or the active layer.
    let name = match p.get("name") {
        Some(v) => v.as_str().ok_or_else(|| bad(cmd, "`name` must be a path name, \"work\" or \"layer\""))?,
        None => "work",
    }
    .to_owned();
    if name == "layer" && p.get("layer").is_some_and(|v| !v.is_u64()) {
        return Err(bad(cmd, "`layer` must be a layer id"));
    }
    let layer = if name == "layer" { Some(layer_id(s, p)?) } else { None };
    // Type on a path: its own path, the text laid along it again (#9114). A vector mask on the
    // layer stays what `"layer"` edits, as with `path.info`, unless `"typePath": true`.
    let type_path = p.get("typePath").and_then(Value::as_bool).unwrap_or(false);
    let typed = layer.filter(|id| {
        s.active().and_then(|d| d.doc.layer(*id)).is_some_and(|l| {
            matches!(&l.content, LayerContent::Text(t) if crate::type_extra_cmds::type_path(t).is_some()) && (type_path || l.vector_mask.is_none())
        })
    });
    if let Some(id) = typed {
        let path = crate::type_extra_cmds::with_text(s, &json!({"layer": id.0}), label, |t, _| {
            let mut path = crate::type_extra_cmds::type_path(t).ok_or_else(|| bad(cmd, "the type layer is not on a path"))?;
            f(&mut path).map_err(|e| bad(cmd, e))?;
            crate::type_extra_cmds::set_type_path(t, &path)?;
            Ok(path_json(&path))
        })?;
        return Ok(json!({ "name": name, "path": path }));
    }
    let shape = layer.filter(|id| s.active().and_then(|d| d.doc.layer(*id)).is_some_and(|l| matches!(l.content, LayerContent::Shape(_))));
    let path = match shape {
        Some(id) => with_shape(s, id, label, |sh, _| {
            f(&mut sh.path).map_err(|e| bad(cmd, e))?;
            sh.live = None;
            sh.psd_raw = None;
            Ok(path_json(&sh.path))
        })?,
        None => s.edit(label, |doc, _| {
            let path = path_mut(doc, &name, layer)?;
            f(path).map_err(|e| bad(cmd, e))?;
            Ok(path_json(path))
        })?,
    };
    Ok(json!({ "name": name, "path": path }))
}

fn anchor_list(cmd: &str, p: &Value) -> Result<Vec<[usize; 2]>> {
    p.get("anchors")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| bad(cmd, "`anchors` must list [subpath, knot] pairs"))?
        .iter()
        .map(|a| {
            let n = |i: usize| a.get(i).and_then(Value::as_u64).and_then(|v| usize::try_from(v).ok());
            n(0).zip(n(1)).map(|(s, k)| [s, k]).ok_or_else(|| bad(cmd, "each anchor is [subpath, knot]"))
        })
        .collect()
}

/// 여러 패스(레이어 패널에서 함께 선택한 셰이프 레이어 등)를 한 번에 고친다: 각 대상을 차례로
/// 고치고 History 단계를 하나로 합친다. 하나라도 실패하면 앞서 고친 것까지 되돌린다.
fn in_targets(s: &mut Session, cmd: &str, targets: &[Value], run: impl Fn(&mut Session, &Value, Vec<[usize; 2]>) -> Result<Value>) -> Result<Value> {
    if targets.is_empty() {
        return Err(bad(cmd, "`targets` must list {name?, layer?, typePath?, anchors}"));
    }
    let parsed = targets.iter().map(|t| anchor_list(cmd, t).map(|a| (t, a))).collect::<Result<Vec<_>>>()?;
    each_target(s, parsed, run)
}

/// [`in_targets`] 의 본체: 미리 읽어 둔 대상마다 `run` 을 실행하고 History 단계를 하나로 합친다.
/// 실패하면 앞서 고친 것까지 되돌린다. 결과는 `{targets:[각 대상의 결과]}`.
fn each_target<T>(s: &mut Session, parsed: Vec<(&Value, T)>, run: impl Fn(&mut Session, &Value, T) -> Result<Value>) -> Result<Value> {
    let mut out = Vec::with_capacity(parsed.len());
    for (i, (t, item)) in parsed.into_iter().enumerate() {
        match run(s, t, item) {
            Ok(r) => {
                if i > 0
                    && let Some(st) = s.active_mut()
                {
                    st.history.purge_last();
                }
                out.push(r);
            }
            Err(e) => {
                if i > 0 {
                    s.rollback();
                }
                return Err(e);
            }
        }
    }
    Ok(json!({ "targets": out }))
}

/// 컴포넌트 명령의 `targets`(여러 셰이프 레이어 등을 한 단계로): 없으면 `None`. `coalesce` 와는 함께 쓸 수 없다.
fn component_targets<'a>(cmd: &str, p: &'a Value) -> Result<Option<&'a [Value]>> {
    let Some(targets) = p.get("targets") else { return Ok(None) };
    if p.get("coalesce").is_some_and(|c| !c.is_null()) {
        return Err(bad(cmd, "`targets` cannot be combined with `coalesce`"));
    }
    let targets = targets.as_array().filter(|t| !t.is_empty()).ok_or_else(|| bad(cmd, "`targets` must list {name?, layer?, components}"))?;
    Ok(Some(targets.as_slice()))
}

fn move_anchors_in_targets(s: &mut Session, p: &Value, targets: &[Value]) -> Result<Value> {
    const CMD: &str = "path.moveAnchors";
    let d = offset(CMD, p)?;
    let label = step_name(CMD, p, "Drag Anchor Points", "Drag Path")?;
    in_targets(s, CMD, targets, |s, t, anchors| edit_path(s, CMD, t, label, |path| edit::move_anchors(path, &anchors, d)))
}

fn move_anchors(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.moveAnchors";
    if let Some(targets) = p.get("targets") {
        if p.get("coalesce").is_some_and(|c| !c.is_null()) {
            return Err(bad(CMD, "`targets` cannot be combined with `coalesce`"));
        }
        let targets = targets.as_array().ok_or_else(|| bad(CMD, "`targets` must be a list"))?;
        return move_anchors_in_targets(s, p, targets);
    }
    let anchors = anchor_list(CMD, p)?;
    let d = offset(CMD, p)?;
    let label = step_name(CMD, p, "Drag Anchor Points", "Drag Path")?;
    if p.get("curvature").and_then(Value::as_bool).unwrap_or(false) {
        return edit_path(s, CMD, p, label, |path| edit::move_anchors_curvature(path, &anchors, d));
    }
    edit_path(s, CMD, p, label, |path| edit::move_anchors(path, &anchors, d))
}

fn move_handle(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.moveHandle";
    let k = knot(CMD, p)?;
    let h = p.get("handle").and_then(Value::as_str).and_then(Handle::parse).ok_or_else(|| bad(CMD, "`handle` must be \"in\" or \"out\""))?;
    let to = point(CMD, p, "to")?.ok_or_else(|| bad(CMD, "missing `to`"))?;
    let independent = p.get("independent").and_then(Value::as_bool).unwrap_or(false);
    let label = step_name(CMD, p, "Drag Direction Point", "Corner Drag")?;
    edit_path(s, CMD, p, label, |path| edit::move_handle(path, k, h, to, independent))
}

fn bend_segment(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.bendSegment";
    let k = knot(CMD, p)?;
    let t = match p.get("t") {
        Some(v) => v.as_f64().filter(|t| (0.0..=1.0).contains(t)).ok_or_else(|| bad(CMD, "`t` must be between 0 and 1"))?,
        None => 0.5,
    };
    let d = offset(CMD, p)?;
    edit_path(s, CMD, p, "Drag Segment", |path| edit::bend_segment(path, k, t, d))
}

fn convert_point(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.convertPoint";
    let k = knot(CMD, p)?;
    let label = step_name(CMD, p, "Convert Point", "Change Anchor Point")?;
    if p.get("curvature").and_then(Value::as_bool).unwrap_or(false) {
        return edit_path(s, CMD, p, label, |path| edit::toggle_curvature_point(path, k));
    }
    let out = point(CMD, p, "out")?;
    edit_path(s, CMD, p, label, |path| edit::convert_point(path, k, out))
}

fn add_anchor(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.addAnchor";
    let k = knot(CMD, p)?;
    let t = match p.get("t") {
        Some(v) => v.as_f64().filter(|t| *t > 0.0 && *t < 1.0).ok_or_else(|| bad(CMD, "`t` must be strictly between 0 and 1"))?,
        None => 0.5,
    };
    let mut added = None;
    let mut r = edit_path(s, CMD, p, "Add Anchor Point", |path| {
        added = Some(edit::add_anchor(path, k, t)?);
        Ok(())
    })?;
    if let (Some(o), Some([sp, kn])) = (r.as_object_mut(), added) {
        o.insert("anchor".into(), json!({"subpath": sp, "knot": kn}));
    }
    Ok(r)
}

fn delete_anchor(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.deleteAnchor";
    let k = knot(CMD, p)?;
    // A saved path may lose its last anchor and stay listed, empty; the Work Path, a shape's path,
    // a vector mask and a Type Path keep refusing it.
    let saved = p.get("name").and_then(Value::as_str).is_some_and(|n| n != "layer" && !crate::vector_cmds::is_work(Some(n)));
    let segments = p.get("segments").and_then(Value::as_bool).unwrap_or(false);
    let mut removed = false;
    let mut r = edit_path(s, CMD, p, "Delete Anchor Point", |path| {
        // The path's only anchor has no segments: it goes, or is refused, as without `segments`.
        let only = path.subpaths.iter().map(|sp| sp.knots.len()).fold(0, usize::saturating_add) <= 1;
        removed = if segments && !only {
            edit::delete_anchor_and_segments(path, k)?
        } else if saved {
            edit::delete_anchor_allow_empty(path, k)?
        } else {
            edit::delete_anchor(path, k)?
        };
        Ok(())
    })?;
    // Delete / Backspace (`segments`) that takes a whole subpath is Delete Selection, as in
    // Photoshop (#12761); the tool's click on a lone anchor stays Delete Anchor Point.
    if removed
        && segments
        && let Some(st) = s.active_mut()
    {
        st.history.set_current_label("Delete Selection");
    }
    if let Some(o) = r.as_object_mut() {
        o.insert("subpathRemoved".into(), json!(removed));
    }
    Ok(r)
}

/// ⌫/Delete on selected anchors (Direct Selection): every selected anchor and its segments go, one
/// History step; `targets` does the same on several shape layers' paths (all or nothing).
fn delete_anchors(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.deleteAnchors";
    if let Some(targets) = p.get("targets") {
        let targets = targets.as_array().ok_or_else(|| bad(CMD, "`targets` must be a list"))?;
        return in_targets(s, CMD, targets, |s, t, anchors| edit_path(s, CMD, t, "Delete Selection", |path| edit::delete_anchors(path, &anchors)));
    }
    let anchors = anchor_list(CMD, p)?;
    edit_path(s, CMD, p, "Delete Selection", |path| edit::delete_anchors(path, &anchors))
}

/// Merge Shape Components on a path (the Pen's and Path Selection's Path Operations menu): the
/// components' operations are baked into plain combined outlines, as for a shape layer.
fn merge_components(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.mergeShapeComponents";
    let tol = match p.get("tolerance") {
        Some(v) => v.as_f64().filter(|t| t.is_finite()).ok_or_else(|| bad(CMD, "`tolerance` must be a number"))?.clamp(0.05, 10.0),
        None => 0.1,
    };
    let mask = p.get("name").and_then(Value::as_str) == Some("layer")
        && layer_id(s, p).ok().and_then(|id| s.active()?.doc.layer(id).map(|l| !matches!(l.content, LayerContent::Shape(_)))).unwrap_or(false);
    edit_path(s, CMD, p, "Merge Shape Components", |path| {
        let mut merged = crate::vector_cmds::bake_path(path, tol).map_err(|e| e.to_string())?;
        // Components that cancel out cover nothing, but an empty vector mask reveals the whole
        // layer (hides it when inverted): flip it so the mask still shows what it did.
        if mask && merged.is_empty() && !path.is_empty() {
            merged.inverted = !path.inverted;
        }
        *path = merged;
        Ok(())
    })
}

/// The Path Operations menu (or + / −) with path components selected: the components holding
/// `subpaths` take `op`, the way Photoshop changes the operation of the selected components. A
/// component's operation lives on its first subpath; the subpaths joined to it keep theirs. The
/// first component is what the others combine with and always draws as Combine
/// (`Path::effective_op`), so it keeps its operation; naming only it is refused.
fn set_operation(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.setOperation";
    let op = p
        .get("op")
        .and_then(Value::as_str)
        .and_then(crate::vector_cmds::op_from)
        .filter(|op| *op != PathOp::Join)
        .ok_or_else(|| bad(CMD, "`op` must be \"combine\", \"subtract\", \"intersect\" or \"exclude\""))?;
    let subpaths: Vec<usize> = p
        .get("subpaths")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| bad(CMD, "`subpaths` must list subpath indices"))?
        .iter()
        .map(|v| v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(CMD, "each subpath is an index")))
        .collect::<Result<_>>()?;
    edit_path(s, CMD, p, "Path Operation", |path| {
        let components = path.components();
        let mut heads = Vec::with_capacity(subpaths.len());
        for i in &subpaths {
            let c = components.iter().find(|c| c.contains(i)).ok_or_else(|| format!("no subpath {i} (the path has {})", path.subpaths.len()))?;
            if c.start != 0 {
                heads.push(c.start);
            }
        }
        if heads.is_empty() {
            return Err("the first component always combines: it is the shape the others act on".into());
        }
        for h in heads {
            if let Some(sp) = path.subpaths.get_mut(h) {
                sp.op = op;
            }
        }
        Ok(())
    })
}

/// `components`: 서브패스 인덱스 목록. 각 인덱스를 담은 컴포넌트(Join 으로 이어진 서브패스 포함)
/// 범위로 바꿔 시작 순으로 중복 없이 돌려준다.
fn component_ranges(path: &Path, indices: &[usize]) -> std::result::Result<Vec<std::ops::Range<usize>>, String> {
    let components = path.components();
    let mut out: Vec<std::ops::Range<usize>> = Vec::with_capacity(indices.len());
    for i in indices {
        let c = components.iter().find(|c| c.contains(i)).ok_or_else(|| format!("no subpath {i} (the path has {})", path.subpaths.len()))?;
        if !out.iter().any(|o| o.start == c.start) {
            out.push(c.clone());
        }
    }
    out.sort_unstable_by_key(|c| c.start);
    Ok(out)
}

fn component_indices(cmd: &str, p: &Value) -> Result<Vec<usize>> {
    p.get("components")
        .and_then(Value::as_array)
        .filter(|a| !a.is_empty())
        .ok_or_else(|| bad(cmd, "`components` must list subpath indices"))?
        .iter()
        .map(|v| v.as_u64().and_then(|i| usize::try_from(i).ok()).ok_or_else(|| bad(cmd, "each component is a subpath index")))
        .collect()
}

/// `subpaths` 를 `d` 만큼 옮겨 `path` 끝에 붙이고, 붙인 컴포넌트의 첫 서브패스 인덱스를 돌려준다.
/// 각 컴포넌트 머리의 연산은 그려지던 대로(`effective_op`) 두되 Join 은 Combine 으로 바꾼다:
/// 그대로 두면 사본이 앞 컴포넌트에 합쳐진다.
fn append_components(path: &mut Path, copies: Vec<(PathOp, Vec<photocraft_doc::vector::Subpath>)>, d: [f64; 2]) -> Vec<usize> {
    let mut heads = Vec::with_capacity(copies.len());
    for (op, subpaths) in copies {
        heads.push(path.subpaths.len());
        for (j, mut sp) in subpaths.into_iter().enumerate() {
            for k in &mut sp.knots {
                for q in [&mut k.anchor, &mut k.in_ctrl, &mut k.out_ctrl] {
                    q.x += d[0];
                    q.y += d[1];
                }
            }
            if j == 0 {
                sp.op = if op == PathOp::Join { PathOp::Combine } else { op };
            }
            path.subpaths.push(sp);
        }
    }
    heads
}

fn move_or_zero(cmd: &str, p: &Value) -> Result<[f64; 2]> {
    if p.get("move").is_some() { offset(cmd, p) } else { Ok([0.0, 0.0]) }
}

fn with_heads(mut r: Value, heads: Vec<usize>) -> Value {
    if let Some(o) = r.as_object_mut() {
        o.insert("components".into(), json!(heads));
    }
    r
}

/// Path Selection 의 ⌥ 드래그: 선택한 컴포넌트의 사본을 `move` 만큼 옮겨 패스 끝에 붙인다(한 단계).
/// `targets` 면 대상마다 그 `components` 를 같은 만큼(한 단계).
fn duplicate_components(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.duplicateComponents";
    let d = move_or_zero(CMD, p)?;
    if let Some(targets) = component_targets(CMD, p)? {
        let parsed = targets.iter().map(|t| component_indices(CMD, t).map(|c| (t, c))).collect::<Result<Vec<_>>>()?;
        return each_target(s, parsed, |s, t, indices| duplicate_in(s, t, &indices, d));
    }
    let indices = component_indices(CMD, p)?;
    duplicate_in(s, p, &indices, d)
}

fn duplicate_in(s: &mut Session, p: &Value, indices: &[usize], d: [f64; 2]) -> Result<Value> {
    const CMD: &str = "path.duplicateComponents";
    let mut heads = Vec::new();
    let r = edit_path(s, CMD, p, "Duplicate Path", |path| {
        let copies = component_ranges(path, indices)?
            .into_iter()
            .map(|c| (path.effective_op(c.start), path.subpaths.get(c).map(<[_]>::to_vec).unwrap_or_default()))
            .collect();
        heads = append_components(path, copies, d);
        Ok(())
    })?;
    Ok(with_heads(r, heads))
}

type Copies = Vec<(PathOp, Vec<photocraft_doc::vector::Subpath>)>;

/// 붙여넣을 컴포넌트(`path`, 압축 JSON): 각 컴포넌트의 연산과 서브패스.
fn pasted_copies(cmd: &str, p: &Value) -> Result<Copies> {
    let src = crate::vector_cmds::parse_path(p.get("path").ok_or_else(|| bad(cmd, "missing `path`"))?).map_err(|e| bad(cmd, e))?;
    if src.subpaths.is_empty() || src.subpaths.iter().any(|sp| sp.knots.is_empty() || sp.knots.iter().any(|k| !finite([k.anchor.x, k.anchor.y]))) {
        return Err(bad(cmd, "`path` must have subpaths with finite anchors"));
    }
    Ok(src.components().into_iter().map(|c| (src.effective_op(c.start), src.subpaths.get(c).map(<[_]>::to_vec).unwrap_or_default())).collect())
}

/// 복사해 둔 컴포넌트(`path`, 압축 JSON)를 대상 패스 끝에 붙인다(제자리 붙여넣기, 한 단계).
/// `targets` 면 대상마다 그 `path` 를(한 단계).
fn paste_components(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.pasteComponents";
    let d = move_or_zero(CMD, p)?;
    if let Some(targets) = component_targets(CMD, p)? {
        let parsed = targets.iter().map(|t| pasted_copies(CMD, t).map(|c| (t, c))).collect::<Result<Vec<_>>>()?;
        return each_target(s, parsed, |s, t, copies| paste_in(s, t, copies, d));
    }
    let copies = pasted_copies(CMD, p)?;
    paste_in(s, p, copies, d)
}

fn paste_in(s: &mut Session, p: &Value, copies: Copies, d: [f64; 2]) -> Result<Value> {
    let mut heads = Vec::new();
    let r = edit_path(s, "path.pasteComponents", p, "Paste", |path| {
        heads = append_components(path, copies, d);
        Ok(())
    })?;
    Ok(with_heads(r, heads))
}

/// Path Selection 의 Delete: 선택한 컴포넌트를 지운다(한 단계). 모두 지우는 것은 `path.deleteAnchor`
/// 와 같은 규칙: 저장된 패스만 비울 수 있고 Work Path·셰이프·벡터 마스크·Type Path 는 거부한다
/// (셰이프 레이어 전체 삭제는 레이어 삭제의 몫). 단 `deleteEmptyLayers` 면 모든 컴포넌트를 지우게 되는
/// 셰이프 레이어는 레이어째 지운다(Photoshop). `targets` 면 대상마다(한 단계, 레이어 삭제는 맨 뒤에).
fn delete_components(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.deleteComponents";
    let drop_layers = p.get("deleteEmptyLayers").and_then(Value::as_bool).unwrap_or(false);
    if let Some(targets) = component_targets(CMD, p)? {
        let mut parsed = Vec::with_capacity(targets.len());
        for t in targets {
            let indices = component_indices(CMD, t)?;
            let whole = if drop_layers { emptied_shape_layer(s, t, &indices)? } else { None };
            parsed.push((t, (indices, whole)));
        }
        // 레이어를 지우는 대상은 컴포넌트를 지우는 대상 뒤에.
        parsed.sort_by_key(|(_, (_, whole))| whole.is_some());
        return each_target(s, parsed, |s, t, (indices, whole)| match whole {
            Some(id) => remove_shape_layer(s, id),
            None => delete_in(s, t, &indices),
        });
    }
    let indices = component_indices(CMD, p)?;
    match if drop_layers { emptied_shape_layer(s, p, &indices)? } else { None } {
        Some(id) => remove_shape_layer(s, id),
        None => delete_in(s, p, &indices),
    }
}

fn delete_in(s: &mut Session, p: &Value, indices: &[usize]) -> Result<Value> {
    const CMD: &str = "path.deleteComponents";
    let saved = p.get("name").and_then(Value::as_str).is_some_and(|n| n != "layer" && !crate::vector_cmds::is_work(Some(n)));
    edit_path(s, CMD, p, "Delete Path", |path| {
        let ranges = component_ranges(path, indices)?;
        let removed: usize = ranges.iter().map(ExactSizeIterator::len).sum();
        if removed >= path.subpaths.len() && !saved {
            return Err("deleting every component would leave the path empty".into());
        }
        for c in ranges.into_iter().rev() {
            path.subpaths.drain(c);
        }
        Ok(())
    })
}

/// `p` 가 셰이프 레이어의 패스이고 `indices` 가 그 모든 컴포넌트를 담으면 그 레이어.
fn emptied_shape_layer(s: &Session, p: &Value, indices: &[usize]) -> Result<Option<photocraft_doc::LayerId>> {
    if p.get("name").and_then(Value::as_str) != Some("layer") {
        return Ok(None);
    }
    let id = layer_id(s, p)?;
    let Some(LayerContent::Shape(sh)) = s.active().and_then(|d| d.doc.layer(id)).map(|l| &l.content) else { return Ok(None) };
    let ranges = component_ranges(&sh.path, indices).map_err(|e| bad("path.deleteComponents", e))?;
    let removed: usize = ranges.iter().map(ExactSizeIterator::len).sum();
    Ok((removed >= sh.path.subpaths.len()).then_some(id))
}

/// 셰이프 레이어를 지운다(`layer.delete` 와 같은 규칙: 클리핑 정리, 마지막 레이어는 남기고, 활성은 이웃으로).
fn remove_shape_layer(s: &mut Session, id: photocraft_doc::LayerId) -> Result<Value> {
    s.edit("Delete Path", |doc, active| {
        let neighbours = crate::layer_multi_cmds::deletion_neighbours(doc, id);
        let before = crate::clip_group::Before::read(doc, &[id]);
        doc.remove(id).ok_or(crate::EngineError::NoLayer(id))?;
        crate::clip_group::settle(doc, &[], &before, false);
        if doc.layers.is_empty() {
            return Err(crate::EngineError::Other("a document must keep at least one layer".into()));
        }
        if active.is_some_and(|current| doc.layer(current).is_none()) {
            *active = neighbours.into_iter().find(|candidate| doc.layer(*candidate).is_some());
        }
        Ok(json!({"layer": id.0, "deleted": true}))
    })
}

/// Path Selection 으로 컴포넌트를 고른 셰이프 레이어의 ⌘J(Layer Via Copy): 그 컴포넌트만 담은
/// 새 셰이프 레이어를 원본 바로 위에 만들고 활성화한다(칠·획·효과는 원본 그대로, 원본은 불변,
/// 한 단계). 셰이프 레이어만 받는다. `targets` 면 대상 레이어마다 하나씩(한 단계), 새 레이어들을
/// 모두 선택하고 첫 대상의 사본을 활성으로.
fn components_to_new_layer(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "path.componentsToNewLayer";
    if let Some(targets) = component_targets(CMD, p)? {
        let parsed = targets.iter().map(|t| component_indices(CMD, t).map(|c| (t, c))).collect::<Result<Vec<_>>>()?;
        let r = each_target(s, parsed, |s, t, indices| to_new_layer(s, t, &indices))?;
        let ids: Vec<photocraft_doc::LayerId> =
            r["targets"].as_array().map(|a| a.iter().filter_map(|t| t["layer"].as_u64()).map(photocraft_doc::LayerId).collect()).unwrap_or_default();
        if let Some(first) = ids.first().copied() {
            s.restore_layer_selection(Some(first), &ids, Some(first))?;
        }
        return Ok(r);
    }
    let indices = component_indices(CMD, p)?;
    to_new_layer(s, p, &indices)
}

fn to_new_layer(s: &mut Session, p: &Value, indices: &[usize]) -> Result<Value> {
    const CMD: &str = "path.componentsToNewLayer";
    let id = layer_id(s, p)?;
    let nid = s.edit("Layer Via Copy", |doc, active| {
        let src = doc.layer(id).ok_or(crate::EngineError::NoLayer(id))?;
        let LayerContent::Shape(sh) = &src.content else { return Err(bad(CMD, format!("layer {} is not a shape layer", id.0))) };
        let ranges = component_ranges(&sh.path, indices).map_err(|e| bad(CMD, e))?;
        let copies = ranges.into_iter().map(|c| (sh.path.effective_op(c.start), sh.path.subpaths.get(c).map(<[_]>::to_vec).unwrap_or_default())).collect();
        let mut dup = src.duplicate();
        dup.name = doc.copy_name(&src.name);
        dup.locks = Default::default();
        if let LayerContent::Shape(sh) = &mut dup.content {
            sh.path.subpaths.clear();
            append_components(&mut sh.path, copies, [0.0, 0.0]);
            sh.live = None;
            sh.psd_raw = None;
            crate::vector_cmds::refresh_shape(doc, sh);
        }
        let nid = doc.insert_above(Some(id), dup);
        // Layer Via Copy 처럼 사본은 원본의 링크 그룹에 들어간다.
        crate::layer_multi_cmds::relink_copies(doc, &[nid])?;
        *active = Some(nid);
        Ok(nid)
    })?;
    Ok(json!({"layer": nid.0}))
}

pub fn specs() -> Vec<CommandSpec> {
    const TARGET: &str = r#""name":str|"work"|"layer"="work","layer":id? (with "layer": a shape layer's path, a vector mask, or else type on a path's Type Path),"typePath":bool=false (with "layer": the Type Path even when the type layer has a vector mask)"#;
    let spec = |id: &'static str, label: &'static str, params: String, run: fn(&mut Session, &Value) -> Result<Value>| CommandSpec {
        id,
        label,
        menu: &[],
        shortcut: None,
        params: crate::vector_cmds::leak(format!("{{{TARGET},{params}}} → {{name,path}}")),
        enabled: has_doc,
        run,
        journal: true,
    };
    vec![
        spec("path.moveAnchors", "Drag Anchor Points", r#""anchors":[[subpath,knot],…],"move":[dx,dy],"targets":[{"name"?,"layer"?,"typePath"?,"anchors":[[subpath,knot],…]},…]? (several paths at once, e.g. the shape layers selected together: each target's anchors move, one History step, all or nothing; replaces the top-level target and anchors),"curvature":bool=false (anchors move with their handles; Direct Selection drag. curvature = the Curvature Pen's drag: every smooth knot of the touched subpaths gets its handles recomputed so the curve flows through the anchors),"stepName":"Drag Path"? (History step name; the Convert Point tool sends it when it drags a whole path; default "Drag Anchor Points"; any other value is refused)"#.into(), move_anchors),
        spec(
            "path.moveHandle",
            "Drag Direction Point",
            r#""subpath":i,"knot":j,"handle":"in|out","to":[x,y],"independent":bool=false (a smooth point turns its other handle to stay collinear; independent = ⌥ / Convert Point, makes a corner),"stepName":"Corner Drag"? (History step name; the Convert Point tool sends it; default "Drag Direction Point"; any other value is refused)"#.into(),
            move_handle,
        ),
        spec(
            "path.bendSegment",
            "Drag Segment",
            r#""subpath":i,"knot":j (the segment leaving it),"t":0..1=0.5 (where it was grabbed),"move":[dx,dy] (a straight segment moves with its anchors; a curve reshapes through the dragged point)"#.into(),
            bend_segment,
        ),
        spec(
            "path.convertPoint",
            "Convert Point",
            r#""subpath":i,"knot":j,"out":[x,y]? (none: corner with retracted handles; given: smooth with this out handle and its mirror),"curvature":bool=false (the Curvature Pen's double-click: toggles smooth/corner and reflows the smooth knots of the subpath; out ignored),"stepName":"Change Anchor Point"? (History step name; the Convert Point tool sends it; default "Convert Point"; any other value is refused)"#.into(),
            convert_point,
        ),
        spec(
            "path.addAnchor",
            "Add Anchor Point",
            r#""subpath":i,"knot":j (the segment leaving it),"t":0<t<1=0.5 (where on the segment) (a curve is split there without changing its shape and gets a smooth anchor; a straight segment gets a corner) (the result also has anchor:{subpath,knot})"#.into(),
            add_anchor,
        ),
        spec(
            "path.deleteAnchor",
            "Delete Anchor Point",
            r#""subpath":i,"knot":j,"segments":bool=false (its neighbours are joined, keeping their handles; segments = ⌫/Delete on a selected anchor: its two segments go too, so a closed subpath opens there and an open one splits; a subpath's last anchor removes the subpath; the path's only anchor empties a saved path and is refused elsewhere) (the result also has subpathRemoved:bool)"#.into(),
            delete_anchor,
        ),
        spec(
            "path.deleteAnchors",
            "Delete Selection",
            r#""anchors":[[subpath,knot],…],"targets":[{"name"?,"layer"?,"typePath"?,"anchors":[[subpath,knot],…]},…]? (several paths at once: one History step, all or nothing; replaces the top-level target and anchors) (⌫/Delete on the anchors selected with Direct Selection: each anchor and its two segments go, so a closed subpath opens there and an open one splits; refused when no anchor would remain)"#.into(),
            delete_anchors,
        ),
        spec(
            "path.mergeShapeComponents",
            "Merge Shape Components",
            r#""tolerance":px=0.1 (bakes the components' path operations into plain combined outlines, traced from the exact coverage)"#.into(),
            merge_components,
        ),
        spec(
            "path.setOperation",
            "Path Operation",
            r#""subpaths":[i,…],"op":"combine|subtract|intersect|exclude" (the shape components holding these subpaths take the operation; the first component always combines and keeps its own; the Path Operations menu with components selected)"#.into(),
            set_operation,
        ),
        spec(
            "path.duplicateComponents",
            "Duplicate Path",
            r#""components":[i,…] (subpath indices; the shape components holding them are copied),"move":[dx,dy]=[0,0] (Path Selection's ⌥-drag: the copies are appended, moved by this offset, each keeping the operation it draws with),"targets":[{"name"?,"layer"?,"components":[i,…]},…]? (several paths at once, e.g. the shape layers selected together: one History step, all or nothing; replaces the top-level target and components) (the result also has components:[first subpath of each copy]; with targets {targets:[…]})"#.into(),
            duplicate_components,
        ),
        spec(
            "path.pasteComponents",
            "Paste",
            r#""path":{subpaths:[…]} (compact form; its components are appended, moved by "move", each keeping the operation it draws with),"move":[dx,dy]=[0,0] (Path Selection's ⌘V of copied path components),"targets":[{"name"?,"layer"?,"path":{subpaths:[…]}},…]? (each path pasted into its own target, one History step, all or nothing) (the result also has components:[first subpath of each pasted component]; with targets {targets:[…]})"#.into(),
            paste_components,
        ),
        spec(
            "path.deleteComponents",
            "Delete Path",
            r#""components":[i,…] (subpath indices; the shape components holding them are removed; removing every component empties a saved path and is refused elsewhere),"deleteEmptyLayers":bool=false (a shape layer losing every component is deleted as a layer instead, in the same step),"targets":[{"name"?,"layer"?,"components":[i,…]},…]? (several paths at once, e.g. the shape layers selected together: one History step, all or nothing; replaces the top-level target and components) (Path Selection's ⌫/Delete)"#.into(),
            delete_components,
        ),
        CommandSpec {
            id: "path.componentsToNewLayer",
            label: "Layer Via Copy",
            menu: &[],
            shortcut: None,
            params: r#"{"layer":id? (a shape layer; default the active layer),"components":[i,…] (subpath indices; the shape components holding them)} → {layer} (Path Selection's ⌘J: a new shape layer right above with only these components, the same fill, stroke and effects, made active; the source is unchanged),"targets":[{"layer":id,"components":[i,…]},…]? (one new layer above each source, one History step; the new layers become the selected layers, the first one active) → {targets:[{layer},…]}"#,
            enabled: has_doc,
            run: components_to_new_layer,
            journal: true,
        },
    ]
}

#[cfg(test)]
mod tests {
    use photocraft_doc::{LayerId, PathOp, ShapeLayer};
    use serde_json::json;

    use crate::Session;

    fn session() -> Session {
        let mut s = Session::new();
        s.execute("file.new", json!({"width": 120, "height": 100, "background": "white"})).unwrap();
        s
    }

    fn square() -> serde_json::Value {
        json!({"subpaths": [{"closed": true, "knots": [[10, 10], [60, 10], [60, 60], [10, 60]]}]})
    }

    fn anchor(v: &serde_json::Value, k: usize) -> [f64; 2] {
        serde_json::from_value(v["path"]["subpaths"][0]["knots"][k]["anchor"].clone()).unwrap()
    }

    fn work(s: &Session) -> photocraft_doc::Path {
        s.active().unwrap().doc.work_path.clone().unwrap()
    }

    #[test]
    fn anchors_move_in_one_undoable_step() {
        let mut s = session();
        s.execute("path.set", json!({"path": square()})).unwrap();
        let before = work(&s);
        let r = s.execute("path.moveAnchors", json!({"anchors": [[0, 1], [0, 2]], "move": [5, -3]})).unwrap();
        assert_eq!((anchor(&r, 1), anchor(&r, 2), anchor(&r, 0)), ([65.0, 7.0], [65.0, 57.0], [10.0, 10.0]));
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Drag Anchor Points"));
        assert!(s.undo());
        assert_eq!(work(&s), before);
    }

    #[test]
    fn a_curvature_anchor_drag_reflows_the_smooth_knots() {
        let mut s = session();
        let smooth = |a: [f64; 2]| json!({"anchor": a, "in": a, "out": a, "smooth": true});
        let path = json!({"subpaths": [{"closed": true, "knots": [smooth([0.0, 50.0]), smooth([100.0, 0.0]), smooth([200.0, 50.0]), smooth([100.0, 100.0])]}]});
        s.execute("path.set", json!({"path": path})).unwrap();
        s.execute("path.moveAnchors", json!({"anchors": [[0, 1]], "move": [0, 60], "curvature": true})).unwrap();
        let p = work(&s);
        let pts = [[0.0, 50.0], [100.0, 60.0], [200.0, 50.0], [100.0, 100.0]];
        let want = photocraft_vector::edit::curvature_knots(&pts, &[false; 4], true);
        for (k, w) in p.subpaths[0].knots.iter().zip(want) {
            assert_eq!([[k.anchor.x, k.anchor.y], [k.in_ctrl.x, k.in_ctrl.y], [k.out_ctrl.x, k.out_ctrl.y]], w);
        }
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Drag Anchor Points"));
        assert!(s.execute("path.moveAnchors", json!({"anchors": [[0, 9]], "move": [1, 0], "curvature": true})).is_err());
    }

    #[test]
    fn a_curvature_convert_toggles_the_point_and_reflows() {
        let mut s = session();
        s.execute("path.set", json!({"path": square()})).unwrap();
        let before = work(&s);
        s.execute("path.convertPoint", json!({"subpath": 0, "knot": 1, "curvature": true})).unwrap();
        let k = work(&s).subpaths[0].knots[1];
        assert!(k.smooth && k.in_ctrl != k.anchor && k.out_ctrl != k.anchor, "{k:?}");
        s.execute("path.convertPoint", json!({"subpath": 0, "knot": 1, "curvature": true})).unwrap();
        assert_eq!(work(&s), before);
        assert!(s.execute("path.convertPoint", json!({"subpath": 0, "knot": 9, "curvature": true})).is_err());
    }

    #[test]
    fn a_coalesced_drag_is_one_history_step() {
        let mut s = session();
        s.execute("path.set", json!({"path": square()})).unwrap();
        let steps = s.active().unwrap().history.entries().len();
        for _ in 0..3 {
            s.execute("path.moveAnchors", json!({"anchors": [[0, 0]], "move": [1, 0], "coalesce": "drag-1"})).unwrap();
        }
        assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);
        assert_eq!(work(&s).subpaths[0].knots[0].anchor.x, 13.0);
    }

    #[test]
    fn handles_segments_and_convert_point() {
        let mut s = session();
        s.execute("path.set", json!({"path": square()})).unwrap();
        // Pull smooth handles out of the corner at (60, 10), then turn one: the other follows.
        s.execute("path.convertPoint", json!({"subpath": 0, "knot": 1, "out": [70, 10]})).unwrap();
        let r = s.execute("path.moveHandle", json!({"subpath": 0, "knot": 1, "handle": "out", "to": [60, 20]})).unwrap();
        let k = &r["path"]["subpaths"][0]["knots"][1];
        assert_eq!((k["in"].clone(), k["smooth"].clone()), (json!([60.0, 0.0]), json!(true)));
        let r = s.execute("path.moveHandle", json!({"subpath": 0, "knot": 1, "handle": "in", "to": [50, 0], "independent": true})).unwrap();
        let k = &r["path"]["subpaths"][0]["knots"][1];
        assert_eq!((k["out"].clone(), k["smooth"].clone()), (json!([60.0, 20.0]), json!(false)));
        // The straight bottom edge (2 → 3) drags with its anchors.
        let r = s.execute("path.bendSegment", json!({"subpath": 0, "knot": 2, "move": [0, 8]})).unwrap();
        assert_eq!((anchor(&r, 2), anchor(&r, 3)), ([60.0, 68.0], [10.0, 68.0]));
        let r = s.execute("path.convertPoint", json!({"subpath": 0, "knot": 1})).unwrap();
        assert_eq!(r["path"]["subpaths"][0]["knots"][1]["out"], json!([60.0, 10.0]));
    }

    #[test]
    fn shape_paths_and_vector_masks_are_edited_and_rerendered() {
        for depth in [8, 16, 32] {
            let mut s = Session::new();
            s.execute("file.new", json!({"width": 120, "height": 100, "depth": depth})).unwrap();
            let id = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
            let r = s.execute("path.moveAnchors", json!({"name": "layer", "layer": id, "anchors": [[0, 1], [0, 2]], "move": [30, 0]})).unwrap();
            assert_eq!(anchor(&r, 1), [80.0, 10.0]);
            let st = s.active().unwrap();
            let photocraft_doc::LayerContent::Shape(ShapeLayer { live, cache, .. }) = &st.doc.layer(LayerId(id)).unwrap().content else { panic!("shape") };
            assert!(live.is_none(), "an edited rectangle is a plain path now");
            assert_eq!(cache.as_ref().unwrap().content_bounds().x1, 80, "depth {depth}: re-rendered");
        }
        let mut s = session();
        let id = s.active().unwrap().active_layer.unwrap().0;
        s.execute("layer.vectorMask.add", json!({"layer": id, "path": square()})).unwrap();
        s.execute("path.moveAnchors", json!({"name": "layer", "layer": id, "anchors": [[0, 0]], "move": [-5, -5]})).unwrap();
        let vm = s.active().unwrap().doc.layer(LayerId(id)).unwrap().vector_mask.clone().unwrap();
        assert_eq!(vm.path.subpaths[0].knots[0].anchor, photocraft_geom::Point::new(5.0, 5.0));
    }

    fn curve() -> serde_json::Value {
        json!({"subpaths": [{"closed": false, "knots": [
            {"anchor": [10, 80], "in": [10, 80], "out": [10, 20]},
            {"anchor": [60, 50], "in": [40, 20], "out": [80, 80], "smooth": true},
            {"anchor": [110, 80], "in": [110, 20], "out": [110, 80]}
        ]}]})
    }

    fn knots(s: &Session) -> usize {
        work(s).subpaths.iter().map(|sp| sp.knots.len()).sum()
    }

    #[test]
    fn anchors_are_added_and_deleted_in_one_undoable_step_each() {
        let mut s = session();
        s.execute("path.set", json!({"path": curve()})).unwrap();
        let before = work(&s);
        let steps = s.active().unwrap().history.entries().len();
        let r = s.execute("path.addAnchor", json!({"subpath": 0, "knot": 0, "t": 0.5})).unwrap();
        assert_eq!(r["anchor"], json!({"subpath": 0, "knot": 1}));
        assert_eq!((knots(&s), s.active().unwrap().history.entries().len()), (4, steps + 1));
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Add Anchor Point"));
        assert!(work(&s).subpaths[0].knots[1].smooth);
        let added = work(&s);
        assert!(s.undo());
        assert_eq!(work(&s), before, "one undo restores the path exactly");
        assert!(s.redo());
        assert_eq!(work(&s), added);
        let r = s.execute("path.deleteAnchor", json!({"subpath": 0, "knot": 1})).unwrap();
        assert_eq!(r["subpathRemoved"], json!(false));
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Delete Anchor Point"));
        assert_eq!(knots(&s), 3);
        // Deleting the middle anchor of the original curve joins the ends with their own handles.
        s.execute("path.set", json!({"path": curve()})).unwrap();
        s.execute("path.deleteAnchor", json!({"subpath": 0, "knot": 1})).unwrap();
        let k = &work(&s).subpaths[0].knots;
        assert_eq!((k.len(), k[0].out_ctrl, k[1].in_ctrl), (2, before.subpaths[0].knots[0].out_ctrl, before.subpaths[0].knots[2].in_ctrl));
    }

    #[test]
    fn deleting_an_anchor_with_its_segments_opens_the_subpath_in_one_step() {
        let mut s = session();
        s.execute("path.set", json!({"path": square()})).unwrap();
        let (before, steps) = (work(&s), s.active().unwrap().history.entries().len());
        let r = s.execute("path.deleteAnchor", json!({"subpath": 0, "knot": 1, "segments": true})).unwrap();
        assert_eq!(r["subpathRemoved"], json!(false));
        let sp = &work(&s).subpaths[0];
        assert_eq!((sp.knots.len(), sp.closed), (3, false));
        assert_eq!(sp.knots[0].anchor, before.subpaths[0].knots[2].anchor, "it starts after the deleted anchor");
        assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Delete Anchor Point"));
        assert!(s.undo());
        assert_eq!(work(&s), before);
    }

    #[test]
    fn anchor_tools_edit_saved_paths_shapes_and_vector_masks() {
        let mut s = session();
        s.execute("path.set", json!({"name": "Outline", "path": square()})).unwrap();
        let r = s.execute("path.deleteAnchor", json!({"name": "Outline", "subpath": 0, "knot": 0})).unwrap();
        assert_eq!((r["path"]["subpaths"][0]["knots"].as_array().unwrap().len(), r["path"]["subpaths"][0]["closed"].clone()), (3, json!(true)));
        for depth in [8, 16, 32] {
            let mut s = Session::new();
            s.execute("file.new", json!({"width": 120, "height": 100, "depth": depth})).unwrap();
            let id = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 40, 40], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
            // Top edge, then pull the new midpoint up: the layer re-renders from the edited path.
            let r = s.execute("path.addAnchor", json!({"name": "layer", "layer": id, "subpath": 0, "knot": 0, "t": 0.5})).unwrap();
            assert_eq!(anchor(&r, 1), [30.0, 10.0]);
            s.execute("path.moveAnchors", json!({"name": "layer", "layer": id, "anchors": [[0, 1]], "move": [0, -8]})).unwrap();
            let st = s.active().unwrap();
            let photocraft_doc::LayerContent::Shape(ShapeLayer { live, cache, .. }) = &st.doc.layer(LayerId(id)).unwrap().content else { panic!("shape") };
            assert!(live.is_none());
            assert_eq!(cache.as_ref().unwrap().content_bounds().y0, 2, "depth {depth}: re-rendered");
            s.execute("path.deleteAnchor", json!({"name": "layer", "layer": id, "subpath": 0, "knot": 1})).unwrap();
            let st = s.active().unwrap();
            let photocraft_doc::LayerContent::Shape(ShapeLayer { cache, path, .. }) = &st.doc.layer(LayerId(id)).unwrap().content else { panic!("shape") };
            assert_eq!((path.subpaths[0].knots.len(), cache.as_ref().unwrap().content_bounds().y0), (4, 10), "depth {depth}");
        }
        let id = s.active().unwrap().active_layer.unwrap().0;
        s.execute("layer.vectorMask.add", json!({"layer": id, "path": square()})).unwrap();
        s.execute("path.addAnchor", json!({"name": "layer", "layer": id, "subpath": 0, "knot": 3, "t": 0.5})).unwrap();
        let vm = s.active().unwrap().doc.layer(LayerId(id)).unwrap().vector_mask.clone().unwrap();
        assert_eq!(vm.path.subpaths[0].knots[4].anchor, photocraft_geom::Point::new(10.0, 35.0), "the closing segment's midpoint");
    }

    #[test]
    fn the_last_anchor_of_a_shape_is_refused() {
        let mut s = session();
        let one = json!({"subpaths": [{"closed": false, "knots": [[10, 10], [50, 10]]}]});
        let id = s.execute("shape.create", json!({"kind": "path", "path": one, "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("path.deleteAnchor", json!({"name": "layer", "layer": id, "subpath": 0, "knot": 0})).unwrap();
        let steps = s.active().unwrap().history.entries().len();
        let e = s.execute("path.deleteAnchor", json!({"name": "layer", "layer": id, "subpath": 0, "knot": 0})).unwrap_err();
        assert!(e.to_string().contains("only anchor"), "{e}");
        assert_eq!(s.active().unwrap().history.entries().len(), steps);
    }

    /// `targets` 와 `coalesce` 를 함께 보내면 거부하고 아무것도 바꾸지 않는다.
    #[test]
    fn targets_with_coalesce_is_refused() {
        let mut s = session();
        let a = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 20, 20]})).unwrap()["layer"].as_u64().unwrap();
        let before = shape_path(&s, a);
        let steps = s.active().unwrap().history.entries().len();
        let targets = json!([{"name": "layer", "layer": a, "anchors": [[0, 0]]}]);
        let e = s.execute("path.moveAnchors", json!({"targets": targets, "move": [3, 4], "coalesce": "drag-1"})).unwrap_err();
        assert!(e.to_string().contains("coalesce"), "{e}");
        assert_eq!(shape_path(&s, a), before);
        assert_eq!(s.active().unwrap().history.entries().len(), steps);
    }

    /// Coverage of `path` at the pixel `(x, y)`.
    fn covered(path: &photocraft_doc::Path, x: i32, y: i32) -> f32 {
        photocraft_vector::fill_rasterizer(path, photocraft_vector::DEFAULT_TOLERANCE).render(photocraft_geom::Rect::from_xywh(x, y, 1, 1))[0]
    }

    /// A 10..60 square with a front 25..45 square cut out of it (Subtract Front Shape), then
    /// Merge Shape Components: plain combined outlines covering the same area, in one step.
    #[test]
    fn merge_shape_components_bakes_a_paths_operations() {
        let mut s = session();
        s.execute("path.set", json!({"path": square()})).unwrap();
        let hole = json!({"subpaths": [{"closed": true, "knots": [[25, 25], [45, 25], [45, 45], [25, 45]]}]});
        s.execute("path.set", json!({"path": hole, "op": "subtract"})).unwrap();
        let before = work(&s);
        let r = s.execute("path.mergeShapeComponents", json!({})).unwrap();
        assert_eq!(r["name"], json!("work"));
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Merge Shape Components"));
        let merged = work(&s);
        assert_eq!(merged.subpaths.len(), 2, "the outline and its hole");
        for (x, y) in [(15, 15), (35, 35), (55, 50), (5, 5)] {
            assert!((covered(&merged, x, y) - covered(&before, x, y)).abs() < 0.01, "({x}, {y})");
        }
        assert_eq!((covered(&merged, 35, 35), covered(&merged, 15, 15)), (0.0, 1.0), "the hole stays a hole");
        assert!(s.undo());
        assert_eq!(work(&s), before);
        // A saved path and a vector mask merge the same way; an inverted mask stays inverted.
        s.execute("path.set", json!({"name": "Mug", "path": square()})).unwrap();
        s.execute("path.mergeShapeComponents", json!({"name": "Mug"})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap().0;
        s.execute("layer.vectorMask.add", json!({"layer": id, "path": square()})).unwrap();
        s.execute("layer.vectorMask.edit", json!({"layer": id, "path": {"subpaths": square()["subpaths"], "inverted": true}})).unwrap();
        s.execute("path.mergeShapeComponents", json!({"name": "layer", "layer": id})).unwrap();
        let vm = s.active().unwrap().doc.layer(LayerId(id)).unwrap().vector_mask.clone().unwrap();
        assert!(vm.path.inverted && !vm.path.subpaths.is_empty());
    }

    #[test]
    fn merge_shape_components_on_a_shape_layer_rerenders_it() {
        let mut s = session();
        let id = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 50, 50], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("shape.create", json!({"kind": "rect", "rect": [25, 25, 20, 20], "addTo": id, "op": "subtract"})).unwrap();
        s.execute("path.mergeShapeComponents", json!({"name": "layer", "layer": id})).unwrap();
        let st = s.active().unwrap();
        let photocraft_doc::LayerContent::Shape(ShapeLayer { path, cache, .. }) = &st.doc.layer(LayerId(id)).unwrap().content else { panic!("shape") };
        assert_eq!(covered(path, 35, 35), 0.0);
        assert!(cache.is_some());
    }

    /// Mask components that cancel out (a square minus itself) cover nothing. Merged, the mask
    /// must still hide (or, inverted, reveal) what it did, not turn into an empty revealing mask.
    #[test]
    fn merging_a_vector_mask_to_nothing_keeps_what_it_shows() {
        for inverted in [false, true] {
            let mut s = session();
            let id = s.active().unwrap().active_layer.unwrap().0;
            let mut cancelled = square();
            cancelled["subpaths"].as_array_mut().unwrap().push(json!({"closed": true, "op": "subtract", "knots": [[10, 10], [60, 10], [60, 60], [10, 60]]}));
            cancelled["inverted"] = json!(inverted);
            s.execute("layer.vectorMask.add", json!({"layer": id, "path": cancelled})).unwrap();
            let mask = |s: &Session| s.active().unwrap().doc.layer(LayerId(id)).unwrap().vector_mask.clone().unwrap();
            let shown = |s: &Session| photocraft_vector::vector_mask_values(&mask(s), photocraft_geom::Rect::from_xywh(0, 0, 120, 100));
            let before = shown(&s);
            assert!(before.iter().all(|v| *v == if inverted { 1.0 } else { 0.0 }), "inverted {inverted}");
            s.execute("path.mergeShapeComponents", json!({"name": "layer", "layer": id})).unwrap();
            assert!(mask(&s).path.is_empty());
            assert_eq!(shown(&s), before, "inverted {inverted}");
        }
    }

    /// A hole cut with Combine by mistake becomes a hole: the component takes Subtract Front Shape,
    /// in one step, on the Work Path, a shape layer (re-rendered) and a vector mask alike.
    #[test]
    fn set_operation_changes_existing_components() {
        let mut s = session();
        let hole = json!({"subpaths": [{"closed": true, "knots": [[25, 25], [45, 25], [45, 45], [25, 45]]}]});
        s.execute("path.set", json!({"path": square()})).unwrap();
        s.execute("path.set", json!({"path": hole, "op": "combine"})).unwrap();
        assert_eq!(covered(&work(&s), 35, 35), 1.0);
        s.execute("path.setOperation", json!({"subpaths": [1], "op": "subtract"})).unwrap();
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Path Operation"));
        assert_eq!(covered(&work(&s), 35, 35), 0.0);
        assert_eq!(work(&s).subpaths[1].op, PathOp::Subtract);
        assert!(s.undo());
        assert_eq!(work(&s).subpaths[1].op, PathOp::Combine);

        let id = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 50, 50], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
        s.execute("shape.create", json!({"kind": "rect", "rect": [25, 25, 20, 20], "addTo": id, "op": "combine"})).unwrap();
        s.execute("path.setOperation", json!({"name": "layer", "layer": id, "subpaths": [1], "op": "subtract"})).unwrap();
        let st = s.active().unwrap();
        let photocraft_doc::LayerContent::Shape(ShapeLayer { path, cache, .. }) = &st.doc.layer(LayerId(id)).unwrap().content else { panic!("shape") };
        assert_eq!(covered(path, 35, 35), 0.0);
        assert!(cache.is_some());
    }

    /// A component's operation is its first subpath's: naming a joined subpath changes the head,
    /// and the joined subpaths stay joined.
    #[test]
    fn set_operation_on_a_joined_subpath_changes_its_component() {
        let mut s = session();
        let mut p = square();
        let subs = p["subpaths"].as_array_mut().unwrap();
        subs.push(json!({"closed": true, "op": "combine", "knots": [[70, 10], [110, 10], [110, 50], [70, 50]]}));
        subs.push(json!({"closed": true, "op": "join", "knots": [[80, 20], [80, 40], [100, 40], [100, 20]]}));
        s.execute("path.set", json!({"path": p})).unwrap();
        s.execute("path.setOperation", json!({"subpaths": [2], "op": "exclude"})).unwrap();
        let ops: Vec<_> = work(&s).subpaths.iter().map(|sp| sp.op).collect();
        assert_eq!(ops, [PathOp::Combine, PathOp::Exclude, PathOp::Join]);
    }

    /// The first component always draws as Combine: naming it with others changes only the
    /// others, and naming only it is refused without a History step (feedback on #7648).
    #[test]
    fn set_operation_leaves_the_first_component_combining() {
        let mut s = session();
        let hole = json!({"subpaths": [{"closed": true, "knots": [[25, 25], [45, 25], [45, 45], [25, 45]]}]});
        s.execute("path.set", json!({"path": square()})).unwrap();
        s.execute("path.set", json!({"path": hole, "op": "combine"})).unwrap();
        let steps = s.active().unwrap().history.entries().len();
        let e = s.execute("path.setOperation", json!({"subpaths": [0], "op": "subtract"})).unwrap_err().to_string();
        assert!(e.contains("first component"), "{e}");
        assert_eq!(s.active().unwrap().history.entries().len(), steps);
        s.execute("path.setOperation", json!({"subpaths": [0, 1], "op": "subtract"})).unwrap();
        let ops: Vec<_> = work(&s).subpaths.iter().map(|sp| sp.op).collect();
        assert_eq!(ops, [PathOp::Combine, PathOp::Subtract]);
        assert_eq!((covered(&work(&s), 35, 35), covered(&work(&s), 15, 15)), (0.0, 1.0));
    }

    #[test]
    fn bad_set_operation_params_change_nothing() {
        let mut s = session();
        s.execute("path.set", json!({"path": square()})).unwrap();
        let steps = s.active().unwrap().history.entries().len();
        for (p, msg) in [
            (json!({"subpaths": [0]}), "`op`"),
            (json!({"subpaths": [0], "op": "join"}), "`op`"),
            (json!({"subpaths": [0], "op": 3}), "`op`"),
            (json!({"op": "subtract"}), "`subpaths`"),
            (json!({"subpaths": [], "op": "subtract"}), "`subpaths`"),
            (json!({"subpaths": [-1], "op": "subtract"}), "index"),
            (json!({"subpaths": [7], "op": "subtract"}), "no subpath 7"),
            (json!({"subpaths": [0], "op": "subtract", "name": "Nope"}), ""),
            (json!({"subpaths": [0], "op": "subtract", "name": "layer", "layer": "x"}), "`layer`"),
        ] {
            let e = s.execute("path.setOperation", p.clone()).unwrap_err().to_string();
            assert!(e.contains(msg), "{p}: {e}");
        }
        assert_eq!(s.active().unwrap().history.entries().len(), steps);
        assert_eq!(work(&s).subpaths[0].op, PathOp::Combine);
    }

    /// Rejected merges name the problem and leave every path as it was, including the one a
    /// malformed target would otherwise have fallen back to (the Work Path, the active layer).
    #[test]
    fn bad_merge_params_change_nothing() {
        let mut s = session();
        s.execute("path.set", json!({"path": square()})).unwrap();
        let hole = json!({"subpaths": [{"closed": true, "knots": [[25, 25], [45, 25], [45, 45], [25, 45]]}]});
        s.execute("path.set", json!({"path": hole, "op": "subtract"})).unwrap();
        let id = s.active().unwrap().active_layer.unwrap().0;
        s.execute("layer.vectorMask.add", json!({"layer": id, "path": square()})).unwrap();
        let state = |s: &Session| {
            let d = s.active().unwrap();
            (d.doc.work_path.clone(), d.doc.paths.clone(), d.doc.layer(LayerId(id)).unwrap().vector_mask.clone(), d.history.entries().len())
        };
        let before = state(&s);
        for (p, msg) in [
            (json!({"tolerance": "fine"}), "tolerance"),
            (json!({"name": 5}), "`name`"),
            (json!({"name": "nope"}), "no path named"),
            (json!({"name": "layer", "layer": "x"}), "`layer`"),
            (json!({"name": "layer", "layer": 999}), "999"),
        ] {
            let e = s.execute("path.mergeShapeComponents", p.clone()).unwrap_err().to_string();
            assert!(e.contains(msg), "{p}: {e}");
            assert!(state(&s) == before, "{p}: nothing changed");
        }
    }

    /// Tracing an open subpath's fill would close it, or drop a straight one or a lone
    /// anchor (a dot under a round or square cap) entirely: the merge
    /// is refused and the path, its stroked layer and the history stay as they were.
    #[test]
    fn merge_refuses_open_subpaths() {
        for open in [json!({"closed": false, "knots": [[10, 10], [60, 60]]}), json!({"closed": false, "knots": [[70, 70]]})] {
            let mut s = session();
            let mut mixed = square();
            mixed["subpaths"].as_array_mut().unwrap().push(open);
            s.execute("path.set", json!({"path": mixed})).unwrap();
            let id = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 50, 50]})).unwrap()["layer"].as_u64().unwrap();
            s.execute("shape.edit", json!({"layer": id, "path": mixed})).unwrap();
            let state = |s: &Session| {
                let d = s.active().unwrap();
                let photocraft_doc::LayerContent::Shape(sh) = &d.doc.layer(LayerId(id)).unwrap().content else { panic!("shape") };
                (d.doc.work_path.clone(), sh.path.clone(), d.history.entries().len())
            };
            let before = state(&s);
            for (cmd, p) in [
                ("path.mergeShapeComponents", json!({})),
                ("path.mergeShapeComponents", json!({"name": "layer", "layer": id})),
                ("layer.combineShapes.mergeShapeComponents", json!({"layer": id})),
            ] {
                let e = s.execute(cmd, p.clone()).unwrap_err().to_string();
                assert!(e.contains("open subpaths"), "{cmd} {p}: {e}");
                assert!(state(&s) == before, "{cmd} {p}: nothing changed");
            }
        }
    }

    #[test]
    fn bad_params_fail_without_an_edit() {
        let mut s = session();
        assert!(s.execute("path.moveAnchors", json!({"anchors": [[0, 0]], "move": [1, 1]})).is_err(), "no work path");
        s.execute("path.set", json!({"path": square()})).unwrap();
        let steps = s.active().unwrap().history.entries().len();
        for (id, p) in [
            ("path.moveAnchors", json!({"anchors": [[0, 9]], "move": [1, 1]})),
            ("path.moveAnchors", json!({"anchors": [], "move": [1, 1]})),
            ("path.moveAnchors", json!({"anchors": [[0]], "move": [1, 1]})),
            ("path.moveAnchors", json!({"anchors": [[0, 0]], "move": [1e300, 1]})),
            ("path.moveAnchors", json!({"anchors": [[0, 0]]})),
            ("path.moveHandle", json!({"subpath": 0, "knot": 0, "handle": "up", "to": [1, 1]})),
            ("path.moveHandle", json!({"subpath": 0, "knot": 0, "handle": "in"})),
            ("path.moveHandle", json!({"subpath": -1, "knot": 0, "handle": "in", "to": [1, 1]})),
            ("path.bendSegment", json!({"subpath": 0, "knot": 0, "t": 2, "move": [1, 1]})),
            ("path.bendSegment", json!({"subpath": 5, "knot": 0, "move": [1, 1]})),
            ("path.convertPoint", json!({"subpath": 0, "knot": 4})),
            ("path.convertPoint", json!({"subpath": 0, "knot": 0, "out": "x"})),
            ("path.convertPoint", json!({"name": "nope", "subpath": 0, "knot": 0})),
            ("path.convertPoint", json!({"name": "layer", "subpath": 0, "knot": 0})),
            ("path.addAnchor", json!({"subpath": 0, "knot": 0, "t": 0})),
            ("path.addAnchor", json!({"subpath": 0, "knot": 0, "t": 1})),
            ("path.addAnchor", json!({"subpath": 0, "knot": 0, "t": -0.5})),
            ("path.addAnchor", json!({"subpath": 0, "knot": 0, "t": "half"})),
            ("path.addAnchor", json!({"subpath": 0, "knot": 4})),
            ("path.addAnchor", json!({"subpath": 1, "knot": 0})),
            ("path.addAnchor", json!({"knot": 0})),
            ("path.addAnchor", json!({"name": "nope", "subpath": 0, "knot": 0})),
            ("path.deleteAnchor", json!({"subpath": 0, "knot": 4})),
            ("path.deleteAnchor", json!({"subpath": 0, "knot": -1})),
            ("path.deleteAnchor", json!({"subpath": 0})),
            ("path.deleteAnchor", json!({"name": "layer", "subpath": 0, "knot": 0})),
        ] {
            assert!(s.execute(id, p.clone()).is_err(), "{id} {p}");
        }
        assert_eq!(s.active().unwrap().history.entries().len(), steps);
    }

    /// 여러 셰이프 레이어의 앵커를 한 단계로 옮기고, 하나가 실패하면 모두 되돌린다.
    #[test]
    fn anchors_of_several_layers_move_in_one_step() {
        let mut s = session();
        let a = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 20, 20]})).unwrap()["layer"].as_u64().unwrap();
        let b = s.execute("shape.create", json!({"kind": "rect", "rect": [50, 50, 20, 20]})).unwrap()["layer"].as_u64().unwrap();
        let (pa, pb) = (shape_path(&s, a), shape_path(&s, b));
        let steps = s.active().unwrap().history.entries().len();
        let targets = json!([{"name": "layer", "layer": a, "anchors": [[0, 0]]}, {"name": "layer", "layer": b, "anchors": [[0, 1], [0, 2]]}]);
        let r = s.execute("path.moveAnchors", json!({"targets": targets, "move": [3, 4]})).unwrap();
        assert_eq!(r["targets"].as_array().map(Vec::len), Some(2));
        let (qa, qb) = (shape_path(&s, a), shape_path(&s, b));
        assert_eq!((qa.subpaths[0].knots[0].anchor.x, qa.subpaths[0].knots[0].anchor.y), (pa.subpaths[0].knots[0].anchor.x + 3.0, pa.subpaths[0].knots[0].anchor.y + 4.0));
        assert_eq!(qa.subpaths[0].knots[1].anchor, pa.subpaths[0].knots[1].anchor);
        assert_eq!(qb.subpaths[0].knots[2].anchor.x, pb.subpaths[0].knots[2].anchor.x + 3.0);
        assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);
        assert!(s.undo());
        assert_eq!((shape_path(&s, a), shape_path(&s, b)), (pa.clone(), pb.clone()));
        // 두 번째 대상이 틀리면(없는 앵커) 첫 대상도 남지 않는다.
        let bad = json!([{"name": "layer", "layer": a, "anchors": [[0, 0]]}, {"name": "layer", "layer": b, "anchors": [[0, 9]]}]);
        assert!(s.execute("path.moveAnchors", json!({"targets": bad, "move": [3, 4]})).is_err());
        assert_eq!((shape_path(&s, a), shape_path(&s, b)), (pa, pb));
        assert_eq!(s.active().unwrap().history.entries().len(), steps);
    }

    /// 선택한 앵커를 한 단계로 지운다: 닫힌 서브패스는 열리고, 모두 지우면 거부한다.
    #[test]
    fn selected_anchors_delete_in_one_undoable_step() {
        let mut s = session();
        let a = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 20, 20]})).unwrap()["layer"].as_u64().unwrap();
        let b = s.execute("shape.create", json!({"kind": "rect", "rect": [50, 50, 20, 20]})).unwrap()["layer"].as_u64().unwrap();
        let (pa, pb) = (shape_path(&s, a), shape_path(&s, b));
        let steps = s.active().unwrap().history.entries().len();
        s.execute("path.deleteAnchors", json!({"name": "layer", "layer": a, "anchors": [[0, 0], [0, 2]]})).unwrap();
        let q = shape_path(&s, a);
        assert_eq!(q.subpaths.len(), 2, "two kept anchors are not neighbours: two open pieces");
        assert!(q.subpaths.iter().all(|sp| !sp.closed && sp.knots.len() == 1));
        assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);
        assert!(s.undo());
        assert_eq!(shape_path(&s, a), pa);
        let all = json!({"name": "layer", "layer": a, "anchors": [[0, 0], [0, 1], [0, 2], [0, 3]]});
        assert!(s.execute("path.deleteAnchors", all).is_err());
        assert_eq!(shape_path(&s, a), pa);
        let targets = json!([{"name": "layer", "layer": a, "anchors": [[0, 1]]}, {"name": "layer", "layer": b, "anchors": [[0, 3]]}]);
        s.execute("path.deleteAnchors", json!({"targets": targets})).unwrap();
        assert_eq!((shape_path(&s, a).subpaths[0].knots.len(), shape_path(&s, b).subpaths[0].knots.len()), (3, 3));
        assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);
        assert!(s.undo());
        assert_eq!((shape_path(&s, a), shape_path(&s, b)), (pa, pb));
    }

    /// 셰이프 레이어: 사각형 A 와, Join 서브패스가 붙은 사각형 B(빼기) 두 컴포넌트.
    fn two_component_shape(s: &mut Session) -> u64 {
        let id = s.execute("shape.create", json!({"kind": "rect", "rect": [10, 10, 30, 30], "fill": "#ff0000"})).unwrap()["layer"].as_u64().unwrap();
        let b = json!({"subpaths": [
            {"closed": true, "knots": [[10, 10], [40, 10], [40, 40], [10, 40]]},
            {"closed": true, "op": "subtract", "knots": [[60, 10], [90, 10], [90, 40], [60, 40]]},
            {"closed": true, "op": "join", "knots": [[70, 20], [70, 30], [80, 30], [80, 20]]},
        ]});
        s.execute("shape.edit", json!({"layer": id, "path": b})).unwrap();
        id
    }

    fn shape_path(s: &Session, id: u64) -> photocraft_doc::Path {
        match &s.active().unwrap().doc.layer(LayerId(id)).unwrap().content {
            photocraft_doc::LayerContent::Shape(sh) => sh.path.clone(),
            _ => panic!("shape"),
        }
    }

    /// 컴포넌트 복제: Join 서브패스까지 통째로, 그려지던 연산으로 옮겨 붙이고 한 단계로 되돌린다.
    #[test]
    fn duplicate_components_appends_moved_copies_in_one_step() {
        let mut s = session();
        let id = two_component_shape(&mut s);
        let before = shape_path(&s, id);
        let steps = s.active().unwrap().history.entries().len();
        let r = s.execute("path.duplicateComponents", json!({"name": "layer", "layer": id, "components": [2, 0], "move": [5, 50]})).unwrap();
        assert_eq!(r["components"], json!([3, 4]));
        let p = shape_path(&s, id);
        assert_eq!(p.subpaths.len(), 6);
        assert_eq!(p.components().len(), 4);
        assert_eq!(p.subpaths[..3], before.subpaths[..], "originals stay");
        let ops: Vec<_> = p.subpaths[3..].iter().map(|sp| sp.op).collect();
        assert_eq!(ops, [PathOp::Combine, PathOp::Subtract, PathOp::Join]);
        assert_eq!((p.subpaths[4].knots[0].anchor.x, p.subpaths[4].knots[0].anchor.y), (65.0, 60.0));
        assert_eq!(s.active().unwrap().history.entries().len(), steps + 1);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Duplicate Path"));
        assert!(s.undo());
        assert_eq!(shape_path(&s, id), before);
    }

    /// 컴포넌트 삭제: Join 서브패스도 함께 지우고, 모두 지우는 것은 셰이프·Work Path 에서 거부,
    /// 저장된 패스는 비운다.
    #[test]
    fn delete_components_removes_whole_components() {
        let mut s = session();
        let id = two_component_shape(&mut s);
        let before = shape_path(&s, id);
        s.execute("path.deleteComponents", json!({"name": "layer", "layer": id, "components": [2]})).unwrap();
        assert_eq!(shape_path(&s, id).subpaths, before.subpaths[..1]);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Delete Path"));
        assert!(s.undo());
        assert_eq!(shape_path(&s, id), before);
        let steps = s.active().unwrap().history.entries().len();
        assert!(s.execute("path.deleteComponents", json!({"name": "layer", "layer": id, "components": [0, 1]})).is_err());
        assert!(s.execute("path.deleteComponents", json!({"name": "layer", "layer": id, "components": [9]})).is_err());
        s.execute("path.set", json!({"path": square()})).unwrap();
        let steps_work = s.active().unwrap().history.entries().len();
        assert!(s.execute("path.deleteComponents", json!({"components": [0]})).is_err(), "the Work Path is not emptied");
        assert_eq!(s.active().unwrap().history.entries().len(), steps_work);
        assert!(steps_work > steps);
        s.execute("path.set", json!({"name": "Saved", "path": square()})).unwrap();
        s.execute("path.deleteComponents", json!({"name": "Saved", "components": [0]})).unwrap();
    }

    /// 붙여넣기: 복사한 컴포넌트를 제자리에 붙이고, 첫 컴포넌트의 연산은 Combine 으로 붙는다.
    #[test]
    fn paste_components_appends_in_place() {
        let mut s = session();
        let id = two_component_shape(&mut s);
        let clip = json!({"subpaths": [{"closed": true, "op": "subtract", "knots": [[0, 0], [5, 0], [5, 5]]}, {"closed": true, "op": "join", "knots": [[1, 1], [2, 1], [2, 2]]}]});
        let r = s.execute("path.pasteComponents", json!({"name": "layer", "layer": id, "path": clip})).unwrap();
        assert_eq!(r["components"], json!([3]));
        let p = shape_path(&s, id);
        assert_eq!((p.subpaths.len(), p.subpaths[3].op, p.subpaths[4].op), (5, PathOp::Combine, PathOp::Join));
        assert_eq!(p.subpaths[3].knots[1].anchor.x, 5.0);
        assert_eq!(s.active().unwrap().history.undo_label(), Some("Paste"));
        assert!(s.execute("path.pasteComponents", json!({"name": "layer", "layer": id, "path": {"subpaths": []}})).is_err());
    }

    /// ⌘J: 고른 컴포넌트만 담은 새 셰이프 레이어가 원본 바로 위에 생기고 활성화된다(원본 불변, 한 단계).
    #[test]
    fn components_to_new_layer_copies_into_a_layer_above() {
        let mut s = session();
        let id = two_component_shape(&mut s);
        let before = shape_path(&s, id);
        let n = s.active().unwrap().doc.layers.len();
        let steps = s.active().unwrap().history.entries().len();
        let r = s.execute("path.componentsToNewLayer", json!({"layer": id, "components": [1]})).unwrap();
        let nid = r["layer"].as_u64().unwrap();
        let st = s.active().unwrap();
        assert_eq!((st.doc.layers.len(), st.active_layer, st.history.entries().len()), (n + 1, Some(LayerId(nid)), steps + 1));
        let ids: Vec<u64> = st.doc.layers.iter().map(|l| l.id.0).collect();
        let at = ids.iter().position(|i| *i == id).unwrap();
        assert_eq!(ids.get(at + 1), Some(&nid), "right above the source");
        let p = shape_path(&s, nid);
        assert_eq!(p.subpaths.len(), 2, "the component with its joined subpath");
        assert_eq!((p.subpaths[0].op, p.subpaths[1].op), (PathOp::Subtract, PathOp::Join));
        assert_eq!(shape_path(&s, id), before, "the source is unchanged");
        let photocraft_doc::LayerContent::Shape(sh) = &s.active().unwrap().doc.layer(LayerId(nid)).unwrap().content else { panic!("shape") };
        assert!(sh.cache.is_some());
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc.layers.len(), n);
        s.execute("path.set", json!({"path": square()})).unwrap();
        let bg = s.active().unwrap().doc.layers[0].id.0;
        assert!(s.execute("path.componentsToNewLayer", json!({"layer": bg, "components": [0]})).is_err());
    }
    /// `targets`: 컴포넌트 복제·붙여넣기·삭제·⌘J 를 여러 셰이프 레이어에 한 단계로, 실패하면 모두 되돌린다.
    #[test]
    fn component_commands_take_several_targets_in_one_step() {
        let mut s = session();
        let a = two_component_shape(&mut s);
        let b = two_component_shape(&mut s);
        let (pa, pb) = (shape_path(&s, a), shape_path(&s, b));
        let len = |s: &Session| s.active().unwrap().history.entries().len();
        let steps = len(&s);
        let t = |id: u64, c: &[usize]| json!({"name": "layer", "layer": id, "components": c});
        let r = s.execute("path.duplicateComponents", json!({"targets": [t(a, &[0]), t(b, &[1])], "move": [3, 4]})).unwrap();
        assert_eq!(r["targets"][1]["components"], json!([3]));
        assert_eq!((shape_path(&s, a).subpaths.len(), shape_path(&s, b).subpaths.len(), len(&s)), (4, 5, steps + 1));
        assert!(s.undo());
        assert_eq!((shape_path(&s, a), shape_path(&s, b)), (pa.clone(), pb.clone()));
        // 하나라도 실패하면 아무것도 바뀌지 않는다.
        assert!(s.execute("path.duplicateComponents", json!({"targets": [t(a, &[0]), t(b, &[9])]})).is_err());
        assert_eq!((shape_path(&s, a), len(&s)), (pa.clone(), steps));
        assert!(s.execute("path.duplicateComponents", json!({"targets": [t(a, &[0])], "coalesce": "x"})).is_err());

        let clip = json!({"subpaths": [{"closed": true, "knots": [[0, 0], [5, 0], [5, 5]]}]});
        s.execute("path.pasteComponents", json!({"targets": [{"name": "layer", "layer": a, "path": clip}, {"name": "layer", "layer": b, "path": clip}]})).unwrap();
        assert_eq!((shape_path(&s, a).subpaths.len(), shape_path(&s, b).subpaths.len(), len(&s)), (4, 4, steps + 1));
        assert!(s.undo());

        // 모든 컴포넌트를 지우는 레이어는 deleteEmptyLayers 로 레이어째 지운다(한 단계).
        let n = s.active().unwrap().doc.layers.len();
        s.execute("path.deleteComponents", json!({"targets": [t(a, &[0, 1]), t(b, &[1])], "deleteEmptyLayers": true})).unwrap();
        let st = s.active().unwrap();
        assert!(st.doc.layer(LayerId(a)).is_none());
        assert_eq!((st.doc.layers.len(), shape_path(&s, b).subpaths.len(), len(&s)), (n - 1, 1, steps + 1));
        assert!(s.undo());
        assert_eq!((shape_path(&s, a), shape_path(&s, b)), (pa.clone(), pb.clone()));
        assert!(s.execute("path.deleteComponents", json!({"targets": [t(a, &[0, 1]), t(b, &[1])]})).is_err(), "without the flag a shape is not emptied");
        assert_eq!((shape_path(&s, b), len(&s)), (pb.clone(), steps));

        let r = s.execute("path.componentsToNewLayer", json!({"targets": [{"layer": a, "components": [0]}, {"layer": b, "components": [1]}]})).unwrap();
        let ids: Vec<LayerId> = r["targets"].as_array().unwrap().iter().map(|t| LayerId(t["layer"].as_u64().unwrap())).collect();
        let st = s.active().unwrap();
        assert_eq!((st.doc.layers.len(), st.active_layer, len(&s)), (n + 2, Some(ids[0]), steps + 1));
        assert_eq!(st.selected_layers(), ids, "the new layers are selected");
        assert_eq!(shape_path(&s, ids[1].0).subpaths.len(), 2);
        assert!(s.undo());
        assert_eq!(s.active().unwrap().doc.layers.len(), n);
    }
}

#[cfg(test)]
#[path = "path_delete_last_anchor_tests.rs"]
mod path_delete_last_anchor_tests;
