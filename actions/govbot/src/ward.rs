//! Which Chicago ward a point is in, from the city's ward boundaries (GeoJSON) on this
//! computer. Pure geometry: nothing is fetched and the point is not kept.

use crate::reps::Point;
use serde_json::Value;

/// The ward number (no leading zeros) whose boundary holds `p`, or None when the point is in
/// no ward or the file has none we can read. Features carry the number in `ward`, `WARD`,
/// `ward_id` or `Ward`; geometry is Polygon or MultiPolygon (holes respected).
pub fn ward_for(geojson: &Value, p: Point) -> Option<String> {
    ward_hit(geojson, p).map(|h| h.ward)
}

/// A ward, and whether the point is within [`NEAR_METRES`] of its boundary (an address close
/// to a ward line can be on either side once the geocoder's own error is counted).
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub ward: String,
    pub near_line: bool,
}

pub const NEAR_METRES: f64 = 50.0;

pub fn ward_hit(geojson: &Value, p: Point) -> Option<Hit> {
    for f in geojson.get("features")?.as_array()? {
        let Some(geom) = f.get("geometry") else { continue };
        let polygons: Vec<&Value> = match geom.get("type").and_then(Value::as_str) {
            Some("Polygon") => vec![geom.get("coordinates")?],
            Some("MultiPolygon") => geom.get("coordinates")?.as_array()?.iter().collect(),
            _ => continue,
        };
        if let Some(poly) = polygons.iter().find(|poly| in_polygon(poly, p)) {
            let near_line = distance_to_rings(poly, p) <= NEAR_METRES;
            let props = f.get("properties")?;
            for k in ["ward", "WARD", "ward_id", "Ward"] {
                if let Some(v) = props.get(k) {
                    let text = v.as_str().map(String::from).or_else(|| v.as_f64().map(|n| (n as i64).to_string()))?;
                    return Some(text.trim_start_matches('0').to_string()).filter(|t| !t.is_empty()).map(|ward| Hit { ward, near_line });
                }
            }
        }
    }
    None
}

/// Metres from `p` to the nearest edge of any ring of one polygon (a local flat-earth
/// approximation, fine over a city).
fn distance_to_rings(rings: &Value, p: Point) -> f64 {
    let (kx, ky) = (111_320.0 * p.lat.to_radians().cos(), 110_540.0);
    let mut best = f64::INFINITY;
    for ring in rings.as_array().into_iter().flatten() {
        let pts: Vec<(f64, f64)> = ring
            .as_array()
            .map(|a| a.iter().filter_map(|c| Some(((c.get(0)?.as_f64()? - p.lon) * kx, (c.get(1)?.as_f64()? - p.lat) * ky))).collect())
            .unwrap_or_default();
        for w in pts.windows(2) {
            let ((x1, y1), (x2, y2)) = (w[0], w[1]);
            let (dx, dy) = (x2 - x1, y2 - y1);
            let len2 = dx * dx + dy * dy;
            let t = if len2 == 0.0 { 0.0 } else { (-(x1 * dx + y1 * dy) / len2).clamp(0.0, 1.0) };
            let (cx, cy) = (x1 + t * dx, y1 + t * dy);
            best = best.min((cx * cx + cy * cy).sqrt());
        }
    }
    best
}

/// `rings` is [outer, hole, hole...]; inside means in the outer ring and in no hole.
fn in_polygon(rings: &Value, p: Point) -> bool {
    let Some(rings) = rings.as_array() else { return false };
    let mut it = rings.iter();
    let Some(outer) = it.next() else { return false };
    inside(outer, p) && !it.any(|hole| inside(hole, p))
}

/// Ray casting: a ray from the point towards +lon crosses the ring's edges an odd number of
/// times when the point is inside. GeoJSON positions are [lon, lat].
fn inside(ring: &Value, p: Point) -> bool {
    let pts: Vec<(f64, f64)> = ring
        .as_array()
        .map(|a| a.iter().filter_map(|c| Some((c.get(0)?.as_f64()?, c.get(1)?.as_f64()?))).collect())
        .unwrap_or_default();
    let mut inside = false;
    let mut j = pts.len().wrapping_sub(1);
    for i in 0..pts.len() {
        let (xi, yi) = pts[i];
        let (xj, yj) = pts[j];
        if (yi > p.lat) != (yj > p.lat) && p.lon < (xj - xi) * (p.lat - yi) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> Value {
        json!([[x0, y0], [x1, y0], [x1, y1], [x0, y1], [x0, y0]])
    }

    #[test]
    fn finds_the_ward_and_respects_holes_and_multipolygons() {
        let g = json!({"type": "FeatureCollection", "features": [
            {"properties": {"ward": "04"}, "geometry": {"type": "Polygon", "coordinates": [square(0.0, 0.0, 10.0, 10.0), square(4.0, 4.0, 6.0, 6.0)]}},
            {"properties": {"WARD": 42}, "geometry": {"type": "MultiPolygon", "coordinates": [[square(20.0, 0.0, 30.0, 10.0)], [square(40.0, 0.0, 50.0, 10.0)]]}},
            {"properties": {"ward": "7"}, "geometry": null},
        ]});
        let at = |lat, lon| ward_for(&g, Point { lat, lon });
        assert_eq!(at(2.0, 2.0).as_deref(), Some("4"), "leading zeros go");
        assert_eq!(at(5.0, 5.0), None, "inside the hole");
        assert_eq!(at(5.0, 45.0).as_deref(), Some("42"), "second part of a MultiPolygon");
        assert_eq!(at(5.0, 15.0), None, "between wards");
        // 0.0001 degrees of longitude is about 8 m at this latitude: near the line; 2.0 is far from it.
        assert!(ward_hit(&g, Point { lat: 2.0, lon: 0.0001 }).unwrap().near_line);
        assert!(!ward_hit(&g, Point { lat: 2.0, lon: 2.0 }).unwrap().near_line);
        assert_eq!(ward_for(&json!({"nope": 1}), Point { lat: 1.0, lon: 1.0 }), None);
    }
}
