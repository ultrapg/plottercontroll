use crate::geometry::{rdp_simplify, PathData, Point};
use crate::path_ops::{generate_angled_hatch, HatchConfig};
use image::GenericImageView;

/// Import mode for PNG / raster image processing.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum PngImportMode {
    EdgeDetection,
    Monochrome,
    Centerlines,
    CrosshatchShading,
    ScanlineWave,
}

impl PngImportMode {
    pub fn all() -> &'static [Self] {
        &[
            PngImportMode::EdgeDetection,
            PngImportMode::Monochrome,
            PngImportMode::Centerlines,
            PngImportMode::CrosshatchShading,
            PngImportMode::ScanlineWave,
        ]
    }

    pub fn name(&self) -> &'static str {
        match self {
            PngImportMode::EdgeDetection => "Edge Detection",
            PngImportMode::Monochrome => "Monochrome / Silhouette",
            PngImportMode::Centerlines => "Centerlines (Sketch)",
            PngImportMode::CrosshatchShading => "Tonal Cross-Hatch",
            PngImportMode::ScanlineWave => "Squiggle / Wave Lines",
        }
    }
}

/// Configuration for PNG / raster image import.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PngImportConfig {
    /// Processing mode.
    pub mode: PngImportMode,
    /// Canny low threshold (0-100).
    pub canny_low: f32,
    /// Canny high threshold (0-100).
    pub canny_high: f32,
    /// Fixed threshold for monochrome / centerline mode (0 = auto/Otsu).
    pub threshold_value: u8,
    /// Simplify tolerance in pixels.
    pub simplify_epsilon: f64,
    /// Minimum contour/path length (in points) to keep.
    pub min_contour_len: usize,
    /// Scale factor from pixels to mm (used when `use_target_width` is false).
    pub pixel_to_mm: f64,
    /// Fill closed contours with hatch lines (Monochrome mode).
    pub fill_enabled: bool,
    /// Spacing between hatch lines (mm).
    pub fill_spacing: f64,
    /// Angle for Monochrome hatch fill (degrees).
    pub fill_angle_deg: f64,
    /// Cross-hatch perpendicular second pass (Monochrome mode).
    pub fill_cross_hatch: bool,
    /// Gaussian blur sigma before tracing (0 = disabled).
    pub blur_sigma: f32,
    /// Contrast multiplier (1.0 = neutral).
    pub contrast: f32,
    /// Brightness offset (-100..=100).
    pub brightness: i32,
    /// Invert brightness before tracing (for white-on-black images).
    pub invert: bool,
    /// Downscale large images so longest side <= max_dimension (0 = no limit).
    pub max_dimension: u32,
    /// Automatically scale output width to `target_width_mm`.
    pub use_target_width: bool,
    /// Desired physical output width in mm when `use_target_width` is true.
    pub target_width_mm: f64,
    /// Number of tonal shading layers (CrosshatchShading mode).
    pub shade_levels: usize,
    /// Line spacing in mm for tonal shading (CrosshatchShading mode).
    pub shade_spacing_mm: f64,
    /// Number of wave scanlines (ScanlineWave mode).
    pub wave_lines: usize,
    /// Wave amplitude multiplier (ScanlineWave mode).
    pub wave_amplitude: f64,
    /// Wave frequency multiplier (ScanlineWave mode).
    pub wave_frequency: f64,
}

impl Default for PngImportConfig {
    fn default() -> Self {
        PngImportConfig {
            mode: PngImportMode::EdgeDetection,
            canny_low: 30.0,
            canny_high: 80.0,
            threshold_value: 0,
            simplify_epsilon: 1.5,
            min_contour_len: 10,
            pixel_to_mm: 0.1,
            fill_enabled: false,
            fill_spacing: 0.5,
            fill_angle_deg: 45.0,
            fill_cross_hatch: false,
            blur_sigma: 0.8,
            contrast: 1.0,
            brightness: 0,
            invert: false,
            max_dimension: 1024,
            use_target_width: true,
            target_width_mm: 100.0,
            shade_levels: 4,
            shade_spacing_mm: 1.5,
            wave_lines: 50,
            wave_amplitude: 1.2,
            wave_frequency: 0.6,
        }
    }
}

