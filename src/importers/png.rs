use crate::geometry::{rdp_simplify, PathData, Point};
use crate::optimizer::{optimize_path_order, OptimizerAlgorithm, OptimizerConfig, OptimizerScope};
use crate::path_ops::{generate_angled_hatch, HatchConfig};
use image::GenericImageView;
use std::collections::HashMap;
use std::fmt::Write as _;

/// Import mode for PNG / raster image-to-plottable conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum PngImportMode {
    EdgeDetection,
    Monochrome,
    Centerlines,
    CrosshatchShading,
    ScanlineWave,
    SpiralArt,
    StippleTsp,
    HalftoneDots,
    FlowField,
    PosterizeBands,
}

impl PngImportMode {
    pub fn all() -> &'static [Self] {
        &[
            PngImportMode::EdgeDetection,
            PngImportMode::Monochrome,
            PngImportMode::Centerlines,
            PngImportMode::CrosshatchShading,
            PngImportMode::ScanlineWave,
            PngImportMode::SpiralArt,
            PngImportMode::StippleTsp,
            PngImportMode::HalftoneDots,
            PngImportMode::FlowField,
            PngImportMode::PosterizeBands,
        ]
    }

    pub fn name(&self) -> &'static str {
        match self {
            PngImportMode::EdgeDetection => "Edge Outlines",
            PngImportMode::Monochrome => "Silhouette / Logo",
            PngImportMode::Centerlines => "Centerline Sketch",
            PngImportMode::CrosshatchShading => "Tonal Cross-Hatch",
            PngImportMode::ScanlineWave => "Squiggle Waves",
            PngImportMode::SpiralArt => "1-Line Spiral",
            PngImportMode::StippleTsp => "Stipple / 1-Line TSP",
            PngImportMode::HalftoneDots => "Halftone Dots",
            PngImportMode::FlowField => "Flow Field Sketch",
            PngImportMode::PosterizeBands => "Posterize / Linocut",
        }
    }

    pub fn short_desc(&self) -> &'static str {
        match self {
            PngImportMode::EdgeDetection => "Canny edge contours for photos and crisp drawings",
            PngImportMode::Monochrome => "Closed black/white outlines with optional hatch fill",
            PngImportMode::Centerlines => "Single-stroke thinned skeleton for sketches and icons",
            PngImportMode::CrosshatchShading => "Multi-layer angled shading hatches for portraits",
            PngImportMode::ScanlineWave => "Frequency & amplitude modulated wave scanlines",
            PngImportMode::SpiralArt => "Continuous single-line Archimedean spiral portrait",
            PngImportMode::StippleTsp => "Importance-sampled stipples or continuous 1-line TSP",
            PngImportMode::HalftoneDots => "Grid of halftone spirals, circles, diamonds, or crosses",
            PngImportMode::FlowField => "Expressive strokes following image contour tangents",
            PngImportMode::PosterizeBands => "Layered tonal contours with alternating hatch fills",
        }
    }

    pub fn cli_key(&self) -> &'static str {
        match self {
            PngImportMode::EdgeDetection => "edges",
            PngImportMode::Monochrome => "monochrome",
            PngImportMode::Centerlines => "centerlines",
            PngImportMode::CrosshatchShading => "crosshatch",
            PngImportMode::ScanlineWave => "wave",
            PngImportMode::SpiralArt => "spiral",
            PngImportMode::StippleTsp => "stipple",
            PngImportMode::HalftoneDots => "halftone",
            PngImportMode::FlowField => "flow",
            PngImportMode::PosterizeBands => "posterize",
        }
    }

    pub fn from_cli_key(key: &str) -> Option<Self> {
        match key.trim().to_ascii_lowercase().as_str() {
            "edges" | "edge" | "canny" => Some(PngImportMode::EdgeDetection),
            "monochrome" | "mono" | "silhouette" | "logo" => Some(PngImportMode::Monochrome),
            "centerlines" | "centerline" | "sketch" => Some(PngImportMode::Centerlines),
            "crosshatch" | "hatch" => Some(PngImportMode::CrosshatchShading),
            "wave" | "waves" | "squiggle" => Some(PngImportMode::ScanlineWave),
            "spiral" => Some(PngImportMode::SpiralArt),
            "stipple" | "tsp" => Some(PngImportMode::StippleTsp),
            "halftone" | "dots" => Some(PngImportMode::HalftoneDots),
            "flow" | "flowfield" => Some(PngImportMode::FlowField),
            "posterize" | "linocut" | "bands" => Some(PngImportMode::PosterizeBands),
            _ => None,
        }
    }

    pub fn is_tonal(&self) -> bool {
        matches!(
            self,
            PngImportMode::CrosshatchShading
                | PngImportMode::ScanlineWave
                | PngImportMode::SpiralArt
                | PngImportMode::StippleTsp
                | PngImportMode::HalftoneDots
                | PngImportMode::FlowField
                | PngImportMode::PosterizeBands
        )
    }
}

/// Shape primitive used inside `PngImportMode::HalftoneDots`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum HalftoneShape {
    FilledSpiral,
    Circle,
    Diamond,
    Cross,
}

impl HalftoneShape {
    pub fn all() -> &'static [Self] {
        &[
            HalftoneShape::FilledSpiral,
            HalftoneShape::Circle,
            HalftoneShape::Diamond,
            HalftoneShape::Cross,
        ]
    }

    pub fn name(&self) -> &'static str {
        match self {
            HalftoneShape::FilledSpiral => "Filled Spiral",
            HalftoneShape::Circle => "Circle",
            HalftoneShape::Diamond => "Diamond",
            HalftoneShape::Cross => "Cross",
        }
    }
}

/// Configuration for PNG / raster image-to-plottable conversion.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PngImportConfig {
    /// Processing mode.
    pub mode: PngImportMode,
    /// Canny low threshold (0-100).
    pub canny_low: f32,
    /// Canny high threshold (0-150).
    pub canny_high: f32,
    /// Fixed threshold for monochrome / centerline mode (0 = auto/Otsu).
    pub threshold_value: u8,
    /// Use local adaptive thresholding in Monochrome / Centerlines mode.
    pub adaptive_threshold: bool,
    /// Adaptive threshold neighborhood radius (pixels).
    pub adaptive_radius: u32,
    /// Adaptive threshold bias subtracted from local mean.
    pub adaptive_bias: i32,
    /// Prune short skeleton branches <= spur_prune_px in Centerlines mode.
    pub spur_prune_px: usize,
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

    // Pre-processing
    /// Rotate image clockwise in 90° steps (0..=3).
    pub rotate_90: u8,
    /// Mirror horizontally before tracing.
    pub flip_h: bool,
    /// Mirror vertically before tracing.
    pub flip_v: bool,
    /// Auto-stretch 1st–99th percentile histogram before tone adjustments.
    pub auto_levels: bool,
    /// Gamma curve adjustment (1.0 = neutral).
    pub gamma: f32,
    /// Levels black point cutoff (0..=254).
    pub black_point: u8,
    /// Levels white point cutoff (1..=255).
    pub white_point: u8,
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

    // Tonal Cross-Hatch
    /// Number of tonal shading layers (CrosshatchShading mode).
    pub shade_levels: usize,
    /// Line spacing in mm for tonal shading (CrosshatchShading mode).
    pub shade_spacing_mm: f64,
    /// Base hatch angle (degrees) for level 0.
    pub hatch_base_angle_deg: f64,
    /// Bridge bright gaps up to this many pixels inside hatch runs.
    pub hatch_gap_bridge_px: f64,

    // Scanline Wave
    /// Number of wave scanlines (ScanlineWave mode).
    pub wave_lines: usize,
    /// Wave amplitude multiplier (ScanlineWave mode).
    pub wave_amplitude: f64,
    /// Wave frequency multiplier (ScanlineWave mode).
    pub wave_frequency: f64,
    /// Lift pen across near-white backgrounds in ScanlineWave mode.
    pub wave_skip_white: bool,
    /// Normalized darkness cutoff below which white regions are skipped.
    pub wave_white_cutoff: f64,
    /// Angle (degrees) of wave scanlines.
    pub wave_angle_deg: f64,
    /// Connect consecutive serpentine rows when not lifting pen on white.
    pub wave_continuous: bool,

    // 1-Line Spiral
    /// Number of concentric spiral rings.
    pub spiral_rings: usize,
    /// Radial modulation amplitude multiplier.
    pub spiral_amplitude: f64,
    /// Wave frequency multiplier along the spiral arc.
    pub spiral_frequency: f64,
    /// Lift pen on bright white background along the spiral.
    pub spiral_skip_white: bool,
    /// Normalized darkness cutoff for skipping white along spiral.
    pub spiral_white_cutoff: f64,
    /// Restrict spiral radius to inscribed circle instead of covering corners.
    pub spiral_circular_crop: bool,

    // Stipple / 1-Line TSP
    /// Number of stipple points sampled.
    pub stipple_count: usize,
    /// Connect stipples into a single continuous TSP tour instead of drawing individual dots.
    pub stipple_tsp_connect: bool,
    /// Maximum stipple dot radius in mm (when `stipple_tsp_connect` is false).
    pub stipple_dot_mm: f64,
    /// Repulsion relaxation iterations for more uniform stipple spacing.
    pub stipple_relax_iters: usize,

    // Halftone Dots
    /// Center-to-center cell spacing in mm.
    pub halftone_spacing_mm: f64,
    /// Shape used for each halftone cell.
    pub halftone_shape: HalftoneShape,
    /// Hexagonal stagger on odd rows.
    pub halftone_stagger: bool,
    /// Grid rotation angle in degrees.
    pub halftone_angle_deg: f64,

    // Flow Field
    /// Maximum number of flow field ink strokes.
    pub flow_num_strokes: usize,
    /// Maximum length per flow stroke in mm.
    pub flow_max_len_mm: f64,
    /// Integration step size in mm.
    pub flow_step_mm: f64,
    /// Darkness residual depleted per stroke (0.1..=1.0).
    pub flow_ink_weight: f64,

    // Posterize / Linocut
    /// Number of posterization bands (2..=6).
    pub posterize_levels: usize,
    /// Fill posterized bands with alternating angled hatches.
    pub posterize_hatch_fill: bool,
    /// Hatch spacing in mm for posterized bands.
    pub posterize_hatch_spacing_mm: f64,

    // Tonal edge reinforcement
    /// Overlay Canny edge outlines onto tonal modes for extra definition.
    pub overlay_edges: bool,

    // Path cleanup / plottability
    /// Chaikin corner-smoothing passes (0..=4).
    pub smooth_iterations: usize,
    /// Join open endpoints within this distance (mm); 0 disables.
    pub join_gap_mm: f64,
    /// Drop paths shorter than this physical length (mm); 0 disables.
    pub min_path_mm: f64,
    /// Reorder paths with nearest-neighbor to minimize pen-up travel.
    pub optimize_order: bool,
}

