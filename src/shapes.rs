use crate::geometry::{PathData, Point};
use std::f64::consts::PI;

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum ShapeKind {
    Rectangle {
        width: f64,
        height: f64,
        corner_radius: f64,
    },
    Ellipse {
        rx: f64,
        ry: f64,
        segments: usize,
    },
    Polygon {
        radius: f64,
        sides: usize,
    },
    Star {
        outer_radius: f64,
        inner_radius: f64,
        points: usize,
    },
    Line {
        dx: f64,
        dy: f64,
    },
    Spiral {
        turns: f64,
        start_radius: f64,
        end_radius: f64,
        points_per_turn: usize,
    },
    GridPattern {
        width: f64,
        height: f64,
        cols: usize,
        rows: usize,
    },
}

pub fn default_shape_name(kind: &ShapeKind) -> String {
    match kind {
        ShapeKind::Rectangle { .. } => "Rectangle".to_string(),
        ShapeKind::Ellipse { .. } => "Ellipse".to_string(),
        ShapeKind::Polygon { sides, .. } => format!("{}-gon", (*sides).clamp(3, 64)),
        ShapeKind::Star { points, .. } => format!("{}-pt Star", (*points).clamp(3, 64)),
        ShapeKind::Line { .. } => "Line".to_string(),
        ShapeKind::Spiral { .. } => "Spiral".to_string(),
        ShapeKind::GridPattern { cols, rows, .. } => {
            format!("Grid {}x{}", (*cols).max(1), (*rows).max(1))
        }
    }
}

pub fn generate_shape_paths(kind: &ShapeKind) -> Vec<PathData> {
    match *kind {
        ShapeKind::Rectangle {
            width,
            height,
            corner_radius,
        } => vec![generate_rectangle(width, height, corner_radius)],
        ShapeKind::Ellipse { rx, ry, segments } => vec![generate_ellipse(rx, ry, segments)],
        ShapeKind::Polygon { radius, sides } => vec![generate_polygon(radius, sides)],
        ShapeKind::Star {
            outer_radius,
            inner_radius,
            points,
        } => vec![generate_star(outer_radius, inner_radius, points)],
        ShapeKind::Line { dx, dy } => vec![generate_line(dx, dy)],
        ShapeKind::Spiral {
            turns,
            start_radius,
            end_radius,
            points_per_turn,
        } => vec![generate_spiral(turns, start_radius, end_radius, points_per_turn)],
        ShapeKind::GridPattern {
            width,
            height,
            cols,
            rows,
        } => generate_grid_pattern(width, height, cols, rows),
    }
}

fn generate_rectangle(width: f64, height: f64, corner_radius: f64) -> PathData {
    let w = width.abs().max(0.1);
    let h = height.abs().max(0.1);
    let hw = w / 2.0;
    let hh = h / 2.0;
    let r = corner_radius.max(0.0).min(hw).min(hh);

    if r <= 0.01 {
        return PathData {
            points: vec![
                Point::new(-hw, -hh),
                Point::new(hw, -hh),
                Point::new(hw, hh),
                Point::new(-hw, hh),
            ],
            closed: true,
        };
    }

    let arc_steps = 8;
    let corners = [
        (Point::new(hw - r, -hh + r), -PI / 2.0, 0.0),       // bottom-right
        (Point::new(hw - r, hh - r), 0.0, PI / 2.0),         // top-right
        (Point::new(-hw + r, hh - r), PI / 2.0, PI),         // top-left
        (Point::new(-hw + r, -hh + r), PI, 3.0 * PI / 2.0),  // bottom-left
    ];

    let mut pts = Vec::with_capacity(4 * (arc_steps + 1));
    for (center, start_a, end_a) in corners {
        for i in 0..=arc_steps {
            let t = i as f64 / arc_steps as f64;
            let a = start_a + t * (end_a - start_a);
            pts.push(Point::new(center.x + r * a.cos(), center.y + r * a.sin()));
        }
    }

    PathData {
        points: pts,
        closed: true,
    }
}

fn generate_ellipse(rx: f64, ry: f64, segments: usize) -> PathData {
    let rx = rx.abs().max(0.1);
    let ry = ry.abs().max(0.1);
    let segs = segments.clamp(8, 256);
    let mut pts = Vec::with_capacity(segs);
    for i in 0..segs {
        let a = 2.0 * PI * (i as f64) / (segs as f64);
        pts.push(Point::new(rx * a.cos(), ry * a.sin()));
    }
    PathData {
        points: pts,
        closed: true,
    }
}

fn generate_polygon(radius: f64, sides: usize) -> PathData {
    let r = radius.abs().max(0.1);
    let n = sides.clamp(3, 64);
    let mut pts = Vec::with_capacity(n);
    for i in 0..n {
        let a = PI / 2.0 + 2.0 * PI * (i as f64) / (n as f64);
        pts.push(Point::new(r * a.cos(), r * a.sin()));
    }
    PathData {
        points: pts,
        closed: true,
    }
}

fn generate_star(outer_radius: f64, inner_radius: f64, points: usize) -> PathData {
    let r_out = outer_radius.abs().max(0.1);
    let r_in = inner_radius.abs().max(0.05).min(r_out);
    let n = points.clamp(3, 64);
    let total = n * 2;
    let mut pts = Vec::with_capacity(total);
    for i in 0..total {
        let a = PI / 2.0 + PI * (i as f64) / (n as f64);
        let r = if i % 2 == 0 { r_out } else { r_in };
        pts.push(Point::new(r * a.cos(), r * a.sin()));
    }
    PathData {
        points: pts,
        closed: true,
    }
}