/// Import an image file from disk and extract vector paths.
pub fn import_png(filepath: &str, config: &PngImportConfig) -> anyhow::Result<Vec<PathData>> {
    let img = image::open(filepath)?;
    let (w, h) = img.dimensions();
    log::info!("Image import: {}x{} ({:?})", w, h, config.mode);
    import_png_from_image(&img, config)
}

/// Extract vector paths from an already-decoded `DynamicImage`.
pub fn import_png_from_image(
    img: &image::DynamicImage,
    config: &PngImportConfig,
) -> anyhow::Result<Vec<PathData>> {
    let gray = preprocess_image(img, config);
    let (proc_w, proc_h) = gray.dimensions();
    if proc_w == 0 || proc_h == 0 {
        anyhow::bail!("Image has zero dimensions");
    }

    let scale_mm = if config.use_target_width && config.target_width_mm > 0.0 {
        config.target_width_mm / (proc_w as f64)
    } else {
        config.pixel_to_mm.max(0.001)
    };

    let mut all_paths = match config.mode {
        PngImportMode::EdgeDetection => extract_edges(&gray, config),
        PngImportMode::Monochrome => extract_monochrome(&gray, config),
        PngImportMode::Centerlines => extract_centerlines(&gray, config),
        PngImportMode::CrosshatchShading => extract_crosshatch_shading(&gray, config, scale_mm),
        PngImportMode::ScanlineWave => extract_scanline_wave(&gray, config),
    };

    // Scale pixels -> mm and flip Y into positive [0..w_mm, 0..h_mm] coordinates
    let max_y = (proc_h.saturating_sub(1)) as f64;
    for path in &mut all_paths {
        for p in &mut path.points {
            p.x *= scale_mm;
            p.y = (max_y - p.y) * scale_mm;
        }
    }

    if config.mode == PngImportMode::Monochrome
        && config.fill_enabled
        && config.fill_spacing > 0.0
    {
        let hatch_cfg = HatchConfig {
            enabled: true,
            spacing: config.fill_spacing,
            angle_deg: config.fill_angle_deg,
            cross_hatch: config.fill_cross_hatch,
            serpentine: true,
        };
        let fill = generate_angled_hatch(&all_paths, &hatch_cfg);
        all_paths.extend(fill);
    }

    log::info!("Image import: total {} paths", all_paths.len());
    Ok(all_paths)
}

/// Composite RGBA onto white, resize if over `max_dimension`, apply contrast/brightness/invert/blur.
pub fn preprocess_image(img: &image::DynamicImage, config: &PngImportConfig) -> image::GrayImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut gray = image::GrayImage::new(w, h);

    for (x, y, px) in rgba.enumerate_pixels() {
        let a = px.0[3] as f32 / 255.0;
        let inv_a = 1.0 - a;
        let r = px.0[0] as f32 * a + 255.0 * inv_a;
        let g = px.0[1] as f32 * a + 255.0 * inv_a;
        let b = px.0[2] as f32 * a + 255.0 * inv_a;
        let luma = (0.299 * r + 0.587 * g + 0.114 * b).clamp(0.0, 255.0) as u8;
        gray.put_pixel(x, y, image::Luma([luma]));
    }

    if config.max_dimension > 0 && w.max(h) > config.max_dimension {
        let ratio = config.max_dimension as f64 / (w.max(h) as f64);
        let new_w = ((w as f64 * ratio).round() as u32).max(1);
        let new_h = ((h as f64 * ratio).round() as u32).max(1);
        gray = image::imageops::resize(&gray, new_w, new_h, image::imageops::FilterType::Triangle);
    }

    let need_tone =
        (config.contrast - 1.0).abs() > 0.01 || config.brightness != 0 || config.invert;
    if need_tone {
        let c = config.contrast;
        let b = config.brightness as f32;
        for p in gray.pixels_mut() {
            let mut v = ((p.0[0] as f32 - 128.0) * c + 128.0 + b).clamp(0.0, 255.0);
            if config.invert {
                v = 255.0 - v;
            }
            p.0[0] = v.round() as u8;
        }
    }

    if config.blur_sigma > 0.05 {
        gray = imageproc::filter::gaussian_blur_f32(&gray, config.blur_sigma.min(6.0));
    }

    gray
}