impl Default for PngImportConfig {
    fn default() -> Self {
        PngImportConfig {
            mode: PngImportMode::EdgeDetection,
            canny_low: 30.0,
            canny_high: 80.0,
            threshold_value: 0,
            adaptive_threshold: false,
            adaptive_radius: 15,
            adaptive_bias: 8,
            spur_prune_px: 4,
            simplify_epsilon: 1.5,
            min_contour_len: 10,
            pixel_to_mm: 0.1,
            fill_enabled: false,
            fill_spacing: 0.5,
            fill_angle_deg: 45.0,
            fill_cross_hatch: false,

            rotate_90: 0,
            flip_h: false,
            flip_v: false,
            auto_levels: false,
            gamma: 1.0,
            black_point: 0,
            white_point: 255,
            blur_sigma: 0.8,
            contrast: 1.0,
            brightness: 0,
            invert: false,
            max_dimension: 1024,
            use_target_width: true,
            target_width_mm: 100.0,

            shade_levels: 4,
            shade_spacing_mm: 1.5,
            hatch_base_angle_deg: 45.0,
            hatch_gap_bridge_px: 2.5,

            wave_lines: 50,
            wave_amplitude: 1.2,
            wave_frequency: 0.6,
            wave_skip_white: true,
            wave_white_cutoff: 0.06,
            wave_angle_deg: 0.0,
            wave_continuous: false,

            spiral_rings: 65,
            spiral_amplitude: 1.0,
            spiral_frequency: 1.4,
            spiral_skip_white: false,
            spiral_white_cutoff: 0.06,
            spiral_circular_crop: false,

            stipple_count: 1500,
            stipple_tsp_connect: true,
            stipple_dot_mm: 0.45,
            stipple_relax_iters: 2,

            halftone_spacing_mm: 2.5,
            halftone_shape: HalftoneShape::FilledSpiral,
            halftone_stagger: true,
            halftone_angle_deg: 15.0,

            flow_num_strokes: 800,
            flow_max_len_mm: 22.0,
            flow_step_mm: 0.7,
            flow_ink_weight: 0.45,

            posterize_levels: 4,
            posterize_hatch_fill: true,
            posterize_hatch_spacing_mm: 1.5,

            overlay_edges: false,

            smooth_iterations: 1,
            join_gap_mm: 0.6,
            min_path_mm: 0.4,
            optimize_order: true,
        }
    }
}

/// Output from image tracing including preprocessed image and physical dimensions.
#[derive(Debug, Clone)]
pub struct PngTraceOutput {
    pub paths: Vec<PathData>,
    pub preprocessed: image::GrayImage,
    pub world_w: f64,
    pub world_h: f64,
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
    trace_png_with_preview(img, config).map(|out| out.paths)
}

