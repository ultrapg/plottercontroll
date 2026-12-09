use crate::geometry::{rdp_simplify, BoundingBox, PathData, Point};

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct HatchConfig {
    pub enabled: bool,
    pub spacing: f64,
    pub angle_deg: f64,
    pub cross_hatch: bool,
    pub serpentine: bool,
}

impl Default for HatchConfig {
    fn default() -> Self {
        HatchConfig {
            enabled: false,
            spacing: 1.0,
            angle_deg: 45.0,
            cross_hatch: false,
            serpentine: true,
        }
    }
}

pub fn generate_angled_hatch(paths: &[PathData], config: &HatchConfig) -> Vec<PathData> {
    if !config.enabled || config.spacing <= 0.0 {
        return Vec::new();
    }

    let closed: Vec<&PathData> = paths
        .iter()
        .filter(|p| p.closed && p.points.len() >= 3)
        .collect();
    if closed.is_empty() {
        return Vec::new();
    }

    let mut result = single_pass_hatch(&closed, config.spacing, config.angle_deg, config.serpentine);
    if config.cross_hatch {
        let second = single_pass_hatch(
            &closed,
            config.spacing,
            config.angle_deg + 90.0,
            config.serpentine,
        );
        result.extend(second);
    }
    result
}

fn single_pass_hatch(
    closed: &[&PathData],
    spacing: f64,
    angle_deg: f64,
    serpentine: bool,
) -> Vec<PathData> {
    let mut all_bbox = BoundingBox::empty();
    for p in closed {
        all_bbox = all_bbox.union(&p.bbox());
    }
    if all_bbox.is_empty() {
        return Vec::new();
    }

    let center = all_bbox.center();
    let angle_rad = angle_deg.to_radians();

    let rotated: Vec<PathData> = closed
        .iter()
        .map(|p| {
            let mut c = (*p).clone();
            if angle_rad.abs() > 1e-9 {
                c.rotate_around(center, -angle_rad);
            }
            c
        })
        .collect();

    let rot_bbox = BoundingBox::from_paths(&rotated);
    let height = rot_bbox.height();
    if height <= 0.0 {
        return Vec::new();
    }

    let mut step = spacing.max(0.1);
    const MAX_SCANLINES: usize = 4000;
    if (height / step).ceil() as usize > MAX_SCANLINES {
        step = height / MAX_SCANLINES as f64;
    }

    let mut fill_paths = Vec::new();
    let mut y = rot_bbox.min_y + step * 0.5;
    let mut line_idx = 0usize;

    while y < rot_bbox.max_y {
        let mut intersections = Vec::new();
        for path in &rotated {
            let n = path.points.len();
            for i in 0..n {
                let j = (i + 1) % n;
                let p1 = path.points[i];
                let p2 = path.points[j];
                if (p1.y < y && p2.y >= y) || (p2.y < y && p1.y >= y) {
                    let t = (y - p1.y) / (p2.y - p1.y);
                    intersections.push(p1.x + t * (p2.x - p1.x));
                }
            }
        }

        intersections.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mut row_segs: Vec<(f64, f64)> = intersections
            .chunks_exact(2)
            .filter_map(|pair| {
                if (pair[1] - pair[0]).abs() > 1e-6 {
                    Some((pair[0], pair[1]))
                } else {
                    None
                }
            })
            .collect();

        if serpentine && line_idx % 2 == 1 {
            row_segs.reverse();
            for (x0, x1) in row_segs {
                let mut seg = PathData {
                    points: vec![Point::new(x1, y), Point::new(x0, y)],
                    closed: false,
                };
                if angle_rad.abs() > 1e-9 {
                    seg.rotate_around(center, angle_rad);
                }
                fill_paths.push(seg);
            }
        } else {
            for (x0, x1) in row_segs {
                let mut seg = PathData {
                    points: vec![Point::new(x0, y), Point::new(x1, y)],
                    closed: false,
                };
                if angle_rad.abs() > 1e-9 {
                    seg.rotate_around(center, angle_rad);
                }
                fill_paths.push(seg);
            }
        }

        y += step;
        line_idx += 1;
    }

    fill_paths
}

/// Clip polylines cleanly against an axis-aligned rectangle using Liang-Barsky.
pub fn clip_paths_to_rect(
    paths: &[PathData],
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
) -> Vec<PathData> {
    let mut out = Vec::new();
    for path in paths {
        if path.points.len() < 2 {
            continue;
        }

        let mut segs: Vec<(Point, Point)> = path
            .points
            .windows(2)
            .map(|w| (w[0], w[1]))
            .collect();
        if path.closed && path.points.len() > 2 {
            let first = path.points[0];
            let last = *path.points.last().unwrap();
            if first.distance_to(last) > 1e-9 {
                segs.push((last, first));
            }
        }

        let mut current: Option<PathData> = None;
        for (a, b) in segs {
            if let Some((ca, cb)) = clip_segment(a, b, min_x, min_y, max_x, max_y) {
                if let Some(ref mut cur) = current {
                    let prev_end = *cur.points.last().unwrap();
                    if prev_end.distance_to(ca) < 1e-6 {
                        cur.points.push(cb);
                        continue;
                    }
                    // Discontinuity due to clipping boundary: flush and start new polyline
                    out.push(cur.clone());
                    current = Some(PathData {
                        points: vec![ca, cb],
                        closed: false,
                    });
                } else {
                    current = Some(PathData {
                        points: vec![ca, cb],
                        closed: false,
                    });
                }
            } else if let Some(cur) = current.take() {
                if cur.points.len() >= 2 {
                    out.push(cur);
                }
            }
        }
        if let Some(mut cur) = current {
            if cur.points.len() >= 2 {
                // Restore closed flag only if the polyline wasn't split and ends back at start
                if path.closed && cur.points.len() > 3 {
                    let first = cur.points[0];
                    let last = *cur.points.last().unwrap();
                    if first.distance_to(last) < 1e-6 {
                        cur.points.pop();
                        cur.closed = true;
                    }
                }
                out.push(cur);
            }
        }
    }
    out
}