/// Extract edge chains using Canny edge detection (with Sobel fallback).
fn extract_edges(gray: &image::GrayImage, config: &PngImportConfig) -> Vec<PathData> {
    let low = config.canny_low.max(0.1);
    let high = config.canny_high.max(low + 0.1);
    let edges = match std::panic::catch_unwind(|| imageproc::edges::canny(gray, low, high)) {
        Ok(e) => e,
        Err(_) => {
            log::warn!("Canny failed, falling back to Sobel gradient magnitude");
            let h = imageproc::gradients::horizontal_sobel(gray);
            let v = imageproc::gradients::vertical_sobel(gray);
            let (w, h_dims) = gray.dimensions();
            let mut edge_img = image::GrayImage::new(w, h_dims);
            for y in 0..h_dims {
                for x in 0..w {
                    let gx = h.get_pixel(x, y).0[0].abs() as f32;
                    let gy = v.get_pixel(x, y).0[0].abs() as f32;
                    let mag = (gx + gy) * 0.5;
                    let val = if mag > 64.0 { 255u8 } else { 0u8 };
                    edge_img.put_pixel(x, y, image::Luma([val]));
                }
            }
            edge_img
        }
    };
    trace_binary_chains(&edges, config.min_contour_len.max(2), config.simplify_epsilon)
}

/// Extract closed contours from a thresholded (monochrome) image.
fn extract_monochrome(gray: &image::GrayImage, config: &PngImportConfig) -> Vec<PathData> {
    let binary = threshold_image(gray, config.threshold_value);
    let inverted = invert_binary(&binary);
    let contours = imageproc::contours::find_contours::<i32>(&inverted);

    let mut paths = Vec::new();
    for contour in &contours {
        let pts: Vec<Point> = contour
            .points
            .iter()
            .map(|p| Point::new(p.x as f64, p.y as f64))
            .collect();
        if pts.len() < config.min_contour_len {
            continue;
        }
        let simplified = rdp_simplify(&pts, config.simplify_epsilon);
        if simplified.len() >= 2 {
            paths.push(PathData {
                points: simplified,
                closed: true,
            });
        }
    }
    paths
}

/// Extract thinned centerlines from dark strokes on a light background.
fn extract_centerlines(gray: &image::GrayImage, config: &PngImportConfig) -> Vec<PathData> {
    let binary = threshold_image(gray, config.threshold_value);
    // Invert so dark strokes become foreground (255) for thinning
    let fg = invert_binary(&binary);
    let skeleton = thin_image(&fg);
    trace_binary_chains(&skeleton, config.min_contour_len.max(2), config.simplify_epsilon)
}