/// Trace an image and return paths, the preprocessed grayscale image, and physical size in mm.
pub fn trace_png_with_preview(
    img: &image::DynamicImage,
    config: &PngImportConfig,
) -> anyhow::Result<PngTraceOutput> {
    let preprocessed = preprocess_image(img, config);
    let (proc_w, proc_h) = preprocessed.dimensions();
    if proc_w == 0 || proc_h == 0 {
        anyhow::bail!("Image has zero dimensions");
    }

    let scale_mm = if config.use_target_width && config.target_width_mm > 0.0 {
        config.target_width_mm / (proc_w as f64)
    } else {
        config.pixel_to_mm.max(0.001)
    };
    let world_w = (proc_w as f64 * scale_mm).max(0.01);
    let world_h = (proc_h as f64 * scale_mm).max(0.01);

    let mut all_paths = match config.mode {
        PngImportMode::EdgeDetection => extract_edges(&preprocessed, config),
        PngImportMode::Monochrome => extract_monochrome(&preprocessed, config),
        PngImportMode::Centerlines => extract_centerlines(&preprocessed, config),
        PngImportMode::CrosshatchShading => extract_crosshatch_shading(&preprocessed, config, scale_mm),
        PngImportMode::ScanlineWave => extract_scanline_wave(&preprocessed, config),
        PngImportMode::SpiralArt => extract_spiral_art(&preprocessed, config),
        PngImportMode::StippleTsp => extract_stipple_tsp(&preprocessed, config, scale_mm),
        PngImportMode::HalftoneDots => extract_halftone_dots(&preprocessed, config, scale_mm),
        PngImportMode::FlowField => extract_flow_field(&preprocessed, config, scale_mm),
        PngImportMode::PosterizeBands => extract_posterize_bands(&preprocessed, config, scale_mm),
    };

    if config.overlay_edges && config.mode.is_tonal() {
        all_paths.extend(extract_edges(&preprocessed, config));
    }

    // Scale pixels -> mm and flip Y into positive [0..world_w, 0..world_h] coordinates
    let max_y = (proc_h.saturating_sub(1)) as f64;
    for path in &mut all_paths {
        for p in &mut path.points {
            p.x = (p.x * scale_mm).clamp(0.0, world_w);
            p.y = ((max_y - p.y) * scale_mm).clamp(0.0, world_h);
        }
    }

    if config.mode == PngImportMode::Monochrome && config.fill_enabled && config.fill_spacing > 0.0 {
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

    all_paths = postprocess_paths(all_paths, config);

    log::info!("Image import: total {} paths ({:.1}x{:.1} mm)", all_paths.len(), world_w, world_h);
    Ok(PngTraceOutput {
        paths: all_paths,
        preprocessed,
        world_w,
        world_h,
    })
}

/// Export generated paths as a clean SVG document (flipped back to SVG Y-down coordinates).
pub fn export_paths_to_svg(
    paths: &[PathData],
    width_mm: f64,
    height_mm: f64,
    filepath: &str,
) -> anyhow::Result<()> {
    let w = width_mm.max(1.0);
    let h = height_mm.max(1.0);
    let mut svg = String::new();
    writeln!(svg, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>")?;
    writeln!(
        svg,
        "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{:.2}mm\" height=\"{:.2}mm\" viewBox=\"0 0 {:.2} {:.2}\">",
        w, h, w, h
    )?;
    writeln!(
        svg,
        "  <g fill=\"none\" stroke=\"#000000\" stroke-width=\"0.35\" stroke-linecap=\"round\" stroke-linejoin=\"round\">"
    )?;
    for path in paths {
        if path.points.len() < 2 {
            continue;
        }
        svg.push_str("    <path d=\"M ");
        for (i, pt) in path.points.iter().enumerate() {
            if i > 0 {
                svg.push_str(" L ");
            }
            let sy = h - pt.y;
            let _ = write!(svg, "{:.3} {:.3}", pt.x, sy);
        }
        if path.closed {
            svg.push_str(" Z");
        }
        svg.push_str("\"/>\n");
    }
    writeln!(svg, "  </g>")?;
    writeln!(svg, "</svg>")?;
    std::fs::write(filepath, svg)?;
    Ok(())
}

/// Composite RGBA onto white, resize if over `max_dimension`, apply orientation, levels, gamma, contrast/brightness/invert, and blur.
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

    match config.rotate_90 % 4 {
        1 => gray = image::imageops::rotate90(&gray),
        2 => gray = image::imageops::rotate180(&gray),
        3 => gray = image::imageops::rotate270(&gray),
        _ => {}
    }
    if config.flip_h {
        gray = image::imageops::flip_horizontal(&gray);
    }
    if config.flip_v {
        gray = image::imageops::flip_vertical(&gray);
    }

    let (auto_lo, auto_hi) = if config.auto_levels {
        compute_percentile_bounds(&gray, 0.01, 0.99)
    } else {
        (0u8, 255u8)
    };

    let bp = config.black_point.min(254) as f32;
    let wp = config.white_point.max(config.black_point.saturating_add(1)) as f32;
    let gamma = config.gamma.clamp(0.25, 4.0);
    let contrast = config.contrast.clamp(0.1, 5.0);
    let brightness = config.brightness as f32;
    let need_lut = config.auto_levels
        || config.black_point > 0
        || config.white_point < 255
        || (gamma - 1.0).abs() > 0.01
        || (contrast - 1.0).abs() > 0.01
        || config.brightness != 0
        || config.invert;

    if need_lut {
        let auto_span = (auto_hi.saturating_sub(auto_lo)).max(1) as f32;
        let lvl_span = (wp - bp).max(1.0);
        let mut lut = [0u8; 256];
        for (i, slot) in lut.iter_mut().enumerate() {
            let mut v = i as f32;
            if config.auto_levels && auto_hi > auto_lo.saturating_add(4) {
                v = ((v - auto_lo as f32) / auto_span * 255.0).clamp(0.0, 255.0);
            }
            if config.black_point > 0 || config.white_point < 255 {
                v = ((v - bp) / lvl_span * 255.0).clamp(0.0, 255.0);
            }
            if (gamma - 1.0).abs() > 0.01 {
                v = (v / 255.0).clamp(0.0, 1.0).powf(1.0 / gamma) * 255.0;
            }
            v = ((v - 128.0) * contrast + 128.0 + brightness).clamp(0.0, 255.0);
            if config.invert {
                v = 255.0 - v;
            }
            *slot = v.round() as u8;
        }
        for p in gray.pixels_mut() {
            p.0[0] = lut[p.0[0] as usize];
        }
    }

    if config.blur_sigma > 0.05 {
        gray = imageproc::filter::gaussian_blur_f32(&gray, config.blur_sigma.min(6.0));
    }

    gray
}

fn compute_percentile_bounds(gray: &image::GrayImage, low_frac: f64, high_frac: f64) -> (u8, u8) {
    let (w, h) = gray.dimensions();
    let total = (w * h) as f64;
    if total <= 0.0 {
        return (0, 255);
    }
    let mut hist = [0u64; 256];
    for p in gray.pixels() {
        hist[p.0[0] as usize] += 1;
    }
    let lo_target = (total * low_frac).round() as u64;
    let hi_target = (total * high_frac).round() as u64;
    let mut acc = 0u64;
    let mut lo = 0u8;
    let mut hi = 255u8;
    let mut found_lo = false;
    for (idx, &c) in hist.iter().enumerate() {
        acc += c;
        if !found_lo && acc >= lo_target {
            lo = idx as u8;
            found_lo = true;
        }
        if acc >= hi_target {
            hi = idx as u8;
            break;
        }
    }
    (lo, hi)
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
    let binary = binarize_for_config(gray, config);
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

/// Extract thinned centerlines from dark strokes on a light background, with spur pruning.
fn extract_centerlines(gray: &image::GrayImage, config: &PngImportConfig) -> Vec<PathData> {
    let (w, h) = gray.dimensions();
    let binary = binarize_for_config(gray, config);
    // Invert so dark strokes become foreground (255) for thinning
    let fg = invert_binary(&binary);

    // Downscale thinning workload to <= 512px max dimension for snappy preview responsiveness
    let (work_fg, scale_back_x, scale_back_y) = if w.max(h) > 512 {
        let ratio = 512.0 / w.max(h) as f64;
        let tw = ((w as f64 * ratio).round() as u32).max(3);
        let th = ((h as f64 * ratio).round() as u32).max(3);
        let resized = image::imageops::resize(&fg, tw, th, image::imageops::FilterType::Nearest);
        (resized, w as f64 / tw as f64, h as f64 / th as f64)
    } else {
        (fg, 1.0, 1.0)
    };

    let mut skeleton = thin_image(&work_fg);
    if config.spur_prune_px > 0 {
        prune_skeleton_spurs(&mut skeleton, config.spur_prune_px.min(24));
    }

    let mut paths = trace_binary_chains(
        &skeleton,
        config.min_contour_len.max(2),
        config.simplify_epsilon / scale_back_x.max(1.0),
    );
    if (scale_back_x - 1.0).abs() > 1e-6 || (scale_back_y - 1.0).abs() > 1e-6 {
        for path in &mut paths {
            for p in &mut path.points {
                p.x *= scale_back_x;
                p.y *= scale_back_y;
            }
        }
    }
    paths
}

/// Remove short noisy twig branches hanging off skeleton junctions.
fn prune_skeleton_spurs(skeleton: &mut image::GrayImage, max_len: usize) {
    let (w_u, h_u) = skeleton.dimensions();
    let w = w_u as usize;
    let h = h_u as usize;
    if w < 3 || h < 3 || max_len == 0 {
        return;
    }
    let mut fg = vec![false; w * h];
    for y in 0..h {
        for x in 0..w {
            fg[y * w + x] = skeleton.get_pixel(x as u32, y as u32).0[0] > 128;
        }
    }

    const DIRS: [(i32, i32); 8] = [
        (0, -1), (1, 0), (0, 1), (-1, 0),
        (1, -1), (1, 1), (-1, 1), (-1, -1),
    ];

    let count_deg = |fg: &[bool], x: usize, y: usize| -> u8 {
        let mut d = 0u8;
        for (dx, dy) in DIRS {
            let nx = x as i32 + dx;
            let ny = y as i32 + dy;
            if nx >= 0 && nx < w as i32 && ny >= 0 && ny < h as i32 {
                if fg[ny as usize * w + nx as usize] {
                    d += 1;
                }
            }
        }
        d
    };

    for _ in 0..max_len {
        let mut to_remove = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let idx = y * w + x;
                if fg[idx] && count_deg(&fg, x, y) == 1 {
                    // Only remove endpoints touching a chain or junction (keep single pixels alone? drop isolates too)
                    to_remove.push(idx);
                }
            }
        }
        if to_remove.is_empty() {
            break;
        }
        // Only peel if endpoint leads to a junction within max_len steps, or remove 1-step twig safely:
        // Checking for a junction along a short walk preserves valid open curve endpoints that aren't spurs.
        let mut pruned_any = false;
        for idx in to_remove {
            let sx = idx % w;
            let sy = idx / w;
            let mut cur = (sx, sy);
            let mut prev = None;
            let mut hits_junction = false;
            for step in 0..max_len {
                let mut next = None;
                let mut deg = 0u8;
                for (dx, dy) in DIRS {
                    let nx = cur.0 as i32 + dx;
                    let ny = cur.1 as i32 + dy;
                    if nx >= 0 && nx < w as i32 && ny >= 0 && ny < h as i32 {
                        let ux = nx as usize;
                        let uy = ny as usize;
                        if fg[uy * w + ux] {
                            deg += 1;
                            if prev != Some((ux, uy)) && next.is_none() {
                                next = Some((ux, uy));
                            }
                        }
                    }
                }
                if step > 0 && deg >= 3 {
                    hits_junction = true;
                    break;
                }
                match next {
                    Some(n) => {
                        prev = Some(cur);
                        cur = n;
                    }
                    None => break,
                }
            }
            if hits_junction {
                fg[idx] = false;
                pruned_any = true;
            }
        }
        if !pruned_any {
            break;
        }
    }

    for y in 0..h {
        for x in 0..w {
            let val = if fg[y * w + x] { 255 } else { 0 };
            skeleton.put_pixel(x as u32, y as u32, image::Luma([val]));
        }
    }
}

/// Multi-layer angled tonal cross-hatch shading with gap bridging.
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
    let offsets = [0.0_f64, 90.0, -45.0, 45.0, 22.5, 112.5];
    let step_px = (config.shade_spacing_mm / scale_mm).max(2.0);
    let cx = w as f64 / 2.0;
    let cy = h as f64 / 2.0;
    let diag = (w as f64).hypot(h as f64) / 2.0;
    let sample_step = 1.5_f64;
    let max_bridge = config.hatch_gap_bridge_px.clamp(0.0, 12.0);

    let mut paths = Vec::new();

    for lvl in 0..levels {
        let threshold = (lvl + 1) as f64 / (levels + 1) as f64;
        let angle_rad = (config.hatch_base_angle_deg + offsets[lvl]).to_radians();
        let (sin_a, cos_a) = angle_rad.sin_cos();

        let mut line_step = step_px;
        const MAX_LINES_PER_LEVEL: f64 = 800.0;
        if (2.0 * diag) / line_step > MAX_LINES_PER_LEVEL {
            line_step = (2.0 * diag) / MAX_LINES_PER_LEVEL;
        }

        let mut ry = -diag;
        let mut row_idx = 0usize;
        while ry <= diag {
            let mut raw_runs: Vec<(Point, Point)> = Vec::new();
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
                    if s.distance_to(e) >= 1.5 {
                        raw_runs.push((s, e));
                    }
                }
                rx += sample_step;
            }
            if let (Some(s), Some(e)) = (run_start, last_pt) {
                if s.distance_to(e) >= 1.5 {
                    raw_runs.push((s, e));
                }
            }

            // Bridge tiny bright gaps along the same hatch line to reduce pen chatter
            let mut runs: Vec<(Point, Point)> = Vec::new();
            for (s, e) in raw_runs {
                if let Some(prev) = runs.last_mut() {
                    if max_bridge > 0.0 && prev.1.distance_to(s) <= max_bridge {
                        prev.1 = e;
                        continue;
                    }
                }
                runs.push((s, e));
            }

            if row_idx % 2 == 1 {
                runs.reverse();
                for (s, e) in runs {
                    if s.distance_to(e) >= 2.0 {
                        paths.push(PathData {
                            points: vec![e, s],
                            closed: false,
                        });
                    }
                }
            } else {
                for (s, e) in runs {
                    if s.distance_to(e) >= 2.0 {
                        paths.push(PathData {
                            points: vec![s, e],
                            closed: false,
                        });
                    }
                }
            }

            ry += line_step;
            row_idx += 1;
        }
    }

    paths
}

