use crate::app::{AppState, BedAlign, InputType, SourceElement};
use crate::geometry::{rdp_simplify, BoundingBox, PathData, Point};
use crate::importers::png::{
    export_paths_to_svg, import_png, trace_png_with_preview, HalftoneShape, PngImportConfig,
    PngImportMode, PngTraceOutput,
};
use crate::importers::svg::{import_svg, SvgImportConfig};
use crate::importers::text::TextImportConfig;
use crate::optimizer::{OptimizerAlgorithm, OptimizerScope};
use crate::serial;
use crate::shapes::{generate_shape_paths, ShapeKind};
use crate::text_editor::TextEditor;
use crate::theme;
use eframe::egui::{
    self, Align, Align2, Color32, Id, Key, Layout, Margin, Order, Pos2, Rect, Rounding, Sense,
    Shape, Stroke, Vec2,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

#[derive(PartialEq, Clone, Copy)]
enum ToolMode {
    Select,
    Pan,
    Line,
    Rectangle,
    Ellipse,
    Polygon,
    Star,
    Freehand,
    Polyline,
}

impl ToolMode {
    fn label(self) -> &'static str {
        match self {
            ToolMode::Select => "Select",
            ToolMode::Pan => "Pan",
            ToolMode::Line => "Line",
            ToolMode::Rectangle => "Rectangle",
            ToolMode::Ellipse => "Ellipse",
            ToolMode::Polygon => "Polygon",
            ToolMode::Star => "Star",
            ToolMode::Freehand => "Freehand",
            ToolMode::Polyline => "Polyline",
        }
    }
}

#[derive(PartialEq, Clone, Copy)]
enum SidebarTab {
    Machine,
    Optimize,
    Printer,
}

#[derive(PartialEq, Clone, Copy)]
enum PaperPreset {
    None,
    A4,
    A4Landscape,
    A5,
    A5Landscape,
    A6,
    Letter,
    Postcard,
}

impl PaperPreset {
    fn all() -> &'static [PaperPreset] {
        &[
            PaperPreset::None,
            PaperPreset::A4,
            PaperPreset::A4Landscape,
            PaperPreset::A5,
            PaperPreset::A5Landscape,
            PaperPreset::A6,
            PaperPreset::Letter,
            PaperPreset::Postcard,
        ]
    }

    fn label(self) -> &'static str {
        match self {
            PaperPreset::None => "None",
            PaperPreset::A4 => "A4 (210 × 297 mm)",
            PaperPreset::A4Landscape => "A4 Landscape (297 × 210 mm)",
            PaperPreset::A5 => "A5 (148 × 210 mm)",
            PaperPreset::A5Landscape => "A5 Landscape (210 × 148 mm)",
            PaperPreset::A6 => "A6 (105 × 148 mm)",
            PaperPreset::Letter => "Letter (216 × 279 mm)",
            PaperPreset::Postcard => "Postcard (100 × 150 mm)",
        }
    }

    fn size_mm(self) -> Option<(f64, f64)> {
        match self {
            PaperPreset::None => None,
            PaperPreset::A4 => Some((210.0, 297.0)),
            PaperPreset::A4Landscape => Some((297.0, 210.0)),
            PaperPreset::A5 => Some((148.0, 210.0)),
            PaperPreset::A5Landscape => Some((210.0, 148.0)),
            PaperPreset::A6 => Some((105.0, 148.0)),
            PaperPreset::Letter => Some((215.9, 279.4)),
            PaperPreset::Postcard => Some((100.0, 150.0)),
        }
    }
}

#[derive(PartialEq, Clone, Copy)]
enum ActiveHandle {
    None,
    Move,
    ScaleNW,
    ScaleNE,
    ScaleSW,
    ScaleSE,
    Rotate,
}

#[derive(Clone, Copy)]
enum TextEditorTarget {
    TextDialog,
    RenameElement(usize),
}

#[derive(PartialEq, Clone, Copy)]
enum PngPreviewView {
    Traced,
    Overlay,
    SideBySide,
    Preprocessed,
    Source,
}

/// The egui application.
pub struct PlotterApp {
    state: AppState,
    pan: Vec2,
    zoom: f64,
    needs_zoom_fit: bool,
    needs_bed_fit: bool,
    initial_fit_done: bool,
    last_canvas_rect: Option<Rect>,

    // Sidebar & view state
    sidebar_tab: SidebarTab,
    show_grid: bool,
    show_travel_moves: bool,
    show_console: bool,
    welcome_dismissed: bool,
    paper_preset: PaperPreset,

    // Snap & cursor state
    snap_enabled: bool,
    snap_step_mm: f64,
    cursor_world: Option<Point>,

    // Serial connection & streaming
    selected_port: String,
    baud_rate: u32,
    available_ports: Vec<String>,
    last_port_refresh: f64,
    stream_active: bool,
    stream_cancel: Option<Arc<AtomicBool>>,
    stream_rx: Option<Receiver<serial::SerialEvent>>,
    stream_progress: (u32, u32),
    stream_log: Vec<String>,

    // Error dialog
    show_error: bool,
    error_message: String,

    // Text dialog state
    show_text_dialog: bool,
    dialog_text: String,
    dialog_font_size: f64,
    dialog_font_path: String,
    dialog_force_hershey: bool,
    dialog_fill_enabled: bool,
    dialog_fill_spacing: f64,

    // Array / Tile dialog state
    show_array_dialog: bool,
    array_rows: usize,
    array_cols: usize,
    array_gap_x: f64,
    array_gap_y: f64,

    // Tool & drawing state
    tool_mode: ToolMode,
    draw_active: bool,
    draw_start: Point,
    draw_current: Point,
    freehand_points: Vec<Point>,
    polyline_points: Vec<Point>,
    freehand_simplify_eps: f64,
    new_poly_sides: usize,
    new_star_points: usize,
    simplify_tolerance_mm: f64,

    // Handle & drag state
    active_handle: ActiveHandle,
    handle_start_world: Point,
    handle_orig_offset: Point,
    handle_orig_center: Point,
    handle_orig_scale: (f64, f64),
    handle_orig_rot: f64,
    slider_snapshotted: bool,
    editing_element_index: Option<usize>,
    selected_element: Option<usize>,

    // Embedded text editor
    text_editor: TextEditor,
    text_editor_target: TextEditorTarget,

    // PNG / Image-to-Plottable Studio dialog
    show_png_dialog: bool,
    png_dialog_config: PngImportConfig,
    png_editing_element: Option<usize>,
    png_importing_target: Option<usize>,
    pending_png_path: Option<String>,
    importing_png_path: Option<String>,
    png_importing: bool,
    png_import_rx: Option<Receiver<anyhow::Result<Vec<PathData>>>>,
    png_import_handle: Option<JoinHandle<()>>,
    png_loaded_image: Option<Arc<image::DynamicImage>>,
    png_source_texture: Option<egui::TextureHandle>,
    png_preprocessed_texture: Option<egui::TextureHandle>,
    png_preview_paths: Vec<PathData>,
    png_preview_world_size: (f64, f64),
    png_preview_dirty: bool,
    png_preview_running: bool,
    png_preview_gen: u64,
    png_preview_debounce_until: Option<Instant>,
    png_preview_rx: Option<Receiver<(u64, anyhow::Result<PngTraceOutput>)>>,
    png_preview_view: PngPreviewView,
    png_preview_zoom: f32,
    png_preview_pan: Vec2,
    png_preview_paper_bg: bool,
    png_preview_show_travels: bool,
    png_preview_estimate: Option<crate::estimator::EstimateResult>,

    // SVG import dialog
    show_svg_dialog: bool,
    svg_dialog_config: SvgImportConfig,
    pending_svg_path: Option<String>,
    importing_svg_path: Option<String>,
    svg_importing: bool,
    svg_import_rx: Option<Receiver<anyhow::Result<Vec<PathData>>>>,
    svg_import_handle: Option<JoinHandle<()>>,

    show_feedrate_help: bool,
}

impl Default for PlotterApp {
    fn default() -> Self {
        let available_ports = serial::list_ports();
        let selected_port = available_ports.first().cloned().unwrap_or_default();
        PlotterApp {
            state: AppState::default(),
            pan: Vec2::ZERO,
            zoom: 1.0,
            needs_zoom_fit: false,
            needs_bed_fit: false,
            initial_fit_done: false,
            last_canvas_rect: None,
            sidebar_tab: SidebarTab::Machine,
            show_grid: true,
            show_travel_moves: false,
            show_console: false,
            welcome_dismissed: false,
            paper_preset: PaperPreset::None,
            snap_enabled: false,
            snap_step_mm: 5.0,
            cursor_world: None,
            selected_port,
            baud_rate: 115200,
            available_ports,
            last_port_refresh: 0.0,
            stream_active: false,
            stream_cancel: None,
            stream_rx: None,
            stream_progress: (0, 0),
            stream_log: Vec::new(),
            show_error: false,
            error_message: String::new(),
            show_text_dialog: false,
            dialog_text: String::new(),
            dialog_font_size: 10.0,
            dialog_font_path: String::new(),
            dialog_force_hershey: false,
            dialog_fill_enabled: false,
            dialog_fill_spacing: 0.5,
            show_array_dialog: false,
            array_rows: 2,
            array_cols: 2,
            array_gap_x: 5.0,
            array_gap_y: 5.0,
            tool_mode: ToolMode::Select,
            draw_active: false,
            draw_start: Point::new(0.0, 0.0),
            draw_current: Point::new(0.0, 0.0),
            freehand_points: Vec::new(),
            polyline_points: Vec::new(),
            freehand_simplify_eps: 0.35,
            new_poly_sides: 6,
            new_star_points: 5,
            simplify_tolerance_mm: 0.5,
            active_handle: ActiveHandle::None,
            handle_start_world: Point::new(0.0, 0.0),
            handle_orig_offset: Point::new(0.0, 0.0),
            handle_orig_center: Point::new(0.0, 0.0),
            handle_orig_scale: (1.0, 1.0),
            handle_orig_rot: 0.0,
            slider_snapshotted: false,
            editing_element_index: None,
            selected_element: None,
            text_editor: TextEditor::default(),
            text_editor_target: TextEditorTarget::TextDialog,
            show_png_dialog: false,
            png_dialog_config: PngImportConfig::default(),
            png_editing_element: None,
            png_importing_target: None,
            pending_png_path: None,
            importing_png_path: None,
            png_importing: false,
            png_import_rx: None,
            png_import_handle: None,
            png_loaded_image: None,
            png_source_texture: None,
            png_preprocessed_texture: None,
            png_preview_paths: Vec::new(),
            png_preview_world_size: (100.0, 100.0),
            png_preview_dirty: false,
            png_preview_running: false,
            png_preview_gen: 0,
            png_preview_debounce_until: None,
            png_preview_rx: None,
            png_preview_view: PngPreviewView::Overlay,
            png_preview_zoom: 1.0,
            png_preview_pan: Vec2::ZERO,
            png_preview_paper_bg: true,
            png_preview_show_travels: false,
            png_preview_estimate: None,
            show_svg_dialog: false,
            svg_dialog_config: SvgImportConfig::default(),
            pending_svg_path: None,
            importing_svg_path: None,
            svg_importing: false,
            svg_import_rx: None,
            svg_import_handle: None,
            show_feedrate_help: false,
        }
    }
}

impl PlotterApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::apply_theme(&cc.egui_ctx);
        Self::default()
    }
}

impl eframe::App for PlotterApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Refresh available serial ports at most every 5 seconds
        let time = ctx.input(|i| i.time);
        if time - self.last_port_refresh >= 5.0 {
            self.available_ports = serial::list_ports();
            if self.selected_port.is_empty() {
                if let Some(first) = self.available_ports.first() {
                    self.selected_port = first.clone();
                }
            }
            self.last_port_refresh = time;
        }

        self.poll_serial();
        self.handle_dropped_files(ctx);
        self.handle_keyboard_shortcuts(ctx);
        self.apply_pending_camera_fit();

        // Render modal dialogs
        self.show_error_dialog(ctx);
        self.show_png_import_dialog(ctx);
        self.show_png_progress_dialog(ctx);
        self.show_svg_import_dialog(ctx);
        self.show_svg_progress_dialog(ctx);
        self.show_array_pattern_dialog(ctx);

        if let Some(result) = self.text_editor.show(ctx) {
            if !result.is_empty() {
                match self.text_editor_target {
                    TextEditorTarget::TextDialog => self.dialog_text = result,
                    TextEditorTarget::RenameElement(idx) => {
                        self.state.save_snapshot();
                        self.state.rename_element(idx, result);
                    }
                }
            }
        }

        self.show_feedrate_help_dialog(ctx);
        self.show_text_input_dialog(ctx);

        // Top menu bar & quick action toolbar
        self.show_top_menu_bar(ctx);
        self.show_quick_toolbar(ctx);

        // Bottom status bar & optional serial console
        self.show_status_bar(ctx);
        if self.show_console {
            self.show_serial_console(ctx);
        }

        // Left settings sidebar, right sources panel, and slim canvas toolstrip
        self.show_left_sidebar(ctx);
        self.show_right_sidebar(ctx);
        self.show_canvas_toolstrip(ctx);

        // Central preview canvas
        self.show_canvas(ctx);

        if self.stream_active {
            ctx.request_repaint();
        }
    }
}

impl PlotterApp {
    fn has_modal_open(&self) -> bool {
        self.show_error
            || self.show_png_dialog
            || self.png_importing
            || self.show_svg_dialog
            || self.svg_importing
            || self.show_text_dialog
            || self.show_feedrate_help
            || self.show_array_dialog
            || self.text_editor.open
    }

    fn snap_val(&self, v: f64) -> f64 {
        if self.snap_enabled && self.snap_step_mm > 0.0 {
            (v / self.snap_step_mm).round() * self.snap_step_mm
        } else {
            v
        }
    }

    fn snap_pt(&self, p: Point) -> Point {
        Point::new(self.snap_val(p.x), self.snap_val(p.y))
    }

    fn bed_center(&self) -> Point {
        Point::new(
            self.state.gcode_config.bed_width / 2.0,
            self.state.gcode_config.bed_height / 2.0,
        )
    }

    fn clamp_selection(&mut self) {
        if let Some(sel) = self.selected_element {
            if sel >= self.state.source_elements.len() {
                self.selected_element = None;
            }
        }
    }

    fn apply_pending_camera_fit(&mut self) {
        let Some(rect) = self.last_canvas_rect else {
            return;
        };
        if self.needs_zoom_fit {
            if self.state.paths.is_empty() {
                self.fit_rect_to_world(
                    rect,
                    self.state.gcode_config.bed_width / 2.0,
                    self.state.gcode_config.bed_height / 2.0,
                    self.state.gcode_config.bed_width,
                    self.state.gcode_config.bed_height,
                    48.0,
                );
            } else {
                let c = self.state.bbox.center();
                let w = self.state.bbox.width().max(1.0);
                let h = self.state.bbox.height().max(1.0);
                self.fit_rect_to_world(rect, c.x, c.y, w, h, 48.0);
            }
            self.needs_zoom_fit = false;
            self.needs_bed_fit = false;
        } else if self.needs_bed_fit {
            self.fit_rect_to_world(
                rect,
                self.state.gcode_config.bed_width / 2.0,
                self.state.gcode_config.bed_height / 2.0,
                self.state.gcode_config.bed_width,
                self.state.gcode_config.bed_height,
                48.0,
            );
            self.needs_bed_fit = false;
        }
    }

    fn fit_rect_to_world(
        &mut self,
        rect: Rect,
        center_x: f64,
        center_y: f64,
        world_w: f64,
        world_h: f64,
        margin: f64,
    ) {
        let avail_w = (rect.width() as f64 - margin * 2.0).max(40.0);
        let avail_h = (rect.height() as f64 - margin * 2.0).max(40.0);
        let zoom = (avail_w / world_w.max(1.0))
            .min(avail_h / world_h.max(1.0))
            .clamp(0.05, 20.0);
        self.zoom = zoom;
        self.pan = Vec2::new(
            -(center_x * zoom) as f32,
            (center_y * zoom) as f32,
        );
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for file in dropped {
            let Some(path) = file.path else { continue };
            let path_str = path.to_string_lossy().to_string();
            let lower = path_str.to_lowercase();
            if lower.ends_with(".svg") {
                self.open_svg_import(&path_str);
                break;
            } else if lower.ends_with(".png")
                || lower.ends_with(".jpg")
                || lower.ends_with(".jpeg")
                || lower.ends_with(".bmp")
                || lower.ends_with(".webp")
            {
                self.open_png_import(&path_str);
                break;
            } else if lower.ends_with(".pcp") {
                self.open_project_path(&path_str);
                break;
            } else {
                self.error_message = format!(
                    "Unsupported file type: {}\nSupported formats: .svg, .png, .jpg, .bmp, .webp, .pcp",
                    path_str
                );
                self.show_error = true;
            }
        }
    }

    fn finish_polyline(&mut self, closed: bool) {
        if self.polyline_points.len() < 2 {
            self.polyline_points.clear();
            return;
        }
        let pts = std::mem::take(&mut self.polyline_points);
        let is_closed = closed && pts.len() >= 3;
        self.state.save_snapshot();
        let idx = self.state.add_drawing(
            if is_closed {
                "Polygon Path".to_string()
            } else {
                "Polyline".to_string()
            },
            vec![PathData {
                points: pts,
                closed: is_closed,
            }],
        );
        if idx != usize::MAX {
            self.selected_element = Some(idx);
        }
    }

    fn cancel_active_drawing(&mut self) {
        self.draw_active = false;
        self.freehand_points.clear();
        self.polyline_points.clear();
        self.active_handle = ActiveHandle::None;
    }

    fn set_tool(&mut self, tool: ToolMode) {
        if self.tool_mode != tool {
            self.cancel_active_drawing();
            self.tool_mode = tool;
        }
    }

    fn handle_keyboard_shortcuts(&mut self, ctx: &egui::Context) {
        if self.text_editor.open {
            return;
        }
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        if esc {
            if self.draw_active || !self.polyline_points.is_empty() {
                self.cancel_active_drawing();
                return;
            }
            if self.show_error {
                self.show_error = false;
                return;
            }
            if self.show_feedrate_help {
                self.show_feedrate_help = false;
                return;
            }
            if self.show_array_dialog {
                self.show_array_dialog = false;
                return;
            }
            if self.show_svg_dialog {
                self.show_svg_dialog = false;
                self.pending_svg_path = None;
                return;
            }
            if self.show_png_dialog {
                self.close_png_dialog();
                return;
            }
            if self.show_text_dialog {
                self.show_text_dialog = false;
                return;
            }
            if self.tool_mode != ToolMode::Select {
                self.set_tool(ToolMode::Select);
                return;
            }
            self.selected_element = None;
            self.welcome_dismissed = true;
            return;
        }

        if self.has_modal_open() || ctx.wants_keyboard_input() {
            return;
        }

        let (
            ctrl,
            shift,
            key_z,
            key_y,
            key_o,
            key_s,
            key_e,
            key_d,
            key_f,
            key_0,
            key_b,
            key_m,
            key_v,
            key_h,
            key_l,
            key_r,
            key_c,
            key_p,
            key_g,
            key_enter,
            key_del,
        ) = ctx.input(|i| {
            let ctrl = i.modifiers.ctrl || i.modifiers.command;
            let shift = i.modifiers.shift;
            (
                ctrl,
                shift,
                i.key_pressed(Key::Z),
                i.key_pressed(Key::Y),
                i.key_pressed(Key::O),
                i.key_pressed(Key::S),
                i.key_pressed(Key::E),
                i.key_pressed(Key::D),
                i.key_pressed(Key::F),
                i.key_pressed(Key::Num0),
                i.key_pressed(Key::B),
                i.key_pressed(Key::M),
                i.key_pressed(Key::V),
                i.key_pressed(Key::H),
                i.key_pressed(Key::L),
                i.key_pressed(Key::R),
                i.key_pressed(Key::C),
                i.key_pressed(Key::P),
                i.key_pressed(Key::G),
                i.key_pressed(Key::Enter),
                i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
            )
        });

        if ctrl && shift && key_z || (ctrl && key_y) {
            if !self.state.redo_stack.is_empty() {
                self.state.redo();
                self.clamp_selection();
            }
            return;
        }
        if ctrl && key_z {
            if !self.state.undo_stack.is_empty() {
                self.state.undo();
                self.clamp_selection();
            }
            return;
        }
        if ctrl && key_d {
            if let Some(idx) = self.selected_element {
                self.state.save_snapshot();
                if let Some(new_idx) = self.state.duplicate_element(idx, 10.0, -10.0) {
                    self.selected_element = Some(new_idx);
                }
            }
            return;
        }
        if ctrl && key_o {
            if let Some(path) = open_file_dialog("pcp") {
                self.open_project_path(&path);
            }
            return;
        }
        if ctrl && key_s {
            if let Some(path) = save_file_dialog("pcp", "PlotterControll Project") {
                self.save_project_path(&path);
            }
            return;
        }
        if ctrl && key_e {
            if let Some(path) = save_file_dialog("gcode", "G-Code Files") {
                self.export_gcode(&path);
            }
            return;
        }

        if self.tool_mode == ToolMode::Polyline && !self.polyline_points.is_empty() {
            if key_enter {
                self.finish_polyline(false);
                return;
            }
            if key_c {
                self.finish_polyline(true);
                return;
            }
        }

        if key_f || key_0 {
            self.needs_zoom_fit = true;
            return;
        }
        if key_b {
            self.needs_bed_fit = true;
            return;
        }
        if key_g {
            self.snap_enabled = !self.snap_enabled;
            return;
        }
        if key_m {
            let next = if self.tool_mode == ToolMode::Pan {
                ToolMode::Select
            } else {
                ToolMode::Pan
            };
            self.set_tool(next);
            return;
        }
        if key_v {
            self.set_tool(ToolMode::Select);
            return;
        }
        if key_h {
            self.set_tool(ToolMode::Pan);
            return;
        }
        if key_l {
            self.set_tool(ToolMode::Line);
            return;
        }
        if key_r {
            self.set_tool(ToolMode::Rectangle);
            return;
        }
        if key_c {
            self.set_tool(ToolMode::Ellipse);
            return;
        }
        if key_p {
            self.set_tool(ToolMode::Polygon);
            return;
        }
        if key_d && !ctrl {
            self.set_tool(ToolMode::Freehand);
            return;
        }
        if key_y && !ctrl {
            self.set_tool(ToolMode::Polyline);
            return;
        }
        if key_del {
            if let Some(idx) = self.selected_element {
                if self
                    .state
                    .source_elements
                    .get(idx)
                    .is_some_and(|e| e.is_locked())
                {
                    self.state.status = "Element is locked — unlock before deleting".to_string();
                } else {
                    self.remove_element_at(idx);
                }
            }
        }
    }

    fn open_svg_import(&mut self, path: &str) {
        self.pending_svg_path = Some(path.to_string());
        self.svg_dialog_config = self.state.svg_config.clone();
        self.show_svg_dialog = true;
    }

    fn open_png_import(&mut self, path: &str) {
        let cfg = self.state.png_config.clone();
        self.load_png_into_studio(path, cfg, None);
    }

    fn open_png_studio(&mut self) {
        if self.png_loaded_image.is_none() {
            self.png_editing_element = None;
            self.png_dialog_config = self.state.png_config.clone();
        }
        self.show_png_dialog = true;
    }