fn clip_segment(
    a: Point,
    b: Point,
    min_x: f64,
    min_y: f64,
    max_x: f64,
    max_y: f64,
) -> Option<(Point, Point)> {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    let p = [-dx, dx, -dy, dy];
    let q = [a.x - min_x, max_x - a.x, a.y - min_y, max_y - a.y];

    let mut t0 = 0.0_f64;
    let mut t1 = 1.0_f64;

    for i in 0..4 {
        if p[i].abs() < 1e-12 {
            if q[i] < 0.0 {
                return None;
            }
        } else {
            let r = q[i] / p[i];
            if p[i] < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
            if t0 > t1 {
                return None;
            }
        }
    }

    Some((
        Point::new(a.x + t0 * dx, a.y + t0 * dy),
        Point::new(a.x + t1 * dx, a.y + t1 * dy),
    ))
}

pub fn simplify_paths_rdp(paths: &[PathData], epsilon: f64) -> Vec<PathData> {
    let eps = epsilon.max(0.01);
    paths
        .iter()
        .filter_map(|p| {
            let pts = rdp_simplify(&p.points, eps);
            if pts.len() >= 2 {
                Some(PathData {
                    points: pts,
                    closed: p.closed,
                })
            } else {
                None
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(x0: f64, y0: f64, x1: f64, y1: f64) -> PathData {
        PathData {
            points: vec![
                Point::new(x0, y0),
                Point::new(x1, y0),
                Point::new(x1, y1),
                Point::new(x0, y1),
            ],
            closed: true,
        }
    }

    #[test]
    fn test_horizontal_and_serpentine_hatch() {
        let sq = vec![square(0.0, 0.0, 10.0, 10.0)];
        let cfg = HatchConfig {
            enabled: true,
            spacing: 2.0,
            angle_deg: 0.0,
            cross_hatch: false,
            serpentine: true,
        };
        let fill = generate_angled_hatch(&sq, &cfg);
        assert_eq!(fill.len(), 5);
        // Line 0 goes left->right, line 1 goes right->left
        assert!(fill[0].points[0].x < fill[0].points[1].x);
        assert!(fill[1].points[0].x > fill[1].points[1].x);
    }

    #[test]
    fn test_angled_and_cross_hatch() {
        let sq = vec![square(0.0, 0.0, 20.0, 20.0)];
        let cfg = HatchConfig {
            enabled: true,
            spacing: 2.0,
            angle_deg: 45.0,
            cross_hatch: true,
            serpentine: true,
        };
        let fill = generate_angled_hatch(&sq, &cfg);
        assert!(!fill.is_empty());
        // Cross hatch produces twice as many passes as single pass
        let single_cfg = HatchConfig {
            cross_hatch: false,
            ..cfg
        };
        let single = generate_angled_hatch(&sq, &single_cfg);
        assert_eq!(fill.len(), single.len() * 2);
    }

    #[test]
    fn test_hatch_excludes_interior_hole() {
        let outer = square(0.0, 0.0, 20.0, 20.0);
        let hole = square(6.0, 6.0, 14.0, 14.0);
        let cfg = HatchConfig {
            enabled: true,
            spacing: 2.0,
            angle_deg: 0.0,
            cross_hatch: false,
            serpentine: false,
        };
        let fill = generate_angled_hatch(&[outer, hole], &cfg);
        // Scanline through y=9.0 should be split into two segments: [0..6] and [14..20]
        let mid_segs: Vec<&PathData> = fill
            .iter()
            .filter(|p| (p.points[0].y - 9.0).abs() < 0.01)
            .collect();
        assert_eq!(mid_segs.len(), 2);
        assert!((mid_segs[0].points[1].x - 6.0).abs() < 1e-6);
        assert!((mid_segs[1].points[0].x - 14.0).abs() < 1e-6);
    }

    #[test]
    fn test_clip_paths_to_rect() {
        // Line partially outside
        let line = PathData {
            points: vec![Point::new(-5.0, 5.0), Point::new(15.0, 5.0)],
            closed: false,
        };
        let clipped = clip_paths_to_rect(&[line], 0.0, 0.0, 10.0, 10.0);
        assert_eq!(clipped.len(), 1);
        assert!((clipped[0].points[0].x - 0.0).abs() < 1e-6);
        assert!((clipped[0].points[1].x - 10.0).abs() < 1e-6);

        // Fully outside
        let outside = PathData {
            points: vec![Point::new(-10.0, -5.0), Point::new(-1.0, -5.0)],
            closed: false,
        };
        assert!(clip_paths_to_rect(&[outside], 0.0, 0.0, 10.0, 10.0).is_empty());

        // Fully inside closed square preserves closed flag
        let inside_sq = square(2.0, 2.0, 8.0, 8.0);
        let clipped_sq = clip_paths_to_rect(&[inside_sq], 0.0, 0.0, 10.0, 10.0);
        assert_eq!(clipped_sq.len(), 1);
        assert!(clipped_sq[0].closed);
        assert_eq!(clipped_sq[0].points.len(), 4);
    }

    #[test]
    fn test_simplify_paths_rdp() {
        let p = PathData {
            points: vec![
                Point::new(0.0, 0.0),
                Point::new(5.0, 0.01),
                Point::new(10.0, 0.0),
            ],
            closed: false,
        };
        let out = simplify_paths_rdp(&[p], 0.1);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].points.len(), 2);
    }
}