fn generate_line(dx: f64, dy: f64) -> PathData {
    let hx = dx / 2.0;
    let hy = dy / 2.0;
    PathData {
        points: vec![Point::new(-hx, -hy), Point::new(hx, hy)],
        closed: false,
    }
}

fn generate_spiral(turns: f64, start_radius: f64, end_radius: f64, points_per_turn: usize) -> PathData {
    let t_count = turns.clamp(0.25, 50.0);
    let r0 = start_radius.max(0.0);
    let r1 = end_radius.max(0.1);
    let ppt = points_per_turn.clamp(12, 120);
    let total_steps = ((t_count * ppt as f64).ceil() as usize).max(8);

    let mut pts = Vec::with_capacity(total_steps + 1);
    for i in 0..=total_steps {
        let frac = i as f64 / total_steps as f64;
        let angle = frac * t_count * 2.0 * PI;
        let r = r0 + (r1 - r0) * frac;
        pts.push(Point::new(r * angle.cos(), r * angle.sin()));
    }

    PathData {
        points: pts,
        closed: false,
    }
}

fn generate_grid_pattern(width: f64, height: f64, cols: usize, rows: usize) -> Vec<PathData> {
    let w = width.abs().max(0.1);
    let h = height.abs().max(0.1);
    let c = cols.clamp(1, 100);
    let r = rows.clamp(1, 100);
    let hw = w / 2.0;
    let hh = h / 2.0;

    let mut paths = Vec::new();
    // Outer rectangle
    paths.push(generate_rectangle(w, h, 0.0));

    // Interior vertical lines (alternating up/down to minimize travel)
    for i in 1..c {
        let x = -hw + w * (i as f64 / c as f64);
        let pts = if i % 2 == 1 {
            vec![Point::new(x, -hh), Point::new(x, hh)]
        } else {
            vec![Point::new(x, hh), Point::new(x, -hh)]
        };
        paths.push(PathData {
            points: pts,
            closed: false,
        });
    }

    // Interior horizontal lines (alternating left/right)
    for j in 1..r {
        let y = -hh + h * (j as f64 / r as f64);
        let pts = if j % 2 == 1 {
            vec![Point::new(-hw, y), Point::new(hw, y)]
        } else {
            vec![Point::new(hw, y), Point::new(-hw, y)]
        };
        paths.push(PathData {
            points: pts,
            closed: false,
        });
    }

    paths
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::BoundingBox;

    #[test]
    fn test_rectangle_sharp_and_rounded() {
        let sharp = generate_shape_paths(&ShapeKind::Rectangle {
            width: 40.0,
            height: 20.0,
            corner_radius: 0.0,
        });
        assert_eq!(sharp.len(), 1);
        assert!(sharp[0].closed);
        assert_eq!(sharp[0].points.len(), 4);
        let bb = BoundingBox::from_paths(&sharp);
        assert!((bb.width() - 40.0).abs() < 1e-6);
        assert!((bb.height() - 20.0).abs() < 1e-6);

        let rounded = generate_shape_paths(&ShapeKind::Rectangle {
            width: 40.0,
            height: 20.0,
            corner_radius: 50.0, // should clamp to 10.0
        });
        assert_eq!(rounded.len(), 1);
        assert!(rounded[0].closed);
        assert!(rounded[0].points.len() > 4);
        let rbb = BoundingBox::from_paths(&rounded);
        assert!((rbb.width() - 40.0).abs() < 1e-6);
        assert!((rbb.height() - 20.0).abs() < 1e-6);
    }

    #[test]
    fn test_ellipse_polygon_star_clamping() {
        let ell = generate_shape_paths(&ShapeKind::Ellipse {
            rx: 15.0,
            ry: 10.0,
            segments: 2, // clamps to 8
        });
        assert_eq!(ell[0].points.len(), 8);
        assert!(ell[0].closed);

        let poly = generate_shape_paths(&ShapeKind::Polygon {
            radius: 10.0,
            sides: 1, // clamps to 3
        });
        assert_eq!(poly[0].points.len(), 3);
        assert!(poly[0].closed);

        let star = generate_shape_paths(&ShapeKind::Star {
            outer_radius: 20.0,
            inner_radius: 8.0,
            points: 5,
        });
        assert_eq!(star[0].points.len(), 10);
        assert!(star[0].closed);
    }

    #[test]
    fn test_line_spiral_grid() {
        let line = generate_shape_paths(&ShapeKind::Line { dx: 30.0, dy: 40.0 });
        assert_eq!(line.len(), 1);
        assert!(!line[0].closed);
        assert_eq!(line[0].points.len(), 2);

        let spiral = generate_shape_paths(&ShapeKind::Spiral {
            turns: 4.0,
            start_radius: 1.0,
            end_radius: 20.0,
            points_per_turn: 24,
        });
        assert_eq!(spiral.len(), 1);
        assert!(!spiral[0].closed);
        assert_eq!(spiral[0].points.len(), 97);

        let grid = generate_shape_paths(&ShapeKind::GridPattern {
            width: 50.0,
            height: 30.0,
            cols: 4,
            rows: 3,
        });
        // 1 outer rect + 3 vertical + 2 horizontal = 6 paths
        assert_eq!(grid.len(), 6);
        assert!(grid[0].closed);
        assert!(!grid[1].closed);
    }

    #[test]
    fn test_default_shape_names() {
        assert_eq!(
            default_shape_name(&ShapeKind::Polygon {
                radius: 10.0,
                sides: 6
            }),
            "6-gon"
        );
        assert_eq!(
            default_shape_name(&ShapeKind::Star {
                outer_radius: 10.0,
                inner_radius: 5.0,
                points: 5
            }),
            "5-pt Star"
        );
    }
}