    fn open_png_retrace(&mut self, idx: usize) {
        let Some(SourceElement::File(ref fs)) = self.state.source_elements.get(idx) else {
            return;
        };
        let path = fs.filepath.clone();
        let cfg = fs
            .png_config
            .clone()
            .unwrap_or_else(|| self.state.png_config.clone());
        self.load_png_into_studio(&path, cfg, Some(idx));
    }

    fn load_png_into_studio(&mut self, path: &str, config: PngImportConfig, editing: Option<usize>) {
        self.pending_png_path = Some(path.to_string());
        self.png_dialog_config = config;
        self.png_editing_element = editing;
        self.png_source_texture = None;
        self.png_preprocessed_texture = None;
        self.png_preview_paths.clear();
        self.png_preview_estimate = None;
        self.png_preview_rx = None;
        self.png_preview_running = false;
        self.png_preview_zoom = 1.0;
        self.png_preview_pan = Vec2::ZERO;
        match image::open(path) {
            Ok(img) => {
                self.png_loaded_image = Some(Arc::new(img));
                self.png_preview_gen = self.png_preview_gen.wrapping_add(1);
                self.png_preview_dirty = true;
                self.png_preview_debounce_until = Some(Instant::now());
                self.show_png_dialog = true;
            }
            Err(e) => {
                self.pending_png_path = None;
                self.png_editing_element = None;
                self.png_loaded_image = None;
                self.error_message = format!("Failed to open image: {}", e);
                self.show_error = true;
            }
        }
    }

    fn close_png_dialog(&mut self) {
        self.show_png_dialog = false;
        self.png_editing_element = None;
        self.pending_png_path = None;
        self.png_loaded_image = None;
        self.png_source_texture = None;
        self.png_preprocessed_texture = None;
        self.png_preview_paths.clear();
        self.png_preview_estimate = None;
        self.png_preview_rx = None;
        self.png_preview_dirty = false;
        self.png_preview_running = false;
        self.png_preview_debounce_until = None;
        self.png_preview_zoom = 1.0;
        self.png_preview_pan = Vec2::ZERO;
    }

    fn open_add_text_dialog(&mut self) {
        self.editing_element_index = None;
        self.dialog_font_size = 10.0;
        self.dialog_text.clear();
        self.dialog_font_path.clear();
        self.dialog_force_hershey = false;
        self.dialog_fill_enabled = false;
        self.dialog_fill_spacing = 0.5;
        self.show_text_dialog = true;
    }

    fn open_project_path(&mut self, path: &str) {
        self.state.clear();
        if let Err(e) = crate::project::load_project(&mut self.state, path) {
            self.error_message = format!("Failed to load project: {}", e);
            self.show_error = true;
        }
        self.selected_element = None;
        self.needs_zoom_fit = true;
    }

    fn save_project_path(&mut self, path: &str) {
        if let Err(e) = crate::project::save_project(&self.state, path) {
            self.error_message = format!("Failed to save project: {}", e);
            self.show_error = true;
        } else {
            self.state.status = format!("Saved project to {}", short_filename(path));
        }
    }

    fn remove_element_at(&mut self, idx: usize) {
        if idx >= self.state.source_elements.len() {
            return;
        }
        self.state.save_snapshot();
        self.state.remove_element(idx);
        if self.selected_element == Some(idx) {
            self.selected_element = None;
        } else if let Some(sel) = self.selected_element {
            if sel > idx {
                self.selected_element = Some(sel - 1);
            }
        }
    }