/// Sample normalized darkness [0.0..1.0] bilinearly at floating-point pixel coordinates.
fn sample_darkness_bilinear(gray: &image::GrayImage, x: f64, y: f64) -> f64 {
    let (w, h) = gray.dimensions();
    if w == 0 || h == 0 {
        return 0.0;
    }
    let fx = x.clamp(0.0, (w - 1) as f64);
    let fy = y.clamp(0.0, (h - 1) as f64);
    let x0 = fx.floor() as u32;
    let y0 = fy.floor() as u32;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - x0 as f64;
    let ty = fy - y0 as f64;

    let v00 = gray.get_pixel(x0, y0).0[0] as f64;
    let v10 = gray.get_pixel(x1, y0).0[0] as f64;
    let v01 = gray.get_pixel(x0, y1).0[0] as f64;
    let v11 = gray.get_pixel(x1, y1).0[0] as f64;

    let luma = (v00 * (1.0 - tx) + v10 * tx) * (1.0 - ty)
        + (v01 * (1.0 - tx) + v11 * tx) * ty;
    1.0 - (luma / 255.0)
}

/// Modulated squiggle / wave scanlines at arbitrary angle with white-background skipping.
fn extract_scanline_wave(gray: &image::GrayImage, config: &PngImportConfig) -> Vec<PathData> {
    let (w, h) = gray.dimensions();
    if w < 2 || h < 2 {
        return Vec::new();
    }

    let num_lines = config.wave_lines.clamp(5, 220);
    let angle_rad = config.wave_angle_deg.to_radians();
    let (sin_a, cos_a) = angle_rad.sin_cos();
    let cx = w as f64 / 2.0;
    let cy = h as f64 / 2.0;
    let span_x = (w as f64) * cos_a.abs() + (h as f64) * sin_a.abs();
    let span_y = (w as f64) * sin_a.abs() + (h as f64) * cos_a.abs();

    let row_spacing = span_y / (num_lines as f64 + 1.0);
    let max_amp = row_spacing * 0.45 * config.wave_amplitude.clamp(0.1, 5.0);
    let freq = config.wave_frequency.clamp(0.05, 3.0);
    let x_step = (span_x / 600.0).max(1.2);
    let half_band = row_spacing * 0.35;

    let mut paths = Vec::new();
    let simp_eps = (config.simplify_epsilon * 0.35).max(0.2);
    let cutoff = config.wave_white_cutoff.clamp(0.01, 0.5);
    let continuous_join = !config.wave_skip_white && config.wave_continuous;
    let mut mega_pts: Vec<Point> = Vec::new();

    for row in 0..num_lines {
        let base_ry = -span_y * 0.5 + (row as f64 + 1.0) * row_spacing;
        let ltr = row % 2 == 0;
        let steps = (span_x / x_step).ceil() as usize;

        let mut phase = 0.0_f64;
        let mut current_seg: Vec<Point> = Vec::new();
        let mut quiet_run = 0usize;

        for s in 0..=steps {
            let rx = if ltr {
                -span_x * 0.5 + s as f64 * x_step
            } else {
                span_x * 0.5 - s as f64 * x_step
            };
            let px = cx + rx * cos_a - base_ry * sin_a;
            let py = cy + rx * sin_a + base_ry * cos_a;

            if px < 0.0 || px >= w as f64 || py < 0.0 || py >= h as f64 {
                if !current_seg.is_empty() && config.wave_skip_white {
                    push_wave_segment(&mut paths, &mut current_seg, simp_eps);
                }
                continue;
            }

            // Band-average darkness across top/center/bottom of row band
            let ox = -sin_a * half_band;
            let oy = cos_a * half_band;
            let d = (sample_darkness_bilinear(gray, px, py) * 2.0
                + sample_darkness_bilinear(gray, px + ox, py + oy)
                + sample_darkness_bilinear(gray, px - ox, py - oy))
                * 0.25;

            if config.wave_skip_white && d < cutoff {
                quiet_run += 1;
                if quiet_run >= 2 {
                    push_wave_segment(&mut paths, &mut current_seg, simp_eps);
                    continue;
                }
            } else {
                quiet_run = 0;
            }

            phase += x_step * freq * (0.25 + d * 2.2);
            let dy_local = if d < 0.03 { 0.0 } else { phase.sin() * max_amp * d };
            let out_x = (px - dy_local * sin_a).clamp(0.0, (w - 1) as f64);
            let out_y = (py + dy_local * cos_a).clamp(0.0, (h - 1) as f64);
            current_seg.push(Point::new(out_x, out_y));
        }

        if continuous_join {
            mega_pts.extend(current_seg);
        } else {
            push_wave_segment(&mut paths, &mut current_seg, simp_eps);
        }
    }

    if continuous_join {
        push_wave_segment(&mut paths, &mut mega_pts, simp_eps);
    }

    paths
}

fn push_wave_segment(paths: &mut Vec<PathData>, pts: &mut Vec<Point>, eps: f64) {
    if pts.len() >= 2 {
        let simplified = rdp_simplify(pts, eps);
        if simplified.len() >= 2 {
            paths.push(PathData {
                points: simplified,
                closed: false,
            });
        }
    }
    pts.clear();
}

/// 1-Line modulated Archimedean spiral portrait.
fn extract_spiral_art(gray: &image::GrayImage, config: &PngImportConfig) -> Vec<PathData> {
    let (w, h) = gray.dimensions();
    if w < 4 || h < 4 {
        return Vec::new();
    }

    let cx = w as f64 / 2.0;
    let cy = h as f64 / 2.0;
    let max_r = if config.spiral_circular_crop {
        cx.min(cy)
    } else {
        cx.hypot(cy)
    };
    let rings = config.spiral_rings.clamp(10, 200) as f64;
    let ring_step = max_r / rings;
    let b = ring_step / (2.0 * std::f64::consts::PI);
    let max_theta = max_r / b;

    let ds = (ring_step * 0.35).clamp(1.0, 2.5);
    let amp = ring_step * 0.44 * config.spiral_amplitude.clamp(0.1, 3.0);
    let freq = config.spiral_frequency.clamp(0.1, 4.0);
    let cutoff = config.spiral_white_cutoff.clamp(0.01, 0.5);

    let mut paths = Vec::new();
    let mut current: Vec<Point> = Vec::new();
    let mut theta = 0.0_f64;
    let mut phase = 0.0_f64;
    let simp_eps = (config.simplify_epsilon * 0.3).max(0.2);

    while theta <= max_theta {
        let r = b * theta;
        let bx = cx + r * theta.cos();
        let by = cy + r * theta.sin();

        let inside = bx >= 0.0 && bx <= (w - 1) as f64 && by >= 0.0 && by <= (h - 1) as f64;
        if inside {
            let d = (sample_darkness_bilinear(gray, bx, by) * 2.0
                + sample_darkness_bilinear(gray, bx + 1.0, by)
                + sample_darkness_bilinear(gray, bx - 1.0, by)
                + sample_darkness_bilinear(gray, bx, by + 1.0)
                + sample_darkness_bilinear(gray, bx, by - 1.0))
                / 6.0;

            if config.spiral_skip_white && d < cutoff {
                push_wave_segment(&mut paths, &mut current, simp_eps);
            } else {
                phase += ds * freq * (0.2 + 2.0 * d);
                let r_mod = (r + phase.sin() * amp * d).max(0.0);
                let px = (cx + r_mod * theta.cos()).clamp(0.0, (w - 1) as f64);
                let py = (cy + r_mod * theta.sin()).clamp(0.0, (h - 1) as f64);
                current.push(Point::new(px, py));
            }
        } else {
            push_wave_segment(&mut paths, &mut current, simp_eps);
        }

        let dtheta = ds / r.max(ring_step * 0.45);
        theta += dtheta;
    }
    push_wave_segment(&mut paths, &mut current, simp_eps);
    paths
}

/// Fast deterministic SplitMix64 PRNG so stippling previews never jitter randomly.
struct SeedRng(u64);

impl SeedRng {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_f64(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / ((1u64 << 53) as f64)
    }
}

