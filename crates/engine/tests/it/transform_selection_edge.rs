//! Shrinking a selected part of an opaque layer must not lighten the pixels along the moved
//! piece's outline: the bicubic pre-reduction of the warp used to fade the piece's edge row into
//! transparency, and the edge then rang lighter than the layer.
use photocraft_geom::Rect;
use serde_json::json;

#[test]
fn shrunk_selection_keeps_the_layer_colour_at_its_edge() {
    let cream = [254.0 / 255.0, 238.0 / 255.0, 185.0 / 255.0, 1.0];
    for (scale, fx, fy) in [(0.7f64, 0.37, 0.61), (0.85, 0.5, 0.25), (0.6, 0.13, 0.9), (0.95, 0.3, 0.3)] {
        let mut s = photocraft_engine::Session::new();
        s.execute("file.new", json!({"width": 300, "height": 200, "background": "white"})).unwrap();
        s.execute("layer.new.layer", json!({})).unwrap();
        s.edit("paint", |doc, active| {
            doc.layer_mut(active.unwrap()).unwrap().surface_mut().unwrap().fill_rect(Rect::new(0, 0, 300, 200), &cream);
            Ok(())
        })
        .unwrap();
        s.execute("select.rect", json!({"x": 55, "y": 60, "width": 140, "height": 70})).unwrap();
        // The top-left corner stays near its place, as when a corner is dragged, off by a fraction.
        let (x, y) = (55.0 + fx, 60.0 + fy);
        let quad = [[x, y], [x + 140.0 * scale, y], [x + 140.0 * scale, y + 70.0 * scale], [x, y + 70.0 * scale]];
        s.execute("edit.transform", json!({"rect": [55, 60, 195, 130], "quad": quad, "interpolation": "bicubic"})).unwrap();
        let st = s.active().unwrap();
        let surf = st.doc.layer(st.active_layer.unwrap()).unwrap().surface().unwrap();
        for (i, p) in surf.read_region(Rect::new(0, 0, 300, 200)).chunks_exact(4).enumerate() {
            if p[3] <= 0.0 {
                continue;
            }
            let lighter = p[..3].iter().zip(&cream).map(|(a, b)| (a - b) * 255.0).fold(f32::MIN, f32::max);
            assert!(lighter <= 1.0, "scale {scale}: +{lighter:.1} lighter than the layer at ({}, {})", i % 300, i / 300);
        }
    }
}