    fn show_error_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_error {
            return;
        }
        egui::Window::new("Error")
            .collapsible(false)
            .resizable(false)
            .min_width(320.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("⚠").size(20.0).color(theme::DANGER));
                    ui.label(&self.error_message);
                });
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(theme::primary_button("OK")).clicked() {
                        self.show_error = false;
                    }
                });
            });
    }

    fn show_array_pattern_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_array_dialog {
            return;
        }
        let Some(sel) = self.selected_element else {
            self.show_array_dialog = false;
            return;
        };
        if sel >= self.state.source_elements.len() {
            self.show_array_dialog = false;
            return;
        }

        egui::Window::new("Array / Tile Pattern")
            .collapsible(false)
            .resizable(false)
            .min_width(300.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                theme::card_frame().show(ui, |ui| {
                    egui::Grid::new("array_grid")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("Columns (X):");
                            ui.add(egui::DragValue::new(&mut self.array_cols).range(1..=20));
                            ui.end_row();

                            ui.label("Rows (Y):");
                            ui.add(egui::DragValue::new(&mut self.array_rows).range(1..=20));
                            ui.end_row();

                            ui.label("X Gap:");
                            ui.add(
                                egui::DragValue::new(&mut self.array_gap_x)
                                    .speed(0.5)
                                    .range(-50.0..=200.0)
                                    .suffix(" mm"),
                            );
                            ui.end_row();

                            ui.label("Y Gap:");
                            ui.add(
                                egui::DragValue::new(&mut self.array_gap_y)
                                    .speed(0.5)
                                    .range(-50.0..=200.0)
                                    .suffix(" mm"),
                            );
                            ui.end_row();
                        });
                });

                let copies = self.array_rows * self.array_cols - 1;
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(format!("Will add {} new copies ({} total)", copies, copies + 1))
                        .size(12.0)
                        .color(theme::TEXT_MUTED),
                );
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(copies > 0, theme::primary_button("Create Array"))
                        .clicked()
                    {
                        self.state.save_snapshot();
                        self.state.array_duplicate_element(
                            sel,
                            self.array_rows,
                            self.array_cols,
                            self.array_gap_x,
                            self.array_gap_y,
                        );
                        self.show_array_dialog = false;
                    }
                    if ui.button("Cancel").clicked() {
                        self.show_array_dialog = false;
                    }
                });
            });
    }

    fn show_png_import_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_png_dialog {
            return;
        }

        // Build (or re-orient) source thumbnail texture cleanly so Overlay matches rotate/flip
        let orient_key = (
            self.png_dialog_config.rotate_90 % 4,
            self.png_dialog_config.flip_h,
            self.png_dialog_config.flip_v,
        );
        let needs_src_tex = self.png_source_texture.is_none();
        if needs_src_tex {
            if let Some(ref img) = self.png_loaded_image {
                let mut thumb = if img.width().max(img.height()) > 512 {
                    img.resize(512, 512, image::imageops::FilterType::Triangle)
                } else {
                    (**img).clone()
                };
                thumb = match orient_key.0 {
                    1 => thumb.rotate90(),
                    2 => thumb.rotate180(),
                    3 => thumb.rotate270(),
                    _ => thumb,
                };
                if orient_key.1 {
                    thumb = thumb.fliph();
                }
                if orient_key.2 {
                    thumb = thumb.flipv();
                }
                let rgba = thumb.to_rgba8();
                let (tw, th) = rgba.dimensions();
                let mut flat = Vec::with_capacity((tw * th * 4) as usize);
                for px in rgba.pixels() {
                    let a = px.0[3] as f32 / 255.0;
                    let inv = 1.0 - a;
                    flat.push((px.0[0] as f32 * a + 255.0 * inv) as u8);
                    flat.push((px.0[1] as f32 * a + 255.0 * inv) as u8);
                    flat.push((px.0[2] as f32 * a + 255.0 * inv) as u8);
                    flat.push(255);
                }
                let color_img =
                    egui::ColorImage::from_rgba_unmultiplied([tw as usize, th as usize], &flat);
                self.png_source_texture = Some(ctx.load_texture(
                    "png_import_preview_src",
                    color_img,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }

        // Poll active preview worker
        if let Some(ref rx) = self.png_preview_rx {
            match rx.try_recv() {
                Ok((gen_id, Ok(out))) => {
                    if gen_id == self.png_preview_gen {
                        let (pw, ph) = out.preprocessed.dimensions();
                        let mut flat = Vec::with_capacity((pw * ph * 4) as usize);
                        for px in out.preprocessed.pixels() {
                            let v = px.0[0];
                            flat.push(v);
                            flat.push(v);
                            flat.push(v);
                            flat.push(255);
                        }
                        let pre_img = egui::ColorImage::from_rgba_unmultiplied(
                            [pw as usize, ph as usize],
                            &flat,
                        );
                        self.png_preprocessed_texture = Some(ctx.load_texture(
                            "png_import_preview_pre",
                            pre_img,
                            egui::TextureOptions::LINEAR,
                        ));
                        self.png_preview_world_size = (out.world_w, out.world_h);
                        self.png_preview_paths = out.paths;
                        self.png_preview_estimate = Some(crate::estimator::estimate(
                            &self.png_preview_paths,
                            &self.state.gcode_config,
                        ));
                    }
                    self.png_preview_running = false;
                    self.png_preview_rx = None;
                }
                Ok((_, Err(_))) | Err(TryRecvError::Disconnected) => {
                    self.png_preview_running = false;
                    self.png_preview_rx = None;
                }
                Err(TryRecvError::Empty) => {
                    ctx.request_repaint();
                }
            }
        }

        // Launch debounced preview worker when settings change
        if self.png_preview_dirty && !self.png_preview_running {
            let ready = self
                .png_preview_debounce_until
                .is_none_or(|deadline| Instant::now() >= deadline);
            if ready {
                if let Some(ref img) = self.png_loaded_image {
                    let img_clone = Arc::clone(img);
                    let cfg = self.png_dialog_config.clone();
                    let gen_id = self.png_preview_gen;
                    let (tx, rx) = mpsc::channel();
                    self.png_preview_rx = Some(rx);
                    self.png_preview_running = true;
                    self.png_preview_dirty = false;
                    self.png_preview_debounce_until = None;
                    std::thread::spawn(move || {
                        let res = trace_png_with_preview(&img_clone, &cfg);
                        tx.send((gen_id, res)).ok();
                    });
                    ctx.request_repaint();
                }
            } else {
                ctx.request_repaint_after(Duration::from_millis(25));
            }
        }

        let filename = self
            .pending_png_path
            .as_deref()
            .map(short_filename)
            .unwrap_or("No Image");
        let (img_w, img_h) = self
            .png_loaded_image
            .as_ref()
            .map(|i| (i.width(), i.height()))
            .unwrap_or((0, 0));

        let title = if let Some(edit_idx) = self.png_editing_element {
            format!("Image-to-Plottable Studio — Editing #{} ({})", edit_idx + 1, filename)
        } else if img_w > 0 {
            format!("Image-to-Plottable Studio — {} ({}×{})", filename, img_w, img_h)
        } else {
            "Image-to-Plottable Studio".to_string()
        };

        let mut import_clicked = false;
        let mut cancel_clicked = false;
        let mut export_svg_clicked = false;
        let mut choose_new_file: Option<String> = None;

        let screen = ctx.screen_rect();
        let (win_w, win_h) = if self.png_loaded_image.is_none() {
            let max_w = (screen.width() - 16.0).max(280.0);
            let max_h = (screen.height() - 16.0).max(200.0);
            (
                (screen.width() - 32.0).clamp(340.0, 520.0).min(max_w),
                (screen.height() - 32.0).clamp(210.0, 280.0).min(max_h),
            )
        } else {
            (
                (screen.width() - 32.0).min(1080.0).max(320.0),
                (screen.height() - 32.0).min(700.0).max(280.0),
            )
        };

        egui::Window::new(title)
            .id(Id::new("png_studio_window"))
            .collapsible(false)
            .resizable(false)
            .fixed_size(Vec2::new(win_w, win_h))
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                if self.png_loaded_image.is_none() {
                    ui.vertical_centered(|ui| {
                        ui.add_space(60.0);
                        ui.label(
                            egui::RichText::new("Image-to-Plottable Studio")
                                .size(18.0)
                                .strong(),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(
                                "Convert photos, logos, sketches, and illustrations into plotter-ready paths.",
                            )
                            .color(theme::TEXT_MUTED),
                        );
                        ui.add_space(16.0);
                        if ui.add(theme::primary_button("Choose Image File...")).clicked() {
                            if let Some(p) = open_file_dialog("png") {
                                choose_new_file = Some(p);
                            }
                        }
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(
                                "Supports .png, .jpg, .jpeg, .bmp, .webp — or drag and drop onto the window.",
                            )
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                        );
                        ui.add_space(40.0);
                    });
                    ui.separator();
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.button("Close").clicked() {
                            cancel_clicked = true;
                        }
                    });
                    return;
                }

                // Header bar: Change Image + 10 one-click style presets
                let mut dirty = false;
                let mut orient_changed = false;
                ui.horizontal(|ui| {
                    let pick_label = if self.png_editing_element.is_some() {
                        "Replace Image..."
                    } else {
                        "Open Image..."
                    };
                    if ui.button(pick_label).clicked() {
                        if let Some(p) = open_file_dialog("png") {
                            choose_new_file = Some(p);
                        }
                    }
                    ui.separator();
                    ui.label(egui::RichText::new("Presets:").color(theme::TEXT_MUTED));
                    let presets_max_w = ui.available_width().max(80.0);
                    egui::ScrollArea::horizontal()
                        .id_salt("png_presets_scroll")
                        .max_width(presets_max_w)
                        .auto_shrink([false, true])
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui.button("Logo / Icon").on_hover_text("Clean vector silhouette").clicked() {
                                    self.png_dialog_config.mode = PngImportMode::Monochrome;
                                    self.png_dialog_config.threshold_value = 0;
                                    self.png_dialog_config.adaptive_threshold = false;
                                    self.png_dialog_config.blur_sigma = 0.5;
                                    self.png_dialog_config.fill_enabled = false;
                                    self.png_dialog_config.invert = false;
                                    self.png_dialog_config.smooth_iterations = 1;
                                    dirty = true;
                                }
                                if ui.button("Line Sketch").on_hover_text("Single-stroke centerline skeleton").clicked() {
                                    self.png_dialog_config.mode = PngImportMode::Centerlines;
                                    self.png_dialog_config.threshold_value = 0;
                                    self.png_dialog_config.adaptive_threshold = false;
                                    self.png_dialog_config.spur_prune_px = 4;
                                    self.png_dialog_config.blur_sigma = 0.7;
                                    self.png_dialog_config.simplify_epsilon = 1.1;
                                    self.png_dialog_config.invert = false;
                                    dirty = true;
                                }
                                if ui.button("Ink Outline").on_hover_text("Canny photo edge contours").clicked() {
                                    self.png_dialog_config.mode = PngImportMode::EdgeDetection;
                                    self.png_dialog_config.blur_sigma = 1.1;
                                    self.png_dialog_config.canny_low = 25.0;
                                    self.png_dialog_config.canny_high = 70.0;
                                    self.png_dialog_config.join_gap_mm = 0.6;
                                    self.png_dialog_config.invert = false;
                                    dirty = true;
                                }
                                if ui.button("1-Line Spiral").on_hover_text("Single modulated Archimedean spiral").clicked() {
                                    self.png_dialog_config.mode = PngImportMode::SpiralArt;
                                    self.png_dialog_config.blur_sigma = 0.9;
                                    self.png_dialog_config.spiral_rings = 65;
                                    self.png_dialog_config.spiral_amplitude = 1.1;
                                    self.png_dialog_config.spiral_frequency = 1.4;
                                    self.png_dialog_config.spiral_skip_white = false;
                                    self.png_dialog_config.spiral_circular_crop = false;
                                    self.png_dialog_config.invert = false;
                                    dirty = true;
                                }
                                if ui.button("1-Line TSP").on_hover_text("Continuous 1-line stipple TSP tour").clicked() {
                                    self.png_dialog_config.mode = PngImportMode::StippleTsp;
                                    self.png_dialog_config.blur_sigma = 0.8;
                                    self.png_dialog_config.stipple_count = 1600;
                                    self.png_dialog_config.stipple_tsp_connect = true;
                                    self.png_dialog_config.stipple_relax_iters = 2;
                                    self.png_dialog_config.invert = false;
                                    dirty = true;
                                }
                                if ui.button("Portrait Hatch").on_hover_text("Multi-layer tonal cross-hatch shading").clicked() {
                                    self.png_dialog_config.mode = PngImportMode::CrosshatchShading;
                                    self.png_dialog_config.blur_sigma = 0.8;
                                    self.png_dialog_config.shade_levels = 4;
                                    self.png_dialog_config.shade_spacing_mm = 1.4;
                                    self.png_dialog_config.hatch_base_angle_deg = 45.0;
                                    self.png_dialog_config.hatch_gap_bridge_px = 2.5;
                                    self.png_dialog_config.invert = false;
                                    dirty = true;
                                }
                                if ui.button("Flow Sketch").on_hover_text("Contour-following flow field strokes").clicked() {
                                    self.png_dialog_config.mode = PngImportMode::FlowField;
                                    self.png_dialog_config.blur_sigma = 1.1;
                                    self.png_dialog_config.flow_num_strokes = 900;
                                    self.png_dialog_config.flow_max_len_mm = 22.0;
                                    self.png_dialog_config.flow_step_mm = 0.7;
                                    self.png_dialog_config.flow_ink_weight = 0.45;
                                    self.png_dialog_config.invert = false;
                                    dirty = true;
                                }
                                if ui.button("Halftone Pop").on_hover_text("Staggered halftone dot grid").clicked() {
                                    self.png_dialog_config.mode = PngImportMode::HalftoneDots;
                                    self.png_dialog_config.blur_sigma = 1.0;
                                    self.png_dialog_config.halftone_spacing_mm = 2.6;
                                    self.png_dialog_config.halftone_shape = HalftoneShape::FilledSpiral;
                                    self.png_dialog_config.halftone_stagger = true;
                                    self.png_dialog_config.halftone_angle_deg = 15.0;
                                    self.png_dialog_config.invert = false;
                                    dirty = true;
                                }
                                if ui.button("Linocut").on_hover_text("Posterized tonal bands with alternating hatches").clicked() {
                                    self.png_dialog_config.mode = PngImportMode::PosterizeBands;
                                    self.png_dialog_config.blur_sigma = 1.1;
                                    self.png_dialog_config.posterize_levels = 4;
                                    self.png_dialog_config.posterize_hatch_fill = true;
                                    self.png_dialog_config.posterize_hatch_spacing_mm = 1.4;
                                    self.png_dialog_config.invert = false;
                                    dirty = true;
                                }
                                if ui.button("Squiggle").on_hover_text("Continuous sinusoidal wave scanlines").clicked() {
                                    self.png_dialog_config.mode = PngImportMode::ScanlineWave;
                                    self.png_dialog_config.blur_sigma = 1.0;
                                    self.png_dialog_config.wave_lines = 55;
                                    self.png_dialog_config.wave_amplitude = 1.2;
                                    self.png_dialog_config.wave_frequency = 0.65;
                                    self.png_dialog_config.wave_skip_white = true;
                                    self.png_dialog_config.wave_white_cutoff = 0.06;
                                    self.png_dialog_config.wave_angle_deg = 0.0;
                                    self.png_dialog_config.invert = false;
                                    dirty = true;
                                }
                            });
                        });
                });
                ui.separator();

                // Main split body: clamped strictly inside window height & width
                let footer_h = 38.0;
                let inner_w = ui.available_width().max(260.0);
                let body_h = (ui.available_height() - footer_h - 8.0).max(160.0);
                let left_w = (inner_w * 0.34).clamp(240.0, 336.0).min(inner_w * 0.46);
                let right_w = (inner_w - left_w - 14.0).max(160.0);

                ui.allocate_ui_with_layout(
                    Vec2::new(inner_w, body_h),
                    Layout::left_to_right(Align::Min),
                    |ui| {
                        ui.allocate_ui_with_layout(
                            Vec2::new(left_w, body_h),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_max_width(left_w);
                                ui.set_max_height(body_h);
                                ui.spacing_mut().slider_width = (left_w - 155.0).clamp(70.0, 120.0);
                                egui::ScrollArea::vertical()
                                    .id_salt("png_settings_scroll")
                                    .max_width(left_w)
                                    .max_height(body_h)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                    // 1. Tracing Mode Selector Grid (all 10 modes)
                                    theme::card_frame().show(ui, |ui| {
                                        theme::section_title(ui, "Tracing Mode");
                                        let modes = PngImportMode::all();
                                        let btn_w = ((ui.available_width() - 8.0) * 0.5).max(80.0);
                                        egui::Grid::new("png_mode_selector_grid")
                                            .num_columns(2)
                                            .spacing([6.0, 5.0])
                                            .show(ui, |ui| {
                                                for (i, mode) in modes.iter().enumerate() {
                                                    let selected = self.png_dialog_config.mode == *mode;
                                                    let resp = ui
                                                        .add_sized(
                                                            [btn_w, 24.0],
                                                            egui::SelectableLabel::new(
                                                                selected,
                                                                mode.name(),
                                                            ),
                                                        )
                                                        .on_hover_text(mode.short_desc());
                                                    if resp.clicked() {
                                                        self.png_dialog_config.mode = *mode;
                                                        dirty = true;
                                                    }
                                                    if i % 2 == 1 {
                                                        ui.end_row();
                                                    }
                                                }
                                            });
                                        ui.add_space(4.0);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(self.png_dialog_config.mode.short_desc())
                                                    .size(11.0)
                                                    .color(theme::TEXT_MUTED),
                                            )
                                            .wrap(),
                                        );
                                    });

                                    ui.add_space(6.0);

                                    // 2. Mode Parameters Card
                                    theme::card_frame().show(ui, |ui| {
                                        theme::section_title(ui, "Mode Parameters");
                                        egui::Grid::new("png_mode_grid")
                                            .num_columns(2)
                                            .spacing([10.0, 6.0])
                                            .show(ui, |ui| {
                                                match self.png_dialog_config.mode {
                                                    PngImportMode::EdgeDetection => {
                                                        ui.label("Canny Low:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.canny_low, 1.0..=100.0)).changed();
                                                        ui.end_row();
                                                        ui.label("Canny High:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.canny_high, 5.0..=160.0)).changed();
                                                        ui.end_row();
                                                    }
                                                    PngImportMode::Monochrome | PngImportMode::Centerlines => {
                                                        ui.label("Adaptive:");
                                                        dirty |= ui.checkbox(&mut self.png_dialog_config.adaptive_threshold, "Local adaptive").on_hover_text("Local neighborhood threshold for uneven lighting").changed();
                                                        ui.end_row();

                                                        if self.png_dialog_config.adaptive_threshold {
                                                            ui.label("Window R:");
                                                            dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.adaptive_radius, 3..=48).suffix(" px")).changed();
                                                            ui.end_row();
                                                            ui.label("Bias:");
                                                            dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.adaptive_bias, -10..=35)).changed();
                                                            ui.end_row();
                                                        } else {
                                                            ui.label("Threshold:").on_hover_text("0 = automatic Otsu threshold");
                                                            let mut t = self.png_dialog_config.threshold_value as u32;
                                                            ui.horizontal(|ui| {
                                                                dirty |= ui.add(egui::Slider::new(&mut t, 0..=255)).changed();
                                                                if t == 0 {
                                                                    ui.label(egui::RichText::new("Auto").size(11.0).color(theme::TEXT_MUTED));
                                                                }
                                                            });
                                                            self.png_dialog_config.threshold_value = t as u8;
                                                            ui.end_row();
                                                        }

                                                        if self.png_dialog_config.mode == PngImportMode::Centerlines {
                                                            ui.label("Spur Prune:");
                                                            dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.spur_prune_px, 0..=16).suffix(" px")).changed();
                                                            ui.end_row();
                                                        }
                                                    }
                                                    PngImportMode::CrosshatchShading => {
                                                        ui.label("Tone Levels:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.shade_levels, 2..=6)).changed();
                                                        ui.end_row();
                                                        ui.label("Spacing:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.shade_spacing_mm, 0.4..=5.0).suffix(" mm")).changed();
                                                        ui.end_row();
                                                        ui.label("Base Angle:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.hatch_base_angle_deg, 0.0..=180.0).suffix("°")).changed();
                                                        ui.end_row();
                                                        ui.label("Bridge Gaps:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.hatch_gap_bridge_px, 0.0..=10.0).suffix(" px")).changed();
                                                        ui.end_row();
                                                    }
                                                    PngImportMode::ScanlineWave => {
                                                        ui.label("Lines:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.wave_lines, 10..=180)).changed();
                                                        ui.end_row();
                                                        ui.label("Amplitude:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.wave_amplitude, 0.2..=3.5)).changed();
                                                        ui.end_row();
                                                        ui.label("Frequency:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.wave_frequency, 0.1..=2.2)).changed();
                                                        ui.end_row();
                                                        ui.label("Angle:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.wave_angle_deg, -90.0..=90.0).suffix("°")).changed();
                                                        ui.end_row();
                                                        ui.label("Background:");
                                                        dirty |= ui.checkbox(&mut self.png_dialog_config.wave_skip_white, "Lift pen on white").changed();
                                                        ui.end_row();
                                                        if self.png_dialog_config.wave_skip_white {
                                                            ui.label("White Cutoff:");
                                                            dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.wave_white_cutoff, 0.01..=0.35)).changed();
                                                            ui.end_row();
                                                        } else {
                                                            ui.label("Serpentine:");
                                                            dirty |= ui.checkbox(&mut self.png_dialog_config.wave_continuous, "Join rows (1 line)").changed();
                                                            ui.end_row();
                                                        }
                                                    }
                                                    PngImportMode::SpiralArt => {
                                                        ui.label("Rings:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.spiral_rings, 15..=160)).changed();
                                                        ui.end_row();
                                                        ui.label("Amplitude:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.spiral_amplitude, 0.2..=2.5)).changed();
                                                        ui.end_row();
                                                        ui.label("Frequency:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.spiral_frequency, 0.2..=3.5)).changed();
                                                        ui.end_row();
                                                        ui.label("Shape:");
                                                        dirty |= ui.checkbox(&mut self.png_dialog_config.spiral_circular_crop, "Circular crop").changed();
                                                        ui.end_row();
                                                        ui.label("Background:");
                                                        dirty |= ui.checkbox(&mut self.png_dialog_config.spiral_skip_white, "Lift pen on white").changed();
                                                        ui.end_row();
                                                        if self.png_dialog_config.spiral_skip_white {
                                                            ui.label("White Cutoff:");
                                                            dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.spiral_white_cutoff, 0.01..=0.35)).changed();
                                                            ui.end_row();
                                                        }
                                                    }
                                                    PngImportMode::StippleTsp => {
                                                        ui.label("Points:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.stipple_count, 100..=5000)).changed();
                                                        ui.end_row();
                                                        ui.label("Relax:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.stipple_relax_iters, 0..=5).suffix(" passes")).changed();
                                                        ui.end_row();
                                                        ui.label("Tour:");
                                                        dirty |= ui.checkbox(&mut self.png_dialog_config.stipple_tsp_connect, "1-line TSP tour").changed();
                                                        ui.end_row();
                                                        if !self.png_dialog_config.stipple_tsp_connect {
                                                            ui.label("Dot Radius:");
                                                            dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.stipple_dot_mm, 0.15..=2.5).suffix(" mm")).changed();
                                                            ui.end_row();
                                                        }
                                                    }
                                                    PngImportMode::HalftoneDots => {
                                                        ui.label("Dot Shape:");
                                                        egui::ComboBox::from_id_salt("png_halftone_shape")
                                                            .selected_text(self.png_dialog_config.halftone_shape.name())
                                                            .show_ui(ui, |ui| {
                                                                for sh in HalftoneShape::all() {
                                                                    if ui.selectable_label(self.png_dialog_config.halftone_shape == *sh, sh.name()).clicked() {
                                                                        self.png_dialog_config.halftone_shape = *sh;
                                                                        dirty = true;
                                                                    }
                                                                }
                                                            });
                                                        ui.end_row();
                                                        ui.label("Grid Spacing:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.halftone_spacing_mm, 0.8..=8.0).suffix(" mm")).changed();
                                                        ui.end_row();
                                                        ui.label("Grid Angle:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.halftone_angle_deg, 0.0..=90.0).suffix("°")).changed();
                                                        ui.end_row();
                                                        ui.label("Layout:");
                                                        dirty |= ui.checkbox(&mut self.png_dialog_config.halftone_stagger, "Hex stagger").changed();
                                                        ui.end_row();
                                                    }
                                                    PngImportMode::FlowField => {
                                                        ui.label("Strokes:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.flow_num_strokes, 100..=2500)).changed();
                                                        ui.end_row();
                                                        ui.label("Max Length:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.flow_max_len_mm, 4.0..=60.0).suffix(" mm")).changed();
                                                        ui.end_row();
                                                        ui.label("Step Size:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.flow_step_mm, 0.25..=2.5).suffix(" mm")).changed();
                                                        ui.end_row();
                                                        ui.label("Ink Depletion:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.flow_ink_weight, 0.15..=0.95)).changed();
                                                        ui.end_row();
                                                    }
                                                    PngImportMode::PosterizeBands => {
                                                        ui.label("Tone Bands:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.posterize_levels, 2..=6)).changed();
                                                        ui.end_row();
                                                        ui.label("Fill Bands:");
                                                        dirty |= ui.checkbox(&mut self.png_dialog_config.posterize_hatch_fill, "Alternating hatch").changed();
                                                        ui.end_row();
                                                        if self.png_dialog_config.posterize_hatch_fill {
                                                            ui.label("Hatch Space:");
                                                            dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.posterize_hatch_spacing_mm, 0.5..=5.0).suffix(" mm")).changed();
                                                            ui.end_row();
                                                        }
                                                    }
                                                }

                                                if matches!(
                                                    self.png_dialog_config.mode,
                                                    PngImportMode::EdgeDetection
                                                        | PngImportMode::Monochrome
                                                        | PngImportMode::Centerlines
                                                        | PngImportMode::PosterizeBands
                                                ) {
                                                    ui.label("Simplify:");
                                                    dirty |= ui.add(
                                                        egui::DragValue::new(&mut self.png_dialog_config.simplify_epsilon)
                                                            .speed(0.1)
                                                            .range(0.1..=10.0)
                                                            .suffix(" px"),
                                                    ).changed();
                                                    ui.end_row();

                                                    ui.label("Min Points:");
                                                    dirty |= ui.add(
                                                        egui::DragValue::new(&mut self.png_dialog_config.min_contour_len)
                                                            .speed(1)
                                                            .range(2..=200)
                                                            .suffix(" pts"),
                                                    ).changed();
                                                    ui.end_row();
                                                }
                                            });

                                        if self.png_dialog_config.mode == PngImportMode::Monochrome {
                                            ui.add_space(4.0);
                                            dirty |= ui.checkbox(&mut self.png_dialog_config.fill_enabled, "Fill closed contours with hatch").changed();
                                            if self.png_dialog_config.fill_enabled {
                                                ui.indent("png_fill_indent", |ui| {
                                                    ui.horizontal(|ui| {
                                                        ui.label("Spacing:");
                                                        dirty |= ui.add(
                                                            egui::DragValue::new(&mut self.png_dialog_config.fill_spacing)
                                                                .speed(0.05)
                                                                .range(0.1..=10.0)
                                                                .suffix(" mm"),
                                                        ).changed();
                                                        ui.label("Angle:");
                                                        dirty |= ui.add(
                                                            egui::DragValue::new(&mut self.png_dialog_config.fill_angle_deg)
                                                                .speed(1.0)
                                                                .range(0.0..=180.0)
                                                                .suffix("°"),
                                                        ).changed();
                                                    });
                                                    dirty |= ui.checkbox(&mut self.png_dialog_config.fill_cross_hatch, "Cross-hatch").changed();
                                                });
                                            }
                                        }

                                        if self.png_dialog_config.mode.is_tonal() {
                                            ui.add_space(4.0);
                                            dirty |= ui
                                                .checkbox(
                                                    &mut self.png_dialog_config.overlay_edges,
                                                    "Overlay crisp edge outlines",
                                                )
                                                .on_hover_text("Add Canny contours on top of tonal shading")
                                                .changed();
                                        }
                                    });

                                    ui.add_space(6.0);

                                    // 3. Tone & Transform
                                    theme::card_frame().show(ui, |ui| {
                                        egui::CollapsingHeader::new("Tone & Transform")
                                            .default_open(false)
                                            .show(ui, |ui| {
                                                ui.horizontal(|ui| {
                                                    let deg = (self.png_dialog_config.rotate_90 % 4) as u16 * 90;
                                                    if ui.button(format!("Rot {}°", deg)).clicked() {
                                                        self.png_dialog_config.rotate_90 = (self.png_dialog_config.rotate_90 + 1) % 4;
                                                        orient_changed = true;
                                                        dirty = true;
                                                    }
                                                    if ui.selectable_label(self.png_dialog_config.flip_h, "Flip H").clicked() {
                                                        self.png_dialog_config.flip_h = !self.png_dialog_config.flip_h;
                                                        orient_changed = true;
                                                        dirty = true;
                                                    }
                                                    if ui.selectable_label(self.png_dialog_config.flip_v, "Flip V").clicked() {
                                                        self.png_dialog_config.flip_v = !self.png_dialog_config.flip_v;
                                                        orient_changed = true;
                                                        dirty = true;
                                                    }
                                                });
                                                ui.horizontal(|ui| {
                                                    dirty |= ui.checkbox(&mut self.png_dialog_config.auto_levels, "Auto Levels").changed();
                                                    dirty |= ui.checkbox(&mut self.png_dialog_config.invert, "Invert").changed();
                                                });
                                                egui::Grid::new("png_pre_grid")
                                                    .num_columns(2)
                                                    .spacing([10.0, 5.0])
                                                    .show(ui, |ui| {
                                                        ui.label("Brightness:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.brightness, -100..=100)).changed();
                                                        ui.end_row();
                                                        ui.label("Contrast:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.contrast, 0.3..=3.0)).changed();
                                                        ui.end_row();
                                                        ui.label("Gamma:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.gamma, 0.3..=2.5)).changed();
                                                        ui.end_row();
                                                        ui.label("Black Cut:");
                                                        let mut bp = self.png_dialog_config.black_point as u32;
                                                        if ui.add(egui::Slider::new(&mut bp, 0..=200)).changed() {
                                                            self.png_dialog_config.black_point = (bp as u8).min(self.png_dialog_config.white_point.saturating_sub(2));
                                                            dirty = true;
                                                        }
                                                        ui.end_row();
                                                        ui.label("White Cut:");
                                                        let mut wp = self.png_dialog_config.white_point as u32;
                                                        if ui.add(egui::Slider::new(&mut wp, 55..=255)).changed() {
                                                            self.png_dialog_config.white_point = (wp as u8).max(self.png_dialog_config.black_point.saturating_add(2));
                                                            dirty = true;
                                                        }
                                                        ui.end_row();
                                                        ui.label("Blur:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.blur_sigma, 0.0..=4.0).suffix(" px")).changed();
                                                        ui.end_row();
                                                        ui.label("Max Size:");
                                                        let max_label = if self.png_dialog_config.max_dimension == 0 {
                                                            "Full".to_string()
                                                        } else {
                                                            format!("{} px", self.png_dialog_config.max_dimension)
                                                        };
                                                        egui::ComboBox::from_id_salt("png_max_dim")
                                                            .selected_text(max_label)
                                                            .show_ui(ui, |ui| {
                                                                for &(val, lbl) in &[
                                                                    (512u32, "512 px (Fast)"),
                                                                    (1024, "1024 px"),
                                                                    (2048, "2048 px"),
                                                                    (0, "Full Resolution"),
                                                                ] {
                                                                    if ui.selectable_label(self.png_dialog_config.max_dimension == val, lbl).clicked() {
                                                                        self.png_dialog_config.max_dimension = val;
                                                                        dirty = true;
                                                                    }
                                                                }
                                                            });
                                                        ui.end_row();
                                                    });
                                            });
                                    });

                                    ui.add_space(6.0);

                                    // 4. Path Cleanup & Output Size
                                    theme::card_frame().show(ui, |ui| {
                                        egui::CollapsingHeader::new("Path Cleanup & Size")
                                            .default_open(true)
                                            .show(ui, |ui| {
                                                dirty |= ui.checkbox(&mut self.png_dialog_config.use_target_width, "Fit to target width (mm)").changed();
                                                if self.png_dialog_config.use_target_width {
                                                    ui.horizontal(|ui| {
                                                        ui.label("Width:");
                                                        dirty |= ui.add(
                                                            egui::DragValue::new(&mut self.png_dialog_config.target_width_mm)
                                                                .speed(1.0)
                                                                .range(5.0..=1000.0)
                                                                .suffix(" mm"),
                                                        ).changed();
                                                        if ui.button("Fit Bed").clicked() {
                                                            self.png_dialog_config.target_width_mm = (self.state.gcode_config.bed_width - 20.0).max(20.0);
                                                            dirty = true;
                                                        }
                                                    });
                                                } else {
                                                    ui.horizontal(|ui| {
                                                        ui.label("Scale:");
                                                        dirty |= ui.add(
                                                            egui::DragValue::new(&mut self.png_dialog_config.pixel_to_mm)
                                                                .speed(0.01)
                                                                .range(0.01..=10.0)
                                                                .suffix(" mm/px"),
                                                        ).changed();
                                                    });
                                                }
                                                ui.add_space(4.0);
                                                egui::Grid::new("png_cleanup_grid")
                                                    .num_columns(2)
                                                    .spacing([10.0, 5.0])
                                                    .show(ui, |ui| {
                                                        ui.label("Smoothness:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.smooth_iterations, 0..=4).suffix(" passes")).changed();
                                                        ui.end_row();
                                                        ui.label("Join Gaps:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.join_gap_mm, 0.0..=5.0).suffix(" mm")).changed();
                                                        ui.end_row();
                                                        ui.label("Min Path:");
                                                        dirty |= ui.add(egui::Slider::new(&mut self.png_dialog_config.min_path_mm, 0.0..=5.0).suffix(" mm")).changed();
                                                        ui.end_row();
                                                    });
                                                dirty |= ui.checkbox(&mut self.png_dialog_config.optimize_order, "Optimize travel order").changed();
                                            });
                                    });
                                });
                            },
                        );

                        ui.separator();

                        // Right Column: Interactive Zoom/Pan Preview & Live Plottability Stats
                        ui.allocate_ui_with_layout(
                            Vec2::new(right_w, body_h),
                            Layout::top_down(Align::Min),
                            |ui| {
                                ui.set_max_width(right_w);
                                ui.set_max_height(body_h);
                                ui.horizontal_wrapped(|ui| {
                                    for &(view, lbl) in &[
                                        (PngPreviewView::Overlay, "Overlay"),
                                        (PngPreviewView::Traced, "Traced"),
                                        (PngPreviewView::SideBySide, "Side-by-Side"),
                                        (PngPreviewView::Preprocessed, "Preprocessed"),
                                        (PngPreviewView::Source, "Source"),
                                    ] {
                                        if ui.selectable_label(self.png_preview_view == view, lbl).clicked() {
                                            self.png_preview_view = view;
                                        }
                                    }
                                    ui.separator();
                                    ui.checkbox(&mut self.png_preview_paper_bg, "Paper")
                                        .on_hover_text("Preview dark ink on white plotter paper");
                                    ui.checkbox(&mut self.png_preview_show_travels, "Travels")
                                        .on_hover_text("Show pen-up rapid travel moves");
                                    if ui.button("Reset View").clicked() {
                                        self.png_preview_zoom = 1.0;
                                        self.png_preview_pan = Vec2::ZERO;
                                    }
                                });

                                ui.add_space(4.0);
                                let stats_h = 24.0;
                                let avail_w = ui.available_width().max(120.0);
                                let avail_h = (ui.available_height() - stats_h - 6.0).max(120.0);
                                let (resp, painter) =
                                    ui.allocate_painter(Vec2::new(avail_w, avail_h), Sense::click_and_drag());
                            let box_rect = resp.rect;

                            // Zoom & Pan interactions inside Studio preview
                            if resp.double_clicked() {
                                self.png_preview_zoom = 1.0;
                                self.png_preview_pan = Vec2::ZERO;
                            }
                            if resp.dragged() {
                                self.png_preview_pan += resp.drag_delta();
                            }
                            if resp.hovered() {
                                let scroll_y = ctx.input(|i| i.smooth_scroll_delta.y);
                                if scroll_y.abs() > 0.1 {
                                    let factor = (1.0 + scroll_y * 0.0025).clamp(0.7, 1.4);
                                    self.png_preview_zoom = (self.png_preview_zoom * factor).clamp(0.5, 12.0);
                                }
                            }

                            let paper_mode = self.png_preview_paper_bg
                                && matches!(self.png_preview_view, PngPreviewView::Traced | PngPreviewView::SideBySide);
                            let bg_col = if paper_mode {
                                Color32::from_rgb(248, 246, 240)
                            } else {
                                theme::BG_CANVAS
                            };
                            painter.rect_filled(box_rect, Rounding::same(8.0), bg_col);

                            let (world_w, world_h) = (
                                self.png_preview_world_size.0.max(0.1),
                                self.png_preview_world_size.1.max(0.1),
                            );
                            let aspect = (world_w as f32) / (world_h as f32);

                            let fit_rect_in = |region: Rect| -> Rect {
                                let inner = region.shrink(14.0);
                                let mut dw = inner.width().max(1.0);
                                let mut dh = dw / aspect;
                                if dh > inner.height().max(1.0) {
                                    dh = inner.height().max(1.0);
                                    dw = dh * aspect;
                                }
                                let z = self.png_preview_zoom;
                                let center = inner.center() + self.png_preview_pan;
                                Rect::from_center_size(center, Vec2::new(dw * z, dh * z))
                            };

                            let draw_paths_in = |p: &egui::Painter, rect: Rect, dark_ink: bool| {
                                let stroke_col = if dark_ink {
                                    Color32::from_rgb(24, 28, 36)
                                } else {
                                    theme::ACCENT_HOVER
                                };
                                let path_stroke = Stroke::new(1.15_f32, stroke_col);
                                let travel_stroke = Stroke::new(0.75_f32, Color32::from_rgba_unmultiplied(230, 80, 70, 115));

                                let to_screen = |pt: Point| -> Pos2 {
                                    let u = (pt.x / world_w) as f32;
                                    let v = (pt.y / world_h) as f32;
                                    Pos2::new(rect.left() + u * rect.width(), rect.bottom() - v * rect.height())
                                };

                                if self.png_preview_show_travels && self.png_preview_paths.len() > 1 {
                                    for w in self.png_preview_paths.windows(2) {
                                        if let (Some(&end_pt), Some(&start_pt)) = (w[0].points.last(), w[1].points.first()) {
                                            p.line_segment([to_screen(end_pt), to_screen(start_pt)], travel_stroke);
                                        }
                                    }
                                }

                                for path in &self.png_preview_paths {
                                    if path.points.len() < 2 {
                                        continue;
                                    }
                                    let mut pts: Vec<Pos2> = path.points.iter().map(|&pt| to_screen(pt)).collect();
                                    if path.closed && pts.len() > 2 {
                                        pts.push(pts[0]);
                                    }
                                    p.add(Shape::line(pts, path_stroke));
                                }
                            };

                            match self.png_preview_view {
                                PngPreviewView::SideBySide => {
                                    let mid_x = box_rect.center().x;
                                    let left_box = Rect::from_min_max(box_rect.min, Pos2::new(mid_x - 2.0, box_rect.max.y));
                                    let right_box = Rect::from_min_max(Pos2::new(mid_x + 2.0, box_rect.min.y), box_rect.max);

                                    let left_clip = painter.with_clip_rect(left_box);
                                    left_clip.rect_filled(left_box, Rounding::ZERO, theme::BG_CANVAS);
                                    let l_rect = fit_rect_in(left_box);
                                    if let Some(ref tex) = self.png_source_texture {
                                        left_clip.image(tex.id(), l_rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                                    }
                                    left_clip.text(left_box.left_top() + Vec2::new(10.0, 8.0), Align2::LEFT_TOP, "Source", egui::FontId::proportional(11.0), theme::TEXT_MUTED);

                                    let right_clip = painter.with_clip_rect(right_box);
                                    let r_rect = fit_rect_in(right_box);
                                    draw_paths_in(&right_clip, r_rect, self.png_preview_paper_bg);
                                    right_clip.text(right_box.left_top() + Vec2::new(10.0, 8.0), Align2::LEFT_TOP, "Plottable Vectors", egui::FontId::proportional(11.0), theme::TEXT_MUTED);

                                    painter.line_segment([Pos2::new(mid_x, box_rect.top()), Pos2::new(mid_x, box_rect.bottom())], Stroke::new(1.5_f32, theme::BORDER_SUBTLE));
                                }
                                _ => {
                                    let clipped = painter.with_clip_rect(box_rect);
                                    let preview_rect = fit_rect_in(box_rect);

                                    match self.png_preview_view {
                                        PngPreviewView::Source => {
                                            if let Some(ref tex) = self.png_source_texture {
                                                clipped.image(tex.id(), preview_rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                                            }
                                        }
                                        PngPreviewView::Preprocessed => {
                                            if let Some(ref tex) = self.png_preprocessed_texture {
                                                clipped.image(tex.id(), preview_rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
                                            }
                                        }
                                        PngPreviewView::Overlay => {
                                            if let Some(ref tex) = self.png_source_texture {
                                                clipped.image(tex.id(), preview_rect, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::from_rgba_unmultiplied(255, 255, 255, 95));
                                            }
                                            if self.png_preview_paths.is_empty() && !self.png_preview_running {
                                                clipped.text(box_rect.center(), Align2::CENTER_CENTER, "No paths extracted — adjust Threshold, Invert, or Mode", egui::FontId::proportional(12.5), theme::TEXT_MUTED);
                                            } else {
                                                draw_paths_in(&clipped, preview_rect, false);
                                            }
                                        }
                                        PngPreviewView::Traced => {
                                            if self.png_preview_paths.is_empty() && !self.png_preview_running {
                                                let col = if self.png_preview_paper_bg { Color32::from_gray(90) } else { theme::TEXT_MUTED };
                                                clipped.text(box_rect.center(), Align2::CENTER_CENTER, "No paths extracted — adjust Threshold, Invert, or Mode", egui::FontId::proportional(12.5), col);
                                            } else {
                                                draw_paths_in(&clipped, preview_rect, self.png_preview_paper_bg);
                                            }
                                        }
                                        PngPreviewView::SideBySide => {}
                                    }
                                }
                            }

                            painter.rect_stroke(box_rect, Rounding::same(8.0), Stroke::new(1.0_f32, theme::BORDER_SUBTLE));

                            // Live Plottability Stats Bar
                            ui.add_space(2.0);
                            let p_count = self.png_preview_paths.len();
                            let lifts = p_count.saturating_sub(1);
                            let stats_text = if let Some(ref est) = self.png_preview_estimate {
                                format!(
                                    "{} paths ({} lifts) | {:.2} m | Est: {} | {:.0}×{:.0} mm",
                                    p_count,
                                    lifts,
                                    est.ink_length_m,
                                    est.total_time_formatted(),
                                    world_w,
                                    world_h
                                )
                            } else {
                                format!("{} paths ({} lifts) | {:.0}×{:.0} mm", p_count, lifts, world_w, world_h)
                            };
                            ui.allocate_ui_with_layout(
                                Vec2::new(ui.available_width(), stats_h),
                                Layout::right_to_left(Align::Center),
                                |ui| {
                                    if self.png_preview_running {
                                        ui.add(egui::Spinner::new());
                                    }
                                    ui.label(
                                        egui::RichText::new(format!("{:.1}x", self.png_preview_zoom))
                                            .size(11.0)
                                            .color(theme::TEXT_MUTED),
                                    )
                                    .on_hover_text("Drag to pan, scroll wheel to zoom, double-click to reset");
                                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(stats_text)
                                                    .size(11.0)
                                                    .color(theme::TEXT_MUTED),
                                            )
                                            .truncate(),
                                        );
                                    });
                                },
                            );
                        },
                    );
                },
            );

                if orient_changed {
                    self.png_source_texture = None;
                }
                if dirty {
                    self.png_preview_gen = self.png_preview_gen.wrapping_add(1);
                    self.png_preview_dirty = true;
                    self.png_preview_debounce_until = Some(Instant::now() + Duration::from_millis(80));
                }

                ui.separator();
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let apply_label = if self.png_editing_element.is_some() {
                        "Update on Canvas"
                    } else {
                        "Import to Canvas"
                    };
                    if ui
                        .add_enabled(
                            !self.png_preview_paths.is_empty(),
                            theme::primary_button(apply_label),
                        )
                        .clicked()
                    {
                        import_clicked = true;
                    }
                    if ui
                        .add_enabled(!self.png_preview_paths.is_empty(), egui::Button::new("Export SVG..."))
                        .on_hover_text("Save traced plotter paths directly as an SVG file")
                        .clicked()
                    {
                        export_svg_clicked = true;
                    }
                    if ui.button("Cancel").clicked() {
                        cancel_clicked = true;
                    }
                });
            });

        if let Some(new_path) = choose_new_file {
            let cfg = self.png_dialog_config.clone();
            let editing = self.png_editing_element;
            self.load_png_into_studio(&new_path, cfg, editing);
            return;
        }

        if export_svg_clicked {
            if let Some(save_path) = save_file_dialog("svg", "SVG Vector") {
                let (w, h) = self.png_preview_world_size;
                if let Err(e) = export_paths_to_svg(&self.png_preview_paths, w, h, &save_path) {
                    self.error_message = format!("SVG export failed: {}", e);
                    self.show_error = true;
                } else {
                    self.state.status = format!("Exported traced SVG to {}", save_path);
                }
            }
        }

        if cancel_clicked {
            self.close_png_dialog();
        } else if import_clicked {
            if !self.state.paths.is_empty() {
                self.state.save_snapshot();
            }
            self.state.png_config = self.png_dialog_config.clone();
            let edit_target = self.png_editing_element;

            if !self.png_preview_dirty
                && !self.png_preview_running
                && !self.png_preview_paths.is_empty()
            {
                let path = self.pending_png_path.clone().unwrap_or_default();
                let paths = std::mem::take(&mut self.png_preview_paths);
                let cfg = self.png_dialog_config.clone();
                if let Some(idx) = edit_target {
                    if self.state.update_png_source(idx, paths, &path, cfg) {
                        self.selected_element = Some(idx);
                    }
                } else {
                    let idx = self.state.add_png_source(paths, &path, cfg);
                    if idx != usize::MAX {
                        self.selected_element = Some(idx);
                    }
                    self.needs_zoom_fit = true;
                }
                self.close_png_dialog();
            } else {
                let path = self.pending_png_path.take().unwrap_or_default();
                self.importing_png_path = Some(path.clone());
                self.png_importing_target = edit_target;
                let config = self.png_dialog_config.clone();
                let (tx, rx) = mpsc::channel();
                self.png_import_rx = Some(rx);
                self.png_importing = true;
                self.close_png_dialog();
                let handle = std::thread::spawn(move || {
                    let result = import_png(&path, &config);
                    tx.send(result).ok();
                });
                self.png_import_handle = Some(handle);
            }
        }
    }

    fn show_png_progress_dialog(&mut self, ctx: &egui::Context) {
        if !self.png_importing {
            return;
        }
        egui::Window::new("Importing Image")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.vertical(|ui| {
                        ui.label("Tracing image into vector paths...");
                        ui.label(
                            egui::RichText::new("Large images may take a moment.")
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );
                    });
                });
                ctx.request_repaint();
            });

        if let Some(ref rx) = self.png_import_rx {
            match rx.try_recv() {
                Ok(Ok(paths)) => {
                    let png_path = self.importing_png_path.take().unwrap_or_default();
                    let target = self.png_importing_target.take();
                    let cfg = self.state.png_config.clone();
                    if let Some(idx) = target {
                        if self.state.update_png_source(idx, paths, &png_path, cfg) {
                            self.selected_element = Some(idx);
                        }
                    } else {
                        let idx = self.state.add_png_source(paths, &png_path, cfg);
                        if idx != usize::MAX {
                            self.selected_element = Some(idx);
                        }
                        self.needs_zoom_fit = true;
                    }
                    self.png_importing = false;
                    self.png_import_rx = None;
                    self.png_import_handle = None;
                }
                Ok(Err(e)) => {
                    self.error_message = format!("Image import failed: {}", e);
                    self.show_error = true;
                    self.png_importing = false;
                    self.png_import_rx = None;
                    self.png_import_handle = None;
                    self.importing_png_path = None;
                    self.png_importing_target = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.error_message = String::from(
                        "Image import thread crashed — image may be too large or corrupt.",
                    );
                    self.show_error = true;
                    self.png_importing = false;
                    self.png_import_rx = None;
                    self.png_import_handle = None;
                    self.importing_png_path = None;
                    self.png_importing_target = None;
                }
            }
        }
    }

    fn show_svg_import_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_svg_dialog {
            return;
        }
        let filename = self
            .pending_svg_path
            .as_deref()
            .map(short_filename)
            .unwrap_or("SVG");
        egui::Window::new(format!("Import SVG — {}", filename))
            .collapsible(false)
            .resizable(false)
            .min_width(360.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new("Configure how the SVG artwork is extracted:")
                        .color(theme::TEXT_MUTED)
                        .size(12.0),
                );
                ui.add_space(6.0);

                theme::card_frame().show(ui, |ui| {
                    ui.checkbox(
                        &mut self.svg_dialog_config.use_raster,
                        "Raster mode (render + trace instead of direct vector paths)",
                    );
                    if self.svg_dialog_config.use_raster {
                        ui.add_space(4.0);
                        ui.indent("svg_raster_indent", |ui| {
                            egui::Grid::new("svg_raster_grid")
                                .num_columns(2)
                                .spacing([12.0, 6.0])
                                .show(ui, |ui| {
                                    ui.label("Raster DPI:");
                                    ui.add(
                                        egui::DragValue::new(
                                            &mut self.svg_dialog_config.raster_dpi,
                                        )
                                        .speed(10.0)
                                        .range(72.0..=1200.0),
                                    );
                                    ui.end_row();

                                    ui.label("Threshold:")
                                        .on_hover_text("0 = automatic Otsu threshold");
                                    let mut t = self.svg_dialog_config.threshold_value as f64;
                                    ui.add(
                                        egui::DragValue::new(&mut t).speed(1.0).range(0.0..=255.0),
                                    );
                                    self.svg_dialog_config.threshold_value = t.round() as u8;
                                    ui.end_row();

                                    ui.label("Simplify Tolerance:");
                                    ui.add(
                                        egui::DragValue::new(
                                            &mut self.svg_dialog_config.simplify_epsilon,
                                        )
                                        .speed(0.1)
                                        .range(0.1..=10.0)
                                        .suffix(" px"),
                                    );
                                    ui.end_row();

                                    ui.label("Min Contour Length:");
                                    ui.add(
                                        egui::DragValue::new(
                                            &mut self.svg_dialog_config.min_contour_len,
                                        )
                                        .speed(1)
                                        .range(1..=200)
                                        .suffix(" pts"),
                                    );
                                    ui.end_row();
                                });
                        });
                    }
                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut self.svg_dialog_config.fill_enabled,
                        "Fill closed shapes with hatch lines",
                    );
                    if self.svg_dialog_config.fill_enabled {
                        ui.indent("svg_fill_indent", |ui| {
                            ui.horizontal(|ui| {
                                ui.label("Hatch spacing:");
                                ui.add(
                                    egui::DragValue::new(
                                        &mut self.svg_dialog_config.fill_spacing,
                                    )
                                    .speed(0.05)
                                    .range(0.1..=5.0)
                                    .suffix(" mm"),
                                );
                            });
                        });
                    }
                });

                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(theme::primary_button("Import SVG")).clicked() {
                        if !self.state.paths.is_empty() {
                            self.state.save_snapshot();
                        }
                        self.state.svg_config = self.svg_dialog_config.clone();
                        let path = self.pending_svg_path.take().unwrap_or_default();
                        self.importing_svg_path = Some(path.clone());
                        let config = self.svg_dialog_config.clone();
                        let (tx, rx) = mpsc::channel();
                        self.svg_import_rx = Some(rx);
                        self.svg_importing = true;
                        self.show_svg_dialog = false;
                        let handle = std::thread::spawn(move || {
                            let result = import_svg(&path, &config);
                            tx.send(result).ok();
                        });
                        self.svg_import_handle = Some(handle);
                    }
                    if ui.button("Cancel").clicked() {
                        self.show_svg_dialog = false;
                        self.pending_svg_path = None;
                    }
                });
            });
    }

    fn show_svg_progress_dialog(&mut self, ctx: &egui::Context) {
        if !self.svg_importing {
            return;
        }
        egui::Window::new("Importing SVG")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.vertical(|ui| {
                        ui.label("Processing SVG paths...");
                        ui.label(
                            egui::RichText::new("Large files may take a moment.")
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );
                    });
                });
                ctx.request_repaint();
            });

        if let Some(ref rx) = self.svg_import_rx {
            match rx.try_recv() {
                Ok(Ok(paths)) => {
                    let svg_path = self.importing_svg_path.take().unwrap_or_default();
                    let idx = self.state.add_file_source(paths, &svg_path, InputType::Svg);
                    if idx != usize::MAX {
                        self.selected_element = Some(idx);
                    }
                    self.needs_zoom_fit = true;
                    self.svg_importing = false;
                    self.svg_import_rx = None;
                    self.svg_import_handle = None;
                }
                Ok(Err(e)) => {
                    self.error_message = format!("SVG import failed: {}", e);
                    self.show_error = true;
                    self.svg_importing = false;
                    self.svg_import_rx = None;
                    self.svg_import_handle = None;
                    self.importing_svg_path = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.error_message = String::from(
                        "SVG import thread crashed — file may be too large or corrupt.",
                    );
                    self.show_error = true;
                    self.svg_importing = false;
                    self.svg_import_rx = None;
                    self.svg_import_handle = None;
                    self.importing_svg_path = None;
                }
            }
        }
    }

    fn show_feedrate_help_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_feedrate_help {
            return;
        }
        egui::Window::new("Feedrate & Speed Guide")
            .collapsible(false)
            .resizable(false)
            .max_width(480.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                theme::card_frame().show(ui, |ui| {
                    theme::section_title(ui, "Standard Feedrates (mm/min)");
                    ui.label("• Max Draw: Fastest drawing speed. Too fast causes skipped ink or wobble.");
                    ui.label("• Min Draw: Slowest drawing speed. Too slow causes ink bleeding.");
                    ui.label("• Z Speed: Speed for lifting and lowering the pen.");
                    ui.label("• Travel: Speed for pen-up moves between paths.");
                });
                ui.add_space(6.0);
                theme::card_frame().show(ui, |ui| {
                    theme::section_title(ui, "Constant Pen Speed");
                    ui.label("Evens out pen velocity across short and long segments:");
                    ui.label(
                        egui::RichText::new("  feedrate = segment_length / seg_time * 60")
                            .monospace()
                            .color(theme::ACCENT_HOVER),
                    );
                    ui.label("• Seg. Time: Minimum target time per move (start around 0.05s).");
                    ui.label("• Min F / Max F: Clamps the computed feedrate to safe bounds.");
                });
                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(theme::primary_button("Close")).clicked() {
                        self.show_feedrate_help = false;
                    }
                });
            });
    }

    fn show_text_input_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_text_dialog {
            return;
        }
        let title = if self.editing_element_index.is_some() {
            "Edit Text Element"
        } else {
            "Add Text Element"
        };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .min_width(360.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                theme::card_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Content:");
                        if ui.add(theme::primary_button("Open Text Editor...")).clicked() {
                            self.text_editor_target = TextEditorTarget::TextDialog;
                            self.text_editor.open_with(&self.dialog_text);
                        }
                    });
                    if self.dialog_text.is_empty() {
                        ui.label(
                            egui::RichText::new(
                                "No text entered yet — click \"Open Text Editor...\"",
                            )
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                        );
                    } else {
                        let preview = if self.dialog_text.chars().count() > 200 {
                            let p: String = self.dialog_text.chars().take(200).collect();
                            format!("{}…", p)
                        } else {
                            self.dialog_text.clone()
                        };
                        let lines: Vec<&str> = preview.lines().collect();
                        let preview = if lines.len() > 8 {
                            format!(
                                "{}…\n({} lines total)",
                                lines[..8].join("\n"),
                                self.dialog_text.lines().count()
                            )
                        } else {
                            preview
                        };
                        egui::Frame::none()
                            .fill(theme::BG_CANVAS)
                            .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                            .rounding(Rounding::same(6.0))
                            .inner_margin(Margin::same(8.0))
                            .show(ui, |ui| {
                                ui.label(egui::RichText::new(preview).monospace().size(12.0));
                            });
                    }
                });

                ui.add_space(6.0);
                theme::card_frame().show(ui, |ui| {
                    egui::Grid::new("text_dialog_grid")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("Font Size:");
                            ui.horizontal(|ui| {
                                if ui.button("−").clicked() {
                                    self.dialog_font_size = (self.dialog_font_size - 1.0).max(1.0);
                                }
                                ui.add(
                                    egui::DragValue::new(&mut self.dialog_font_size)
                                        .speed(0.5)
                                        .range(1.0..=500.0)
                                        .suffix(" mm"),
                                );
                                if ui.button("+").clicked() {
                                    self.dialog_font_size =
                                        (self.dialog_font_size + 1.0).min(500.0);
                                }
                            });
                            ui.end_row();

                            ui.label("Font File:");
                            ui.horizontal(|ui| {
                                if ui.button("Browse TTF/OTF...").clicked() {
                                    if let Some(path) = open_file_dialog("ttf") {
                                        self.dialog_font_path = path;
                                    }
                                }
                                if !self.dialog_font_path.is_empty() && ui.small_button("×").clicked()
                                {
                                    self.dialog_font_path.clear();
                                }
                            });
                            ui.end_row();
                        });

                    if !self.dialog_font_path.is_empty() {
                        ui.label(
                            egui::RichText::new(short_filename(&self.dialog_font_path))
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        )
                        .on_hover_text(&self.dialog_font_path);
                    }
                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut self.dialog_force_hershey,
                        "Force Hershey (single-line plotter font)",
                    );
                    ui.checkbox(&mut self.dialog_fill_enabled, "Fill glyphs with hatch");
                    if self.dialog_fill_enabled {
                        ui.indent("text_fill_indent", |ui| {
                            ui.horizontal(|ui| {
                                ui.label("Hatch spacing:");
                                ui.add(
                                    egui::DragValue::new(&mut self.dialog_fill_spacing)
                                        .speed(0.05)
                                        .range(0.1..=5.0)
                                        .suffix(" mm"),
                                );
                            });
                        });
                    }
                });

                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let can_add = !self.dialog_text.trim().is_empty();
                    let confirm_label = if self.editing_element_index.is_some() {
                        "Save Changes"
                    } else {
                        "Add to Canvas"
                    };
                    if ui
                        .add_enabled(can_add, theme::primary_button(confirm_label))
                        .clicked()
                    {
                        let mut text_config = TextImportConfig::default();
                        if !self.dialog_font_path.is_empty()
                            && std::path::Path::new(&self.dialog_font_path).exists()
                        {
                            text_config.font_path = Some(self.dialog_font_path.clone());
                        }
                        text_config.font_size = self.dialog_font_size;
                        text_config.force_hershey = self.dialog_force_hershey;
                        text_config.fill_enabled = self.dialog_fill_enabled;
                        text_config.fill_spacing = self.dialog_fill_spacing;

                        let is_new = self.editing_element_index.is_none();
                        match self.editing_element_index {
                            Some(idx) => {
                                self.state.save_snapshot();
                                self.state.edit_text(idx, &self.dialog_text, text_config);
                            }
                            None => {
                                self.state.save_snapshot();
                                let idx = self.state.add_text(&self.dialog_text, text_config);
                                if idx != usize::MAX {
                                    self.selected_element = Some(idx);
                                }
                            }
                        }
                        self.editing_element_index = None;
                        if let Some(ref err) = self.state.error {
                            self.error_message = err.clone();
                            self.show_error = true;
                            self.state.error = None;
                        } else if is_new {
                            self.needs_zoom_fit = true;
                        }
                        self.show_text_dialog = false;
                    }
                    if ui.button("Cancel").clicked() {
                        self.show_text_dialog = false;
                    }
                });
            });
    }

    fn show_top_menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("menu_bar").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("File", |ui| {
                    if ui.button("Open Project...  (Ctrl+O)").clicked() {
                        if let Some(path) = open_file_dialog("pcp") {
                            self.open_project_path(&path);
                        }
                        ui.close_menu();
                    }
                    if ui.button("Save Project...  (Ctrl+S)").clicked() {
                        if let Some(path) = save_file_dialog("pcp", "PlotterControll Project") {
                            self.save_project_path(&path);
                        }
                        ui.close_menu();
                    }
                    if ui.button("Export G-code...  (Ctrl+E)").clicked() {
                        if let Some(path) = save_file_dialog("gcode", "G-Code Files") {
                            self.export_gcode(&path);
                        }
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("Clear Workspace").clicked() {
                        self.state.clear();
                        self.selected_element = None;
                        self.needs_bed_fit = true;
                        ui.close_menu();
                    }
                    if ui.button("Quit").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });

                ui.menu_button("Edit", |ui| {
                    let can_undo = !self.state.undo_stack.is_empty();
                    let can_redo = !self.state.redo_stack.is_empty();
                    if ui
                        .add_enabled(can_undo, egui::Button::new("Undo  (Ctrl+Z)"))
                        .clicked()
                    {
                        self.state.undo();
                        self.clamp_selection();
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(can_redo, egui::Button::new("Redo  (Ctrl+Y)"))
                        .clicked()
                    {
                        self.state.redo();
                        self.clamp_selection();
                        ui.close_menu();
                    }
                    ui.separator();
                    let has_sel = self.selected_element.is_some();
                    if ui
                        .add_enabled(has_sel, egui::Button::new("Duplicate Selected  (Ctrl+D)"))
                        .clicked()
                    {
                        if let Some(idx) = self.selected_element {
                            self.state.save_snapshot();
                            if let Some(new_idx) = self.state.duplicate_element(idx, 10.0, -10.0) {
                                self.selected_element = Some(new_idx);
                            }
                        }
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(has_sel, egui::Button::new("Array / Tile Selected..."))
                        .clicked()
                    {
                        self.show_array_dialog = true;
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(
                            !self.state.paths.is_empty(),
                            egui::Button::new("Auto-Fit to Bed"),
                        )
                        .clicked()
                    {
                        self.state.save_snapshot();
                        self.state.auto_fit();
                        self.needs_zoom_fit = true;
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(
                            !self.state.source_elements.is_empty(),
                            egui::Button::new("Reset Positions"),
                        )
                        .clicked()
                    {
                        self.state.save_snapshot();
                        self.state.reset_all_offsets();
                        self.needs_zoom_fit = true;
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(
                            !self.state.paths.is_empty(),
                            egui::Button::new("Optimize Paths"),
                        )
                        .clicked()
                    {
                        self.state.save_snapshot();
                        self.state.optimize_paths();
                        ui.close_menu();
                    }
                });

                ui.menu_button("Insert", |ui| {
                    if ui.button("SVG File...").clicked() {
                        if let Some(path) = open_file_dialog("svg") {
                            self.open_svg_import(&path);
                        }
                        ui.close_menu();
                    }
                    if ui.button("Image Studio (PNG/JPG)...").clicked() {
                        if let Some(path) = open_file_dialog("png") {
                            self.open_png_import(&path);
                        }
                        ui.close_menu();
                    }
                    if ui.button("Text Element...").clicked() {
                        self.open_add_text_dialog();
                        ui.close_menu();
                    }
                    ui.separator();
                    let center = self.bed_center();
                    if ui.button("Rectangle (50 × 35 mm)").clicked() {
                        self.insert_shape_and_select(
                            ShapeKind::Rectangle {
                                width: 50.0,
                                height: 35.0,
                                corner_radius: 0.0,
                            },
                            center,
                        );
                        ui.close_menu();
                    }
                    if ui.button("Circle (Ø 40 mm)").clicked() {
                        self.insert_shape_and_select(
                            ShapeKind::Ellipse {
                                rx: 20.0,
                                ry: 20.0,
                                segments: 64,
                            },
                            center,
                        );
                        ui.close_menu();
                    }
                    if ui.button("Hexagon").clicked() {
                        self.insert_shape_and_select(
                            ShapeKind::Polygon {
                                radius: 25.0,
                                sides: 6,
                            },
                            center,
                        );
                        ui.close_menu();
                    }
                    if ui.button("5-Point Star").clicked() {
                        self.insert_shape_and_select(
                            ShapeKind::Star {
                                outer_radius: 25.0,
                                inner_radius: 11.0,
                                points: 5,
                            },
                            center,
                        );
                        ui.close_menu();
                    }
                    if ui.button("Archimedean Spiral").clicked() {
                        self.insert_shape_and_select(
                            ShapeKind::Spiral {
                                turns: 5.0,
                                start_radius: 2.0,
                                end_radius: 40.0,
                                points_per_turn: 36,
                            },
                            center,
                        );
                        ui.close_menu();
                    }
                    if ui.button("Grid Pattern (4 × 4)").clicked() {
                        self.insert_shape_and_select(
                            ShapeKind::GridPattern {
                                width: 80.0,
                                height: 80.0,
                                cols: 4,
                                rows: 4,
                            },
                            center,
                        );
                        ui.close_menu();
                    }
                    if ui.button("Bed Border Frame").clicked() {
                        let w = (self.state.gcode_config.bed_width - 10.0).max(10.0);
                        let h = (self.state.gcode_config.bed_height - 10.0).max(10.0);
                        self.insert_shape_and_select(
                            ShapeKind::Rectangle {
                                width: w,
                                height: h,
                                corner_radius: 0.0,
                            },
                            center,
                        );
                        ui.close_menu();
                    }
                });

                ui.menu_button("View", |ui| {
                    if ui.button("Fit Artwork  (F)").clicked() {
                        self.needs_zoom_fit = true;
                        ui.close_menu();
                    }
                    if ui.button("Fit Bed  (B)").clicked() {
                        self.needs_bed_fit = true;
                        ui.close_menu();
                    }
                    if ui.button("Zoom In").clicked() {
                        self.zoom = (self.zoom * 1.25).min(50.0);
                        ui.close_menu();
                    }
                    if ui.button("Zoom Out").clicked() {
                        self.zoom = (self.zoom * 0.8).max(0.05);
                        ui.close_menu();
                    }
                    ui.separator();
                    ui.checkbox(&mut self.show_grid, "Show Bed Grid");
                    ui.checkbox(&mut self.snap_enabled, "Snap to Grid  (G)");
                    ui.checkbox(&mut self.show_travel_moves, "Show Travel Moves");
                    ui.checkbox(&mut self.show_console, "Show Serial Console");
                    ui.separator();
                    ui.menu_button("Paper Guide", |ui| {
                        for &preset in PaperPreset::all() {
                            if ui
                                .selectable_label(self.paper_preset == preset, preset.label())
                                .clicked()
                            {
                                self.paper_preset = preset;
                                ui.close_menu();
                            }
                        }
                    });
                });

                ui.menu_button("Device", |ui| {
                    let names: Vec<String> = std::iter::once("Custom".to_string())
                        .chain(self.state.profiles.iter().map(|p| p.name.clone()))
                        .collect();
                    for n in &names {
                        let active = self.state.profile_name == *n;
                        let label = if active {
                            format!("✔ {}", n)
                        } else {
                            format!("   {}", n)
                        };
                        if ui.button(label).clicked() {
                            self.state.apply_profile(n);
                            self.needs_bed_fit = true;
                            ui.close_menu();
                        }
                    }
                });
            });
        });
    }

    fn insert_shape_and_select(&mut self, kind: ShapeKind, center: Point) {
        self.state.save_snapshot();
        let idx = self.state.add_shape(kind, center);
        self.selected_element = Some(idx);
        self.set_tool(ToolMode::Select);
    }

    fn show_quick_toolbar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("toolbar")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(10.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui
                        .button("+ SVG")
                        .on_hover_text("Import an SVG vector file")
                        .clicked()
                    {
                        if let Some(path) = open_file_dialog("svg") {
                            self.open_svg_import(&path);
                        }
                    }
                    if ui
                        .button("Image Studio")
                        .on_hover_text("Open Image-to-Plottable Studio (10 vectorization modes)")
                        .clicked()
                    {
                        self.open_png_studio();
                    }
                    if ui
                        .button("+ Text")
                        .on_hover_text("Add a text element")
                        .clicked()
                    {
                        self.open_add_text_dialog();
                    }

                    ui.separator();

                    let sel_active = self.tool_mode == ToolMode::Select;
                    if ui
                        .selectable_label(sel_active, "Select")
                        .on_hover_text("Select, move, resize & rotate elements (V)")
                        .clicked()
                    {
                        self.set_tool(ToolMode::Select);
                    }
                    let pan_active = self.tool_mode == ToolMode::Pan;
                    if ui
                        .selectable_label(pan_active, "Pan")
                        .on_hover_text("Pan canvas (H). Middle/right-drag or Space+drag always pans.")
                        .clicked()
                    {
                        self.set_tool(ToolMode::Pan);
                    }

                    ui.separator();

                    let can_undo = !self.state.undo_stack.is_empty();
                    let can_redo = !self.state.redo_stack.is_empty();
                    if ui
                        .add_enabled(can_undo, egui::Button::new("↺ Undo"))
                        .on_hover_text("Undo (Ctrl+Z)")
                        .clicked()
                    {
                        self.state.undo();
                        self.clamp_selection();
                    }
                    if ui
                        .add_enabled(can_redo, egui::Button::new("↻ Redo"))
                        .on_hover_text("Redo (Ctrl+Y)")
                        .clicked()
                    {
                        self.state.redo();
                        self.clamp_selection();
                    }

                    ui.separator();

                    let has_sel = self.selected_element.is_some();
                    if ui
                        .add_enabled(has_sel, egui::Button::new("Duplicate"))
                        .on_hover_text("Duplicate selected element (Ctrl+D)")
                        .clicked()
                    {
                        if let Some(idx) = self.selected_element {
                            self.state.save_snapshot();
                            if let Some(new_idx) = self.state.duplicate_element(idx, 10.0, -10.0) {
                                self.selected_element = Some(new_idx);
                            }
                        }
                    }
                    if ui
                        .add_enabled(has_sel, egui::Button::new("Center"))
                        .on_hover_text("Center selected element on the bed")
                        .clicked()
                    {
                        if let Some(idx) = self.selected_element {
                            self.state.save_snapshot();
                            self.state
                                .align_element_to_bed(idx, BedAlign::CenterBoth, 5.0);
                        }
                    }
                    if ui
                        .add_enabled(!self.state.paths.is_empty(), egui::Button::new("Fit to Bed"))
                        .on_hover_text("Scale & center all artwork to fit within the bed margins")
                        .clicked()
                    {
                        self.state.save_snapshot();
                        self.state.auto_fit();
                        self.needs_zoom_fit = true;
                    }

                    if ui
                        .selectable_label(self.snap_enabled, format!("Snap {}mm", self.snap_step_mm as i32))
                        .on_hover_text("Toggle snap to grid (G)")
                        .clicked()
                    {
                        self.snap_enabled = !self.snap_enabled;
                    }

                    // Right-aligned primary actions & device badge
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !self.stream_active {
                            let can_stream = !self.state.paths.is_empty();
                            if ui
                                .add_enabled(can_stream, theme::primary_button("▶ Stream"))
                                .on_hover_text("Stream G-code directly to the connected printer")
                                .clicked()
                            {
                                if self.selected_port.is_empty() {
                                    self.sidebar_tab = SidebarTab::Printer;
                                    self.state.status =
                                        "Select a serial port in the Printer tab first".to_string();
                                } else {
                                    self.start_streaming();
                                }
                            }
                        } else {
                            if ui.add(theme::danger_button("⏹ Stop")).clicked() {
                                self.stop_streaming();
                            }
                            if self.stream_progress.1 > 0 {
                                let pct = (self.stream_progress.0 as f32
                                    / self.stream_progress.1 as f32)
                                    * 100.0;
                                ui.label(
                                    egui::RichText::new(format!("{:.0}%", pct))
                                        .strong()
                                        .color(theme::ACCENT_HOVER),
                                );
                            }
                        }

                        if ui
                            .add_enabled(
                                !self.state.paths.is_empty(),
                                egui::Button::new("Export G-code"),
                            )
                            .on_hover_text("Export .gcode file (Ctrl+E)")
                            .clicked()
                        {
                            if let Some(path) = save_file_dialog("gcode", "G-Code Files") {
                                self.export_gcode(&path);
                            }
                        }

                        theme::badge(ui, &self.state.profile_name, theme::TEXT_MUTED);
                    });
                });
            });
    }

    fn show_canvas_toolstrip(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("toolstrip")
            .resizable(false)
            .exact_width(56.0)
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(5.0, 8.0)),
            )
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    let tools = [
                        (ToolMode::Select, "Sel", "Select / Transform (V)"),
                        (ToolMode::Pan, "Pan", "Pan Viewport (H)"),
                    ];
                    for (mode, label, tip) in tools {
                        let active = self.tool_mode == mode;
                        let btn = egui::SelectableLabel::new(active, label);
                        if ui.add_sized([44.0, 26.0], btn).on_hover_text(tip).clicked() {
                            self.set_tool(mode);
                        }
                    }

                    ui.separator();

                    let draw_tools = [
                        (ToolMode::Line, "Line", "Draw Line (L) — Hold Shift for 45° snap"),
                        (ToolMode::Rectangle, "Rect", "Draw Rectangle (R) — Hold Shift for square"),
                        (ToolMode::Ellipse, "Oval", "Draw Ellipse (C) — Hold Shift for circle"),
                        (ToolMode::Polygon, "Poly", "Draw Regular Polygon (P)"),
                        (ToolMode::Star, "Star", "Draw Star"),
                        (ToolMode::Freehand, "Draw", "Freehand Sketch (D)"),
                        (ToolMode::Polyline, "Path", "Multi-point Polyline (Y)"),
                    ];
                    for (mode, label, tip) in draw_tools {
                        let active = self.tool_mode == mode;
                        let btn = egui::SelectableLabel::new(active, label);
                        if ui.add_sized([44.0, 26.0], btn).on_hover_text(tip).clicked() {
                            self.set_tool(mode);
                        }
                    }

                    // Contextual tool options (Polygon sides / Star points)
                    if self.tool_mode == ToolMode::Polygon {
                        ui.add_space(2.0);
                        ui.label(egui::RichText::new("Sides").size(10.0).color(theme::TEXT_MUTED));
                        ui.add(egui::DragValue::new(&mut self.new_poly_sides).range(3..=32));
                    } else if self.tool_mode == ToolMode::Star {
                        ui.add_space(2.0);
                        ui.label(egui::RichText::new("Pts").size(10.0).color(theme::TEXT_MUTED));
                        ui.add(egui::DragValue::new(&mut self.new_star_points).range(3..=24));
                    }

                    ui.separator();

                    ui.menu_button("+Gen", |ui| {
                        let center = self.bed_center();
                        if ui.button("Spiral").clicked() {
                            self.insert_shape_and_select(
                                ShapeKind::Spiral {
                                    turns: 5.0,
                                    start_radius: 2.0,
                                    end_radius: 40.0,
                                    points_per_turn: 36,
                                },
                                center,
                            );
                            ui.close_menu();
                        }
                        if ui.button("Grid Pattern (4×4)").clicked() {
                            self.insert_shape_and_select(
                                ShapeKind::GridPattern {
                                    width: 80.0,
                                    height: 80.0,
                                    cols: 4,
                                    rows: 4,
                                },
                                center,
                            );
                            ui.close_menu();
                        }
                        if ui.button("Bed Border Frame").clicked() {
                            let w = (self.state.gcode_config.bed_width - 10.0).max(10.0);
                            let h = (self.state.gcode_config.bed_height - 10.0).max(10.0);
                            self.insert_shape_and_select(
                                ShapeKind::Rectangle {
                                    width: w,
                                    height: h,
                                    corner_radius: 0.0,
                                },
                                center,
                            );
                            ui.close_menu();
                        }
                        if let Some((pw, ph)) = self.paper_preset.size_mm() {
                            if ui.button("Paper Border Frame").clicked() {
                                self.insert_shape_and_select(
                                    ShapeKind::Rectangle {
                                        width: (pw - 6.0).max(10.0),
                                        height: (ph - 6.0).max(10.0),
                                        corner_radius: 0.0,
                                    },
                                    center,
                                );
                                ui.close_menu();
                            }
                        }
                    });

                    ui.separator();

                    if ui
                        .add_sized(
                            [44.0, 24.0],
                            egui::SelectableLabel::new(self.snap_enabled, "Snap"),
                        )
                        .on_hover_text("Toggle Grid Snap (G)")
                        .clicked()
                    {
                        self.snap_enabled = !self.snap_enabled;
                    }
                    if ui
                        .add_sized(
                            [44.0, 22.0],
                            egui::Button::new(
                                egui::RichText::new(format!("{}mm", self.snap_step_mm as i32))
                                    .size(10.5),
                            ),
                        )
                        .on_hover_text("Cycle snap step: 1mm / 5mm / 10mm")
                        .clicked()
                    {
                        self.snap_step_mm = if (self.snap_step_mm - 1.0).abs() < 0.1 {
                            5.0
                        } else if (self.snap_step_mm - 5.0).abs() < 0.1 {
                            10.0
                        } else {
                            1.0
                        };
                    }
                });
            });
    }

    fn show_left_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("sidebar")
            .resizable(true)
            .default_width(285.0)
            .min_width(240.0)
            .show(ctx, |ui| {
                ui.add_space(4.0);
                ui.columns(3, |cols| {
                    if cols[0]
                        .selectable_label(self.sidebar_tab == SidebarTab::Machine, "⚙ Machine")
                        .clicked()
                    {
                        self.sidebar_tab = SidebarTab::Machine;
                    }
                    if cols[1]
                        .selectable_label(self.sidebar_tab == SidebarTab::Optimize, "⚡ Optimize")
                        .clicked()
                    {
                        self.sidebar_tab = SidebarTab::Optimize;
                    }
                    if cols[2]
                        .selectable_label(self.sidebar_tab == SidebarTab::Printer, "🔌 Printer")
                        .clicked()
                    {
                        self.sidebar_tab = SidebarTab::Printer;
                    }
                });
                ui.separator();

                egui::ScrollArea::vertical().show(ui, |ui| match self.sidebar_tab {
                    SidebarTab::Machine => self.show_machine_tab(ui),
                    SidebarTab::Optimize => self.show_optimize_tab(ui),
                    SidebarTab::Printer => self.show_printer_tab(ui),
                });
            });
    }

    fn show_machine_tab(&mut self, ui: &mut egui::Ui) {
        // Device Profile selector
        theme::card_frame().show(ui, |ui| {
            theme::section_title(ui, "Device Profile");
            let current_profile = self.state.profile_name.clone();
            let names: Vec<String> = std::iter::once("Custom".to_string())
                .chain(self.state.profiles.iter().map(|p| p.name.clone()))
                .collect();
            egui::ComboBox::from_id_salt("sb_profile_combo")
                .width(ui.available_width())
                .selected_text(&current_profile)
                .show_ui(ui, |ui| {
                    for n in &names {
                        if ui.selectable_label(current_profile == *n, n).clicked() {
                            self.state.apply_profile(n);
                            self.needs_bed_fit = true;
                        }
                    }
                });
        });

        ui.add_space(6.0);

        // Bed & Machine card
        theme::card_frame().show(ui, |ui| {
            theme::section_title(ui, "Bed & Paper Guide");
            let mut changed = false;
            egui::Grid::new("bed_grid")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Bed Width:")
                        .on_hover_text("Physical bed width along the X axis (mm)");
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.state.gcode_config.bed_width)
                                .speed(1.0)
                                .range(10.0..=1000.0)
                                .suffix(" mm"),
                        )
                        .changed();
                    ui.end_row();

                    ui.label("Bed Height:")
                        .on_hover_text("Physical bed depth along the Y axis (mm)");
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.state.gcode_config.bed_height)
                                .speed(1.0)
                                .range(10.0..=1000.0)
                                .suffix(" mm"),
                        )
                        .changed();
                    ui.end_row();

                    ui.label("Paper Guide:")
                        .on_hover_text("Visual paper size overlay centered on the bed");
                    egui::ComboBox::from_id_salt("sb_paper_guide")
                        .selected_text(self.paper_preset.label())
                        .show_ui(ui, |ui| {
                            for &preset in PaperPreset::all() {
                                if ui
                                    .selectable_label(self.paper_preset == preset, preset.label())
                                    .clicked()
                                {
                                    self.paper_preset = preset;
                                }
                            }
                        });
                    ui.end_row();
                });

            ui.add_space(4.0);
            changed |= ui
                .checkbox(
                    &mut self.state.gcode_config.auto_home,
                    "Auto-home on start (G28)",
                )
                .on_hover_text("Home all axes before starting the plot")
                .changed();
            changed |= ui
                .checkbox(&mut self.state.gcode_config.y_axis_invert, "Invert Y axis")
                .on_hover_text("Mirror Y within bed (Y = bed_height - Y) — stays in positive coordinates")
                .changed();
            if changed {
                self.state.gcode_dirty = true;
                self.state.estimate_dirty = true;
            }
        });

        ui.add_space(6.0);

        // Pen Settings card
        theme::card_frame().show(ui, |ui| {
            theme::section_title(ui, "Pen Heights & Tip");
            let mut changed = false;
            egui::Grid::new("pen_grid")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Pen Up Z:")
                        .on_hover_text("Z height when pen is lifted off the paper");
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.state.gcode_config.pen_up_z)
                                .speed(0.1)
                                .range(0.0..=50.0)
                                .suffix(" mm"),
                        )
                        .changed();
                    ui.end_row();

                    ui.label("Pen Down Z:")
                        .on_hover_text("Z height when pen tip touches the paper");
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.state.gcode_config.pen_down_z)
                                .speed(0.1)
                                .range(-10.0..=50.0)
                                .suffix(" mm"),
                        )
                        .changed();
                    ui.end_row();

                    ui.label("Tip Width:")
                        .on_hover_text("Used for ink volume estimation");
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.state.gcode_config.pen_thickness)
                                .speed(0.05)
                                .range(0.1..=5.0)
                                .suffix(" mm"),
                        )
                        .changed();
                    ui.end_row();
                });
            if changed {
                self.state.gcode_dirty = true;
                self.state.estimate_dirty = true;
            }
        });

        ui.add_space(6.0);

        // Speeds & Feedrates card
        theme::card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                theme::section_title(ui, "Speeds & Feedrates");
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .small_button("?")
                        .on_hover_text("Open detailed speed & feedrate guide")
                        .clicked()
                    {
                        self.show_feedrate_help = true;
                    }
                });
            });

            let mut changed = false;
            egui::Grid::new("speed_grid")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Draw Max:");
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.state.gcode_config.feedrate_xy)
                                .speed(50.0)
                                .range(100.0..=15000.0)
                                .suffix(" mm/m"),
                        )
                        .changed();
                    ui.end_row();

                    ui.label("Draw Min:");
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.state.gcode_config.min_feedrate_xy)
                                .speed(50.0)
                                .range(10.0..=5000.0)
                                .suffix(" mm/m"),
                        )
                        .changed();
                    ui.end_row();

                    ui.label("Z Lift:");
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.state.gcode_config.feedrate_z)
                                .speed(10.0)
                                .range(10.0..=5000.0)
                                .suffix(" mm/m"),
                        )
                        .changed();
                    ui.end_row();

                    ui.label("Travel:");
                    changed |= ui
                        .add(
                            egui::DragValue::new(&mut self.state.gcode_config.travel_feedrate)
                                .speed(100.0)
                                .range(500.0..=30000.0)
                                .suffix(" mm/m"),
                        )
                        .changed();
                    ui.end_row();
                });

            ui.separator();
            changed |= ui
                .checkbox(&mut self.state.gcode_config.const_speed, "Constant pen speed")
                .on_hover_text("Cap per-segment feedrate so every move takes at least Seg. Time")
                .changed();

            if self.state.gcode_config.const_speed {
                ui.indent("const_speed_indent", |ui| {
                    egui::Grid::new("const_speed_grid")
                        .num_columns(2)
                        .spacing([12.0, 6.0])
                        .show(ui, |ui| {
                            ui.label("Seg. Time:");
                            changed |= ui
                                .add(
                                    egui::DragValue::new(
                                        &mut self.state.gcode_config.min_segment_time,
                                    )
                                    .speed(0.005)
                                    .range(0.005..=1.0)
                                    .suffix(" s"),
                                )
                                .changed();
                            ui.end_row();

                            ui.label("Min F:");
                            changed |= ui
                                .add(
                                    egui::DragValue::new(
                                        &mut self.state.gcode_config.const_speed_min_feedrate,
                                    )
                                    .speed(50.0)
                                    .range(10.0..=5000.0),
                                )
                                .changed();
                            ui.end_row();

                            ui.label("Max F:");
                            changed |= ui
                                .add(
                                    egui::DragValue::new(
                                        &mut self.state.gcode_config.const_speed_max_feedrate,
                                    )
                                    .speed(100.0)
                                    .range(100.0..=15000.0),
                                )
                                .changed();
                            ui.end_row();
                        });
                });
            }

            if changed {
                self.state.gcode_dirty = true;
                self.state.estimate_dirty = true;
            }
        });
    }

    fn show_optimize_tab(&mut self, ui: &mut egui::Ui) {
        self.state.refresh_estimate();

        // Job Estimate card
        theme::card_frame().show(ui, |ui| {
            theme::section_title(ui, "Job Estimate");
            if let Some(ref est) = self.state.estimate {
                if est.total_paths == 0 {
                    ui.label(
                        egui::RichText::new("Load or draw artwork to see time & ink estimates.")
                            .color(theme::TEXT_MUTED)
                            .size(12.0),
                    );
                } else {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Est. Time:").color(theme::TEXT_MUTED));
                        ui.label(
                            egui::RichText::new(est.total_time_formatted())
                                .size(18.0)
                                .strong()
                                .color(theme::ACCENT_HOVER),
                        );
                    });
                    ui.add_space(4.0);
                    egui::Grid::new("estimate_grid")
                        .num_columns(2)
                        .spacing([14.0, 5.0])
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new("Drawing:").color(theme::TEXT_MUTED));
                            ui.label(format!(
                                "{}  ({:.0} mm)",
                                est.drawing_time_formatted(),
                                est.drawing_distance_mm
                            ));
                            ui.end_row();

                            ui.label(egui::RichText::new("Travel:").color(theme::TEXT_MUTED));
                            ui.label(format!(
                                "{}  ({:.0} mm)",
                                est.travel_time_formatted(),
                                est.travel_distance_mm
                            ));
                            ui.end_row();

                            ui.label(egui::RichText::new("Pen lifts:").color(theme::TEXT_MUTED));
                            ui.label(est.pen_up_down_time_formatted());
                            ui.end_row();

                            ui.label(egui::RichText::new("Ink usage:").color(theme::TEXT_MUTED));
                            ui.label(format!(
                                "{:.2} m  ({:.1} mm³)",
                                est.ink_length_m, est.ink_volume_mm3
                            ));
                            ui.end_row();

                            ui.label(egui::RichText::new("Paths / Pts:").color(theme::TEXT_MUTED));
                            ui.label(format!(
                                "{} / {}",
                                est.total_paths,
                                self.state.point_count()
                            ));
                            ui.end_row();
                        });
                }
            }
        });

        ui.add_space(6.0);

        // Path Optimization card
        theme::card_frame().show(ui, |ui| {
            theme::section_title(ui, "Path Travel Optimization");
            let mut changed = false;
            changed |= ui
                .checkbox(
                    &mut self.state.gcode_config.optimizer_config.enabled,
                    "Enable travel optimization",
                )
                .on_hover_text("Reorder paths to minimize pen-up travel between strokes")
                .changed();

            if self.state.gcode_config.optimizer_config.enabled {
                ui.add_space(4.0);
                egui::Grid::new("opt_grid")
                    .num_columns(2)
                    .spacing([12.0, 6.0])
                    .show(ui, |ui| {
                        ui.label("Algorithm:");
                        let algo_label =
                            match self.state.gcode_config.optimizer_config.algorithm {
                                OptimizerAlgorithm::NearestNeighbor => "Nearest Neighbor",
                                OptimizerAlgorithm::TwoOpt => "2-opt",
                            };
                        egui::ComboBox::from_id_salt("opt_algo")
                            .selected_text(algo_label)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(
                                        self.state.gcode_config.optimizer_config.algorithm
                                            == OptimizerAlgorithm::NearestNeighbor,
                                        "Nearest Neighbor",
                                    )
                                    .clicked()
                                {
                                    self.state.gcode_config.optimizer_config.algorithm =
                                        OptimizerAlgorithm::NearestNeighbor;
                                    changed = true;
                                }
                                if ui
                                    .selectable_label(
                                        self.state.gcode_config.optimizer_config.algorithm
                                            == OptimizerAlgorithm::TwoOpt,
                                        "2-opt",
                                    )
                                    .clicked()
                                {
                                    self.state.gcode_config.optimizer_config.algorithm =
                                        OptimizerAlgorithm::TwoOpt;
                                    changed = true;
                                }
                            });
                        ui.end_row();

                        ui.label("Scope:");
                        let scope_label = match self.state.gcode_config.optimizer_config.scope {
                            OptimizerScope::PerElement => "Per-Element",
                            OptimizerScope::Global => "Global (All Paths)",
                        };
                        egui::ComboBox::from_id_salt("opt_scope")
                            .selected_text(scope_label)
                            .show_ui(ui, |ui| {
                                if ui
                                    .selectable_label(
                                        self.state.gcode_config.optimizer_config.scope
                                            == OptimizerScope::PerElement,
                                        "Per-Element",
                                    )
                                    .clicked()
                                {
                                    self.state.gcode_config.optimizer_config.scope =
                                        OptimizerScope::PerElement;
                                    changed = true;
                                }
                                if ui
                                    .selectable_label(
                                        self.state.gcode_config.optimizer_config.scope
                                            == OptimizerScope::Global,
                                        "Global (All Paths)",
                                    )
                                    .clicked()
                                {
                                    self.state.gcode_config.optimizer_config.scope =
                                        OptimizerScope::Global;
                                    changed = true;
                                }
                            });
                        ui.end_row();
                    });

                changed |= ui
                    .checkbox(
                        &mut self.state.gcode_config.optimizer_config.reverse_paths,
                        "Allow path reversal",
                    )
                    .changed();
                changed |= ui
                    .checkbox(
                        &mut self
                            .state
                            .gcode_config
                            .optimizer_config
                            .start_at_closest_to_origin,
                        "Start near origin (0, 0)",
                    )
                    .changed();

                ui.add_space(4.0);
                if ui
                    .add_enabled(
                        !self.state.paths.is_empty(),
                        theme::primary_button("Optimize Paths Now"),
                    )
                    .clicked()
                {
                    self.state.save_snapshot();
                    self.state.optimize_paths();
                }
            }

            ui.separator();
            ui.checkbox(
                &mut self.show_travel_moves,
                "Show pen-up travel moves on canvas",
            );

            if changed {
                self.state.gcode_dirty = true;
                self.state.estimate_dirty = true;
            }
        });
    }

    fn show_printer_tab(&mut self, ui: &mut egui::Ui) {
        // Serial Connection card
        theme::card_frame().show(ui, |ui| {
            theme::section_title(ui, "Serial Connection");
            let port_label = if self.selected_port.is_empty() {
                "No port selected".to_string()
            } else {
                self.selected_port.clone()
            };
            ui.horizontal(|ui| {
                egui::ComboBox::from_id_salt("port_selector")
                    .width((ui.available_width() - 72.0).max(110.0))
                    .selected_text(&port_label)
                    .show_ui(ui, |ui| {
                        if self.available_ports.is_empty() {
                            ui.label(
                                egui::RichText::new("No serial ports found")
                                    .color(theme::TEXT_MUTED),
                            );
                        } else {
                            for port in &self.available_ports {
                                ui.selectable_value(&mut self.selected_port, port.clone(), port);
                            }
                        }
                    });
                if ui
                    .button("Refresh")
                    .on_hover_text("Scan for connected USB serial ports")
                    .clicked()
                {
                    self.available_ports = serial::list_ports();
                    if self.selected_port.is_empty() {
                        if let Some(first) = self.available_ports.first() {
                            self.selected_port = first.clone();
                        }
                    }
                }
            });

            ui.add_space(4.0);
            egui::Grid::new("baud_grid")
                .num_columns(2)
                .spacing([12.0, 6.0])
                .show(ui, |ui| {
                    ui.label("Baud Rate:");
                    egui::ComboBox::from_id_salt("baud_selector")
                        .selected_text(format!("{}", self.baud_rate))
                        .show_ui(ui, |ui| {
                            for &b in &[115200u32, 250000, 57600, 9600] {
                                ui.selectable_value(&mut self.baud_rate, b, format!("{}", b));
                            }
                        });
                    ui.end_row();
                });
        });

        ui.add_space(6.0);

        // Stream Job card
        theme::card_frame().show(ui, |ui| {
            theme::section_title(ui, "Stream Job");
            if !self.stream_active {
                let ready = !self.selected_port.is_empty() && !self.state.paths.is_empty();
                if self.selected_port.is_empty() {
                    ui.label(
                        egui::RichText::new("Connect & select a serial port above to stream.")
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    );
                } else if self.state.paths.is_empty() {
                    ui.label(
                        egui::RichText::new("Load or draw artwork first.")
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    );
                }
                ui.add_space(4.0);
                if ui
                    .add_enabled(ready, theme::primary_button("▶ Stream to Printer"))
                    .clicked()
                {
                    self.start_streaming();
                }
            } else {
                ui.label(
                    egui::RichText::new(format!("Streaming to {}", self.selected_port))
                        .color(theme::SUCCESS)
                        .strong(),
                );
                ui.add_space(4.0);
                let p = if self.stream_progress.1 > 0 {
                    self.stream_progress.0 as f32 / self.stream_progress.1 as f32
                } else {
                    0.0
                };
                ui.add(egui::ProgressBar::new(p).show_percentage());
                ui.label(
                    egui::RichText::new(format!(
                        "Lines: {} / {}",
                        self.stream_progress.0, self.stream_progress.1
                    ))
                    .size(11.5)
                    .color(theme::TEXT_MUTED),
                );
                ui.add_space(6.0);
                if ui.add(theme::danger_button("⏹ Stop Streaming")).clicked() {
                    self.stop_streaming();
                }
            }

            ui.separator();
            let console_label = if self.show_console {
                "Hide Serial Console"
            } else {
                "Show Serial Console"
            };
            if ui.button(console_label).clicked() {
                self.show_console = !self.show_console;
            }
        });
    }

    fn show_right_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("element_manager")
            .resizable(true)
            .default_width(295.0)
            .min_width(250.0)
            .show(ctx, |ui| {
                // Header
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Sources").size(15.0).strong());
                    theme::badge(
                        ui,
                        &format!("{}", self.state.source_elements.len()),
                        theme::ACCENT_HOVER,
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !self.state.source_elements.is_empty()
                            && ui
                                .small_button("Clear")
                                .on_hover_text("Remove all sources")
                                .clicked()
                        {
                            self.state.save_snapshot();
                            self.state.clear();
                            self.selected_element = None;
                            self.needs_bed_fit = true;
                        }
                    });
                });
                ui.separator();

                // Pinned bottom quick-add bar
                egui::TopBottomPanel::bottom("sources_add_bar")
                    .frame(
                        egui::Frame::none()
                            .fill(theme::BG_PANEL)
                            .inner_margin(Margin::symmetric(4.0, 6.0)),
                    )
                    .show_inside(ui, |ui| {
                        ui.columns(3, |cols| {
                            if cols[0].button("+ SVG").clicked() {
                                if let Some(path) = open_file_dialog("svg") {
                                    self.open_svg_import(&path);
                                }
                            }
                            if cols[1].button("+ Image").clicked() {
                                if let Some(path) = open_file_dialog("png") {
                                    self.open_png_import(&path);
                                }
                            }
                            if cols[2].add(theme::primary_button("+ Text")).clicked() {
                                self.open_add_text_dialog();
                            }
                        });
                    });

                egui::ScrollArea::vertical().show(ui, |ui| {
                    if self.state.source_elements.is_empty() {
                        theme::card_frame().show(ui, |ui| {
                            ui.label(
                                egui::RichText::new("No artwork loaded")
                                    .strong()
                                    .color(theme::TEXT_PRIMARY),
                            );
                            ui.label(
                                egui::RichText::new(
                                    "Draw shapes from the left toolstrip, add SVG/PNG/Text below, or drag & drop a file onto the canvas.",
                                )
                                .size(12.0)
                                .color(theme::TEXT_MUTED),
                            );
                        });
                        return;
                    }

                    let count = self.state.source_elements.len();
                    let mut to_remove: Option<usize> = None;
                    let mut to_swap: Option<(usize, usize)> = None;
                    let mut to_select: Option<Option<usize>> = None;

                    let elements = self.state.source_elements.clone();
                    for (i, elem) in elements.iter().enumerate() {
                        let is_selected = self.selected_element == Some(i);
                        let elem_color = theme::element_color(i);
                        let frame = if is_selected {
                            theme::selected_card_frame()
                        } else {
                            theme::card_frame()
                        };

                        frame.show(ui, |ui| {
                            // Element header row
                            ui.horizontal(|ui| {
                                theme::color_dot(ui, elem_color);
                                theme::badge(ui, elem.short_type_badge(), elem_color);

                                let display_name = truncate_label(&elem.name(), 12);
                                let name_text = if elem.is_visible() {
                                    egui::RichText::new(display_name)
                                } else {
                                    egui::RichText::new(display_name).color(theme::TEXT_MUTED)
                                };
                                let full_tip = match elem {
                                    SourceElement::File(fs) => fs.filepath.clone(),
                                    SourceElement::Text(te) => te.content.clone(),
                                    SourceElement::Shape(_) | SourceElement::Drawing(_) => {
                                        elem.name()
                                    }
                                };
                                if ui
                                    .selectable_label(is_selected, name_text)
                                    .on_hover_text(full_tip)
                                    .clicked()
                                {
                                    to_select = if is_selected {
                                        Some(None)
                                    } else {
                                        Some(Some(i))
                                    };
                                }

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui
                                        .small_button("×")
                                        .on_hover_text("Remove element")
                                        .clicked()
                                    {
                                        to_remove = Some(i);
                                    }
                                    let vis_icon = "👁";
                                    let vis_color = if elem.is_visible() {
                                        theme::SUCCESS
                                    } else {
                                        theme::TEXT_MUTED
                                    };
                                    if ui
                                        .add(
                                            egui::Button::new(
                                                egui::RichText::new(vis_icon).color(vis_color),
                                            )
                                            .small(),
                                        )
                                        .on_hover_text(if elem.is_visible() {
                                            "Hide element"
                                        } else {
                                            "Show element"
                                        })
                                        .clicked()
                                    {
                                        self.state.save_snapshot();
                                        self.state.set_visible(i, !elem.is_visible());
                                    }
                                    if elem.is_locked() {
                                        ui.label(
                                            egui::RichText::new("🔒")
                                                .size(10.5)
                                                .color(theme::WARNING),
                                        )
                                        .on_hover_text("Locked");
                                    }
                                    if ui
                                        .add_enabled(i + 1 < count, egui::Button::new("⬇").small())
                                        .on_hover_text("Move down")
                                        .clicked()
                                    {
                                        to_swap = Some((i, i + 1));
                                    }
                                    if ui
                                        .add_enabled(i > 0, egui::Button::new("⬆").small())
                                        .on_hover_text("Move up")
                                        .clicked()
                                    {
                                        to_swap = Some((i - 1, i));
                                    }
                                });
                            });

                            if is_selected {
                                ui.separator();
                                self.show_element_inspector(ui, i, elem);
                            }
                        });
                        ui.add_space(4.0);
                    }

                    if let Some(idx) = to_remove {
                        self.remove_element_at(idx);
                    }
                    if let Some((i, j)) = to_swap {
                        self.state.save_snapshot();
                        self.state.swap_elements(i, j);
                        if self.selected_element == Some(i) {
                            self.selected_element = Some(j);
                        } else if self.selected_element == Some(j) {
                            self.selected_element = Some(i);
                        }
                    }
                    if let Some(sel) = to_select {
                        self.selected_element = sel;
                    }
                });
            });
    }

    fn show_element_inspector(&mut self, ui: &mut egui::Ui, idx: usize, elem: &SourceElement) {
        let locked = elem.is_locked();
        let eb = self.state.element_bbox(idx);

        // Header row: dimensions, Rename, Lock
        ui.horizontal(|ui| {
            if let Some(bb) = eb {
                ui.label(
                    egui::RichText::new(format!("{:.1} × {:.1} mm", bb.width(), bb.height()))
                        .size(11.0)
                        .color(theme::TEXT_MUTED),
                );
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let lock_label = if locked { "🔓 Unlock" } else { "🔒 Lock" };
                if ui
                    .selectable_label(locked, lock_label)
                    .on_hover_text("Lock/unlock transform & edits")
                    .clicked()
                {
                    self.state.save_snapshot();
                    self.state.set_element_locked(idx, !locked);
                }
                if ui
                    .small_button("✏ Rename")
                    .on_hover_text("Rename element")
                    .clicked()
                {
                    self.text_editor_target = TextEditorTarget::RenameElement(idx);
                    self.text_editor.open_with(&elem.name());
                }
            });
        });

        ui.add_enabled_ui(!locked, |ui| {
            // Transform: Position
            let offset = elem.path_offset();
            let mut offset_x = offset.x;
            let mut offset_y = offset.y;
            ui.horizontal(|ui| {
                ui.label("Pos:");
                let rx = ui.add(
                    egui::DragValue::new(&mut offset_x)
                        .speed(0.5)
                        .prefix("X ")
                        .suffix("mm"),
                );
                Self::handle_slider_undo(&mut self.state, &mut self.slider_snapshotted, &rx, |s| {
                    s.set_element_offset(idx, offset_x, offset_y);
                });
                let ry = ui.add(
                    egui::DragValue::new(&mut offset_y)
                        .speed(0.5)
                        .prefix("Y ")
                        .suffix("mm"),
                );
                Self::handle_slider_undo(&mut self.state, &mut self.slider_snapshotted, &ry, |s| {
                    s.set_element_offset(idx, offset_x, offset_y);
                });
                if (offset.x != 0.0 || offset.y != 0.0)
                    && ui.small_button("0").on_hover_text("Reset offset").clicked()
                {
                    self.state.save_snapshot();
                    self.state.reset_element_offset(idx);
                }
            });

            // Transform: Scale X / Y with aspect lock
            let (eff_sx, eff_sy) = elem.effective_scale();
            let mut sx = eff_sx;
            let mut sy = eff_sy;
            let mut aspect_locked = elem.extras().aspect_locked;

            ui.horizontal(|ui| {
                ui.label("Scale:");
                let rx = ui.add(
                    egui::DragValue::new(&mut sx)
                        .speed(0.02)
                        .range(0.01..=100.0)
                        .prefix("X ")
                        .suffix("x"),
                );
                Self::handle_slider_undo(&mut self.state, &mut self.slider_snapshotted, &rx, |s| {
                    if aspect_locked {
                        sy = sx;
                    }
                    s.set_element_scale(idx, sx, sy);
                });

                let ry = ui.add(
                    egui::DragValue::new(&mut sy)
                        .speed(0.02)
                        .range(0.01..=100.0)
                        .prefix("Y ")
                        .suffix("x"),
                );
                Self::handle_slider_undo(&mut self.state, &mut self.slider_snapshotted, &ry, |s| {
                    if aspect_locked {
                        sx = sy;
                    }
                    s.set_element_scale(idx, sx, sy);
                });

                if ui
                    .selectable_label(aspect_locked, "Link")
                    .on_hover_text("Lock X/Y aspect ratio")
                    .clicked()
                {
                    aspect_locked = !aspect_locked;
                    self.state.save_snapshot();
                    if let Some(el) = self.state.source_elements.get_mut(idx) {
                        el.extras_mut().aspect_locked = aspect_locked;
                    }
                }
                if ((eff_sx - 1.0).abs() > 0.001 || (eff_sy - 1.0).abs() > 0.001)
                    && ui.small_button("1x").on_hover_text("Reset scale").clicked()
                {
                    self.state.save_snapshot();
                    self.state.set_element_scale(idx, 1.0, 1.0);
                }
            });

            if aspect_locked {
                let mut uni = sx;
                let s_resp = ui.add(
                    egui::Slider::new(&mut uni, 0.05..=20.0)
                        .logarithmic(true)
                        .show_value(false),
                );
                Self::handle_slider_undo(
                    &mut self.state,
                    &mut self.slider_snapshotted,
                    &s_resp,
                    |s| s.set_element_scale(idx, uni, uni),
                );
            }

            // Transform: Rotation & Flip
            let mut rot = elem.extras().rotation_deg;
            ui.horizontal(|ui| {
                ui.label("Rot:");
                let r_resp = ui.add(
                    egui::DragValue::new(&mut rot)
                        .speed(1.0)
                        .range(-180.0..=180.0)
                        .suffix("°"),
                );
                Self::handle_slider_undo(
                    &mut self.state,
                    &mut self.slider_snapshotted,
                    &r_resp,
                    |s| s.set_element_rotation(idx, rot),
                );
                if ui.small_button("−90°").clicked() {
                    self.state.save_snapshot();
                    self.state.set_element_rotation(idx, rot - 90.0);
                }
                if ui.small_button("+90°").clicked() {
                    self.state.save_snapshot();
                    self.state.set_element_rotation(idx, rot + 90.0);
                }
                if rot.abs() > 0.01 && ui.small_button("0°").clicked() {
                    self.state.save_snapshot();
                    self.state.set_element_rotation(idx, 0.0);
                }
            });

            ui.horizontal(|ui| {
                ui.label("Flip:");
                if ui
                    .selectable_label(elem.extras().flip_x, "Flip H")
                    .clicked()
                {
                    self.state.save_snapshot();
                    self.state.toggle_element_flip(idx, true, false);
                }
                if ui
                    .selectable_label(elem.extras().flip_y, "Flip V")
                    .clicked()
                {
                    self.state.save_snapshot();
                    self.state.toggle_element_flip(idx, false, true);
                }
            });

            // Align to Bed row
            ui.horizontal(|ui| {
                ui.label("Align:");
                let aligns = [
                    (BedAlign::Left, "L", "Align left edge to bed margin"),
                    (BedAlign::CenterH, "CH", "Center horizontally on bed"),
                    (BedAlign::Right, "R", "Align right edge to bed margin"),
                    (BedAlign::Top, "T", "Align top edge to bed margin"),
                    (BedAlign::CenterV, "CV", "Center vertically on bed"),
                    (BedAlign::Bottom, "B", "Align bottom edge to bed margin"),
                    (BedAlign::CenterBoth, "Ctr", "Center on bed"),
                ];
                for (align, lbl, tip) in aligns {
                    if ui.small_button(lbl).on_hover_text(tip).clicked() {
                        self.state.save_snapshot();
                        self.state.align_element_to_bed(idx, align, 5.0);
                    }
                }
            });

            // Type-specific parameters
            match elem {
                SourceElement::Shape(ref se) => {
                    ui.separator();
                    let mut kind = se.kind.clone();
                    let mut shape_changed = false;
                    let mut shape_drag_started = false;
                    let mut shape_drag_stopped = false;

                    let mut track = |resp: &egui::Response| {
                        shape_drag_started |= resp.drag_started();
                        shape_changed |= resp.changed();
                        shape_drag_stopped |= resp.drag_stopped();
                    };

                    match kind {
                        ShapeKind::Rectangle {
                            ref mut width,
                            ref mut height,
                            ref mut corner_radius,
                        } => {
                            ui.horizontal(|ui| {
                                ui.label("W:");
                                track(&ui.add(
                                    egui::DragValue::new(width).speed(0.5).range(0.5..=1000.0).suffix("mm"),
                                ));
                                ui.label("H:");
                                track(&ui.add(
                                    egui::DragValue::new(height).speed(0.5).range(0.5..=1000.0).suffix("mm"),
                                ));
                            });
                            ui.horizontal(|ui| {
                                ui.label("Corner R:");
                                track(&ui.add(
                                    egui::DragValue::new(corner_radius).speed(0.2).range(0.0..=200.0).suffix("mm"),
                                ));
                            });
                        }
                        ShapeKind::Ellipse {
                            ref mut rx,
                            ref mut ry,
                            ref mut segments,
                        } => {
                            ui.horizontal(|ui| {
                                ui.label("Rx:");
                                track(&ui.add(
                                    egui::DragValue::new(rx).speed(0.5).range(0.5..=500.0).suffix("mm"),
                                ));
                                ui.label("Ry:");
                                track(&ui.add(
                                    egui::DragValue::new(ry).speed(0.5).range(0.5..=500.0).suffix("mm"),
                                ));
                            });
                            ui.horizontal(|ui| {
                                ui.label("Segments:");
                                track(&ui.add(egui::DragValue::new(segments).range(8..=256)));
                            });
                        }
                        ShapeKind::Polygon {
                            ref mut radius,
                            ref mut sides,
                        } => {
                            ui.horizontal(|ui| {
                                ui.label("Radius:");
                                track(&ui.add(
                                    egui::DragValue::new(radius).speed(0.5).range(0.5..=500.0).suffix("mm"),
                                ));
                                ui.label("Sides:");
                                track(&ui.add(egui::DragValue::new(sides).range(3..=64)));
                            });
                        }
                        ShapeKind::Star {
                            ref mut outer_radius,
                            ref mut inner_radius,
                            ref mut points,
                        } => {
                            ui.horizontal(|ui| {
                                ui.label("Out R:");
                                track(&ui.add(
                                    egui::DragValue::new(outer_radius).speed(0.5).range(1.0..=500.0).suffix("mm"),
                                ));
                                ui.label("In R:");
                                track(&ui.add(
                                    egui::DragValue::new(inner_radius).speed(0.5).range(0.2..=500.0).suffix("mm"),
                                ));
                            });
                            ui.horizontal(|ui| {
                                ui.label("Points:");
                                track(&ui.add(egui::DragValue::new(points).range(3..=64)));
                            });
                        }
                        ShapeKind::Line {
                            ref mut dx,
                            ref mut dy,
                        } => {
                            ui.horizontal(|ui| {
                                ui.label("dX:");
                                track(&ui.add(
                                    egui::DragValue::new(dx).speed(0.5).range(-1000.0..=1000.0).suffix("mm"),
                                ));
                                ui.label("dY:");
                                track(&ui.add(
                                    egui::DragValue::new(dy).speed(0.5).range(-1000.0..=1000.0).suffix("mm"),
                                ));
                            });
                        }
                        ShapeKind::Spiral {
                            ref mut turns,
                            ref mut start_radius,
                            ref mut end_radius,
                            ref mut points_per_turn,
                        } => {
                            ui.horizontal(|ui| {
                                ui.label("Turns:");
                                track(&ui.add(
                                    egui::DragValue::new(turns).speed(0.2).range(0.25..=50.0),
                                ));
                                ui.label("End R:");
                                track(&ui.add(
                                    egui::DragValue::new(end_radius).speed(0.5).range(0.5..=500.0).suffix("mm"),
                                ));
                            });
                            ui.horizontal(|ui| {
                                ui.label("Start R:");
                                track(&ui.add(
                                    egui::DragValue::new(start_radius).speed(0.2).range(0.0..=500.0).suffix("mm"),
                                ));
                                ui.label("Res:");
                                track(&ui.add(egui::DragValue::new(points_per_turn).range(12..=120)));
                            });
                        }
                        ShapeKind::GridPattern {
                            ref mut width,
                            ref mut height,
                            ref mut cols,
                            ref mut rows,
                        } => {
                            ui.horizontal(|ui| {
                                ui.label("W:");
                                track(&ui.add(
                                    egui::DragValue::new(width).speed(0.5).range(1.0..=1000.0).suffix("mm"),
                                ));
                                ui.label("H:");
                                track(&ui.add(
                                    egui::DragValue::new(height).speed(0.5).range(1.0..=1000.0).suffix("mm"),
                                ));
                            });
                            ui.horizontal(|ui| {
                                ui.label("Cols:");
                                track(&ui.add(egui::DragValue::new(cols).range(1..=100)));
                                ui.label("Rows:");
                                track(&ui.add(egui::DragValue::new(rows).range(1..=100)));
                            });
                        }
                    }

                    if shape_drag_started {
                        self.state.save_snapshot();
                        self.slider_snapshotted = true;
                    }
                    if shape_changed {
                        if !self.slider_snapshotted {
                            self.state.save_snapshot();
                        }
                        self.state.update_shape(idx, kind);
                    }
                    if shape_drag_stopped {
                        self.slider_snapshotted = false;
                    }
                }
                SourceElement::Text(ref te) => {
                    ui.separator();
                    let mut font_size = te.config.font_size;
                    ui.horizontal(|ui| {
                        ui.label("Font:");
                        let dv_resp = ui.add(
                            egui::DragValue::new(&mut font_size)
                                .speed(0.2)
                                .range(1.0..=500.0)
                                .suffix(" mm"),
                        );
                        Self::handle_slider_undo(
                            &mut self.state,
                            &mut self.slider_snapshotted,
                            &dv_resp,
                            |s| s.set_text_font_size(idx, font_size),
                        );
                        if ui.button("Edit Text...").clicked() {
                            self.dialog_text = te.content.clone();
                            self.dialog_font_size = te.config.font_size;
                            self.dialog_force_hershey = te.config.force_hershey;
                            self.dialog_fill_enabled = te.config.fill_enabled;
                            self.dialog_fill_spacing = te.config.fill_spacing;
                            self.dialog_font_path = te.config.font_path.clone().unwrap_or_default();
                            self.editing_element_index = Some(idx);
                            self.show_text_dialog = true;
                        }
                    });
                }
                SourceElement::File(ref fs) => {
                    let info = if matches!(fs.input_type, InputType::Png) {
                        if let Some(ref cfg) = fs.png_config {
                            format!("{} paths ({})", fs.paths.len(), cfg.mode.name())
                        } else {
                            format!("{} source paths", fs.paths.len())
                        }
                    } else {
                        format!("{} source paths", fs.paths.len())
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(info)
                                .size(11.0)
                                .color(theme::TEXT_MUTED),
                        )
                        .wrap(),
                    );
                    if matches!(fs.input_type, InputType::Png) {
                        if ui.button("Re-trace in Studio").clicked() {
                            self.open_png_retrace(idx);
                        }
                    }
                }
                SourceElement::Drawing(ref de) => {
                    let pts: usize = de.paths.iter().map(|p| p.points.len()).sum();
                    ui.label(
                        egui::RichText::new(format!("{} paths, {} pts", de.paths.len(), pts))
                            .size(11.0)
                            .color(theme::TEXT_MUTED),
                    );
                }
            }
        });

        // Hatch Fill (live non-destructive for all elements)
        ui.separator();
        let mut hatch = elem.extras().hatch.clone();
        let mut hatch_changed = false;
        let mut hatch_drag_started = false;
        let mut hatch_drag_stopped = false;

        hatch_changed |= ui
            .checkbox(&mut hatch.enabled, "Hatch Fill")
            .on_hover_text("Generate angled pen hatch lines inside closed contours")
            .changed();
        if hatch.enabled {
            ui.indent("elem_hatch_indent", |ui| {
                ui.horizontal(|ui| {
                    ui.label("Spacing:");
                    let r = ui.add(
                        egui::DragValue::new(&mut hatch.spacing)
                            .speed(0.05)
                            .range(0.1..=20.0)
                            .suffix(" mm"),
                    );
                    hatch_drag_started |= r.drag_started();
                    hatch_changed |= r.changed();
                    hatch_drag_stopped |= r.drag_stopped();

                    ui.label("Angle:");
                    let ra = ui.add(
                        egui::DragValue::new(&mut hatch.angle_deg)
                            .speed(1.0)
                            .range(0.0..=180.0)
                            .suffix("°"),
                    );
                    hatch_drag_started |= ra.drag_started();
                    hatch_changed |= ra.changed();
                    hatch_drag_stopped |= ra.drag_stopped();
                });
                ui.horizontal(|ui| {
                    hatch_changed |= ui.checkbox(&mut hatch.cross_hatch, "Cross-hatch").changed();
                    hatch_changed |= ui.checkbox(&mut hatch.serpentine, "Serpentine").changed();
                });
            });
        }

        if hatch_drag_started {
            self.state.save_snapshot();
            self.slider_snapshotted = true;
        }
        if hatch_changed {
            if !self.slider_snapshotted {
                self.state.save_snapshot();
            }
            self.state.set_element_hatch(idx, hatch);
        }
        if hatch_drag_stopped {
            self.slider_snapshotted = false;
        }

        // Element actions row
        ui.separator();
        ui.horizontal(|ui| {
            if ui
                .small_button("Duplicate")
                .on_hover_text("Duplicate element (Ctrl+D)")
                .clicked()
            {
                self.state.save_snapshot();
                if let Some(new_idx) = self.state.duplicate_element(idx, 10.0, -10.0) {
                    self.selected_element = Some(new_idx);
                }
            }
            if ui
                .small_button("Array...")
                .on_hover_text("Tile element into a grid of copies")
                .clicked()
            {
                self.show_array_dialog = true;
            }
            if ui
                .add_enabled(!locked, egui::Button::new("Clip Bed").small())
                .on_hover_text("Clip element paths to the physical bed boundaries")
                .clicked()
            {
                self.state.save_snapshot();
                self.state.clip_element_to_bed(idx);
            }
        });
        ui.add_enabled_ui(!locked, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Simplify:").size(11.5));
                ui.add(
                    egui::DragValue::new(&mut self.simplify_tolerance_mm)
                        .speed(0.05)
                        .range(0.05..=10.0)
                        .suffix(" mm"),
                );
                if ui
                    .small_button("Apply")
                    .on_hover_text("Reduce point count with Ramer-Douglas-Peucker simplification")
                    .clicked()
                {
                    self.state.save_snapshot();
                    self.state.simplify_element(idx, self.simplify_tolerance_mm);
                }
            });
        });
    }

    fn handle_slider_undo<F: FnOnce(&mut AppState)>(
        state: &mut AppState,
        slider_snapshotted: &mut bool,
        resp: &egui::Response,
        apply: F,
    ) {
        if resp.drag_started() {
            state.save_snapshot();
            *slider_snapshotted = true;
        }
        if resp.changed() {
            if !*slider_snapshotted {
                state.save_snapshot();
            }
            apply(state);
        }
        if resp.drag_stopped() {
            *slider_snapshotted = false;
        }
    }

    fn show_status_bar(&mut self, ctx: &egui::Context) {
        self.state.refresh_estimate();
        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .inner_margin(Margin::symmetric(10.0, 4.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(&self.state.status)
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let console_label = if self.show_console {
                            "Console ⬇"
                        } else {
                            "Console ⬆"
                        };
                        if ui.small_button(console_label).clicked() {
                            self.show_console = !self.show_console;
                        }

                        ui.separator();

                        ui.label(
                            egui::RichText::new(format!("Tool: {}", self.tool_mode.label()))
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );

                        if let Some(c) = self.cursor_world {
                            ui.separator();
                            ui.label(
                                egui::RichText::new(format!("X:{:.1}  Y:{:.1} mm", c.x, c.y))
                                    .monospace()
                                    .size(11.5)
                                    .color(theme::TEXT_PRIMARY),
                            );
                        }

                        if !self.state.paths.is_empty() {
                            ui.separator();
                            if let Some(ref est) = self.state.estimate {
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Est: {}",
                                        est.total_time_formatted()
                                    ))
                                    .size(11.5)
                                    .color(theme::ACCENT_HOVER),
                                );
                                ui.separator();
                            }
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} paths  |  {} pts",
                                    self.state.path_count(),
                                    self.state.point_count()
                                ))
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                            );
                        }
                    });
                });
            });
    }

    fn show_serial_console(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("stream_log")
            .resizable(true)
            .default_height(130.0)
            .min_height(80.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Serial Console").strong().size(12.5));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui.small_button("×").clicked() {
                            self.show_console = false;
                        }
                        if ui.small_button("Clear").clicked() {
                            self.stream_log.clear();
                        }
                    });
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        if self.stream_log.is_empty() {
                            ui.label(
                                egui::RichText::new("No serial output yet.")
                                    .monospace()
                                    .size(11.5)
                                    .color(theme::TEXT_MUTED),
                            );
                        } else {
                            for line in self.stream_log.iter().rev().take(100).rev() {
                                ui.label(egui::RichText::new(line).monospace().size(11.5));
                            }
                        }
                    });
            });
    }

    fn show_canvas(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(theme::BG_CANVAS))
            .show(ctx, |ui| {
                let (response, painter) =
                    ui.allocate_painter(ui.available_size(), Sense::click_and_drag());
                let rect = response.rect;
                self.last_canvas_rect = Some(rect);

                if !self.initial_fit_done {
                    self.fit_rect_to_world(
                        rect,
                        self.state.gcode_config.bed_width / 2.0,
                        self.state.gcode_config.bed_height / 2.0,
                        self.state.gcode_config.bed_width,
                        self.state.gcode_config.bed_height,
                        48.0,
                    );
                    self.initial_fit_done = true;
                }

                // Scroll wheel zoom anchored on cursor
                if response.hovered() {
                    ctx.input(|i| {
                        let scroll = i.raw_scroll_delta.y;
                        if scroll != 0.0 {
                            let old_zoom = self.zoom;
                            let factor_step = 1.0 + (scroll as f64) * 0.0012;
                            self.zoom =
                                (self.zoom * factor_step.clamp(0.5, 2.0)).clamp(0.05, 50.0);
                            if let Some(pos) = i.pointer.hover_pos() {
                                let cursor = pos - rect.center();
                                let ratio = (self.zoom / old_zoom) as f32;
                                self.pan = cursor - (cursor - self.pan) * ratio;
                            }
                        }
                    });
                }

                let origin = rect.center() + self.pan;
                let zoom_f = self.zoom as f32;
                let ox = self.state.position_offset.x as f32;
                let oy = self.state.position_offset.y as f32;
                let world_to_screen = |wx: f64, wy: f64| -> Pos2 {
                    Pos2::new(
                        origin.x + (wx as f32 + ox) * zoom_f,
                        origin.y - (wy as f32 + oy) * zoom_f,
                    )
                };
                let screen_to_world = |pos: Pos2| -> Point {
                    Point::new(
                        ((pos.x - origin.x) / zoom_f - ox) as f64,
                        ((origin.y - pos.y) / zoom_f - oy) as f64,
                    )
                };

                // Update live cursor coordinates
                self.cursor_world = if response.hovered() {
                    ctx.input(|i| i.pointer.hover_pos()).map(screen_to_world)
                } else {
                    None
                };

                let (space_held, shift_held, press_origin, hover_pos) = ctx.input(|i| {
                    (
                        i.key_down(Key::Space),
                        i.modifiers.shift,
                        i.pointer.press_origin(),
                        i.pointer.hover_pos(),
                    )
                });

                let middle_or_right = response.dragged_by(egui::PointerButton::Middle)
                    || response.dragged_by(egui::PointerButton::Secondary);
                let left_drag = response.dragged_by(egui::PointerButton::Primary);
                let left_drag_started = response.drag_started_by(egui::PointerButton::Primary);

                // Panning (middle/right/Space+left or Pan tool)
                if middle_or_right
                    || (left_drag && (space_held || self.tool_mode == ToolMode::Pan))
                {
                    self.pan += response.drag_delta();
                } else if self.tool_mode == ToolMode::Select {
                    // Select tool: handles, hit-test move, or click select
                    if left_drag_started {
                        if let Some(start_scr) = press_origin.or(response.interact_pointer_pos()) {
                            let start_world = screen_to_world(start_scr);
                            let mut matched_handle = ActiveHandle::None;

                            if let Some(sel) = self.selected_element {
                                if let Some(elem) = self.state.source_elements.get(sel) {
                                    if !elem.is_locked() {
                                        if let Some(eb) = self.state.element_bbox(sel) {
                                            let p_min = world_to_screen(eb.min_x, eb.max_y);
                                            let p_max = world_to_screen(eb.max_x, eb.min_y);
                                            let sr = Rect::from_two_pos(p_min, p_max).expand(4.0);
                                            let rot_pos = Pos2::new(sr.center().x, sr.top() - 22.0);

                                            if start_scr.distance(rot_pos) <= 12.0 {
                                                matched_handle = ActiveHandle::Rotate;
                                            } else if start_scr.distance(sr.left_top()) <= 11.0 {
                                                matched_handle = ActiveHandle::ScaleNW;
                                            } else if start_scr.distance(sr.right_top()) <= 11.0 {
                                                matched_handle = ActiveHandle::ScaleNE;
                                            } else if start_scr.distance(sr.left_bottom()) <= 11.0 {
                                                matched_handle = ActiveHandle::ScaleSW;
                                            } else if start_scr.distance(sr.right_bottom()) <= 11.0 {
                                                matched_handle = ActiveHandle::ScaleSE;
                                            }
                                            if matched_handle != ActiveHandle::None {
                                                self.active_handle = matched_handle;
                                                self.handle_start_world = start_world;
                                                self.handle_orig_center = eb.center();
                                                self.handle_orig_scale = elem.effective_scale();
                                                self.handle_orig_rot = elem.extras().rotation_deg;
                                                self.state.save_snapshot();
                                            }
                                        }
                                    }
                                }
                            }

                            if matched_handle == ActiveHandle::None {
                                if let Some(hit_idx) =
                                    self.state.hit_test_element(start_world, 8.0 / self.zoom)
                                {
                                    self.selected_element = Some(hit_idx);
                                    let move_info = self
                                        .state
                                        .source_elements
                                        .get(hit_idx)
                                        .filter(|e| !e.is_locked())
                                        .map(|e| e.path_offset());
                                    if let Some(orig_offset) = move_info {
                                        self.state.save_snapshot();
                                        self.active_handle = ActiveHandle::Move;
                                        self.handle_start_world = start_world;
                                        self.handle_orig_offset = orig_offset;
                                    }
                                } else {
                                    self.selected_element = None;
                                    self.active_handle = ActiveHandle::None;
                                }
                            }
                        }
                    } else if left_drag && self.active_handle != ActiveHandle::None {
                        if let Some(sel) = self.selected_element {
                            if let Some(cur_scr) = response.interact_pointer_pos().or(hover_pos) {
                                let cur_world = screen_to_world(cur_scr);
                                match self.active_handle {
                                    ActiveHandle::Move => {
                                        if self.snap_enabled {
                                            let dx = cur_world.x - self.handle_start_world.x;
                                            let dy = cur_world.y - self.handle_start_world.y;
                                            let nx = self.snap_val(self.handle_orig_offset.x + dx);
                                            let ny = self.snap_val(self.handle_orig_offset.y + dy);
                                            self.state.set_element_offset(sel, nx, ny);
                                        } else {
                                            let d = response.drag_delta();
                                            let z = self.zoom.max(0.05);
                                            self.state.move_element(
                                                sel,
                                                d.x as f64 / z,
                                                -(d.y as f64 / z),
                                            );
                                        }
                                    }
                                    ActiveHandle::ScaleNW
                                    | ActiveHandle::ScaleNE
                                    | ActiveHandle::ScaleSW
                                    | ActiveHandle::ScaleSE => {
                                        let c = self.handle_orig_center;
                                        let aspect_locked = self
                                            .state
                                            .source_elements
                                            .get(sel)
                                            .is_some_and(|e| e.extras().aspect_locked);
                                        let (orig_sx, orig_sy) = self.handle_orig_scale;
                                        if aspect_locked {
                                            let r0 = (self.handle_start_world.x - c.x)
                                                .hypot(self.handle_start_world.y - c.y)
                                                .max(1.0);
                                            let r1 = (cur_world.x - c.x)
                                                .hypot(cur_world.y - c.y)
                                                .max(0.2);
                                            let factor = (r1 / r0).clamp(0.05, 20.0);
                                            self.state.set_element_scale(
                                                sel,
                                                orig_sx * factor,
                                                orig_sy * factor,
                                            );
                                        } else {
                                            let dx0 = (self.handle_start_world.x - c.x)
                                                .abs()
                                                .max(1.0);
                                            let dy0 = (self.handle_start_world.y - c.y)
                                                .abs()
                                                .max(1.0);
                                            let dx1 = (cur_world.x - c.x).abs().max(0.2);
                                            let dy1 = (cur_world.y - c.y).abs().max(0.2);
                                            let fx = (dx1 / dx0).clamp(0.05, 20.0);
                                            let fy = (dy1 / dy0).clamp(0.05, 20.0);
                                            self.state.set_element_scale(
                                                sel,
                                                orig_sx * fx,
                                                orig_sy * fy,
                                            );
                                        }
                                    }
                                    ActiveHandle::Rotate => {
                                        let c = self.handle_orig_center;
                                        let a0 = (self.handle_start_world.y - c.y)
                                            .atan2(self.handle_start_world.x - c.x);
                                        let a1 = (cur_world.y - c.y).atan2(cur_world.x - c.x);
                                        let mut new_deg =
                                            self.handle_orig_rot + (a1 - a0).to_degrees();
                                        if shift_held {
                                            new_deg = (new_deg / 15.0).round() * 15.0;
                                        }
                                        self.state.set_element_rotation(sel, new_deg);
                                    }
                                    ActiveHandle::None => {}
                                }
                            }
                        }
                    } else if !left_drag {
                        self.active_handle = ActiveHandle::None;
                    }

                    if response.clicked_by(egui::PointerButton::Primary) && !space_held {
                        if let Some(click_scr) = response.interact_pointer_pos() {
                            let click_world = screen_to_world(click_scr);
                            self.selected_element =
                                self.state.hit_test_element(click_world, 8.0 / self.zoom);
                        }
                        if self.state.source_elements.is_empty() {
                            self.welcome_dismissed = true;
                        }
                    }
                } else if self.tool_mode == ToolMode::Polyline {
                    if response.double_clicked_by(egui::PointerButton::Primary) {
                        self.finish_polyline(false);
                    } else if response.clicked_by(egui::PointerButton::Primary) {
                        if let Some(pos) = response.interact_pointer_pos() {
                            let pt = self.snap_pt(screen_to_world(pos));
                            let duplicate = self
                                .polyline_points
                                .last()
                                .is_some_and(|p| p.distance_to(pt) < 0.05);
                            if !duplicate {
                                self.polyline_points.push(pt);
                            }
                            self.welcome_dismissed = true;
                        }
                    }
                } else {
                    // Drag-to-draw tools: Line, Rectangle, Ellipse, Polygon, Star, Freehand
                    if left_drag_started {
                        if let Some(start_scr) = press_origin.or(response.interact_pointer_pos()) {
                            let raw_w = screen_to_world(start_scr);
                            let snapped = if self.tool_mode == ToolMode::Freehand {
                                raw_w
                            } else {
                                self.snap_pt(raw_w)
                            };
                            self.draw_active = true;
                            self.draw_start = snapped;
                            self.draw_current = snapped;
                            if self.tool_mode == ToolMode::Freehand {
                                self.freehand_points.clear();
                                self.freehand_points.push(raw_w);
                            }
                            self.welcome_dismissed = true;
                        }
                    } else if self.draw_active && left_drag {
                        if let Some(cur_scr) = response.interact_pointer_pos().or(hover_pos) {
                            let raw_w = screen_to_world(cur_scr);
                            if self.tool_mode == ToolMode::Freehand {
                                let min_step = (1.5 / self.zoom).max(0.2);
                                if self
                                    .freehand_points
                                    .last()
                                    .is_none_or(|p| p.distance_to(raw_w) >= min_step)
                                {
                                    self.freehand_points.push(raw_w);
                                }
                                self.draw_current = raw_w;
                            } else {
                                let mut cur = self.snap_pt(raw_w);
                                if shift_held {
                                    let dx = cur.x - self.draw_start.x;
                                    let dy = cur.y - self.draw_start.y;
                                    match self.tool_mode {
                                        ToolMode::Rectangle | ToolMode::Ellipse => {
                                            let side = dx.abs().max(dy.abs());
                                            cur.x = self.draw_start.x + dx.signum() * side;
                                            cur.y = self.draw_start.y + dy.signum() * side;
                                        }
                                        ToolMode::Line => {
                                            let len = dx.hypot(dy);
                                            let angle = (dy.atan2(dx) / (std::f64::consts::PI / 4.0))
                                                .round()
                                                * (std::f64::consts::PI / 4.0);
                                            cur.x = self.draw_start.x + len * angle.cos();
                                            cur.y = self.draw_start.y + len * angle.sin();
                                        }
                                        _ => {}
                                    }
                                }
                                self.draw_current = cur;
                            }
                        }
                    } else if self.draw_active && !left_drag {
                        self.finalize_drag_drawing();
                    }
                }

                // Draw plotter bed
                let bed_w = self.state.gcode_config.bed_width;
                let bed_h = self.state.gcode_config.bed_height;
                let bed_w_f = (bed_w * self.zoom) as f32;
                let bed_h_f = (bed_h * self.zoom) as f32;
                let bed_rect = Rect::from_min_size(
                    Pos2::new(origin.x, origin.y - bed_h_f),
                    Vec2::new(bed_w_f, bed_h_f),
                );

                painter.rect_filled(
                    bed_rect.translate(Vec2::new(4.0, 4.0)),
                    Rounding::ZERO,
                    Color32::from_black_alpha(60),
                );
                painter.rect_filled(bed_rect, Rounding::ZERO, theme::BG_BED);

                // Bed-clipped 10mm minor / 50mm major grid
                if self.show_grid && (self.zoom * 10.0) > 4.0 {
                    let bed_painter = painter.with_clip_rect(bed_rect.intersect(rect));
                    let minor_color = Color32::from_rgba_unmultiplied(255, 255, 255, 13);
                    let major_color = Color32::from_rgba_unmultiplied(255, 255, 255, 32);

                    let mut x = 10.0;
                    while x < bed_w {
                        let sx = origin.x + (x as f32) * zoom_f;
                        let is_major = (x as i32) % 50 == 0;
                        bed_painter.line_segment(
                            [Pos2::new(sx, bed_rect.top()), Pos2::new(sx, bed_rect.bottom())],
                            Stroke::new(
                                if is_major { 1.0_f32 } else { 0.5_f32 },
                                if is_major { major_color } else { minor_color },
                            ),
                        );
                        x += 10.0;
                    }
                    let mut y = 10.0;
                    while y < bed_h {
                        let sy = origin.y - (y as f32) * zoom_f;
                        let is_major = (y as i32) % 50 == 0;
                        bed_painter.line_segment(
                            [Pos2::new(bed_rect.left(), sy), Pos2::new(bed_rect.right(), sy)],
                            Stroke::new(
                                if is_major { 1.0_f32 } else { 0.5_f32 },
                                if is_major { major_color } else { minor_color },
                            ),
                        );
                        y += 10.0;
                    }
                }

                // Paper size guide overlay
                if let Some((pw, ph)) = self.paper_preset.size_mm() {
                    let px0 = (bed_w - pw) / 2.0;
                    let py0 = (bed_h - ph) / 2.0;
                    let p_tl = world_to_screen(px0, py0 + ph);
                    let p_br = world_to_screen(px0 + pw, py0);
                    let p_rect = Rect::from_two_pos(p_tl, p_br);
                    let p_stroke =
                        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(56, 189, 248, 130));
                    theme::draw_dashed_segment(
                        &painter,
                        p_rect.left_top(),
                        p_rect.right_top(),
                        p_stroke,
                        6.0,
                        4.0,
                    );
                    theme::draw_dashed_segment(
                        &painter,
                        p_rect.right_top(),
                        p_rect.right_bottom(),
                        p_stroke,
                        6.0,
                        4.0,
                    );
                    theme::draw_dashed_segment(
                        &painter,
                        p_rect.right_bottom(),
                        p_rect.left_bottom(),
                        p_stroke,
                        6.0,
                        4.0,
                    );
                    theme::draw_dashed_segment(
                        &painter,
                        p_rect.left_bottom(),
                        p_rect.left_top(),
                        p_stroke,
                        6.0,
                        4.0,
                    );
                    painter.text(
                        Pos2::new(p_rect.left() + 4.0, p_rect.top() + 3.0),
                        Align2::LEFT_TOP,
                        self.paper_preset.label(),
                        egui::FontId::proportional(10.5),
                        Color32::from_rgba_unmultiplied(56, 189, 248, 175),
                    );
                }

                // Bed border
                let out_of_bed = self.state.is_out_of_bed();
                let bed_stroke = if out_of_bed {
                    Stroke::new(1.5_f32, theme::WARNING)
                } else {
                    Stroke::new(1.2_f32, theme::BORDER_BED)
                };
                painter.rect_stroke(bed_rect, Rounding::ZERO, bed_stroke);

                // Origin (0,0) axis ticks & bed dimension label
                let axis_len = 16.0_f32.min(bed_w_f * 0.25).max(8.0);
                painter.line_segment(
                    [origin, Pos2::new(origin.x + axis_len, origin.y)],
                    Stroke::new(2.0_f32, Color32::from_rgb(239, 68, 68)),
                );
                painter.line_segment(
                    [origin, Pos2::new(origin.x, origin.y - axis_len)],
                    Stroke::new(2.0_f32, Color32::from_rgb(34, 197, 94)),
                );
                painter.text(
                    Pos2::new(origin.x - 4.0, origin.y + 4.0),
                    Align2::RIGHT_TOP,
                    "(0,0)",
                    egui::FontId::proportional(10.5),
                    theme::TEXT_MUTED,
                );
                painter.text(
                    Pos2::new(bed_rect.center().x, bed_rect.top() - 6.0),
                    Align2::CENTER_BOTTOM,
                    format!("{:.0} × {:.0} mm", bed_w, bed_h),
                    egui::FontId::proportional(11.0),
                    theme::TEXT_MUTED,
                );

                // Travel moves (pen-up dashed lines)
                if self.show_travel_moves && self.state.paths.len() > 1 {
                    let travel_stroke = Stroke::new(
                        1.0_f32,
                        Color32::from_rgba_unmultiplied(245, 158, 11, 120),
                    );
                    let mut prev_end: Option<Pos2> = None;
                    for path in &self.state.paths {
                        if path.points.len() < 2 {
                            continue;
                        }
                        let start = world_to_screen(path.points[0].x, path.points[0].y);
                        if let Some(pe) = prev_end {
                            theme::draw_dashed_segment(&painter, pe, start, travel_stroke, 5.0, 4.0);
                        }
                        let last = path.points[path.points.len() - 1];
                        prev_end = Some(world_to_screen(last.x, last.y));
                    }
                }

                // Draw paths colored by source element
                for (elem_idx, elem) in self.state.source_elements.iter().enumerate() {
                    if !elem.is_visible() {
                        continue;
                    }
                    let (start, count) = elem.path_range();
                    if count == 0 || start >= self.state.paths.len() {
                        continue;
                    }
                    let end = (start + count).min(self.state.paths.len());
                    let base_color = theme::element_color(elem_idx);
                    let (color, width) = match self.selected_element {
                        Some(sel) if sel == elem_idx => (base_color, 1.8_f32),
                        Some(_) => (
                            Color32::from_rgba_unmultiplied(
                                base_color.r(),
                                base_color.g(),
                                base_color.b(),
                                105,
                            ),
                            1.2_f32,
                        ),
                        None => (base_color, 1.5_f32),
                    };

                    for path in &self.state.paths[start..end] {
                        if path.points.len() < 2 {
                            continue;
                        }
                        let mut points: Vec<Pos2> = path
                            .points
                            .iter()
                            .map(|p| world_to_screen(p.x, p.y))
                            .collect();
                        if path.closed && points.len() > 2 {
                            points.push(points[0]);
                        }
                        painter.add(Shape::line(points, Stroke::new(width, color)));
                    }
                }

                // Selected element bounding box & interactive handles
                if let Some(sel) = self.selected_element {
                    if let (Some(elem), Some(eb)) = (
                        self.state.source_elements.get(sel),
                        self.state.element_bbox(sel),
                    ) {
                        let p_min = world_to_screen(eb.min_x, eb.max_y);
                        let p_max = world_to_screen(eb.max_x, eb.min_y);
                        let sel_rect = Rect::from_two_pos(p_min, p_max).expand(4.0);
                        let box_color = if elem.is_locked() {
                            theme::TEXT_MUTED
                        } else {
                            theme::element_color(sel)
                        };
                        let box_stroke = Stroke::new(1.2_f32, box_color);
                        let tl = sel_rect.left_top();
                        let tr = sel_rect.right_top();
                        let br = sel_rect.right_bottom();
                        let bl = sel_rect.left_bottom();
                        theme::draw_dashed_segment(&painter, tl, tr, box_stroke, 6.0, 4.0);
                        theme::draw_dashed_segment(&painter, tr, br, box_stroke, 6.0, 4.0);
                        theme::draw_dashed_segment(&painter, br, bl, box_stroke, 6.0, 4.0);
                        theme::draw_dashed_segment(&painter, bl, tl, box_stroke, 6.0, 4.0);

                        if self.tool_mode == ToolMode::Select && !elem.is_locked() {
                            // 4 corner scale handles
                            for corner in [tl, tr, br, bl] {
                                let hr = Rect::from_center_size(corner, Vec2::splat(8.0));
                                painter.rect_filled(hr, Rounding::same(2.0), Color32::WHITE);
                                painter.rect_stroke(
                                    hr,
                                    Rounding::same(2.0),
                                    Stroke::new(1.5_f32, box_color),
                                );
                            }
                            // Top rotation stem & handle
                            let top_mid = Pos2::new(sel_rect.center().x, sel_rect.top());
                            let rot_pos = Pos2::new(sel_rect.center().x, sel_rect.top() - 22.0);
                            painter.line_segment([top_mid, rot_pos], box_stroke);
                            painter.circle_filled(rot_pos, 5.0, Color32::WHITE);
                            painter.circle_stroke(rot_pos, 5.0, Stroke::new(1.5_f32, box_color));
                        }
                    }
                }

                // Live ghost preview for active drag-drawing or polyline
                if self.draw_active {
                    self.draw_live_shape_preview(&painter, &world_to_screen);
                } else if self.tool_mode == ToolMode::Polyline && !self.polyline_points.is_empty() {
                    let preview_stroke = Stroke::new(1.6_f32, theme::ACCENT_HOVER);
                    let scr_pts: Vec<Pos2> = self
                        .polyline_points
                        .iter()
                        .map(|p| world_to_screen(p.x, p.y))
                        .collect();
                    if scr_pts.len() >= 2 {
                        painter.add(Shape::line(scr_pts.clone(), preview_stroke));
                    }
                    for &pt in &scr_pts {
                        painter.circle_filled(pt, 3.0, theme::ACCENT_HOVER);
                    }
                    if let (Some(&last_scr), Some(cur_w)) = (scr_pts.last(), self.cursor_world) {
                        let snapped_cur = self.snap_pt(cur_w);
                        let cur_scr = world_to_screen(snapped_cur.x, snapped_cur.y);
                        theme::draw_dashed_segment(
                            &painter,
                            last_scr,
                            cur_scr,
                            Stroke::new(1.2_f32, theme::ACCENT_HOVER),
                            5.0,
                            3.0,
                        );
                    }
                }

                // Start point marker
                if let Some(first_path) = self.state.paths.first() {
                    if let Some(first_pt) = first_path.points.first() {
                        let sp = world_to_screen(first_pt.x, first_pt.y);
                        painter.circle_stroke(sp, 6.5, Stroke::new(1.5_f32, theme::SUCCESS));
                        painter.circle_filled(sp, 3.5, theme::SUCCESS);
                    }
                }

                // Drag-and-drop hover overlay
                let is_hovering_file = ctx.input(|i| !i.raw.hovered_files.is_empty());
                if is_hovering_file {
                    painter.rect_filled(
                        rect,
                        Rounding::ZERO,
                        Color32::from_rgba_unmultiplied(17, 19, 24, 190),
                    );
                    painter.rect_stroke(
                        rect.shrink(16.0),
                        Rounding::same(12.0),
                        Stroke::new(2.0_f32, theme::ACCENT),
                    );
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        "Drop SVG, Image (PNG/JPG), or .pcp project file to open",
                        egui::FontId::proportional(18.0),
                        Color32::WHITE,
                    );
                }

                // Empty state welcome overlay (only when not dismissed, no modals, and no elements)
                if !self.welcome_dismissed
                    && self.state.source_elements.is_empty()
                    && !is_hovering_file
                    && !self.has_modal_open()
                {
                    egui::Area::new(Id::new("welcome_overlay"))
                        .order(Order::Middle)
                        .pivot(Align2::CENTER_CENTER)
                        .fixed_pos(rect.center())
                        .show(ctx, |ui| {
                            theme::card_frame().show(ui, |ui| {
                                ui.set_min_width(290.0);
                                ui.horizontal(|ui| {
                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui
                                            .small_button("×")
                                            .on_hover_text("Dismiss")
                                            .clicked()
                                        {
                                            self.welcome_dismissed = true;
                                        }
                                    });
                                });
                                ui.vertical_centered(|ui| {
                                    ui.label(
                                        egui::RichText::new("Ready to Plot")
                                            .size(18.0)
                                            .strong(),
                                    );
                                    ui.label(
                                        egui::RichText::new(
                                            "Draw shapes on the left or import artwork",
                                        )
                                        .size(12.5)
                                        .color(theme::TEXT_MUTED),
                                    );
                                    ui.add_space(10.0);
                                    ui.horizontal(|ui| {
                                        if ui.add(theme::primary_button("Import SVG")).clicked() {
                                            if let Some(path) = open_file_dialog("svg") {
                                                self.open_svg_import(&path);
                                            }
                                        }
                                        if ui.button("Import Image").clicked() {
                                            if let Some(path) = open_file_dialog("png") {
                                                self.open_png_import(&path);
                                            }
                                        }
                                        if ui.button("Add Text").clicked() {
                                            self.open_add_text_dialog();
                                        }
                                    });
                                    ui.add_space(4.0);
                                    if ui.button("Open Project (.pcp)...").clicked() {
                                        if let Some(path) = open_file_dialog("pcp") {
                                            self.open_project_path(&path);
                                        }
                                    }
                                    ui.add_space(4.0);
                                    ui.label(
                                        egui::RichText::new("or drag & drop a file anywhere")
                                            .size(11.0)
                                            .color(theme::TEXT_MUTED),
                                    );
                                    ui.add_space(2.0);
                                });
                            });
                        });
                }

                // Polyline status hint banner
                if self.tool_mode == ToolMode::Polyline && !self.polyline_points.is_empty() {
                    egui::Area::new(Id::new("polyline_banner"))
                        .order(Order::Middle)
                        .pivot(Align2::CENTER_TOP)
                        .fixed_pos(Pos2::new(rect.center().x, rect.top() + 10.0))
                        .show(ctx, |ui| {
                            theme::card_frame().show(ui, |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Polyline ({} pts)  |  Click: add  •  Enter / Double-click: finish  •  C: close  •  Esc: cancel",
                                            self.polyline_points.len()
                                        ))
                                        .size(11.5)
                                        .color(theme::ACCENT_HOVER),
                                    );
                                    if ui.small_button("Finish").clicked() {
                                        self.finish_polyline(false);
                                    }
                                    if self.polyline_points.len() >= 3 && ui.small_button("Close").clicked() {
                                        self.finish_polyline(true);
                                    }
                                });
                            });
                        });
                } else if out_of_bed {
                    // Out-of-bed warning banner
                    egui::Area::new(Id::new("oob_banner"))
                        .order(Order::Middle)
                        .pivot(Align2::CENTER_TOP)
                        .fixed_pos(Pos2::new(rect.center().x, rect.top() + 10.0))
                        .show(ctx, |ui| {
                            egui::Frame::none()
                                .fill(Color32::from_rgb(48, 35, 18))
                                .stroke(Stroke::new(1.0_f32, theme::WARNING))
                                .rounding(Rounding::same(8.0))
                                .inner_margin(Margin::symmetric(10.0, 5.0))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new("⚠ Paths extend outside bed")
                                                .size(12.0)
                                                .strong()
                                                .color(theme::WARNING),
                                        );
                                        if ui.small_button("Auto-Fit").clicked() {
                                            self.state.save_snapshot();
                                            self.state.auto_fit();
                                            self.needs_zoom_fit = true;
                                        }
                                    });
                                });
                        });
                }

                // Floating bottom-right canvas HUD
                egui::Area::new(Id::new("canvas_hud"))
                    .order(Order::Middle)
                    .pivot(Align2::RIGHT_BOTTOM)
                    .fixed_pos(Pos2::new(rect.right() - 12.0, rect.bottom() - 12.0))
                    .show(ctx, |ui| {
                        theme::card_frame().show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui.small_button("−").on_hover_text("Zoom Out").clicked() {
                                    self.zoom = (self.zoom * 0.8).max(0.05);
                                }
                                ui.label(
                                    egui::RichText::new(format!("{:.0}%", self.zoom * 100.0))
                                        .size(11.5)
                                        .monospace(),
                                );
                                if ui.small_button("+").on_hover_text("Zoom In").clicked() {
                                    self.zoom = (self.zoom * 1.25).min(50.0);
                                }
                                ui.separator();
                                if ui
                                    .small_button("Fit Art")
                                    .on_hover_text("Zoom to fit artwork (F)")
                                    .clicked()
                                {
                                    self.needs_zoom_fit = true;
                                }
                                if ui
                                    .small_button("Fit Bed")
                                    .on_hover_text("Zoom to fit bed (B)")
                                    .clicked()
                                {
                                    self.needs_bed_fit = true;
                                }
                                ui.separator();
                                if ui
                                    .selectable_label(self.show_grid, "Grid")
                                    .on_hover_text("Toggle 10mm / 50mm bed grid")
                                    .clicked()
                                {
                                    self.show_grid = !self.show_grid;
                                }
                                if ui
                                    .selectable_label(self.show_travel_moves, "Travel")
                                    .on_hover_text("Toggle pen-up travel lines")
                                    .clicked()
                                {
                                    self.show_travel_moves = !self.show_travel_moves;
                                }
                            });
                        });
                    });
            });
    }

    fn build_drag_shape(&self) -> Option<(ShapeKind, Point, String)> {
        let a = self.draw_start;
        let b = self.draw_current;
        let dx = b.x - a.x;
        let dy = b.y - a.y;
        let mid = Point::new((a.x + b.x) / 2.0, (a.y + b.y) / 2.0);
        match self.tool_mode {
            ToolMode::Line => {
                let len = dx.hypot(dy);
                if len < 0.5 {
                    return None;
                }
                Some((
                    ShapeKind::Line { dx, dy },
                    mid,
                    format!("{:.1} mm", len),
                ))
            }
            ToolMode::Rectangle => {
                let w = dx.abs();
                let h = dy.abs();
                if w < 0.5 && h < 0.5 {
                    return None;
                }
                Some((
                    ShapeKind::Rectangle {
                        width: w.max(0.5),
                        height: h.max(0.5),
                        corner_radius: 0.0,
                    },
                    mid,
                    format!("{:.1} × {:.1} mm", w, h),
                ))
            }
            ToolMode::Ellipse => {
                let w = dx.abs();
                let h = dy.abs();
                if w < 0.5 && h < 0.5 {
                    return None;
                }
                Some((
                    ShapeKind::Ellipse {
                        rx: (w / 2.0).max(0.25),
                        ry: (h / 2.0).max(0.25),
                        segments: 64,
                    },
                    mid,
                    format!("{:.1} × {:.1} mm", w, h),
                ))
            }
            ToolMode::Polygon => {
                let r = dx.hypot(dy);
                if r < 0.5 {
                    return None;
                }
                Some((
                    ShapeKind::Polygon {
                        radius: r,
                        sides: self.new_poly_sides,
                    },
                    a,
                    format!("R {:.1} mm ({}-gon)", r, self.new_poly_sides),
                ))
            }
            ToolMode::Star => {
                let r = dx.hypot(dy);
                if r < 0.5 {
                    return None;
                }
                Some((
                    ShapeKind::Star {
                        outer_radius: r,
                        inner_radius: r * 0.45,
                        points: self.new_star_points,
                    },
                    a,
                    format!("R {:.1} mm ({}-pt)", r, self.new_star_points),
                ))
            }
            _ => None,
        }
    }

    fn draw_live_shape_preview<F: Fn(f64, f64) -> Pos2>(
        &self,
        painter: &egui::Painter,
        world_to_screen: &F,
    ) {
        let preview_stroke = Stroke::new(1.8_f32, theme::ACCENT_HOVER);
        if self.tool_mode == ToolMode::Freehand {
            if self.freehand_points.len() >= 2 {
                let pts: Vec<Pos2> = self
                    .freehand_points
                    .iter()
                    .map(|p| world_to_screen(p.x, p.y))
                    .collect();
                painter.add(Shape::line(pts, preview_stroke));
            }
            return;
        }
        if let Some((kind, center, label)) = self.build_drag_shape() {
            let paths = generate_shape_paths(&kind);
            for path in paths {
                let mut pts: Vec<Pos2> = path
                    .points
                    .iter()
                    .map(|p| world_to_screen(p.x + center.x, p.y + center.y))
                    .collect();
                if path.closed && pts.len() > 2 {
                    pts.push(pts[0]);
                }
                if pts.len() >= 2 {
                    painter.add(Shape::line(pts, preview_stroke));
                }
            }
            let cur_scr = world_to_screen(self.draw_current.x, self.draw_current.y);
            painter.text(
                Pos2::new(cur_scr.x + 12.0, cur_scr.y - 12.0),
                Align2::LEFT_BOTTOM,
                label,
                egui::FontId::proportional(11.5),
                theme::ACCENT_HOVER,
            );
        }
    }

    fn finalize_drag_drawing(&mut self) {
        self.draw_active = false;
        if self.tool_mode == ToolMode::Freehand {
            let raw = std::mem::take(&mut self.freehand_points);
            if raw.len() >= 2 {
                let bb = BoundingBox::from_paths(&[PathData {
                    points: raw.clone(),
                    closed: false,
                }]);
                if bb.longest_dimension() >= 0.5 {
                    let simplified = rdp_simplify(&raw, self.freehand_simplify_eps);
                    let pts = if simplified.len() >= 2 {
                        simplified
                    } else {
                        raw
                    };
                    self.state.save_snapshot();
                    let idx = self.state.add_drawing(
                        "Freehand".to_string(),
                        vec![PathData {
                            points: pts,
                            closed: false,
                        }],
                    );
                    if idx != usize::MAX {
                        self.selected_element = Some(idx);
                    }
                }
            }
            return;
        }

        if let Some((kind, center, _)) = self.build_drag_shape() {
            self.state.save_snapshot();
            let idx = self.state.add_shape(kind, center);
            self.selected_element = Some(idx);
        }
    }

    fn export_gcode(&mut self, path: &str) {
        if let Err(e) = self.state.export_gcode(path) {
            self.error_message = format!("Export failed: {}", e);
            self.show_error = true;
        }
    }

    fn start_streaming(&mut self) {
        if self.selected_port.is_empty() {
            self.error_message = "No serial port selected.".to_string();
            self.show_error = true;
            return;
        }

        self.state.refresh_gcode();
        if self.state.gcode.is_empty() {
            self.error_message = "No G-code to stream.".to_string();
            self.show_error = true;
            return;
        }

        match serial::open_port(&self.selected_port, self.baud_rate) {
            Ok(port) => {
                let cancel = Arc::new(AtomicBool::new(false));
                let rx = serial::stream_gcode(port, &self.state.gcode, cancel.clone());
                self.stream_cancel = Some(cancel);
                self.stream_rx = Some(rx);
                self.stream_active = true;
                self.stream_progress = (0, 0);
                self.show_console = true;
                self.stream_log.clear();
                self.stream_log
                    .push(format!("Connected to {}", self.selected_port));
            }
            Err(e) => {
                self.error_message = format!("Failed to open port: {}", e);
                self.show_error = true;
            }
        }
    }

    fn stop_streaming(&mut self) {
        if let Some(ref cancel) = self.stream_cancel {
            cancel.store(true, Ordering::Relaxed);
        }
        self.stream_active = false;
        self.stream_log.push("Streaming stopped.".to_string());
    }

    fn poll_serial(&mut self) {
        if let Some(ref rx) = self.stream_rx {
            loop {
                match rx.try_recv() {
                    Ok(serial::SerialEvent::LineSent {
                        line,
                        line_number,
                        total,
                    }) => {
                        self.stream_progress = (line_number, total);
                        if !line.is_empty() && !line.starts_with(';') {
                            self.stream_log
                                .push(format!("[{}/{}] {}", line_number, total, line));
                        }
                    }
                    Ok(serial::SerialEvent::Error(err)) => {
                        self.stream_log.push(format!("Error: {}", err));
                        self.stream_active = false;
                    }
                    Ok(serial::SerialEvent::Complete) => {
                        self.stream_log.push("Streaming complete!".to_string());
                        self.stream_active = false;
                        self.state.status = "Streaming complete!".to_string();
                    }
                    Ok(serial::SerialEvent::Connected) => {
                        self.stream_log.push("Connected.".to_string());
                    }
                    Ok(serial::SerialEvent::Disconnected) => {
                        self.stream_log.push("Disconnected.".to_string());
                        self.stream_active = false;
                    }
                    Ok(serial::SerialEvent::Response(resp)) => {
                        if resp != "ok" {
                            self.stream_log.push(format!("<< {}", resp));
                        }
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.stream_active = false;
                        break;
                    }
                }
            }
        }
    }
}