/// Multi-layer angled tonal cross-hatch shading.
fn extract_crosshatch_shading(
    gray: &image::GrayImage,
    config: &PngImportConfig,
    scale_mm: f64,
) -> Vec<PathData> {
    let (w, h) = gray.dimensions();
    if w == 0 || h == 0 {
        return Vec::new();
    }

    let levels = config.shade_levels.clamp(2, 6);
    let angles = [45.0_f64, 135.0, 0.0, 90.0, 22.5, 112.5];
    let step_px = (config.shade_spacing_mm / scale_mm).max(2.0);
    let cx = w as f64 / 2.0;
    let cy = h as f64 / 2.0;
    let diag = (w as f64).hypot(h as f64) / 2.0;
    let sample_step = 1.5_f64;

    let mut paths = Vec::new();

    for lvl in 0..levels {
        let threshold = (lvl + 1) as f64 / (levels + 1) as f64;
        let angle_rad = angles[lvl].to_radians();
        let (sin_a, cos_a) = angle_rad.sin_cos();

        let mut line_step = step_px;
        const MAX_LINES_PER_LEVEL: f64 = 800.0;
        if (2.0 * diag) / line_step > MAX_LINES_PER_LEVEL {
            line_step = (2.0 * diag) / MAX_LINES_PER_LEVEL;
        }

        let mut ry = -diag;
        let mut row_idx = 0usize;
        while ry <= diag {
            let mut runs: Vec<(Point, Point)> = Vec::new();
            let mut run_start: Option<Point> = None;
            let mut last_pt: Option<Point> = None;

            let mut rx = -diag;
            while rx <= diag {
                let ix = cx + rx * cos_a - ry * sin_a;
                let iy = cy + rx * sin_a + ry * cos_a;
                let inside = ix >= 0.0 && ix < w as f64 && iy >= 0.0 && iy < h as f64;
                let dark_enough = if inside {
                    let luma = gray.get_pixel(ix as u32, iy as u32).0[0];
                    let darkness = 1.0 - (luma as f64 / 255.0);
                    darkness >= threshold
                } else {
                    false
                };

                if dark_enough {
                    let pt = Point::new(ix, iy);
                    if run_start.is_none() {
                        run_start = Some(pt);
                    }
                    last_pt = Some(pt);
                } else if let (Some(s), Some(e)) = (run_start.take(), last_pt.take()) {
                    if s.distance_to(e) >= 2.0 {
                        runs.push((s, e));
                    }
                }
                rx += sample_step;
            }
            if let (Some(s), Some(e)) = (run_start, last_pt) {
                if s.distance_to(e) >= 2.0 {
                    runs.push((s, e));
                }
            }

            if row_idx % 2 == 1 {
                runs.reverse();
                for (s, e) in runs {
                    paths.push(PathData {
                        points: vec![e, s],
                        closed: false,
                    });
                }
            } else {
                for (s, e) in runs {
                    paths.push(PathData {
                        points: vec![s, e],
                        closed: false,
                    });
                }
            }

            ry += line_step;
            row_idx += 1;
        }
    }

    paths
}

/// Continuous serpentine squiggle / wave scanlines modulated by image darkness.
fn extract_scanline_wave(gray: &image::GrayImage, config: &PngImportConfig) -> Vec<PathData> {
    let (w, h) = gray.dimensions();
    if w < 2 || h < 2 {
        return Vec::new();
    }

    let num_lines = config.wave_lines.clamp(5, 200);
    let row_spacing = (h as f64) / (num_lines as f64 + 1.0);
    let max_amp = row_spacing * 0.45 * config.wave_amplitude.clamp(0.1, 5.0);
    let freq = config.wave_frequency.clamp(0.05, 3.0);
    let x_step = ((w as f64) / 600.0).max(1.2);

    let mut paths = Vec::new();
    let simp_eps = (config.simplify_epsilon * 0.35).max(0.2);

    for row in 0..num_lines {
        let base_y = (row as f64 + 1.0) * row_spacing;
        let iy = (base_y.round() as u32).min(h - 1);
        let ltr = row % 2 == 0;

        let mut pts = Vec::new();
        let mut phase = 0.0_f64;
        let steps = ((w as f64) / x_step).ceil() as usize;

        for s in 0..=steps {
            let x = if ltr {
                (s as f64 * x_step).min((w - 1) as f64)
            } else {
                ((w - 1) as f64 - s as f64 * x_step).max(0.0)
            };
            let ix = (x.round() as u32).min(w - 1);
            let luma = gray.get_pixel(ix, iy).0[0];
            let d = 1.0 - (luma as f64 / 255.0);
            phase += x_step * freq * (0.25 + d * 2.2);
            let dy = if d < 0.03 {
                0.0
            } else {
                phase.sin() * max_amp * d
            };
            let py = (base_y + dy).clamp(0.0, (h - 1) as f64);
            pts.push(Point::new(x, py));
        }

        let simplified = rdp_simplify(&pts, simp_eps);
        if simplified.len() >= 2 {
            paths.push(PathData {
                points: simplified,
                closed: false,
            });
        }
    }

    paths
}