/// Darkness-weighted importance stippling + optional Voronoi-like relaxation & 1-Line TSP tour.
fn extract_stipple_tsp(
    gray: &image::GrayImage,
    config: &PngImportConfig,
    scale_mm: f64,
) -> Vec<PathData> {
    let (w_u, h_u) = gray.dimensions();
    let w = w_u as usize;
    let h = h_u as usize;
    if w < 2 || h < 2 {
        return Vec::new();
    }

    // Build row CDF + flat weights for exact O(N log(H) + N log(W)) importance sampling
    let mut row_cdf = Vec::with_capacity(h);
    let mut weights = vec![0.0_f64; w * h];
    let mut total_w = 0.0_f64;
    for y in 0..h {
        for x in 0..w {
            let d = 1.0 - (gray.get_pixel(x as u32, y as u32).0[0] as f64 / 255.0);
            let wt = if d > 0.04 { d.powf(1.6) } else { 0.0 };
            weights[y * w + x] = wt;
            total_w += wt;
        }
        row_cdf.push(total_w);
    }

    if total_w <= 1e-6 {
        return Vec::new();
    }

    let count = config.stipple_count.clamp(50, 6000);
    let mut rng = SeedRng(0x5A17_F00D_1234_ABCD);
    let mut pts: Vec<(f64, f64, f64)> = Vec::with_capacity(count);

    for _ in 0..count {
        let target = rng.next_f64() * total_w;
        let y = row_cdf.partition_point(|&v| v < target).min(h - 1);
        let row_start = if y == 0 { 0.0 } else { row_cdf[y - 1] };
        let row_sum = (row_cdf[y] - row_start).max(1e-9);
        let mut x_target = rng.next_f64() * row_sum;
        let mut picked_x = w - 1;
        for x in 0..w {
            let wt = weights[y * w + x];
            if x_target <= wt {
                picked_x = x;
                break;
            }
            x_target -= wt;
        }
        let px = (picked_x as f64 + rng.next_f64()).clamp(0.0, (w - 1) as f64);
        let py = (y as f64 + rng.next_f64()).clamp(0.0, (h - 1) as f64);
        let d = sample_darkness_bilinear(gray, px, py);
        pts.push((px, py, d));
    }

    // Fast spatial-hash repulsion to space stipples naturally while keeping dark density
    let relax_iters = config.stipple_relax_iters.clamp(0, 5);
    if relax_iters > 0 && pts.len() > 2 {
        let avg_spacing = ((w as f64 * h as f64) / pts.len() as f64).sqrt().max(2.0);
        let cell_size = avg_spacing.max(2.0);
        let gw = ((w as f64 / cell_size).ceil() as usize).max(1);
        let gh = ((h as f64 / cell_size).ceil() as usize).max(1);
        let mut grid: Vec<Vec<usize>> = vec![Vec::new(); gw * gh];

        for _ in 0..relax_iters {
            for bucket in &mut grid {
                bucket.clear();
            }
            for (idx, &(x, y, _)) in pts.iter().enumerate() {
                let gx = ((x / cell_size) as usize).min(gw - 1);
                let gy = ((y / cell_size) as usize).min(gh - 1);
                grid[gy * gw + gx].push(idx);
            }

            let mut disp = vec![(0.0_f64, 0.0_f64); pts.len()];
            for i in 0..pts.len() {
                let (xi, yi, di) = pts[i];
                let ideal_r = avg_spacing * (1.25 - 0.8 * di).clamp(0.35, 1.35);
                let gx = ((xi / cell_size) as usize).min(gw - 1);
                let gy = ((yi / cell_size) as usize).min(gh - 1);
                for ny in gy.saturating_sub(1)..=(gy + 1).min(gh - 1) {
                    for nx in gx.saturating_sub(1)..=(gx + 1).min(gw - 1) {
                        for &j in &grid[ny * gw + nx] {
                            if j == i {
                                continue;
                            }
                            let (xj, yj, _) = pts[j];
                            let dx = xi - xj;
                            let dy = yi - yj;
                            let dist = (dx * dx + dy * dy).sqrt();
                            if dist > 1e-4 && dist < ideal_r {
                                let push = (ideal_r - dist) / dist * 0.28;
                                disp[i].0 += dx * push;
                                disp[i].1 += dy * push;
                            }
                        }
                    }
                }
            }

            for (i, (dx, dy)) in disp.into_iter().enumerate() {
                let nx = (pts[i].0 + dx).clamp(0.0, (w - 1) as f64);
                let ny = (pts[i].1 + dy).clamp(0.0, (h - 1) as f64);
                let nd = sample_darkness_bilinear(gray, nx, ny);
                if nd >= 0.04 {
                    pts[i] = (nx, ny, nd);
                }
            }
        }
    }

    if !config.stipple_tsp_connect {
        let base_r_px = (config.stipple_dot_mm / scale_mm).clamp(0.8, 12.0);
        let mut paths = Vec::with_capacity(pts.len());
        for (px, py, d) in pts {
            let r = base_r_px * (0.35 + 0.75 * d);
            let mut ring = Vec::with_capacity(7);
            for k in 0..6 {
                let ang = k as f64 * (std::f64::consts::TAU / 6.0);
                ring.push(Point::new(
                    (px + r * ang.cos()).clamp(0.0, (w - 1) as f64),
                    (py + r * ang.sin()).clamp(0.0, (h - 1) as f64),
                ));
            }
            paths.push(PathData {
                points: ring,
                closed: true,
            });
        }
        return paths;
    }

    // Build nearest-neighbor tour then untangle crossings via windowed 2-opt
    let n = pts.len();
    let points: Vec<Point> = pts.iter().map(|&(x, y, _)| Point::new(x, y)).collect();
    let mut visited = vec![false; n];
    let mut tour = Vec::with_capacity(n);

    // Start near top-left
    let start = points
        .iter()
        .enumerate()
        .min_by(|(_, a), (_, b)| {
            (a.x * a.x + a.y * a.y)
                .partial_cmp(&(b.x * b.x + b.y * b.y))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i)
        .unwrap_or(0);

    let mut cur = start;
    visited[cur] = true;
    tour.push(points[cur]);

    for _ in 1..n {
        let p = points[cur];
        let mut best_idx = cur;
        let mut best_d2 = f64::INFINITY;
        for (j, cand) in points.iter().enumerate() {
            if visited[j] {
                continue;
            }
            let dx = p.x - cand.x;
            let dy = p.y - cand.y;
            let d2 = dx * dx + dy * dy;
            if d2 < best_d2 {
                best_d2 = d2;
                best_idx = j;
            }
        }
        visited[best_idx] = true;
        tour.push(points[best_idx]);
        cur = best_idx;
    }

    // Windowed 2-opt untangling (fast O(N * window) per pass)
    let window = 64usize;
    for _pass in 0..10 {
        let mut improved = false;
        if tour.len() < 4 {
            break;
        }
        for i in 0..tour.len() - 3 {
            let max_j = (i + 2 + window).min(tour.len() - 1);
            let a = tour[i];
            let b = tour[i + 1];
            let d_ab = a.distance_to(b);
            for j in (i + 2)..max_j {
                let c = tour[j];
                let d = tour[j + 1];
                let before = d_ab + c.distance_to(d);
                let after = a.distance_to(c) + b.distance_to(d);
                if after + 0.05 < before {
                    tour[i + 1..=j].reverse();
                    improved = true;
                    break;
                }
            }
        }
        if !improved {
            break;
        }
    }

    vec![PathData {
        points: tour,
        closed: false,
    }]
}

/// Regular or staggered grid of halftone dots (spiral, circle, diamond, or cross).
fn extract_halftone_dots(
    gray: &image::GrayImage,
    config: &PngImportConfig,
    scale_mm: f64,
) -> Vec<PathData> {
    let (w, h) = gray.dimensions();
    if w < 2 || h < 2 {
        return Vec::new();
    }

    let step_px = (config.halftone_spacing_mm / scale_mm).max(3.0);
    let row_dy = if config.halftone_stagger {
        step_px * 0.8660254
    } else {
        step_px
    };
    let cx = w as f64 / 2.0;
    let cy = h as f64 / 2.0;
    let diag = (w as f64).hypot(h as f64) / 2.0 + step_px;
    let angle_rad = config.halftone_angle_deg.to_radians();
    let (sin_a, cos_a) = angle_rad.sin_cos();

    let mut paths = Vec::new();
    let sample_offset = step_px * 0.25;
    let row_count = ((2.0 * diag) / row_dy).ceil() as isize;
    let col_count = ((2.0 * diag) / step_px).ceil() as isize;

    for row in 0..=row_count {
        let ry = -diag + row as f64 * row_dy;
        let stagger = if config.halftone_stagger && row % 2 == 1 {
            step_px * 0.5
        } else {
            0.0
        };
        let ltr = row % 2 == 0;

        for c in 0..=col_count {
            let col = if ltr { c } else { col_count - c };
            let rx = -diag + col as f64 * step_px + stagger;
            let px = cx + rx * cos_a - ry * sin_a;
            let py = cy + rx * sin_a + ry * cos_a;

            if px < 0.0 || px >= w as f64 || py < 0.0 || py >= h as f64 {
                continue;
            }

            let d = (sample_darkness_bilinear(gray, px, py) * 2.0
                + sample_darkness_bilinear(gray, px - sample_offset, py)
                + sample_darkness_bilinear(gray, px + sample_offset, py)
                + sample_darkness_bilinear(gray, px, py - sample_offset)
                + sample_darkness_bilinear(gray, px, py + sample_offset))
                / 6.0;

            if d < 0.05 {
                continue;
            }

            let radius = step_px * 0.45 * d.powf(0.75);
            if radius < 0.6 {
                continue;
            }

            let clamp_pt = |x: f64, y: f64| {
                Point::new(x.clamp(0.0, (w - 1) as f64), y.clamp(0.0, (h - 1) as f64))
            };

            match config.halftone_shape {
                HalftoneShape::FilledSpiral => {
                    let turns = (radius * scale_mm / 0.38).clamp(1.2, 4.5);
                    let segs = (turns * 12.0).round() as usize;
                    let mut pts = Vec::with_capacity(segs + 1);
                    for i in 0..=segs {
                        let t = i as f64 / segs as f64;
                        let r = radius * t;
                        let ang = t * turns * std::f64::consts::TAU;
                        pts.push(clamp_pt(px + r * ang.cos(), py + r * ang.sin()));
                    }
                    paths.push(PathData {
                        points: pts,
                        closed: false,
                    });
                }
                HalftoneShape::Circle => {
                    let segs = if radius > 12.0 { 20 } else { 12 };
                    let mut pts = Vec::with_capacity(segs);
                    for i in 0..segs {
                        let ang = i as f64 * std::f64::consts::TAU / segs as f64;
                        pts.push(clamp_pt(px + radius * ang.cos(), py + radius * ang.sin()));
                    }
                    paths.push(PathData {
                        points: pts,
                        closed: true,
                    });
                }
                HalftoneShape::Diamond => {
                    let pts = vec![
                        clamp_pt(px, py - radius),
                        clamp_pt(px + radius, py),
                        clamp_pt(px, py + radius),
                        clamp_pt(px - radius, py),
                    ];
                    paths.push(PathData {
                        points: pts,
                        closed: true,
                    });
                }
                HalftoneShape::Cross => {
                    paths.push(PathData {
                        points: vec![clamp_pt(px - radius, py - radius), clamp_pt(px + radius, py + radius)],
                        closed: false,
                    });
                    paths.push(PathData {
                        points: vec![clamp_pt(px - radius, py + radius), clamp_pt(px + radius, py - radius)],
                        closed: false,
                    });
                }
            }
        }
    }

    paths
}

/// Flow-field sketch: ink streamlines following smoothed image contour tangents with darkness depletion.
fn extract_flow_field(
    gray: &image::GrayImage,
    config: &PngImportConfig,
    scale_mm: f64,
) -> Vec<PathData> {
    let (w_u, h_u) = gray.dimensions();
    let w = w_u as usize;
    let h = h_u as usize;
    if w < 4 || h < 4 {
        return Vec::new();
    }

    let gx_img = imageproc::gradients::horizontal_sobel(gray);
    let gy_img = imageproc::gradients::vertical_sobel(gray);

    // Build smoothed contour tangent vectors (tx = -gy, ty = gx)
    let mut tx = vec![0.707_f32; w * h];
    let mut ty = vec![0.707_f32; w * h];
    for y in 1..h - 1 {
        for x in 1..w - 1 {
            let mut sum_x = 0.0_f32;
            let mut sum_y = 0.0_f32;
            for oy in -1i32..=1 {
                for ox in -1i32..=1 {
                    let ux = (x as i32 + ox) as u32;
                    let uy = (y as i32 + oy) as u32;
                    let gx = gx_img.get_pixel(ux, uy).0[0] as f32;
                    let gy = gy_img.get_pixel(ux, uy).0[0] as f32;
                    // Align gradient orientation gently so opposite edges don't cancel in 3x3 smoothing
                    sum_x += -gy;
                    sum_y += gx;
                }
            }
            let mag = (sum_x * sum_x + sum_y * sum_y).sqrt();
            if mag > 8.0 {
                tx[y * w + x] = sum_x / mag;
                ty[y * w + x] = sum_y / mag;
            }
        }
    }

    let mut residual = vec![0.0_f32; w * h];
    for y in 0..h {
        for x in 0..w {
            residual[y * w + x] = 1.0 - (gray.get_pixel(x as u32, y as u32).0[0] as f32 / 255.0);
        }
    }

    let step_px = (config.flow_step_mm / scale_mm).clamp(1.0, 8.0);
    let max_steps = ((config.flow_max_len_mm / scale_mm) / step_px).round().clamp(4.0, 200.0) as usize;
    let half_steps = (max_steps / 2).max(2);
    let max_strokes = config.flow_num_strokes.clamp(50, 3000);
    let ink_weight = config.flow_ink_weight.clamp(0.1, 1.0) as f32;
    let brush_r = ((0.55 / scale_mm).round() as i32).clamp(1, 5);

    // Coarse seed grid for O(grid_cells) peak seed selection
    let cell = 8usize;
    let gw = w.div_ceil(cell);
    let gh = h.div_ceil(cell);
    let mut cell_best: Vec<(f32, usize, usize)> = vec![(0.0, 0, 0); gw * gh];

    let update_cell = |cy: usize, cx: usize, residual: &[f32], cell_best: &mut [(f32, usize, usize)]| {
        let mut best_r = 0.0_f32;
        let mut bx = cx * cell;
        let mut by = cy * cell;
        let y_end = ((cy + 1) * cell).min(h);
        let x_end = ((cx + 1) * cell).min(w);
        for y in (cy * cell)..y_end {
            for x in (cx * cell)..x_end {
                let r = residual[y * w + x];
                if r > best_r {
                    best_r = r;
                    bx = x;
                    by = y;
                }
            }
        }
        cell_best[cy * gw + cx] = (best_r, bx, by);
    };

    for cy in 0..gh {
        for cx in 0..gw {
            update_cell(cy, cx, &residual, &mut cell_best);
        }
    }

    let trace_dir = |sx: f64, sy: f64, sign: f64, residual: &[f32]| -> Vec<Point> {
        let mut out = Vec::new();
        let mut cx_f = sx;
        let mut cy_f = sy;
        let ix0 = (sx as usize).min(w - 1);
        let iy0 = (sy as usize).min(h - 1);
        let mut prev_vx = tx[iy0 * w + ix0] as f64 * sign;
        let mut prev_vy = ty[iy0 * w + ix0] as f64 * sign;

        for _ in 0..half_steps {
            let ix = (cx_f.round() as isize).clamp(0, (w - 1) as isize) as usize;
            let iy = (cy_f.round() as isize).clamp(0, (h - 1) as isize) as usize;
            let mut vx = tx[iy * w + ix] as f64;
            let mut vy = ty[iy * w + ix] as f64;
            if vx * prev_vx + vy * prev_vy < 0.0 {
                vx = -vx;
                vy = -vy;
            }
            // Reject sharp U-turns
            if vx * prev_vx + vy * prev_vy < 0.35 {
                break;
            }
            let nx = cx_f + vx * step_px;
            let ny = cy_f + vy * step_px;
            if nx < 0.0 || nx >= w as f64 || ny < 0.0 || ny >= h as f64 {
                break;
            }
            let r_next = residual[(ny as usize).min(h - 1) * w + (nx as usize).min(w - 1)];
            if r_next < 0.06 {
                break;
            }
            out.push(Point::new(nx, ny));
            prev_vx = vx;
            prev_vy = vy;
            cx_f = nx;
            cy_f = ny;
        }
        out
    };

    let mut paths = Vec::new();

    for _ in 0..max_strokes {
        let mut best_cell_val = 0.0_f32;
        let mut sx = 0usize;
        let mut sy = 0usize;
        for &(val, bx, by) in &cell_best {
            if val > best_cell_val {
                best_cell_val = val;
                sx = bx;
                sy = by;
            }
        }
        if best_cell_val < 0.12 {
            break;
        }

        let mut backward = trace_dir(sx as f64, sy as f64, -1.0, &residual);
        backward.reverse();
        backward.push(Point::new(sx as f64, sy as f64));
        let forward = trace_dir(sx as f64, sy as f64, 1.0, &residual);
        backward.extend(forward);

        // Always deplete residual around the seed + traced stroke so we never stall
        let mut dirty_cells: Vec<(usize, usize)> = vec![(sy / cell, sx / cell)];
        for pt in &backward {
            let px = pt.x.round() as i32;
            let py = pt.y.round() as i32;
            for oy in -brush_r..=brush_r {
                for ox in -brush_r..=brush_r {
                    if ox * ox + oy * oy > brush_r * brush_r {
                        continue;
                    }
                    let nx = px + ox;
                    let ny = py + oy;
                    if nx >= 0 && nx < w as i32 && ny >= 0 && ny < h as i32 {
                        let ux = nx as usize;
                        let uy = ny as usize;
                        residual[uy * w + ux] = (residual[uy * w + ux] - ink_weight).max(0.0);
                        let key = (uy / cell, ux / cell);
                        if !dirty_cells.contains(&key) {
                            dirty_cells.push(key);
                        }
                    }
                }
            }
        }
        residual[sy * w + sx] = 0.0;
        for (cy, cx) in dirty_cells {
            if cy < gh && cx < gw {
                update_cell(cy, cx, &residual, &mut cell_best);
            }
        }

        if backward.len() >= 2 {
            let simp = rdp_simplify(&backward, (config.simplify_epsilon * 0.4).max(0.25));
            if simp.len() >= 2 {
                paths.push(PathData {
                    points: simp,
                    closed: false,
                });
            }
        }
    }

    paths
}

/// Multi-band posterization / linocut contours with optional alternating hatch fill.
fn extract_posterize_bands(
    gray: &image::GrayImage,
    config: &PngImportConfig,
    scale_mm: f64,
) -> Vec<PathData> {
    let (w, h) = gray.dimensions();
    if w < 2 || h < 2 {
        return Vec::new();
    }

    let levels = config.posterize_levels.clamp(2, 6);
    let angles = [45.0_f64, 135.0, 0.0, 90.0, 22.5, 112.5];
    let spacing_px = (config.posterize_hatch_spacing_mm / scale_mm).max(1.8);
    let mut paths = Vec::new();

    for lvl in 1..=levels {
        let darkness_thresh = lvl as f64 / (levels as f64 + 0.5);
        let luma_thresh = ((1.0 - darkness_thresh) * 255.0).round().clamp(1.0, 254.0) as u8;

        let mut mask = image::GrayImage::new(w, h);
        for (x, y, p) in gray.enumerate_pixels() {
            let val = if p.0[0] <= luma_thresh { 255u8 } else { 0u8 };
            mask.put_pixel(x, y, image::Luma([val]));
        }

        let contours = imageproc::contours::find_contours::<i32>(&mask);
        let mut band_contours = Vec::new();
        for contour in &contours {
            let pts: Vec<Point> = contour
                .points
                .iter()
                .map(|p| Point::new(p.x as f64, p.y as f64))
                .collect();
            if pts.len() < config.min_contour_len.max(3) {
                continue;
            }
            let simplified = rdp_simplify(&pts, config.simplify_epsilon);
            if simplified.len() >= 3 {
                band_contours.push(PathData {
                    points: simplified,
                    closed: true,
                });
            }
        }

        if config.posterize_hatch_fill && !band_contours.is_empty() {
            let hatch_cfg = HatchConfig {
                enabled: true,
                spacing: spacing_px,
                angle_deg: angles[(lvl - 1) % angles.len()],
                cross_hatch: false,
                serpentine: true,
            };
            let fill = generate_angled_hatch(&band_contours, &hatch_cfg);
            paths.extend(band_contours);
            paths.extend(fill);
        } else {
            paths.extend(band_contours);
        }
    }

    paths
}

fn path_arc_length(path: &PathData) -> f64 {
    let mut total: f64 = path.points.windows(2).map(|w| w[0].distance_to(w[1])).sum();
    if path.closed && path.points.len() > 2 {
        total += path.points[0].distance_to(*path.points.last().unwrap());
    }
    total
}

/// Apply smoothing, nearby endpoint joining, minimum length filtering, and travel optimization.
fn postprocess_paths(mut paths: Vec<PathData>, config: &PngImportConfig) -> Vec<PathData> {
    let apply_smooth = config.smooth_iterations > 0
        && !matches!(
            config.mode,
            PngImportMode::StippleTsp
                | PngImportMode::HalftoneDots
                | PngImportMode::CrosshatchShading
        );

    if apply_smooth {
        let iters = config.smooth_iterations.min(4);
        for p in &mut paths {
            if p.points.len() >= 3 {
                p.points = chaikin_smooth(&p.points, p.closed, iters);
            }
        }
    }

    if config.join_gap_mm > 0.0
        && !matches!(config.mode, PngImportMode::StippleTsp | PngImportMode::HalftoneDots)
    {
        paths = join_nearby_paths(paths, config.join_gap_mm);
    }

    let filter_min = config.min_path_mm > 0.0
        && !(matches!(config.mode, PngImportMode::StippleTsp) && !config.stipple_tsp_connect);
    if filter_min {
        paths.retain(|p| p.points.len() >= 2 && path_arc_length(p) >= config.min_path_mm);
    } else {
        paths.retain(|p| p.points.len() >= 2);
    }

    if config.optimize_order && paths.len() > 1 {
        let opt_cfg = OptimizerConfig {
            enabled: true,
            algorithm: OptimizerAlgorithm::NearestNeighbor,
            scope: OptimizerScope::Global,
            reverse_paths: true,
            start_at_closest_to_origin: true,
        };
        let (reordered, _) = optimize_path_order(&paths, &opt_cfg, &[]);
        paths = reordered;
    }

    paths
}

/// Chaikin corner-cutting smoothing (preserves endpoints on open polylines).
pub fn chaikin_smooth(points: &[Point], closed: bool, iterations: usize) -> Vec<Point> {
    if points.len() < 3 || iterations == 0 {
        return points.to_vec();
    }
    let mut cur = points.to_vec();
    for _ in 0..iterations {
        if cur.len() < 3 {
            break;
        }
        let mut next = Vec::with_capacity(cur.len() * 2);
        if closed {
            let n = cur.len();
            for i in 0..n {
                let p0 = cur[i];
                let p1 = cur[(i + 1) % n];
                next.push(Point::new(0.75 * p0.x + 0.25 * p1.x, 0.75 * p0.y + 0.25 * p1.y));
                next.push(Point::new(0.25 * p0.x + 0.75 * p1.x, 0.25 * p0.y + 0.75 * p1.y));
            }
        } else {
            next.push(cur[0]);
            for w in cur.windows(2) {
                let p0 = w[0];
                let p1 = w[1];
                next.push(Point::new(0.75 * p0.x + 0.25 * p1.x, 0.75 * p0.y + 0.25 * p1.y));
                next.push(Point::new(0.25 * p0.x + 0.75 * p1.x, 0.25 * p0.y + 0.75 * p1.y));
            }
            next.push(*cur.last().unwrap());
        }
        cur = next;
    }
    cur
}

/// Greedily join open polylines whose endpoints fall within `max_gap_mm`.
pub fn join_nearby_paths(paths: Vec<PathData>, max_gap_mm: f64) -> Vec<PathData> {
    if paths.len() <= 1 || max_gap_mm <= 0.0 {
        return paths;
    }

    let mut closed_paths = Vec::new();
    let mut open_paths: Vec<Vec<Point>> = Vec::new();
    for p in paths {
        if p.points.len() < 2 {
            continue;
        }
        if p.closed {
            closed_paths.push(p);
        } else {
            open_paths.push(p.points);
        }
    }

    if open_paths.len() <= 1 {
        closed_paths.extend(open_paths.into_iter().map(|points| PathData {
            points,
            closed: false,
        }));
        return closed_paths;
    }

    let cell = max_gap_mm.max(0.25);
    let cell_of = |pt: Point| -> (i64, i64) {
        ((pt.x / cell).floor() as i64, (pt.y / cell).floor() as i64)
    };

    // Index both endpoints (idx * 2 = start, idx * 2 + 1 = end) in a spatial hash
    let mut grid: HashMap<(i64, i64), Vec<(usize, bool)>> = HashMap::new();
    for (idx, pts) in open_paths.iter().enumerate() {
        grid.entry(cell_of(pts[0])).or_default().push((idx, false));
        grid.entry(cell_of(*pts.last().unwrap())).or_default().push((idx, true));
    }

    let mut used = vec![false; open_paths.len()];
    let mut merged = Vec::new();

    for i in 0..open_paths.len() {
        if used[i] {
            continue;
        }
        used[i] = true;
        let mut chain = std::mem::take(&mut open_paths[i]);

        loop {
            let tail = *chain.last().unwrap();
            let (gx, gy) = cell_of(tail);
            let mut best: Option<(f64, usize, bool)> = None;

            for dy in -1..=1 {
                for dx in -1..=1 {
                    if let Some(bucket) = grid.get(&(gx + dx, gy + dy)) {
                        for &(cand_idx, is_end) in bucket {
                            if used[cand_idx] || open_paths[cand_idx].is_empty() {
                                continue;
                            }
                            let ep = if is_end {
                                *open_paths[cand_idx].last().unwrap()
                            } else {
                                open_paths[cand_idx][0]
                            };
                            let d = tail.distance_to(ep);
                            if d <= max_gap_mm && best.is_none_or(|(bd, _, _)| d < bd) {
                                best = Some((d, cand_idx, is_end));
                            }
                        }
                    }
                }
            }

            if let Some((_, cand_idx, is_end)) = best {
                used[cand_idx] = true;
                let mut next_pts = std::mem::take(&mut open_paths[cand_idx]);
                if is_end {
                    next_pts.reverse();
                }
                if tail.distance_to(next_pts[0]) < 1e-4 {
                    chain.extend_from_slice(&next_pts[1..]);
                } else {
                    chain.extend(next_pts);
                }
            } else {
                break;
            }
        }

        merged.push(PathData {
            points: chain,
            closed: false,
        });
    }

    closed_paths.extend(merged);
    closed_paths
}

fn binarize_for_config(gray: &image::GrayImage, config: &PngImportConfig) -> image::GrayImage {
    if config.adaptive_threshold {
        binarize_adaptive(gray, config.adaptive_radius, config.adaptive_bias)
    } else if config.threshold_value > 0 {
        binarize_fixed(gray, config.threshold_value)
    } else {
        binarize_otsu(gray)
    }
}

/// Fast summed-area table adaptive thresholding for uneven illumination.
fn binarize_adaptive(gray: &image::GrayImage, radius: u32, bias: i32) -> image::GrayImage {
    let (w_u, h_u) = gray.dimensions();
    let w = w_u as usize;
    let h = h_u as usize;
    if w == 0 || h == 0 {
        return gray.clone();
    }

    let r = radius.clamp(2, 64) as usize;
    let stride = w + 1;
    let mut sat = vec![0i64; (w + 1) * (h + 1)];
    for y in 0..h {
        let mut row_acc = 0i64;
        for x in 0..w {
            row_acc += gray.get_pixel(x as u32, y as u32).0[0] as i64;
            sat[(y + 1) * stride + (x + 1)] = sat[y * stride + (x + 1)] + row_acc;
        }
    }

    let mut out = image::GrayImage::new(w_u, h_u);
    for y in 0..h {
        let y0 = y.saturating_sub(r);
        let y1 = (y + r + 1).min(h);
        for x in 0..w {
            let x0 = x.saturating_sub(r);
            let x1 = (x + r + 1).min(w);
            let count = ((x1 - x0) * (y1 - y0)) as i64;
            let sum = sat[y1 * stride + x1]
                - sat[y0 * stride + x1]
                - sat[y1 * stride + x0]
                + sat[y0 * stride + x0];
            let local_mean = sum / count.max(1);
            let px = gray.get_pixel(x as u32, y as u32).0[0] as i64;
            let val = if px < local_mean - bias as i64 { 0u8 } else { 255u8 };
            out.put_pixel(x as u32, y as u32, image::Luma([val]));
        }
    }
    out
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

/// Fast active-pixel Zhang-Suen morphological thinning with iteration cap.
fn thin_image(binary: &image::GrayImage) -> image::GrayImage {
    let (w_u, h_u) = binary.dimensions();
    let w = w_u as usize;
    let h = h_u as usize;
    if w < 3 || h < 3 {
        return binary.clone();
    }

    let mut grid = vec![0u8; w * h];
    let mut active = Vec::new();
    for y in 0..h {
        for x in 0..w {
            if binary.get_pixel(x as u32, y as u32).0[0] > 128 {
                grid[y * w + x] = 1;
                if x > 0 && x + 1 < w && y > 0 && y + 1 < h {
                    active.push((x, y));
                }
            }
        }
    }

    const MAX_ITERS: usize = 200;
    for _ in 0..MAX_ITERS {
        let mut del1 = Vec::new();
        for &(x, y) in &active {
            let idx = y * w + x;
            if grid[idx] == 0 {
                continue;
            }
            let p = get_region_buf(&grid, w, x, y);
            if zhang_suen_condition1(p) {
                del1.push(idx);
            }
        }
        for &idx in &del1 {
            grid[idx] = 0;
        }

        let mut del2 = Vec::new();
        for &(x, y) in &active {
            let idx = y * w + x;
            if grid[idx] == 0 {
                continue;
            }
            let p = get_region_buf(&grid, w, x, y);
            if zhang_suen_condition2(p) {
                del2.push(idx);
            }
        }
        for &idx in &del2 {
            grid[idx] = 0;
        }

        if del1.is_empty() && del2.is_empty() {
            break;
        }
        active.retain(|&(x, y)| grid[y * w + x] != 0);
    }

    let mut out = image::GrayImage::new(w_u, h_u);
    for y in 0..h {
        for x in 0..w {
            let v = if grid[y * w + x] != 0 { 255 } else { 0 };
            out.put_pixel(x as u32, y as u32, image::Luma([v]));
        }
    }
    out
}

type PixelRegion = [u8; 9]; // P9 P2 P3 / P8 P1 P4 / P7 P6 P5

fn get_region_buf(grid: &[u8], w: usize, x: usize, y: usize) -> PixelRegion {
    [
        grid[y * w + x],
        grid[(y - 1) * w + x],
        grid[(y - 1) * w + (x + 1)],
        grid[y * w + (x + 1)],
        grid[(y + 1) * w + (x + 1)],
        grid[(y + 1) * w + x],
        grid[(y + 1) * w + (x - 1)],
        grid[y * w + (x - 1)],
        grid[(y - 1) * w + (x - 1)],
    ]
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

    const DIRS: [(i32, i32); 8] = [
        (0, -1), (1, 0), (0, 1), (-1, 0),
        (1, -1), (1, 1), (-1, 1), (-1, -1),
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

    fn synthetic_shaded_test_image() -> image::DynamicImage {
        let mut luma = image::GrayImage::from_pixel(96, 96, image::Luma([245]));
        // Hollow dark square frame + shaded gradient core
        for y in 16..80 {
            for x in 16..80 {
                if x < 22 || x >= 74 || y < 22 || y >= 74 {
                    luma.put_pixel(x, y, image::Luma([20]));
                } else {
                    let shade = 40 + ((x + y) as u32 % 140) as u8;
                    luma.put_pixel(x, y, image::Luma([shade]));
                }
            }
        }
        image::DynamicImage::ImageLuma8(luma)
    }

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
            *px = image::Rgba([0, 0, 0, 0]);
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
    fn test_all_ten_modes_produce_positive_scaled_paths() {
        let dyn_img = synthetic_shaded_test_image();

        for mode in PngImportMode::all() {
            let cfg = PngImportConfig {
                mode: *mode,
                target_width_mm: 96.0,
                use_target_width: true,
                min_contour_len: 3,
                simplify_epsilon: 1.0,
                blur_sigma: 0.5,
                shade_spacing_mm: 3.0,
                wave_lines: 16,
                spiral_rings: 20,
                stipple_count: 180,
                halftone_spacing_mm: 4.0,
                flow_num_strokes: 80,
                posterize_hatch_spacing_mm: 3.0,
                ..Default::default()
            };
            let out = trace_png_with_preview(&dyn_img, &cfg).unwrap();
            assert!(!out.paths.is_empty(), "mode {:?} produced no paths", mode);
            for p in &out.paths {
                assert!(p.points.len() >= 2);
                for pt in &p.points {
                    assert!(pt.x.is_finite() && pt.y.is_finite());
                    assert!(pt.x >= -0.01 && pt.x <= 96.01, "{:?} x={}", mode, pt.x);
                    assert!(pt.y >= -0.01 && pt.y <= 96.01, "{:?} y={}", mode, pt.y);
                }
            }
        }
    }

    #[test]
    fn test_spiral_and_stipple_one_line_modes() {
        let dyn_img = synthetic_shaded_test_image();

        let spiral_cfg = PngImportConfig {
            mode: PngImportMode::SpiralArt,
            spiral_rings: 20,
            spiral_skip_white: false,
            target_width_mm: 80.0,
            ..Default::default()
        };
        let spiral_paths = import_png_from_image(&dyn_img, &spiral_cfg).unwrap();
        assert!(!spiral_paths.is_empty());

        let tsp_cfg = PngImportConfig {
            mode: PngImportMode::StippleTsp,
            stipple_count: 150,
            stipple_tsp_connect: true,
            ..Default::default()
        };
        let tsp_paths = import_png_from_image(&dyn_img, &tsp_cfg).unwrap();
        assert_eq!(tsp_paths.len(), 1, "TSP mode should emit 1 continuous tour");
        assert_eq!(tsp_paths[0].points.len(), 150);

        let dots_cfg = PngImportConfig {
            mode: PngImportMode::StippleTsp,
            stipple_count: 80,
            stipple_tsp_connect: false,
            ..Default::default()
        };
        let dot_paths = import_png_from_image(&dyn_img, &dots_cfg).unwrap();
        assert_eq!(dot_paths.len(), 80);
    }

    #[test]
    fn test_wave_skip_white_on_blank_image() {
        let white = image::DynamicImage::ImageLuma8(image::GrayImage::from_pixel(
            64,
            64,
            image::Luma([255]),
        ));
        let cfg = PngImportConfig {
            mode: PngImportMode::ScanlineWave,
            wave_skip_white: true,
            wave_white_cutoff: 0.06,
            ..Default::default()
        };
        let paths = import_png_from_image(&white, &cfg).unwrap();
        assert!(paths.is_empty(), "Pure white canvas should yield no wave paths");
    }

    #[test]
    fn test_rotate_and_adaptive_and_path_cleanup_and_svg_export() {
        let rect_img = image::DynamicImage::ImageLuma8(image::GrayImage::from_pixel(
            120,
            60,
            image::Luma([240]),
        ));
        let rot_cfg = PngImportConfig {
            rotate_90: 1,
            use_target_width: true,
            target_width_mm: 60.0,
            ..Default::default()
        };
        let pre = preprocess_image(&rect_img, &rot_cfg);
        assert_eq!(pre.dimensions(), (60, 120));

        // Adaptive thresholding
        let adaptive = binarize_adaptive(&synthetic_shaded_test_image().to_luma8(), 8, 6);
        assert_eq!(adaptive.dimensions(), (96, 96));

        // Join nearby paths + Chaikin
        let p1 = PathData {
            points: vec![Point::new(0.0, 0.0), Point::new(5.0, 0.0)],
            closed: false,
        };
        let p2 = PathData {
            points: vec![Point::new(5.2, 0.0), Point::new(10.0, 5.0)],
            closed: false,
        };
        let joined = join_nearby_paths(vec![p1, p2], 0.5);
        assert_eq!(joined.len(), 1);
        let smoothed = chaikin_smooth(&joined[0].points, false, 1);
        assert!(smoothed.len() > joined[0].points.len());

        // SVG export
        let tmp_svg = std::env::temp_dir().join("plottercontroll_png_test.svg");
        export_paths_to_svg(&joined, 80.0, 80.0, tmp_svg.to_str().unwrap()).unwrap();
        let svg_text = std::fs::read_to_string(&tmp_svg).unwrap();
        std::fs::remove_file(&tmp_svg).ok();
        assert!(svg_text.contains("<svg") && svg_text.contains("<path d=\"M "));
    }

    #[test]
    fn test_centerlines_traces_dark_stroke_not_background() {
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
            spur_prune_px: 2,
            min_contour_len: 2,
            simplify_epsilon: 0.5,
            smooth_iterations: 0,
            use_target_width: true,
            target_width_mm: 80.0,
            ..Default::default()
        };
        let paths = import_png_from_image(&dyn_img, &cfg).unwrap();
        assert!(!paths.is_empty());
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