fn short_filename(path: &str) -> &str {
    std::path::Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path)
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() > max_chars {
        let prefix: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{}…", prefix)
    } else {
        s.to_string()
    }
}

fn open_file_dialog(extension: &str) -> Option<String> {
    #[cfg(feature = "gui")]
    {
        use rfd::FileDialog;
        let mut dialog = FileDialog::new();
        match extension {
            "svg" => dialog = dialog.add_filter("SVG Files", &["svg"]),
            "png" => {
                dialog = dialog.add_filter("Image Files", &["png", "jpg", "jpeg", "bmp", "webp"])
            }
            "ttf" => dialog = dialog.add_filter("Font Files", &["ttf", "otf"]),
            "pcp" => dialog = dialog.add_filter("PlotterControll Project", &["pcp"]),
            _ => {}
        }
        dialog.pick_file().map(|p| p.to_string_lossy().to_string())
    }
    #[cfg(not(feature = "gui"))]
    {
        let _ = extension;
        None
    }
}

fn save_file_dialog(extension: &str, filter_name: &str) -> Option<String> {
    #[cfg(feature = "gui")]
    {
        use rfd::FileDialog;
        let mut dialog = FileDialog::new();
        if !extension.is_empty() {
            dialog = dialog.add_filter(filter_name, &[extension]);
        }
        dialog
            .save_file()
            .map(|p| p.to_string_lossy().to_string())
    }
    #[cfg(not(feature = "gui"))]
    {
        let _ = (extension, filter_name);
        None
    }
}