fn threshold_image(gray: &image::GrayImage, threshold: u8) -> image::GrayImage {
    if threshold > 0 {
        binarize_fixed(gray, threshold)
    } else {
        binarize_otsu(gray)
    }
}

fn invert_binary(binary: &image::GrayImage) -> image::GrayImage {
    let (w, h) = binary.dimensions();
    let mut out = image::GrayImage::new(w, h);
    for (x, y, p) in binary.enumerate_pixels() {
        out.put_pixel(x, y, image::Luma([if p.0[0] > 128 { 0 } else { 255 }]));
    }
    out
}

fn binarize_fixed(gray: &image::GrayImage, threshold: u8) -> image::GrayImage {
    let (w, h) = gray.dimensions();
    let mut out = image::GrayImage::new(w, h);
    for (x, y, p) in gray.enumerate_pixels() {
        out.put_pixel(x, y, image::Luma([if p.0[0] > threshold { 255 } else { 0 }]));
    }
    out
}

/// Binarize using Otsu's method.
fn binarize_otsu(gray: &image::GrayImage) -> image::GrayImage {
    let (w, h) = gray.dimensions();
    let total_pixels = (w * h) as usize;
    if total_pixels == 0 {
        return gray.clone();
    }

    let mut hist = [0u64; 256];
    for pixel in gray.pixels() {
        hist[pixel.0[0] as usize] += 1;
    }

    let mut sum_b: f64 = 0.0;
    let mut w_b: f64 = 0.0;
    let mut max_variance: f64 = 0.0;
    let mut threshold: u8 = 0;
    let total = total_pixels as f64;
    let sum_all: f64 = hist
        .iter()
        .enumerate()
        .map(|(i, &c)| i as f64 * c as f64)
        .sum();

    for (t, &count) in hist.iter().enumerate() {
        w_b += count as f64;
        if w_b == 0.0 {
            continue;
        }
        let w_f = total - w_b;
        if w_f == 0.0 {
            break;
        }
        sum_b += t as f64 * count as f64;
        let m_b = sum_b / w_b;
        let m_f = (sum_all - sum_b) / w_f;
        let variance = w_b * w_f * (m_b - m_f) * (m_b - m_f);
        if variance > max_variance {
            max_variance = variance;
            threshold = t as u8;
        }
    }

    let mut out = image::GrayImage::new(w, h);
    for (x, y, p) in gray.enumerate_pixels() {
        let val = if p.0[0] > threshold { 255u8 } else { 0u8 };
        out.put_pixel(x, y, image::Luma([val]));
    }
    out
}

/// Morphological thinning (Zhang-Suen algorithm) with iteration cap.
fn thin_image(binary: &image::GrayImage) -> image::GrayImage {
    let (w, h) = binary.dimensions();
    if w < 3 || h < 3 {
        return binary.clone();
    }
    let mut img = binary.clone();
    const MAX_ITERS: usize = 200;

    for _ in 0..MAX_ITERS {
        let mut changed = false;
        let mut step1 = img.clone();
        for y in 1..h as i32 - 1 {
            for x in 1..w as i32 - 1 {
                if img.get_pixel(x as u32, y as u32).0[0] == 0 {
                    continue;
                }
                let p = get_pixel_region(&img, x, y);
                if zhang_suen_condition1(p) {
                    step1.put_pixel(x as u32, y as u32, image::Luma([0]));
                    changed = true;
                }
            }
        }

        let mut step2 = step1.clone();
        for y in 1..h as i32 - 1 {
            for x in 1..w as i32 - 1 {
                if step1.get_pixel(x as u32, y as u32).0[0] == 0 {
                    continue;
                }
                let p = get_pixel_region(&step1, x, y);
                if zhang_suen_condition2(p) {
                    step2.put_pixel(x as u32, y as u32, image::Luma([0]));
                    changed = true;
                }
            }
        }

        img = step2;
        if !changed {
            break;
        }
    }

    img
}

