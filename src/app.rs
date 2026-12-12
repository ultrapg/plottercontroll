use crate::estimator::{self, EstimateResult};
use crate::gcode_gen::{generate_gcode, GCodeConfig};
use crate::geometry::{BoundingBox, PathData, Point};
use crate::importers::png::{import_png, PngImportConfig};
use crate::importers::svg::{import_svg, SvgImportConfig};
use crate::importers::text::{text_to_paths, TextImportConfig};
use crate::optimizer;
use crate::path_ops::{clip_paths_to_rect, generate_angled_hatch, simplify_paths_rdp, HatchConfig};
use crate::profiles::{self, DeviceProfile};
use crate::shapes::{default_shape_name, generate_shape_paths, ShapeKind};

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub enum InputType {
    Svg,
    Png,
    Text,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct ElementExtras {
    pub scale_x: f64,
    pub scale_y: f64,
    pub aspect_locked: bool,
    pub rotation_deg: f64,
    pub flip_x: bool,
    pub flip_y: bool,
    pub locked: bool,
    pub custom_name: Option<String>,
    pub hatch: HatchConfig,
}

impl Default for ElementExtras {
    fn default() -> Self {
        ElementExtras {
            scale_x: 1.0,
            scale_y: 1.0,
            aspect_locked: true,
            rotation_deg: 0.0,
            flip_x: false,
            flip_y: false,
            locked: false,
            custom_name: None,
            hatch: HatchConfig::default(),
        }
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct FileSource {
    pub filepath: String,
    pub input_type: InputType,
    pub paths: Vec<PathData>,
    pub path_offset: Point,
    pub scale: f64,
    pub visible: bool,
    #[serde(default)]
    pub png_config: Option<PngImportConfig>,
    #[serde(default)]
    pub extras: ElementExtras,
    #[serde(skip)]
    pub path_start: usize,
    #[serde(skip)]
    pub path_count: usize,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct TextElement {
    pub content: String,
    pub config: TextImportConfig,
    pub path_offset: Point,
    pub visible: bool,
    #[serde(default)]
    pub extras: ElementExtras,
    #[serde(skip)]
    pub path_start: usize,
    #[serde(skip)]
    pub path_count: usize,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct ShapeElement {
    pub kind: ShapeKind,
    pub path_offset: Point,
    pub visible: bool,
    #[serde(default)]
    pub extras: ElementExtras,
    #[serde(skip)]
    pub path_start: usize,
    #[serde(skip)]
    pub path_count: usize,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct DrawingElement {
    pub name: String,
    pub paths: Vec<PathData>,
    pub path_offset: Point,
    pub visible: bool,
    #[serde(default)]
    pub extras: ElementExtras,
    #[serde(skip)]
    pub path_start: usize,
    #[serde(skip)]
    pub path_count: usize,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(tag = "type")]
pub enum SourceElement {
    #[serde(rename = "file")]
    File(FileSource),
    #[serde(rename = "text")]
    Text(TextElement),
    #[serde(rename = "shape")]
    Shape(ShapeElement),
    #[serde(rename = "drawing")]
    Drawing(DrawingElement),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BedAlign {
    Left,
    CenterH,
    Right,
    Top,
    CenterV,
    Bottom,
    CenterBoth,
}

impl SourceElement {
    pub fn is_visible(&self) -> bool {
        match self {
            SourceElement::File(fs) => fs.visible,
            SourceElement::Text(te) => te.visible,
            SourceElement::Shape(se) => se.visible,
            SourceElement::Drawing(de) => de.visible,
        }
    }

    pub fn is_locked(&self) -> bool {
        self.extras().locked
    }

    pub fn extras(&self) -> &ElementExtras {
        match self {
            SourceElement::File(fs) => &fs.extras,
            SourceElement::Text(te) => &te.extras,
            SourceElement::Shape(se) => &se.extras,
            SourceElement::Drawing(de) => &de.extras,
        }
    }

    pub fn extras_mut(&mut self) -> &mut ElementExtras {
        match self {
            SourceElement::File(fs) => &mut fs.extras,
            SourceElement::Text(te) => &mut te.extras,
            SourceElement::Shape(se) => &mut se.extras,
            SourceElement::Drawing(de) => &mut de.extras,
        }
    }

    pub fn path_offset(&self) -> Point {
        match self {
            SourceElement::File(fs) => fs.path_offset,
            SourceElement::Text(te) => te.path_offset,
            SourceElement::Shape(se) => se.path_offset,
            SourceElement::Drawing(de) => de.path_offset,
        }
    }

    pub fn path_offset_mut(&mut self) -> &mut Point {
        match self {
            SourceElement::File(fs) => &mut fs.path_offset,
            SourceElement::Text(te) => &mut te.path_offset,
            SourceElement::Shape(se) => &mut se.path_offset,
            SourceElement::Drawing(de) => &mut de.path_offset,
        }
    }

    pub fn path_range(&self) -> (usize, usize) {
        match self {
            SourceElement::File(fs) => (fs.path_start, fs.path_count),
            SourceElement::Text(te) => (te.path_start, te.path_count),
            SourceElement::Shape(se) => (se.path_start, se.path_count),
            SourceElement::Drawing(de) => (de.path_start, de.path_count),
        }
    }

    pub fn set_path_range(&mut self, start: usize, count: usize) {
        match self {
            SourceElement::File(fs) => {
                fs.path_start = start;
                fs.path_count = count;
            }
            SourceElement::Text(te) => {
                te.path_start = start;
                te.path_count = count;
            }
            SourceElement::Shape(se) => {
                se.path_start = start;
                se.path_count = count;
            }
            SourceElement::Drawing(de) => {
                de.path_start = start;
                de.path_count = count;
            }
        }
    }

    pub fn effective_scale(&self) -> (f64, f64) {
        let ex = self.extras();
        match self {
            SourceElement::File(fs) => (fs.scale * ex.scale_x, fs.scale * ex.scale_y),
            _ => (ex.scale_x, ex.scale_y),
        }
    }

    pub fn name(&self) -> String {
        if let Some(ref custom) = self.extras().custom_name {
            if !custom.trim().is_empty() {
                return custom.clone();
            }
        }
        match self {
            SourceElement::File(fs) => std::path::Path::new(&fs.filepath)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| fs.filepath.clone()),
            SourceElement::Text(te) => {
                if te.content.chars().count() > 14 {
                    let prefix: String = te.content.chars().take(14).collect();
                    format!("\"{}…\"", prefix)
                } else {
                    format!("\"{}\"", te.content)
                }
            }
            SourceElement::Shape(se) => default_shape_name(&se.kind),
            SourceElement::Drawing(de) => de.name.clone(),
        }
    }

    pub fn short_type_badge(&self) -> &'static str {
        match self {
            SourceElement::File(fs) => match fs.input_type {
                InputType::Svg => "SVG",
                InputType::Png => "PNG",
                InputType::Text => "TXT",
            },
            SourceElement::Text(_) => "TXT",
            SourceElement::Shape(_) => "SHP",
            SourceElement::Drawing(_) => "DRW",
        }
    }
}

pub struct AppState {
    pub paths: Vec<PathData>,
    pub source_elements: Vec<SourceElement>,
    pub bbox: BoundingBox,
    pub gcode_config: GCodeConfig,
    pub gcode: String,
    pub png_config: PngImportConfig,
    pub svg_config: SvgImportConfig,
    pub text_config: TextImportConfig,
    pub gcode_dirty: bool,
    pub error: Option<String>,
    pub status: String,
    pub position_offset: Point,
    pub undo_stack: Vec<StateSnapshot>,
    pub redo_stack: Vec<StateSnapshot>,
    pub dragging: bool,
    pub profiles: Vec<DeviceProfile>,
    pub profile_name: String,
    pub estimate: Option<EstimateResult>,
    pub estimate_dirty: bool,
}

#[derive(Clone)]
pub struct StateSnapshot {
    pub paths: Vec<PathData>,
    pub source_elements: Vec<SourceElement>,
    pub bbox: BoundingBox,
    pub position_offset: Point,
    pub status: String,
    pub gcode: String,
    pub gcode_dirty: bool,
}

const MAX_UNDO: usize = 50;

impl AppState {
    pub fn save_snapshot(&mut self) {
        self.undo_stack.push(StateSnapshot {
            paths: self.paths.clone(),
            source_elements: self.source_elements.clone(),
            bbox: self.bbox,
            position_offset: self.position_offset,
            status: self.status.clone(),
            gcode: self.gcode.clone(),
            gcode_dirty: self.gcode_dirty,
        });
        if self.undo_stack.len() > MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn undo(&mut self) {
        let Some(snap) = self.undo_stack.pop() else { return };
        self.redo_stack.push(StateSnapshot {
            paths: std::mem::take(&mut self.paths),
            source_elements: std::mem::take(&mut self.source_elements),
            bbox: self.bbox,
            position_offset: self.position_offset,
            status: self.status.clone(),
            gcode: std::mem::take(&mut self.gcode),
            gcode_dirty: self.gcode_dirty,
        });
        self.paths = snap.paths;
        self.source_elements = snap.source_elements;
        self.bbox = snap.bbox;
        self.position_offset = snap.position_offset;
        self.status = snap.status;
        self.gcode = snap.gcode;
        self.gcode_dirty = snap.gcode_dirty;
        self.estimate_dirty = true;
        self.dragging = false;
    }

    pub fn redo(&mut self) {
        let Some(snap) = self.redo_stack.pop() else { return };
        self.undo_stack.push(StateSnapshot {
            paths: std::mem::take(&mut self.paths),
            source_elements: std::mem::take(&mut self.source_elements),
            bbox: self.bbox,
            position_offset: self.position_offset,
            status: self.status.clone(),
            gcode: std::mem::take(&mut self.gcode),
            gcode_dirty: self.gcode_dirty,
        });
        self.paths = snap.paths;
        self.source_elements = snap.source_elements;
        self.bbox = snap.bbox;
        self.position_offset = snap.position_offset;
        self.status = snap.status;
        self.gcode = snap.gcode;
        self.gcode_dirty = snap.gcode_dirty;
        self.estimate_dirty = true;
        self.dragging = false;
    }
}

impl Default for AppState {
    fn default() -> Self {
        let profiles = profiles::builtin_profiles();
        let (gcode_config, profile_name) = if let Some(first) = profiles.first() {
            (first.config.clone(), first.name.clone())
        } else {
            (
                GCodeConfig::default(),
                profiles::default_profile_name().to_string(),
            )
        };
        AppState {
            paths: Vec::new(),
            source_elements: Vec::new(),
            bbox: BoundingBox::empty(),
            gcode_config,
            gcode: String::new(),
            png_config: PngImportConfig::default(),
            svg_config: SvgImportConfig::default(),
            text_config: TextImportConfig::default(),
            gcode_dirty: true,
            error: None,
            status: "Ready".to_string(),
            position_offset: Point::new(0.0, 0.0),
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            dragging: false,
            profiles,
            profile_name,
            estimate: None,
            estimate_dirty: true,
        }
    }
}

fn raw_element_paths(elem: &SourceElement) -> Vec<PathData> {
    match elem {
        SourceElement::File(fs) => {
            if (fs.scale - 1.0).abs() > 1e-9 {
                fs.paths
                    .iter()
                    .map(|p| {
                        let mut c = p.clone();
                        c.scale(fs.scale, fs.scale);
                        c
                    })
                    .collect()
            } else {
                fs.paths.clone()
            }
        }
        SourceElement::Text(te) => text_to_paths(&te.content, &te.config),
        SourceElement::Shape(se) => generate_shape_paths(&se.kind),
        SourceElement::Drawing(de) => de.paths.clone(),
    }
}

fn apply_transform_and_hatch(
    mut paths: Vec<PathData>,
    extras: &ElementExtras,
    offset: Point,
) -> Vec<PathData> {
    if paths.is_empty() {
        return paths;
    }
    let raw_bbox = BoundingBox::from_paths(&paths);
    let center = raw_bbox.center();
    let do_scale = (extras.scale_x - 1.0).abs() > 1e-6 || (extras.scale_y - 1.0).abs() > 1e-6;
    let do_flip = extras.flip_x || extras.flip_y;
    let do_rotate = extras.rotation_deg.abs() > 1e-6;
    let angle_rad = extras.rotation_deg.to_radians();
    let do_translate = offset.x != 0.0 || offset.y != 0.0;

    for p in &mut paths {
        if do_scale {
            p.scale_around(center, extras.scale_x, extras.scale_y);
        }
        if do_flip {
            p.flip_around(center, extras.flip_x, extras.flip_y);
        }
        if do_rotate {
            p.rotate_around(center, angle_rad);
        }
        if do_translate {
            p.translate(offset.x, offset.y);
        }
    }

    if extras.hatch.enabled && extras.hatch.spacing > 0.0 {
        let fill = generate_angled_hatch(&paths, &extras.hatch);
        paths.extend(fill);
    }

    paths
}

fn normalize_angle_deg(deg: f64) -> f64 {
    let mut a = deg % 360.0;
    if a > 180.0 {
        a -= 360.0;
    } else if a <= -180.0 {
        a += 360.0;
    }
    if a.abs() < 1e-6 {
        0.0
    } else {
        a
    }
}

impl AppState {
    pub fn rebuild_all_paths(&mut self) {
        self.paths.clear();
        for elem in &mut self.source_elements {
            if !elem.is_visible() {
                elem.set_path_range(0, 0);
                continue;
            }
            let raw = raw_element_paths(elem);
            if raw.is_empty() {
                elem.set_path_range(0, 0);
                continue;
            }
            let transformed = apply_transform_and_hatch(raw, elem.extras(), elem.path_offset());
            let start = self.paths.len();
            let count = transformed.len();
            self.paths.extend(transformed);
            elem.set_path_range(start, count);
        }
        self.bbox = BoundingBox::from_paths(&self.paths);
        self.gcode_dirty = true;
        self.estimate_dirty = true;
    }

    pub fn add_text(&mut self, text: &str, config: TextImportConfig) -> usize {
        let raw = text_to_paths(text, &config);
        if raw.is_empty() {
            self.error = Some("No paths generated from text".to_string());
            return usize::MAX;
        }
        let path_offset = if self.paths.is_empty() {
            Point::new(0.0, 0.0)
        } else {
            let current_bbox = self.bbox;
            let text_bbox = BoundingBox::from_paths(&raw);
            let gap = 3.0;
            Point::new(
                current_bbox.min_x - text_bbox.min_x,
                current_bbox.min_y - text_bbox.max_y - gap,
            )
        };
        let idx = self.source_elements.len();
        self.source_elements.push(SourceElement::Text(TextElement {
            content: text.to_string(),
            config,
            path_offset,
            visible: true,
            extras: ElementExtras::default(),
            path_start: 0,
            path_count: 0,
        }));
        self.rebuild_all_paths();
        self.status = format!("Added text '{}'", text);
        log::info!("Added text element {}: '{}'", idx, text);
        idx
    }

    pub fn edit_text(&mut self, idx: usize, text: &str, config: TextImportConfig) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            self.error = Some("Invalid element index".to_string());
            return;
        };
        match elem {
            SourceElement::Text(ref mut te) => {
                te.content = text.to_string();
                te.config = config;
            }
            _ => {
                self.error = Some("Element is not a text element".to_string());
                return;
            }
        }
        self.rebuild_all_paths();
        self.status = format!("Edited text element {}", idx);
        log::info!("Edited text element {}", idx);
    }

    pub fn add_shape(&mut self, kind: ShapeKind, center: Point) -> usize {
        let name = default_shape_name(&kind);
        let idx = self.source_elements.len();
        self.source_elements.push(SourceElement::Shape(ShapeElement {
            kind,
            path_offset: center,
            visible: true,
            extras: ElementExtras::default(),
            path_start: 0,
            path_count: 0,
        }));
        self.rebuild_all_paths();
        self.status = format!("Added {}", name);
        idx
    }

    pub fn update_shape(&mut self, idx: usize, kind: ShapeKind) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            return;
        };
        if elem.is_locked() {
            return;
        }
        if let SourceElement::Shape(ref mut se) = elem {
            se.kind = kind;
            self.rebuild_all_paths();
        }
    }

    pub fn add_drawing(&mut self, name: String, mut paths: Vec<PathData>) -> usize {
        if paths.is_empty() {
            return usize::MAX;
        }
        let bb = BoundingBox::from_paths(&paths);
        let center = bb.center();
        for p in &mut paths {
            p.translate(-center.x, -center.y);
        }
        let idx = self.source_elements.len();
        self.source_elements
            .push(SourceElement::Drawing(DrawingElement {
                name: name.clone(),
                paths,
                path_offset: center,
                visible: true,
                extras: ElementExtras::default(),
                path_start: 0,
                path_count: 0,
            }));
        self.rebuild_all_paths();
        self.status = format!("Added {}", name);
        idx
    }

    pub fn remove_element(&mut self, idx: usize) {
        if idx >= self.source_elements.len() {
            self.error = Some("Invalid element index".to_string());
            return;
        }
        self.source_elements.remove(idx);
        self.rebuild_all_paths();
        self.status = format!("Removed element {}", idx);
        log::info!("Removed element {}", idx);
    }

    pub fn move_element(&mut self, idx: usize, dx: f64, dy: f64) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            return;
        };
        if elem.is_locked() {
            return;
        }
        let offset = elem.path_offset_mut();
        offset.x += dx;
        offset.y += dy;
        let (start, count) = elem.path_range();
        for p in self.paths.iter_mut().skip(start).take(count) {
            p.translate(dx, dy);
        }
        self.bbox = BoundingBox::from_paths(&self.paths);
        self.gcode_dirty = true;
        self.estimate_dirty = true;
    }

    pub fn move_all_elements(&mut self, dx: f64, dy: f64) {
        let mut ranges = Vec::new();
        for elem in &mut self.source_elements {
            if !elem.is_visible() || elem.is_locked() {
                continue;
            }
            let offset = elem.path_offset_mut();
            offset.x += dx;
            offset.y += dy;
            ranges.push(elem.path_range());
        }
        for (start, count) in ranges {
            for p in self.paths.iter_mut().skip(start).take(count) {
                p.translate(dx, dy);
            }
        }
        self.bbox = BoundingBox::from_paths(&self.paths);
        self.gcode_dirty = true;
        self.estimate_dirty = true;
    }

    pub fn set_element_offset(&mut self, idx: usize, x: f64, y: f64) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            return;
        };
        if elem.is_locked() {
            return;
        }
        *elem.path_offset_mut() = Point::new(x, y);
        self.rebuild_all_paths();
    }

    pub fn reset_element_offset(&mut self, idx: usize) {
        self.set_element_offset(idx, 0.0, 0.0);
    }

    pub fn reset_all_offsets(&mut self) {
        self.position_offset = Point::new(0.0, 0.0);
        for elem in &mut self.source_elements {
            if !elem.is_locked() {
                *elem.path_offset_mut() = Point::new(0.0, 0.0);
            }
        }
        self.rebuild_all_paths();
    }

    pub fn set_element_scale(&mut self, idx: usize, sx: f64, sy: f64) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            return;
        };
        if elem.is_locked() {
            return;
        }
        let sx = sx.clamp(0.01, 100.0);
        let sy = sy.clamp(0.01, 100.0);
        if let SourceElement::File(ref mut fs) = elem {
            fs.scale = 1.0;
        }
        let ex = elem.extras_mut();
        ex.scale_x = sx;
        ex.scale_y = sy;
        self.rebuild_all_paths();
    }

    pub fn set_element_rotation(&mut self, idx: usize, deg: f64) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            return;
        };
        if elem.is_locked() {
            return;
        }
        elem.extras_mut().rotation_deg = normalize_angle_deg(deg);
        self.rebuild_all_paths();
    }

    pub fn toggle_element_flip(&mut self, idx: usize, flip_x: bool, flip_y: bool) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            return;
        };
        if elem.is_locked() {
            return;
        }
        let ex = elem.extras_mut();
        if flip_x {
            ex.flip_x = !ex.flip_x;
        }
        if flip_y {
            ex.flip_y = !ex.flip_y;
        }
        self.rebuild_all_paths();
    }

    pub fn set_element_locked(&mut self, idx: usize, locked: bool) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            return;
        };
        elem.extras_mut().locked = locked;
    }

    pub fn rename_element(&mut self, idx: usize, name: String) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            return;
        };
        let trimmed = name.trim().to_string();
        if trimmed.is_empty() {
            elem.extras_mut().custom_name = None;
        } else {
            if let SourceElement::Drawing(ref mut de) = elem {
                de.name = trimmed.clone();
            }
            elem.extras_mut().custom_name = Some(trimmed);
        }
    }

    pub fn set_element_hatch(&mut self, idx: usize, hatch: HatchConfig) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            return;
        };
        elem.extras_mut().hatch = hatch;
        self.rebuild_all_paths();
    }

    pub fn duplicate_element(&mut self, idx: usize, dx: f64, dy: f64) -> Option<usize> {
        let orig = self.source_elements.get(idx)?.clone();
        let mut copy = orig;
        copy.extras_mut().locked = false;
        let offset = copy.path_offset_mut();
        offset.x += dx;
        offset.y += dy;
        let new_idx = self.source_elements.len();
        self.source_elements.push(copy);
        self.rebuild_all_paths();
        self.status = format!("Duplicated element #{}", idx + 1);
        Some(new_idx)
    }

    pub fn array_duplicate_element(
        &mut self,
        idx: usize,
        rows: usize,
        cols: usize,
        gap_x: f64,
        gap_y: f64,
    ) -> usize {
        let Some(orig) = self.source_elements.get(idx).cloned() else {
            return 0;
        };
        let rows = rows.clamp(1, 20);
        let cols = cols.clamp(1, 20);
        let bb = self.element_bbox(idx).unwrap_or_else(BoundingBox::empty);
        let step_x = bb.width().max(1.0) + gap_x;
        let step_y = bb.height().max(1.0) + gap_y;

        let mut added = 0;
        for r in 0..rows {
            for c in 0..cols {
                if r == 0 && c == 0 {
                    continue;
                }
                let mut copy = orig.clone();
                copy.extras_mut().locked = false;
                let offset = copy.path_offset_mut();
                offset.x += (c as f64) * step_x;
                offset.y -= (r as f64) * step_y;
                self.source_elements.push(copy);
                added += 1;
            }
        }
        if added > 0 {
            self.rebuild_all_paths();
            self.status = format!("Created {}x{} array ({} copies)", cols, rows, added);
        }
        added
    }

    pub fn align_element_to_bed(&mut self, idx: usize, align: BedAlign, margin: f64) {
        let Some(elem) = self.source_elements.get(idx) else {
            return;
        };
        if elem.is_locked() {
            return;
        }
        let Some(bb) = self.element_bbox(idx) else {
            return;
        };
        let bed_w = self.gcode_config.bed_width;
        let bed_h = self.gcode_config.bed_height;

        let (dx, dy) = match align {
            BedAlign::Left => (margin - bb.min_x, 0.0),
            BedAlign::CenterH => (bed_w / 2.0 - bb.center().x, 0.0),
            BedAlign::Right => ((bed_w - margin) - bb.max_x, 0.0),
            BedAlign::Bottom => (0.0, margin - bb.min_y),
            BedAlign::CenterV => (0.0, bed_h / 2.0 - bb.center().y),
            BedAlign::Top => (0.0, (bed_h - margin) - bb.max_y),
            BedAlign::CenterBoth => (bed_w / 2.0 - bb.center().x, bed_h / 2.0 - bb.center().y),
        };
        self.move_element(idx, dx, dy);
        self.status = "Aligned element to bed".to_string();
    }

    pub fn simplify_element(&mut self, idx: usize, epsilon: f64) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            return;
        };
        if elem.is_locked() {
            return;
        }
        match elem {
            SourceElement::File(ref mut fs) => {
                let simplified = simplify_paths_rdp(&fs.paths, epsilon);
                if !simplified.is_empty() {
                    fs.paths = simplified;
                }
            }
            SourceElement::Drawing(ref mut de) => {
                let simplified = simplify_paths_rdp(&de.paths, epsilon);
                if !simplified.is_empty() {
                    de.paths = simplified;
                }
            }
            SourceElement::Shape(_) | SourceElement::Text(_) => {
                let raw = raw_element_paths(elem);
                let simplified = simplify_paths_rdp(&raw, epsilon);
                if !simplified.is_empty() {
                    let name = elem.name();
                    let offset = elem.path_offset();
                    let visible = elem.is_visible();
                    let extras = elem.extras().clone();
                    *elem = SourceElement::Drawing(DrawingElement {
                        name,
                        paths: simplified,
                        path_offset: offset,
                        visible,
                        extras,
                        path_start: 0,
                        path_count: 0,
                    });
                }
            }
        }
        self.rebuild_all_paths();
        self.status = format!("Simplified paths (tol {:.2} mm)", epsilon);
    }

    pub fn clip_element_to_bed(&mut self, idx: usize) {
        let Some(elem) = self.source_elements.get(idx) else {
            return;
        };
        if elem.is_locked() {
            return;
        }
        let raw = raw_element_paths(elem);
        if raw.is_empty() {
            return;
        }
        // Transform base geometry without hatch first, then clip, then allow hatch to re-generate
        let mut base_extras = elem.extras().clone();
        let saved_hatch = base_extras.hatch.clone();
        base_extras.hatch.enabled = false;
        let world_paths = apply_transform_and_hatch(raw, &base_extras, elem.path_offset());

        let clipped = clip_paths_to_rect(
            &world_paths,
            0.0,
            0.0,
            self.gcode_config.bed_width,
            self.gcode_config.bed_height,
        );
        if clipped.is_empty() {
            self.status = "Clipped result is empty (element lies outside bed)".to_string();
            return;
        }

        let new_bb = BoundingBox::from_paths(&clipped);
        let new_center = new_bb.center();
        let centered: Vec<PathData> = clipped
            .into_iter()
            .map(|mut p| {
                p.translate(-new_center.x, -new_center.y);
                p
            })
            .collect();

        let name = elem.name();
        let visible = elem.is_visible();
        let custom_name = elem.extras().custom_name.clone();
        let new_extras = ElementExtras {
            hatch: saved_hatch,
            custom_name,
            ..ElementExtras::default()
        };

        let elem_mut = &mut self.source_elements[idx];
        match elem_mut {
            SourceElement::File(ref mut fs) => {
                fs.paths = centered;
                fs.scale = 1.0;
                fs.path_offset = new_center;
                fs.extras = new_extras;
            }
            SourceElement::Drawing(ref mut de) => {
                de.paths = centered;
                de.path_offset = new_center;
                de.extras = new_extras;
            }
            SourceElement::Shape(_) | SourceElement::Text(_) => {
                *elem_mut = SourceElement::Drawing(DrawingElement {
                    name,
                    paths: centered,
                    path_offset: new_center,
                    visible,
                    extras: new_extras,
                    path_start: 0,
                    path_count: 0,
                });
            }
        }
        self.rebuild_all_paths();
        self.status = "Clipped element to bed bounds".to_string();
    }

    pub fn hit_test_element(&self, world_pt: Point, tolerance_mm: f64) -> Option<usize> {
        let tol = tolerance_mm.max(0.5);
        // Check from top (last drawn) to bottom (first drawn)
        for idx in (0..self.source_elements.len()).rev() {
            let elem = &self.source_elements[idx];
            if !elem.is_visible() {
                continue;
            }
            let (start, count) = elem.path_range();
            if count == 0 || start >= self.paths.len() {
                continue;
            }
            let end = (start + count).min(self.paths.len());
            for path in &self.paths[start..end] {
                if path.distance_to_point(world_pt) <= tol {
                    return Some(idx);
                }
            }
        }
        // Fallback: interior hit for closed shapes / elements
        for idx in (0..self.source_elements.len()).rev() {
            let elem = &self.source_elements[idx];
            if !elem.is_visible() {
                continue;
            }
            if let Some(bb) = self.element_bbox(idx) {
                if bb.contains_point(world_pt, tol * 0.5) {
                    return Some(idx);
                }
            }
        }
        None
    }

    pub fn element_bbox(&self, idx: usize) -> Option<BoundingBox> {
        let elem = self.source_elements.get(idx)?;
        let (start, count) = elem.path_range();
        if count == 0 || start >= self.paths.len() {
            return None;
        }
        let end = (start + count).min(self.paths.len());
        let slice = &self.paths[start..end];
        if slice.is_empty() {
            None
        } else {
            Some(BoundingBox::from_paths(slice))
        }
    }

    pub fn is_out_of_bed(&self) -> bool {
        if self.paths.is_empty() {
            return false;
        }
        self.bbox.min_x < -0.01
            || self.bbox.min_y < -0.01
            || self.bbox.max_x > self.gcode_config.bed_width + 0.01
            || self.bbox.max_y > self.gcode_config.bed_height + 0.01
    }

    pub fn set_text_font_size(&mut self, idx: usize, font_size: f64) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            return;
        };
        if elem.is_locked() {
            return;
        }
        match elem {
            SourceElement::Text(ref mut te) => {
                te.config.font_size = font_size.max(0.1).min(500.0);
            }
            _ => return,
        }
        self.rebuild_all_paths();
    }

    pub fn set_visible(&mut self, idx: usize, visible: bool) {
        let Some(elem) = self.source_elements.get_mut(idx) else {
            return;
        };
        match elem {
            SourceElement::File(ref mut fs) => fs.visible = visible,
            SourceElement::Text(ref mut te) => te.visible = visible,
            SourceElement::Shape(ref mut se) => se.visible = visible,
            SourceElement::Drawing(ref mut de) => de.visible = visible,
        }
        self.rebuild_all_paths();
    }

    pub fn swap_elements(&mut self, i: usize, j: usize) {
        if i >= self.source_elements.len() || j >= self.source_elements.len() {
            return;
        }
        self.source_elements.swap(i, j);
        self.rebuild_all_paths();
    }

    pub fn add_file_source(
        &mut self,
        paths: Vec<PathData>,
        filepath: &str,
        input_type: InputType,
    ) -> usize {
        if paths.is_empty() {
            self.error = Some("No paths in file source".to_string());
            return usize::MAX;
        }
        let idx = self.source_elements.len();
        self.source_elements.push(SourceElement::File(FileSource {
            filepath: filepath.to_string(),
            input_type,
            paths,
            path_offset: Point::new(0.0, 0.0),
            scale: 1.0,
            visible: true,
            png_config: None,
            extras: ElementExtras::default(),
            path_start: 0,
            path_count: 0,
        }));
        self.rebuild_all_paths();
        self.status = format!("Added file: {}", filepath);
        log::info!("Added file source {}: {}", idx, filepath);
        idx
    }

    pub fn add_png_source(
        &mut self,
        paths: Vec<PathData>,
        filepath: &str,
        config: PngImportConfig,
    ) -> usize {
        if paths.is_empty() {
            self.error = Some("No paths extracted from image".to_string());
            return usize::MAX;
        }
        let idx = self.source_elements.len();
        self.source_elements.push(SourceElement::File(FileSource {
            filepath: filepath.to_string(),
            input_type: InputType::Png,
            paths,
            path_offset: Point::new(0.0, 0.0),
            scale: 1.0,
            visible: true,
            png_config: Some(config),
            extras: ElementExtras::default(),
            path_start: 0,
            path_count: 0,
        }));
        self.rebuild_all_paths();
        self.status = format!("Added traced image: {}", filepath);
        log::info!("Added PNG source {}: {}", idx, filepath);
        idx
    }

    pub fn update_png_source(
        &mut self,
        idx: usize,
        paths: Vec<PathData>,
        filepath: &str,
        config: PngImportConfig,
    ) -> bool {
        if paths.is_empty() {
            self.error = Some("No paths extracted from image".to_string());
            return false;
        }
        let Some(SourceElement::File(ref mut fs)) = self.source_elements.get_mut(idx) else {
            return false;
        };
        fs.filepath = filepath.to_string();
        fs.paths = paths;
        fs.png_config = Some(config);
        self.rebuild_all_paths();
        self.status = format!("Updated traced image: {}", filepath);
        log::info!("Updated PNG source {}: {}", idx, filepath);
        true
    }

    pub fn apply_profile(&mut self, name: &str) {
        for p in &self.profiles {
            if p.name == name {
                self.gcode_config = p.config.clone();
                self.profile_name = p.name.clone();
                self.gcode_dirty = true;
                self.estimate_dirty = true;
                self.status = format!("Device profile: {}", name);
                return;
            }
        }
        if name == profiles::default_profile_name() {
            self.gcode_config = GCodeConfig::default();
            self.profile_name = profiles::default_profile_name().to_string();
            self.gcode_dirty = true;
            self.estimate_dirty = true;
            self.status = "Device profile: Custom".to_string();
        }
    }

    pub fn clear(&mut self) {
        self.paths.clear();
        self.source_elements.clear();
        self.bbox = BoundingBox::empty();
        self.gcode = String::new();
        self.gcode_dirty = true;
        self.estimate_dirty = true;
        self.estimate = None;
        self.error = None;
        self.status = "Cleared".to_string();
        self.position_offset = Point::new(0.0, 0.0);
        self.undo_stack.clear();
        self.redo_stack.clear();
        self.dragging = false;
    }

    pub fn auto_fit(&mut self) {
        if self.paths.is_empty() {
            return;
        }
        let margin = 5.0;
        let (scale, offset_x, offset_y) = self.bbox.fit_to(
            self.gcode_config.bed_width,
            self.gcode_config.bed_height,
            margin,
        );

        let elem_count = self.source_elements.len();
        if elem_count == 0 {
            for path in &mut self.paths {
                path.scale(scale, scale);
                path.translate(offset_x, offset_y);
            }
            self.bbox = BoundingBox::from_paths(&self.paths);
            self.gcode_dirty = true;
            self.estimate_dirty = true;
            self.status = format!(
                "Auto-fit: scale={:.3}, offset=({:.1}, {:.1})",
                scale, offset_x, offset_y
            );
            return;
        }

        for idx in 0..elem_count {
            if !self.source_elements[idx].is_visible() {
                continue;
            }
            let Some(old_bb) = self.element_bbox(idx) else {
                continue;
            };
            let old_center = old_bb.center();
            let new_center = Point::new(scale * old_center.x + offset_x, scale * old_center.y + offset_y);

            let raw = raw_element_paths(&self.source_elements[idx]);
            let raw_center = BoundingBox::from_paths(&raw).center();

            let elem = &mut self.source_elements[idx];
            if let SourceElement::File(ref mut fs) = elem {
                fs.extras.scale_x *= fs.scale * scale;
                fs.extras.scale_y *= fs.scale * scale;
                fs.scale = 1.0;
            } else {
                let ex = elem.extras_mut();
                ex.scale_x *= scale;
                ex.scale_y *= scale;
            }
            *elem.path_offset_mut() =
                Point::new(new_center.x - raw_center.x, new_center.y - raw_center.y);
        }

        self.position_offset = Point::new(0.0, 0.0);
        self.rebuild_all_paths();
        self.status = format!(
            "Auto-fit: scale={:.3}, offset=({:.1}, {:.1})",
            scale, offset_x, offset_y
        );
    }

    pub fn load_svg(&mut self, filepath: &str) -> anyhow::Result<()> {
        let paths = import_svg(filepath, &self.svg_config)?;
        if paths.is_empty() {
            anyhow::bail!("No paths found in SVG file");
        }
        self.source_elements.clear();
        self.add_file_source(paths, filepath, InputType::Svg);
        Ok(())
    }

    pub fn load_png(&mut self, filepath: &str) -> anyhow::Result<()> {
        let paths = import_png(filepath, &self.png_config)?;
        if paths.is_empty() {
            anyhow::bail!("No paths extracted from PNG image");
        }
        self.source_elements.clear();
        self.add_png_source(paths, filepath, self.png_config.clone());
        Ok(())
    }

    pub fn load_text(&mut self, text: &str, config: Option<TextImportConfig>) {
        let config = config.unwrap_or_default();
        self.source_elements.clear();
        self.add_text(text, config);
    }

    pub fn refresh_gcode(&mut self) {
        if self.gcode_dirty {
            if self.position_offset.x != 0.0 || self.position_offset.y != 0.0 {
                let offset = self.position_offset;
                let paths: Vec<PathData> = self
                    .paths
                    .iter()
                    .map(|p| {
                        let mut p = p.clone();
                        p.translate(offset.x, offset.y);
                        p
                    })
                    .collect();
                self.gcode = generate_gcode(&paths, &self.gcode_config);
            } else {
                self.gcode = generate_gcode(&self.paths, &self.gcode_config);
            }
            self.gcode_dirty = false;
        }
    }

    pub fn export_gcode(&mut self, filepath: &str) -> anyhow::Result<()> {
        self.refresh_gcode();
        std::fs::write(filepath, &self.gcode)?;
        self.status = format!("Exported G-code to {}", filepath);
        Ok(())
    }

    pub fn get_gcode(&mut self) -> &str {
        self.refresh_gcode();
        &self.gcode
    }

    pub fn path_count(&self) -> usize {
        self.paths.len()
    }

    pub fn point_count(&self) -> usize {
        self.paths.iter().map(|p| p.points.len()).sum()
    }

    pub fn estimated_length(&self) -> f64 {
        self.paths
            .iter()
            .map(|p| {
                if p.points.len() < 2 {
                    return 0.0;
                }
                let seg_sum: f64 = p.points.windows(2).map(|w| w[0].distance_to(w[1])).sum();
                if p.closed && p.points.len() > 2 {
                    let d = p.points[0].distance_to(p.points[p.points.len() - 1]);
                    if d > 0.01 {
                        return seg_sum + d;
                    }
                }
                seg_sum
            })
            .sum()
    }

    pub fn optimize_paths(&mut self) {
        let ranges: Vec<(usize, usize)> = self
            .source_elements
            .iter()
            .map(|e| e.path_range())
            .collect();

        let (new_paths, new_ranges) = optimizer::optimize_path_order(
            &self.paths,
            &self.gcode_config.optimizer_config,
            &ranges,
        );

        self.paths = new_paths;
        for (i, elem) in self.source_elements.iter_mut().enumerate() {
            if i < new_ranges.len() {
                let (start, count) = new_ranges[i];
                elem.set_path_range(start, count);
            }
        }
        self.bbox = BoundingBox::from_paths(&self.paths);
        self.gcode_dirty = true;
        self.estimate_dirty = true;
        self.status = format!("Optimized {} paths", self.paths.len());
    }

    pub fn refresh_estimate(&mut self) {
        if self.estimate_dirty {
            self.estimate = Some(estimator::estimate(&self.paths, &self.gcode_config));
            self.estimate_dirty = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_add_shape_transform_and_align() {
        let mut state = AppState::default();
        let idx = state.add_shape(
            ShapeKind::Rectangle {
                width: 40.0,
                height: 20.0,
                corner_radius: 0.0,
            },
            Point::new(50.0, 50.0),
        );
        assert_eq!(idx, 0);
        let bb = state.element_bbox(0).unwrap();
        assert!((bb.width() - 40.0).abs() < 1e-6);
        assert!((bb.height() - 20.0).abs() < 1e-6);
        assert!((bb.center().x - 50.0).abs() < 1e-6);

        // Rotate 90 degrees swaps width & height
        state.set_element_rotation(0, 90.0);
        let bb_rot = state.element_bbox(0).unwrap();
        assert!((bb_rot.width() - 20.0).abs() < 1e-6);
        assert!((bb_rot.height() - 40.0).abs() < 1e-6);

        // Align center to bed
        state.align_element_to_bed(0, BedAlign::CenterBoth, 5.0);
        let bb_cen = state.element_bbox(0).unwrap();
        assert!((bb_cen.center().x - state.gcode_config.bed_width / 2.0).abs() < 1e-6);
        assert!((bb_cen.center().y - state.gcode_config.bed_height / 2.0).abs() < 1e-6);
    }

    #[test]
    fn test_duplicate_array_and_lock() {
        let mut state = AppState::default();
        let idx = state.add_shape(
            ShapeKind::Ellipse {
                rx: 10.0,
                ry: 10.0,
                segments: 16,
            },
            Point::new(30.0, 100.0),
        );
        let dup = state.duplicate_element(idx, 25.0, 0.0).unwrap();
        assert_eq!(state.source_elements.len(), 2);
        let bb_dup = state.element_bbox(dup).unwrap();
        assert!((bb_dup.center().x - 55.0).abs() < 1e-6);

        // Lock element 0 and verify movement/scale are blocked
        state.set_element_locked(0, true);
        state.move_element(0, 10.0, 10.0);
        state.set_element_scale(0, 2.0, 2.0);
        let bb0 = state.element_bbox(0).unwrap();
        assert!((bb0.center().x - 30.0).abs() < 1e-6);
        assert!((bb0.width() - 20.0).abs() < 1e-6);

        // move_all_elements moves unlocked element 1 while leaving locked element 0 untouched
        state.move_all_elements(5.0, -5.0);
        let bb0_after = state.element_bbox(0).unwrap();
        let bb1_after = state.element_bbox(1).unwrap();
        assert!((bb0_after.center().x - 30.0).abs() < 1e-6);
        assert!((bb1_after.center().x - 60.0).abs() < 1e-6);
        assert!((bb1_after.center().y - 95.0).abs() < 1e-6);

        // Array duplicate element 1 (2x3 -> 5 new copies)
        let added = state.array_duplicate_element(1, 2, 3, 5.0, 5.0);
        assert_eq!(added, 5);
        assert_eq!(state.source_elements.len(), 7);
    }

    #[test]
    fn test_hit_test_and_clip_to_bed() {
        let mut state = AppState::default();
        state.gcode_config.bed_width = 100.0;
        state.gcode_config.bed_height = 100.0;
        let idx = state.add_shape(
            ShapeKind::Rectangle {
                width: 40.0,
                height: 20.0,
                corner_radius: 0.0,
            },
            Point::new(100.0, 50.0), // half extends outside right edge [80..120]
        );
        assert_eq!(state.hit_test_element(Point::new(90.0, 50.0), 2.0), Some(idx));
        assert_eq!(state.hit_test_element(Point::new(10.0, 10.0), 2.0), None);
        assert!(state.is_out_of_bed());

        state.clip_element_to_bed(idx);
        assert!(!state.is_out_of_bed());
        let clipped_bb = state.element_bbox(idx).unwrap();
        assert!((clipped_bb.min_x - 80.0).abs() < 1e-6);
        assert!((clipped_bb.max_x - 100.0).abs() < 1e-6);
    }

    #[test]
    fn test_v1_source_element_deserialization_compat() {
        let v1_json = r#"{
            "type": "file",
            "filepath": "test.svg",
            "input_type": "Svg",
            "paths": [{"points": [{"x": 0.0, "y": 0.0}, {"x": 10.0, "y": 10.0}], "closed": false}],
            "path_offset": {"x": 5.0, "y": 5.0},
            "scale": 1.5,
            "visible": true
        }"#;
        let elem: SourceElement = serde_json::from_str(v1_json).unwrap();
        assert!(elem.is_visible());
        assert!(!elem.is_locked());
        assert!((elem.extras().scale_x - 1.0).abs() < 1e-9);
    }
}
