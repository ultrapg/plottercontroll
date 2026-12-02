use crate::app::{AppState, InputType, SourceElement};
use crate::importers::png::{import_png, PngImportConfig, PngImportMode};
use crate::importers::svg::{import_svg, SvgImportConfig};
use crate::importers::text::TextImportConfig;
use crate::optimizer::{OptimizerAlgorithm, OptimizerScope};
use crate::serial;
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

#[derive(PartialEq, Clone, Copy)]
enum DragMode {
    Pan,
    Position,
}

#[derive(PartialEq, Clone, Copy)]
enum SidebarTab {
    Machine,
    Optimize,
    Printer,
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

    // Drag & selection state
    drag_mode: DragMode,
    drag_snapshotted: bool,
    slider_snapshotted: bool,
    editing_element_index: Option<usize>,
    selected_element: Option<usize>,

    // Embedded text editor
    text_editor: TextEditor,

    // PNG import dialog
    show_png_dialog: bool,
    png_dialog_config: PngImportConfig,
    pending_png_path: Option<String>,
    importing_png_path: Option<String>,
    png_importing: bool,
    png_import_rx: Option<Receiver<anyhow::Result<Vec<crate::geometry::PathData>>>>,
    png_import_handle: Option<JoinHandle<()>>,

    // SVG import dialog
    show_svg_dialog: bool,
    svg_dialog_config: SvgImportConfig,
    pending_svg_path: Option<String>,
    importing_svg_path: Option<String>,
    svg_importing: bool,
    svg_import_rx: Option<Receiver<anyhow::Result<Vec<crate::geometry::PathData>>>>,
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
            drag_mode: DragMode::Pan,
            drag_snapshotted: false,
            slider_snapshotted: false,
            editing_element_index: None,
            selected_element: None,
            text_editor: TextEditor::default(),
            show_png_dialog: false,
            png_dialog_config: PngImportConfig::default(),
            pending_png_path: None,
            importing_png_path: None,
            png_importing: false,
            png_import_rx: None,
            png_import_handle: None,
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