type PixelRegion = [u8; 9]; // P9 P2 P3 / P8 P1 P4 / P7 P6 P5

fn get_pixel_region(img: &image::GrayImage, cx: i32, cy: i32) -> PixelRegion {
    let p1 = img.get_pixel(cx as u32, cy as u32).0[0];
    let p2 = img.get_pixel(cx as u32, (cy - 1) as u32).0[0];
    let p3 = img.get_pixel((cx + 1) as u32, (cy - 1) as u32).0[0];
    let p4 = img.get_pixel((cx + 1) as u32, cy as u32).0[0];
    let p5 = img.get_pixel((cx + 1) as u32, (cy + 1) as u32).0[0];
    let p6 = img.get_pixel(cx as u32, (cy + 1) as u32).0[0];
    let p7 = img.get_pixel((cx - 1) as u32, (cy + 1) as u32).0[0];
    let p8 = img.get_pixel((cx - 1) as u32, cy as u32).0[0];
    let p9 = img.get_pixel((cx - 1) as u32, (cy - 1) as u32).0[0];

    let b = |v: u8| if v > 128 { 1u8 } else { 0u8 };
    [b(p1), b(p2), b(p3), b(p4), b(p5), b(p6), b(p7), b(p8), b(p9)]
}

fn zhang_suen_condition1(p: PixelRegion) -> bool {
    let b = p[1] + p[2] + p[3] + p[4] + p[5] + p[6] + p[7] + p[8];
    if !(2..=6).contains(&b) {
        return false;
    }
    if count_transitions(p) != 1 {
        return false;
    }
    if p[1] * p[3] * p[5] != 0 || p[3] * p[5] * p[7] != 0 {
        return false;
    }
    true
}

fn zhang_suen_condition2(p: PixelRegion) -> bool {
    let b = p[1] + p[2] + p[3] + p[4] + p[5] + p[6] + p[7] + p[8];
    if !(2..=6).contains(&b) {
        return false;
    }
    if count_transitions(p) != 1 {
        return false;
    }
    if p[1] * p[3] * p[7] != 0 || p[1] * p[5] * p[7] != 0 {
        return false;
    }
    true
}

fn count_transitions(p: PixelRegion) -> u8 {
    // Count 0->1 transitions in P2,P3,P4,P5,P6,P7,P8,P9,P2
    let seq = [p[1], p[2], p[3], p[4], p[5], p[6], p[7], p[8], p[1]];
    let mut count = 0u8;
    for i in 0..8 {
        if seq[i] == 0 && seq[i + 1] == 1 {
            count += 1;
        }
    }
    count
}

/// Branch-aware 8-connected pixel chain tracer (handles endpoints, junctions, and closed loops).
fn trace_binary_chains(
    binary: &image::GrayImage,
    min_len: usize,
    epsilon: f64,
) -> Vec<PathData> {
    let (w_u, h_u) = binary.dimensions();
    let w = w_u as usize;
    let h = h_u as usize;
    if w == 0 || h == 0 {
        return Vec::new();
    }

    let mut fg = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            fg[y * w + x] = binary.get_pixel(x as u32, y as u32).0[0] > 128;
        }
    }

    // Cardinal neighbors first, then diagonals
    const DIRS: [(i32, i32); 8] = [
        (0, -1),
        (1, 0),
        (0, 1),
        (-1, 0),
        (1, -1),
        (1, 1),
        (-1, 1),
        (-1, -1),
    ];

    let mut deg = vec![0u8; w * h];
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            if !fg[idx] {
                continue;
            }
            let mut d = 0u8;
            for (dx, dy) in DIRS {
                let nx = x as i32 + dx;
                let ny = y as i32 + dy;
                if nx >= 0 && nx < w as i32 && ny >= 0 && ny < h as i32 {
                    if fg[(ny as usize) * w + (nx as usize)] {
                        d += 1;
                    }
                }
            }
            deg[idx] = d;
        }
    }

    let mut visited = vec![false; w * h];
    let mut paths = Vec::new();

    let next_neighbor = |cx: usize,
                         cy: usize,
                         prev: Option<(usize, usize)>,
                         visited: &[bool]|
     -> Option<(usize, usize)> {
        let mut best: Option<(i32, usize, usize)> = None;
        let prev_dir = prev.map(|(px, py)| (cx as i32 - px as i32, cy as i32 - py as i32));
        for (i, (dx, dy)) in DIRS.iter().enumerate() {
            let nx = cx as i32 + dx;
            let ny = cy as i32 + dy;
            if nx < 0 || nx >= w as i32 || ny < 0 || ny >= h as i32 {
                continue;
            }
            let ux = nx as usize;
            let uy = ny as usize;
            let nidx = uy * w + ux;
            if !fg[nidx] || visited[nidx] {
                continue;
            }
            // Score: prefer continuing straight, then cardinal over diagonal
            let mut score = if i < 4 { 10 } else { 0 };
            if let Some((pdx, pdy)) = prev_dir {
                score += (pdx * dx + pdy * dy) * 20;
            }
            if best.is_none_or(|(bs, _, _)| score > bs) {
                best = Some((score, ux, uy));
            }
        }
        best.map(|(_, x, y)| (x, y))
    };

    // Pass 1: trace open chains starting from endpoints (deg == 1) and junctions (deg >= 3)
    for sy in 0..h {
        for sx in 0..w {
            let sidx = sy * w + sx;
            if !fg[sidx] || deg[sidx] == 2 || deg[sidx] == 0 {
                continue;
            }
            visited[sidx] = true;

            for (dx, dy) in DIRS {
                let nx = sx as i32 + dx;
                let ny = sy as i32 + dy;
                if nx < 0 || nx >= w as i32 || ny < 0 || ny >= h as i32 {
                    continue;
                }
                let mut cx = nx as usize;
                let mut cy = ny as usize;
                let nidx = cy * w + cx;
                if !fg[nidx] || visited[nidx] {
                    continue;
                }

                let mut pts = vec![
                    Point::new(sx as f64, sy as f64),
                    Point::new(cx as f64, cy as f64),
                ];
                visited[nidx] = true;
                let mut prev = (sx, sy);

                while let Some((qx, qy)) = next_neighbor(cx, cy, Some(prev), &visited) {
                    let qidx = qy * w + qx;
                    pts.push(Point::new(qx as f64, qy as f64));
                    visited[qidx] = true;
                    prev = (cx, cy);
                    cx = qx;
                    cy = qy;
                    if deg[qidx] != 2 {
                        break;
                    }
                }

                if pts.len() >= min_len {
                    let simplified = rdp_simplify(&pts, epsilon);
                    if simplified.len() >= 2 {
                        paths.push(PathData {
                            points: simplified,
                            closed: false,
                        });
                    }
                }
            }
        }
    }

    // Pass 2: remaining unvisited pixels are closed loops (all deg == 2)
    for sy in 0..h {
        for sx in 0..w {
            let sidx = sy * w + sx;
            if !fg[sidx] || visited[sidx] {
                continue;
            }
            visited[sidx] = true;
            let mut pts = vec![Point::new(sx as f64, sy as f64)];
            let mut cx = sx;
            let mut cy = sy;
            let mut prev: Option<(usize, usize)> = None;

            while let Some((qx, qy)) = next_neighbor(cx, cy, prev, &visited) {
                visited[qy * w + qx] = true;
                pts.push(Point::new(qx as f64, qy as f64));
                prev = Some((cx, cy));
                cx = qx;
                cy = qy;
            }

            let is_closed = pts.len() >= 3 && (cx as i32 - sx as i32).abs() <= 1 && (cy as i32 - sy as i32).abs() <= 1;
            if pts.len() >= min_len {
                let simplified = rdp_simplify(&pts, epsilon);
                if simplified.len() >= 2 {
                    paths.push(PathData {
                        points: simplified,
                        closed: is_closed,
                    });
                }
            }
        }
    }

    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_binarize_otsu() {
        let gray = image::GrayImage::new(10, 10);
        let binary = binarize_otsu(&gray);
        assert_eq!(binary.dimensions(), (10, 10));
    }

    #[test]
    fn test_zhang_suen_conditions() {
        let p = [1u8; 9];
        assert!(!zhang_suen_condition1(p));
        assert!(!zhang_suen_condition2(p));
    }

    #[test]
    fn test_transparent_rgba_composites_onto_white() {
        let mut rgba = image::RgbaImage::new(20, 20);
        for px in rgba.pixels_mut() {
            *px = image::Rgba([0, 0, 0, 0]); // fully transparent black -> white
        }
        for x in 5..15 {
            for y in 5..15 {
                rgba.put_pixel(x, y, image::Rgba([0, 0, 0, 255]));
            }
        }
        let dyn_img = image::DynamicImage::ImageRgba8(rgba);
        let cfg = PngImportConfig {
            blur_sigma: 0.0,
            ..Default::default()
        };
        let gray = preprocess_image(&dyn_img, &cfg);
        assert_eq!(gray.get_pixel(0, 0).0[0], 255);
        assert_eq!(gray.get_pixel(10, 10).0[0], 0);
    }

    #[test]
    fn test_all_five_modes_produce_positive_scaled_paths() {
        // Synthetic 80x80 white image with a dark hollow frame (5px border)
        let mut luma = image::GrayImage::from_pixel(80, 80, image::Luma([255]));
        for x in 20..60 {
            for y in 20..60 {
                if x < 25 || x >= 55 || y < 25 || y >= 55 {
                    luma.put_pixel(x, y, image::Luma([30]));
                }
            }
        }
        let dyn_img = image::DynamicImage::ImageLuma8(luma);

        for mode in PngImportMode::all() {
            let cfg = PngImportConfig {
                mode: *mode,
                target_width_mm: 80.0,
                use_target_width: true,
                min_contour_len: 3,
                simplify_epsilon: 1.0,
                blur_sigma: 0.5,
                shade_spacing_mm: 2.0,
                wave_lines: 12,
                ..Default::default()
            };
            let paths = import_png_from_image(&dyn_img, &cfg).unwrap();
            assert!(!paths.is_empty(), "mode {:?} produced no paths", mode);
            for p in &paths {
                for pt in &p.points {
                    assert!(pt.x >= -0.01 && pt.x <= 80.01);
                    assert!(pt.y >= -0.01 && pt.y <= 80.01);
                }
            }
        }
    }

    #[test]
    fn test_centerlines_traces_dark_stroke_not_background() {
        // White background with a 5px thick dark vertical line at x = 38..43
        let mut luma = image::GrayImage::from_pixel(80, 80, image::Luma([255]));
        for y in 10..70 {
            for x in 38..43 {
                luma.put_pixel(x, y, image::Luma([0]));
            }
        }
        let dyn_img = image::DynamicImage::ImageLuma8(luma);
        let cfg = PngImportConfig {
            mode: PngImportMode::Centerlines,
            blur_sigma: 0.0,
            min_contour_len: 2,
            simplify_epsilon: 0.5,
            use_target_width: true,
            target_width_mm: 80.0,
            ..Default::default()
        };
        let paths = import_png_from_image(&dyn_img, &cfg).unwrap();
        assert!(!paths.is_empty());
        // Skeleton points should lie right along x ~ 40, not along image border x=0 or x=79
        for p in &paths {
            for pt in &p.points {
                assert!(
                    (pt.x - 40.0).abs() <= 4.0,
                    "centerline drifted to x={}",
                    pt.x
                );
            }
        }
    }
}