        if let Some(result) = self.text_editor.show(ctx) {
            if !result.is_empty() {
                self.dialog_text = result;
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

        // Left & right sidebars
        self.show_left_sidebar(ctx);
        self.show_right_sidebar(ctx);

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
            || self.text_editor.open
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
                // Include both artwork and bed if close, or focus tightly on artwork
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
            } else if lower.ends_with(".png") {
                self.open_png_import(&path_str);
                break;
            } else if lower.ends_with(".pcp") {
                self.open_project_path(&path_str);
                break;
            } else {
                self.error_message = format!(
                    "Unsupported file type: {}\nSupported formats: .svg, .png, .pcp",
                    path_str
                );
                self.show_error = true;
            }
        }
    }

    fn handle_keyboard_shortcuts(&mut self, ctx: &egui::Context) {
        if self.text_editor.open {
            return;
        }
        let esc = ctx.input(|i| i.key_pressed(Key::Escape));
        if esc {
            if self.show_error {
                self.show_error = false;
                return;
            }
            if self.show_feedrate_help {
                self.show_feedrate_help = false;
                return;
            }
            if self.show_svg_dialog {
                self.show_svg_dialog = false;
                self.pending_svg_path = None;
                return;
            }
            if self.show_png_dialog {
                self.show_png_dialog = false;
                self.pending_png_path = None;
                return;
            }
            if self.show_text_dialog {
                self.show_text_dialog = false;
                return;
            }
            self.selected_element = None;
            self.welcome_dismissed = true;
            return;
        }

        if self.has_modal_open() || ctx.wants_keyboard_input() {
            return;
        }

        let (ctrl, shift, key_z, key_y, key_o, key_s, key_e, key_f, key_0, key_b, key_m, key_v, key_del) =
            ctx.input(|i| {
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
                    i.key_pressed(Key::F),
                    i.key_pressed(Key::Num0),
                    i.key_pressed(Key::B),
                    i.key_pressed(Key::M),
                    i.key_pressed(Key::V),
                    i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
                )
            });

        if ctrl && shift && key_z || (ctrl && key_y) {
            if !self.state.redo_stack.is_empty() {
                self.state.redo();
            }
            return;
        }
        if ctrl && key_z {
            if !self.state.undo_stack.is_empty() {
                self.state.undo();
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
        if key_f || key_0 {
            self.needs_zoom_fit = true;
            return;
        }
        if key_b {
            self.needs_bed_fit = true;
            return;
        }
        if key_m || key_v {
            self.drag_mode = match self.drag_mode {
                DragMode::Pan => DragMode::Position,
                DragMode::Position => DragMode::Pan,
            };
            return;
        }
        if key_del {
            if let Some(idx) = self.selected_element {
                self.remove_element_at(idx);
            }
        }
    }

    fn open_svg_import(&mut self, path: &str) {
        self.pending_svg_path = Some(path.to_string());
        self.svg_dialog_config = self.state.svg_config.clone();
        self.show_svg_dialog = true;
    }

    fn open_png_import(&mut self, path: &str) {
        self.pending_png_path = Some(path.to_string());
        self.png_dialog_config = self.state.png_config.clone();
        self.show_png_dialog = true;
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

    fn show_png_import_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_png_dialog {
            return;
        }
        let filename = self
            .pending_png_path
            .as_deref()
            .map(short_filename)
            .unwrap_or("PNG");
        egui::Window::new(format!("Import PNG — {}", filename))
            .collapsible(false)
            .resizable(false)
            .min_width(360.0)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new("Configure how the raster image is traced into plotter paths:")
                        .color(theme::TEXT_MUTED)
                        .size(12.0),
                );
                ui.add_space(6.0);

                theme::card_frame().show(ui, |ui| {
                    egui::Grid::new("png_import_grid")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("Tracing Mode:");
                            let current_mode = self.png_dialog_config.mode.name();
                            egui::ComboBox::from_id_salt("png_mode")
                                .selected_text(current_mode)
                                .show_ui(ui, |ui| {
                                    for mode in PngImportMode::all() {
                                        if ui
                                            .selectable_label(
                                                self.png_dialog_config.mode == *mode,
                                                mode.name(),
                                            )
                                            .clicked()
                                        {
                                            self.png_dialog_config.mode = *mode;
                                        }
                                    }
                                });
                            ui.end_row();

                            match self.png_dialog_config.mode {
                                PngImportMode::EdgeDetection => {
                                    ui.label("Canny Low:");
                                    ui.add(
                                        egui::DragValue::new(&mut self.png_dialog_config.canny_low)
                                            .speed(1.0)
                                            .range(0.0..=100.0),
                                    );
                                    ui.end_row();

                                    ui.label("Canny High:");
                                    ui.add(
                                        egui::DragValue::new(&mut self.png_dialog_config.canny_high)
                                            .speed(1.0)
                                            .range(0.0..=100.0),
                                    );
                                    ui.end_row();
                                }
                                PngImportMode::Monochrome => {
                                    ui.label("Threshold:")
                                        .on_hover_text("0 = automatic Otsu threshold");
                                    let mut t = self.png_dialog_config.threshold_value as f64;
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            egui::DragValue::new(&mut t)
                                                .speed(1.0)
                                                .range(0.0..=255.0),
                                        );
                                        if self.png_dialog_config.threshold_value == 0 {
                                            ui.label(
                                                egui::RichText::new("Auto (Otsu)")
                                                    .size(11.0)
                                                    .color(theme::TEXT_MUTED),
                                            );
                                        }
                                    });
                                    self.png_dialog_config.threshold_value = t.round() as u8;
                                    ui.end_row();
                                }
                                PngImportMode::Centerlines => {
                                    ui.label("Details:");
                                    ui.label(
                                        egui::RichText::new("Binarizes & thins to single centerlines")
                                            .size(11.5)
                                            .color(theme::TEXT_MUTED),
                                    );
                                    ui.end_row();
                                }
                            }

                            ui.label("Simplify Tolerance:");
                            ui.add(
                                egui::DragValue::new(&mut self.png_dialog_config.simplify_epsilon)
                                    .speed(0.1)
                                    .range(0.1..=10.0)
                                    .suffix(" px"),
                            );
                            ui.end_row();

                            ui.label("Min Contour Length:");
                            ui.add(
                                egui::DragValue::new(&mut self.png_dialog_config.min_contour_len)
                                    .speed(1)
                                    .range(1..=200)
                                    .suffix(" pts"),
                            );
                            ui.end_row();

                            ui.label("Pixel Scale:");
                            ui.add(
                                egui::DragValue::new(&mut self.png_dialog_config.pixel_to_mm)
                                    .speed(0.01)
                                    .range(0.01..=10.0)
                                    .suffix(" mm/px"),
                            );
                            ui.end_row();
                        });

                    if self.png_dialog_config.mode != PngImportMode::Centerlines {
                        ui.add_space(4.0);
                        ui.checkbox(
                            &mut self.png_dialog_config.fill_enabled,
                            "Fill contours with hatch lines",
                        );
                        if self.png_dialog_config.fill_enabled {
                            ui.indent("png_fill_indent", |ui| {
                                ui.horizontal(|ui| {
                                    ui.label("Hatch spacing:");
                                    ui.add(
                                        egui::DragValue::new(
                                            &mut self.png_dialog_config.fill_spacing,
                                        )
                                        .speed(0.05)
                                        .range(0.1..=5.0)
                                        .suffix(" mm"),
                                    );
                                });
                            });
                        }
                    }
                });

                ui.add_space(10.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add(theme::primary_button("Import PNG")).clicked() {
                        if !self.state.paths.is_empty() {
                            self.state.save_snapshot();
                        }
                        self.state.png_config = self.png_dialog_config.clone();
                        let path = self.pending_png_path.take().unwrap_or_default();
                        self.importing_png_path = Some(path.clone());
                        let config = self.png_dialog_config.clone();
                        let (tx, rx) = mpsc::channel();
                        self.png_import_rx = Some(rx);
                        self.png_importing = true;
                        self.show_png_dialog = false;
                        let handle = std::thread::spawn(move || {
                            let result = import_png(&path, &config);
                            tx.send(result).ok();
                        });
                        self.png_import_handle = Some(handle);
                    }
                    if ui.button("Cancel").clicked() {
                        self.show_png_dialog = false;
                        self.pending_png_path = None;
                    }
                });
            });
    }

    fn show_png_progress_dialog(&mut self, ctx: &egui::Context) {
        if !self.png_importing {
            return;
        }
        egui::Window::new("Importing PNG")
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new());
                    ui.vertical(|ui| {
                        ui.label("Tracing PNG into vector paths...");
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
                    let idx = self.state.add_file_source(paths, &png_path, InputType::Png);
                    if idx != usize::MAX {
                        self.selected_element = Some(idx);
                    }
                    self.needs_zoom_fit = true;
                    self.png_importing = false;
                    self.png_import_rx = None;
                    self.png_import_handle = None;
                }
                Ok(Err(e)) => {
                    self.error_message = format!("PNG import failed: {}", e);
                    self.show_error = true;
                    self.png_importing = false;
                    self.png_import_rx = None;
                    self.png_import_handle = None;
                    self.importing_png_path = None;
                }
                Err(TryRecvError::Empty) => {}
                Err(TryRecvError::Disconnected) => {
                    self.error_message = String::from(
                        "PNG import thread crashed — image may be too large or corrupt.",
                    );
                    self.show_error = true;
                    self.png_importing = false;
                    self.png_import_rx = None;
                    self.png_import_handle = None;
                    self.importing_png_path = None;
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
                                        egui::DragValue::new(&mut self.svg_dialog_config.raster_dpi)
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
                                    egui::DragValue::new(&mut self.svg_dialog_config.fill_spacing)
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
                            self.text_editor.open_with(&self.dialog_text);
                        }
                    });
                    if self.dialog_text.is_empty() {
                        ui.label(
                            egui::RichText::new("No text entered yet — click \"Open Text Editor...\"")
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
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(can_redo, egui::Button::new("Redo  (Ctrl+Y)"))
                        .clicked()
                    {
                        self.state.redo();
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui
                        .add_enabled(!self.state.paths.is_empty(), egui::Button::new("Auto-Fit to Bed"))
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
                        .add_enabled(!self.state.paths.is_empty(), egui::Button::new("Optimize Paths"))
                        .clicked()
                    {
                        self.state.save_snapshot();
                        self.state.optimize_paths();
                        ui.close_menu();
                    }
                });

                ui.menu_button("Import", |ui| {
                    if ui.button("SVG File...").clicked() {
                        if let Some(path) = open_file_dialog("svg") {
                            self.open_svg_import(&path);
                        }
                        ui.close_menu();
                    }
                    if ui.button("PNG Image...").clicked() {
                        if let Some(path) = open_file_dialog("png") {
                            self.open_png_import(&path);
                        }
                        ui.close_menu();
                    }
                    if ui.button("Text Element...").clicked() {
                        self.open_add_text_dialog();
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
                    ui.checkbox(&mut self.show_travel_moves, "Show Travel Moves");
                    ui.checkbox(&mut self.show_console, "Show Serial Console");
                });

                ui.menu_button("Device", |ui| {
                    let names: Vec<String> = std::iter::once("Custom".to_string())
                        .chain(self.state.profiles.iter().map(|p| p.name.clone()))
                        .collect();
                    for n in &names {
                        let active = self.state.profile_name == *n;
                        let label = if active {
                            format!("✓ {}", n)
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
                    // Import quick buttons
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
                        .button("+ PNG")
                        .on_hover_text("Import & trace a PNG image")
                        .clicked()
                    {
                        if let Some(path) = open_file_dialog("png") {
                            self.open_png_import(&path);
                        }
                    }
                    if ui
                        .button("+ Text")
                        .on_hover_text("Add a text element")
                        .clicked()
                    {
                        self.open_add_text_dialog();
                    }

                    ui.separator();

                    // Segmented Pan / Move mode toggle
                    let pan_btn = egui::SelectableLabel::new(
                        self.drag_mode == DragMode::Pan,
                        "Pan",
                    );
                    if ui
                        .add(pan_btn)
                        .on_hover_text("Pan canvas on left-drag (M to toggle). Middle/right drag always pans.")
                        .clicked()
                    {
                        self.drag_mode = DragMode::Pan;
                    }
                    let move_btn = egui::SelectableLabel::new(
                        self.drag_mode == DragMode::Position,
                        "Move",
                    );
                    if ui
                        .add(move_btn)
                        .on_hover_text("Move selected element (or all elements) on left-drag (M to toggle)")
                        .clicked()
                    {
                        self.drag_mode = DragMode::Position;
                    }

                    ui.separator();

                    let can_undo = !self.state.undo_stack.is_empty();
                    let can_redo = !self.state.redo_stack.is_empty();
                    if ui
                        .add_enabled(can_undo, egui::Button::new("Undo"))
                        .on_hover_text("Undo (Ctrl+Z)")
                        .clicked()
                    {
                        self.state.undo();
                    }
                    if ui
                        .add_enabled(can_redo, egui::Button::new("Redo"))
                        .on_hover_text("Redo (Ctrl+Y)")
                        .clicked()
                    {
                        self.state.redo();
                    }

                    if ui
                        .add_enabled(!self.state.paths.is_empty(), egui::Button::new("Fit to Bed"))
                        .on_hover_text("Scale & center artwork to fit within the bed margins")
                        .clicked()
                    {
                        self.state.save_snapshot();
                        self.state.auto_fit();
                        self.needs_zoom_fit = true;
                    }

                    // Right-aligned primary actions & device badge
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if !self.stream_active {
                            let can_stream = !self.state.paths.is_empty();
                            if ui
                                .add_enabled(can_stream, theme::primary_button("Stream"))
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
                            if ui.add(theme::danger_button("Stop")).clicked() {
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

    fn show_left_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("sidebar")
            .resizable(true)
            .default_width(295.0)
            .min_width(250.0)
            .show(ctx, |ui| {
                // Segmented 3-tab header
                ui.add_space(4.0);
                ui.columns(3, |cols| {
                    if cols[0]
                        .selectable_label(self.sidebar_tab == SidebarTab::Machine, "Machine")
                        .clicked()
                    {
                        self.sidebar_tab = SidebarTab::Machine;
                    }
                    if cols[1]
                        .selectable_label(self.sidebar_tab == SidebarTab::Optimize, "Optimize")
                        .clicked()
                    {
                        self.sidebar_tab = SidebarTab::Optimize;
                    }
                    if cols[2]
                        .selectable_label(self.sidebar_tab == SidebarTab::Printer, "Printer")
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
            theme::section_title(ui, "Bed & Machine");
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
                });

            ui.add_space(4.0);
            changed |= ui
                .checkbox(&mut self.state.gcode_config.auto_home, "Auto-home on start (G28)")
                .on_hover_text("Home all axes before starting the plot")
                .changed();
            changed |= ui
                .checkbox(&mut self.state.gcode_config.y_axis_invert, "Invert Y axis")
                .on_hover_text("Flip Y direction for bed-slinger printers")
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
                        egui::RichText::new("Load artwork to see time & ink estimates.")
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
            ui.checkbox(&mut self.show_travel_moves, "Show pen-up travel moves on canvas");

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
                        egui::RichText::new("Load an SVG, PNG, or text element first.")
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    );
                }
                ui.add_space(4.0);
                if ui
                    .add_enabled(ready, theme::primary_button("Stream to Printer"))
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
                if ui.add(theme::danger_button("Stop Streaming")).clicked() {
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
            .default_width(275.0)
            .min_width(230.0)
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
                            if cols[1].button("+ PNG").clicked() {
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
                                    "Add an SVG, PNG, or text below — or drag & drop a file onto the canvas.",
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
                                ui.label(egui::RichText::new("●").color(elem_color).size(12.0));
                                theme::badge(ui, elem.short_type_badge(), elem_color);

                                let display_name = truncate_label(&elem.name(), 14);
                                let name_text = if elem.is_visible() {
                                    egui::RichText::new(display_name)
                                } else {
                                    egui::RichText::new(display_name).color(theme::TEXT_MUTED)
                                };
                                let full_tip = match elem {
                                    SourceElement::File(fs) => fs.filepath.clone(),
                                    SourceElement::Text(te) => te.content.clone(),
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
                                    let vis_icon = if elem.is_visible() { "●" } else { "○" };
                                    let vis_color = if elem.is_visible() {
                                        theme::SUCCESS
                                    } else {
                                        theme::TEXT_MUTED
                                    };
                                    if ui
                                        .add(egui::Button::new(
                                            egui::RichText::new(vis_icon).color(vis_color),
                                        ).small())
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
                                    if ui
                                        .add_enabled(i + 1 < count, egui::Button::new("▼").small())
                                        .on_hover_text("Move down")
                                        .clicked()
                                    {
                                        to_swap = Some((i, i + 1));
                                    }
                                    if ui
                                        .add_enabled(i > 0, egui::Button::new("▲").small())
                                        .on_hover_text("Move up")
                                        .clicked()
                                    {
                                        to_swap = Some((i - 1, i));
                                    }
                                });
                            });

                            // Selected element inspector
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
        match elem {
            SourceElement::File(ref fs) => {
                let mut scale = fs.scale;
                let mut offset_x = fs.path_offset.x;
                let mut offset_y = fs.path_offset.y;

                ui.horizontal(|ui| {
                    ui.label("Scale:");
                    let dv_resp = ui.add(
                        egui::DragValue::new(&mut scale)
                            .speed(0.02)
                            .range(0.01..=100.0)
                            .suffix("x"),
                    );
                    Self::handle_slider_undo(
                        &mut self.state,
                        &mut self.slider_snapshotted,
                        &dv_resp,
                        |s| s.set_file_scale(idx, scale),
                    );

                    ui.label(
                        egui::RichText::new(format!("{:.0}%", scale * 100.0))
                            .size(11.5)
                            .color(theme::TEXT_MUTED),
                    );
                    if ui.small_button("1x").on_hover_text("Reset scale to 100%").clicked()
                        && (fs.scale - 1.0).abs() > 0.001
                    {
                        self.state.save_snapshot();
                        self.state.set_file_scale(idx, 1.0);
                    }
                });

                let slider_resp = ui.add(
                    egui::Slider::new(&mut scale, 0.05..=20.0)
                        .logarithmic(true)
                        .show_value(false),
                );
                Self::handle_slider_undo(
                    &mut self.state,
                    &mut self.slider_snapshotted,
                    &slider_resp,
                    |s| s.set_file_scale(idx, scale),
                );

                ui.horizontal(|ui| {
                    ui.label("Offset:");
                    let rx = ui.add(
                        egui::DragValue::new(&mut offset_x)
                            .speed(0.5)
                            .prefix("X ")
                            .suffix("mm"),
                    );
                    Self::handle_slider_undo(
                        &mut self.state,
                        &mut self.slider_snapshotted,
                        &rx,
                        |s| s.set_element_offset(idx, offset_x, offset_y),
                    );
                    let ry = ui.add(
                        egui::DragValue::new(&mut offset_y)
                            .speed(0.5)
                            .prefix("Y ")
                            .suffix("mm"),
                    );
                    Self::handle_slider_undo(
                        &mut self.state,
                        &mut self.slider_snapshotted,
                        &ry,
                        |s| s.set_element_offset(idx, offset_x, offset_y),
                    );
                    if (fs.path_offset.x != 0.0 || fs.path_offset.y != 0.0)
                        && ui.small_button("0").on_hover_text("Reset offset").clicked()
                    {
                        self.state.save_snapshot();
                        self.state.reset_element_offset(idx);
                    }
                });

                ui.label(
                    egui::RichText::new(format!("{} paths", fs.paths.len()))
                        .size(11.0)
                        .color(theme::TEXT_MUTED),
                );
            }
            SourceElement::Text(ref te) => {
                let mut font_size = te.config.font_size;
                let mut offset_x = te.path_offset.x;
                let mut offset_y = te.path_offset.y;

                ui.horizontal(|ui| {
                    ui.label("Size:");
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
                    if ui.small_button("−").clicked() && te.config.font_size > 1.0 {
                        self.state.save_snapshot();
                        self.state
                            .set_text_font_size(idx, (te.config.font_size - 1.0).max(1.0));
                    }
                    if ui.small_button("+").clicked() && te.config.font_size < 500.0 {
                        self.state.save_snapshot();
                        self.state
                            .set_text_font_size(idx, (te.config.font_size + 1.0).min(500.0));
                    }
                });

                let slider_resp = ui.add(
                    egui::Slider::new(&mut font_size, 2.0..=100.0)
                        .show_value(false),
                );
                Self::handle_slider_undo(
                    &mut self.state,
                    &mut self.slider_snapshotted,
                    &slider_resp,
                    |s| s.set_text_font_size(idx, font_size),
                );

                ui.horizontal(|ui| {
                    ui.label("Offset:");
                    let rx = ui.add(
                        egui::DragValue::new(&mut offset_x)
                            .speed(0.5)
                            .prefix("X ")
                            .suffix("mm"),
                    );
                    Self::handle_slider_undo(
                        &mut self.state,
                        &mut self.slider_snapshotted,
                        &rx,
                        |s| s.set_element_offset(idx, offset_x, offset_y),
                    );
                    let ry = ui.add(
                        egui::DragValue::new(&mut offset_y)
                            .speed(0.5)
                            .prefix("Y ")
                            .suffix("mm"),
                    );
                    Self::handle_slider_undo(
                        &mut self.state,
                        &mut self.slider_snapshotted,
                        &ry,
                        |s| s.set_element_offset(idx, offset_x, offset_y),
                    );
                    if (te.path_offset.x != 0.0 || te.path_offset.y != 0.0)
                        && ui.small_button("0").on_hover_text("Reset offset").clicked()
                    {
                        self.state.save_snapshot();
                        self.state.reset_element_offset(idx);
                    }
                });

                if ui.button("Edit Text & Font...").clicked() {
                    self.dialog_text = te.content.clone();
                    self.dialog_font_size = te.config.font_size;
                    self.dialog_force_hershey = te.config.force_hershey;
                    self.dialog_fill_enabled = te.config.fill_enabled;
                    self.dialog_fill_spacing = te.config.fill_spacing;
                    self.dialog_font_path = te.config.font_path.clone().unwrap_or_default();
                    self.editing_element_index = Some(idx);
                    self.show_text_dialog = true;
                }
            }
        }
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
                            "Console ▼"
                        } else {
                            "Console ▲"
                        };
                        if ui.small_button(console_label).clicked() {
                            self.show_console = !self.show_console;
                        }

                        ui.separator();

                        let drag_hint = match self.drag_mode {
                            DragMode::Pan => "Drag: Pan".to_string(),
                            DragMode::Position => match self.selected_element {
                                Some(i) => format!("Drag: Move #{}", i + 1),
                                None => "Drag: Move All".to_string(),
                            },
                        };
                        ui.label(
                            egui::RichText::new(drag_hint)
                                .size(11.5)
                                .color(theme::TEXT_MUTED),
                        );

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

                if response.clicked() && self.state.source_elements.is_empty() {
                    self.welcome_dismissed = true;
                }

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

                // Canvas drag interaction (middle/right/Space+left always pan)
                let space_held = ctx.input(|i| i.key_down(Key::Space));
                let middle_or_right =
                    response.dragged_by(egui::PointerButton::Middle)
                        || response.dragged_by(egui::PointerButton::Secondary);
                let left_drag = response.dragged_by(egui::PointerButton::Primary);

                if middle_or_right || (left_drag && (space_held || self.drag_mode == DragMode::Pan))
                {
                    self.pan += response.drag_delta();
                    self.drag_snapshotted = false;
                } else if left_drag
                    && self.drag_mode == DragMode::Position
                    && !self.state.paths.is_empty()
                {
                    if !self.drag_snapshotted {
                        self.state.save_snapshot();
                        self.drag_snapshotted = true;
                    }
                    let d = response.drag_delta();
                    let z = self.zoom.max(0.05);
                    let dx = d.x as f64 / z;
                    let dy = -(d.y as f64 / z);
                    if let Some(idx) = self.selected_element {
                        self.state.move_element(idx, dx, dy);
                    } else {
                        self.state.move_all_elements(dx, dy);
                    }
                } else {
                    self.drag_snapshotted = false;
                }

                // Scroll wheel zoom anchored on cursor
                if response.hovered() {
                    ctx.input(|i| {
                        let scroll = i.raw_scroll_delta.y;
                        if scroll != 0.0 {
                            let old_zoom = self.zoom;
                            let factor_step = 1.0 + (scroll as f64) * 0.0012;
                            self.zoom = (self.zoom * factor_step.clamp(0.5, 2.0)).clamp(0.05, 50.0);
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

                // Draw plotter bed
                let bed_w = self.state.gcode_config.bed_width;
                let bed_h = self.state.gcode_config.bed_height;
                let bed_w_f = (bed_w * self.zoom) as f32;
                let bed_h_f = (bed_h * self.zoom) as f32;
                let bed_rect = Rect::from_min_size(
                    Pos2::new(origin.x, origin.y - bed_h_f),
                    Vec2::new(bed_w_f, bed_h_f),
                );

                // Subtle bed drop shadow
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
                            Stroke::new(if is_major { 1.0_f32 } else { 0.5_f32 }, if is_major { major_color } else { minor_color }),
                        );
                        x += 10.0;
                    }
                    let mut y = 10.0;
                    while y < bed_h {
                        let sy = origin.y - (y as f32) * zoom_f;
                        let is_major = (y as i32) % 50 == 0;
                        bed_painter.line_segment(
                            [Pos2::new(bed_rect.left(), sy), Pos2::new(bed_rect.right(), sy)],
                            Stroke::new(if is_major { 1.0_f32 } else { 0.5_f32 }, if is_major { major_color } else { minor_color }),
                        );
                        y += 10.0;
                    }
                }

                // Bed border (amber warning if paths extend out of bounds)
                let out_of_bed = self.state.is_out_of_bed();
                let bed_stroke = if out_of_bed {
                    Stroke::new(1.5_f32, theme::WARNING)
                } else {
                    Stroke::new(1.2_f32, theme::BORDER_BED)
                };
                painter.rect_stroke(bed_rect, Rounding::ZERO, bed_stroke);

                // Origin (0,0) axis ticks & bed dimension labels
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
                    let (start, count) = match elem {
                        SourceElement::File(fs) => (fs.path_start, fs.path_count),
                        SourceElement::Text(te) => (te.path_start, te.path_count),
                    };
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

                // Selected element bounding box highlight
                if let Some(sel) = self.selected_element {
                    if let Some(eb) = self.state.element_bbox(sel) {
                        let p_min = world_to_screen(eb.min_x, eb.max_y);
                        let p_max = world_to_screen(eb.max_x, eb.min_y);
                        let sel_rect = Rect::from_two_pos(p_min, p_max).expand(4.0);
                        let box_stroke = Stroke::new(1.2_f32, theme::element_color(sel));
                        let tl = sel_rect.left_top();
                        let tr = sel_rect.right_top();
                        let br = sel_rect.right_bottom();
                        let bl = sel_rect.left_bottom();
                        theme::draw_dashed_segment(&painter, tl, tr, box_stroke, 6.0, 4.0);
                        theme::draw_dashed_segment(&painter, tr, br, box_stroke, 6.0, 4.0);
                        theme::draw_dashed_segment(&painter, br, bl, box_stroke, 6.0, 4.0);
                        theme::draw_dashed_segment(&painter, bl, tl, box_stroke, 6.0, 4.0);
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
                        "Drop SVG, PNG, or .pcp project file to open",
                        egui::FontId::proportional(18.0),
                        Color32::WHITE,
                    );
                }

                // Empty state welcome overlay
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
                                            "Import artwork or add text to get started",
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
                                        if ui.button("Import PNG").clicked() {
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

                // Out-of-bed warning banner
                if out_of_bed {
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
            "png" => dialog = dialog.add_filter("PNG Images", &["png"]),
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
