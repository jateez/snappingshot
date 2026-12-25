//! The editing model: selection, annotations, history and the input cursor.
//!
//! Pure state, no GPUI. Every coordinate is in image pixels (see [`crate::geometry`]).
//! `scale` (image pixels per logical pixel) is used only to size UI-relative quantities such
//! as stroke widths and keyboard step distances.

use crate::{
    geometry::{Pt, Rect, bounds_of, constrain_square, dist_to_segment, snap_angle},
    mask::Hole,
    vim::Motion,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    /// Choose the capture area (how depends on [`SnipMode`]).
    Select,
    Rect,
    Ellipse,
    Arrow,
    Line,
    Pen,
    Highlighter,
    Text,
    Sticker,
    BlackBar,
    WhiteBar,
    Blur,
    Eraser,
    /// Pick a colour from the screenshot.
    Picker,
}

impl Tool {
    pub const ALL: [Tool; 14] = [
        Tool::Select,
        Tool::Rect,
        Tool::Ellipse,
        Tool::Arrow,
        Tool::Pen,
        Tool::Text,
        Tool::BlackBar,
        Tool::Blur,
        Tool::Line,
        Tool::Highlighter,
        Tool::Sticker,
        Tool::WhiteBar,
        Tool::Eraser,
        Tool::Picker,
    ];

    /// Shown in the toolbar; the rest live in the "More" menu.
    pub fn is_everyday(self) -> bool {
        matches!(
            self,
            Tool::Select
                | Tool::Rect
                | Tool::Ellipse
                | Tool::Arrow
                | Tool::Pen
                | Tool::Text
                | Tool::BlackBar
                | Tool::Blur
        )
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select area",
            Tool::Rect => "Box",
            Tool::Ellipse => "Circle",
            Tool::Arrow => "Arrow",
            Tool::Line => "Line (shift: 15° steps)",
            Tool::Pen => "Pen",
            Tool::Highlighter => "Highlighter",
            Tool::Text => "Text",
            Tool::Sticker => "Sticker",
            Tool::BlackBar => "Black bar",
            Tool::WhiteBar => "White bar",
            Tool::Blur => "Blur",
            Tool::Eraser => "Eraser",
            Tool::Picker => "Colour picker",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Tool::Select => "s",
            Tool::Rect => "r",
            Tool::Ellipse => "c",
            Tool::Arrow => "a",
            Tool::Line => "A",
            Tool::Pen => "p",
            Tool::Highlighter => "P",
            Tool::Text => "i",
            Tool::Sticker => "n",
            Tool::BlackBar => "x",
            Tool::WhiteBar => "X",
            Tool::Blur => "z",
            Tool::Eraser => "E",
            Tool::Picker => "C",
        }
    }

    fn is_freehand(self) -> bool {
        matches!(self, Tool::Pen | Tool::Highlighter)
    }
}

/// How the Select tool picks the capture area.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SnipMode {
    /// Drag a rectangle.
    #[default]
    Region,
    /// Draw any outline; everything outside it becomes transparent.
    Freeform,
    /// Click (or `space`) the window under the pointer; dragging still draws a region.
    Window,
    /// The whole monitor.
    Screen,
}

impl SnipMode {
    pub const ALL: [SnipMode; 4] =
        [SnipMode::Region, SnipMode::Freeform, SnipMode::Window, SnipMode::Screen];

    pub fn label(self) -> &'static str {
        match self {
            SnipMode::Region => "Region",
            SnipMode::Freeform => "Freeform",
            SnipMode::Window => "Window",
            SnipMode::Screen => "Full screen",
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            SnipMode::Region => "region",
            SnipMode::Freeform => "freeform",
            SnipMode::Window => "window",
            SnipMode::Screen => "screen",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == s)
    }

    pub fn next(self) -> Self {
        let i = Self::ALL.iter().position(|m| *m == self).unwrap_or(0);
        Self::ALL[(i + 1) % Self::ALL.len()]
    }
}

/// The swatches, as `0xRRGGBB`. A picked colour is used as-is and need not be one of these.
pub const PALETTE: [(u32, &str); 6] = [
    (0xE5_2B_2B, "Red"),
    (0xFF_C4_00, "Yellow"),
    (0x2E_B8_5C, "Green"),
    (0x2F_7B_F5, "Blue"),
    (0x11_11_11, "Black"),
    (0xFF_FF_FF, "White"),
];

/// Fill opacities for boxes and circles (`F` cycles).
pub const FILLS: [f32; 4] = [0.0, 0.25, 0.5, 1.0];

/// Stickers (`n` again cycles the next one).
pub const STICKERS: [&str; 10] = ["👍", "✅", "❌", "⭐", "❤️", "⚠️", "👉", "❓", "🔥", "😀"];

#[derive(Clone, Debug, PartialEq)]
pub enum Mark {
    Rect { rect: Rect, fill: f32 },
    Ellipse { rect: Rect, fill: f32 },
    Line { from: Pt, to: Pt, arrow: bool },
    Pen { points: Vec<Pt>, highlighter: bool },
    Text { at: Pt, text: String, size: f32 },
    Sticker { center: Pt, emoji: &'static str, size: f32 },
    Bar { rect: Rect },
    Blur { rect: Rect },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shape {
    /// Unique within a session; keys the rendered sprite.
    pub id: u64,
    pub mark: Mark,
    /// `0xRRGGBB`
    pub rgb: u32,
    /// Outline width in image pixels.
    pub stroke: f32,
    pub shadow: bool,
    /// Added by automatic redaction (so it can be removed as a group).
    pub auto: bool,
}

impl Shape {
    pub fn hole(&self) -> Option<Hole> {
        match self.mark {
            Mark::Rect { rect, .. } => Some(Hole::Rect(rect)),
            Mark::Ellipse { rect, .. } => Some(Hole::Ellipse(rect)),
            _ => None,
        }
    }

    /// Redactions are part of the picture: drawn under the spotlight dim, not over it.
    pub fn is_redaction(&self) -> bool {
        matches!(self.mark, Mark::Bar { .. } | Mark::Blur { .. })
    }

    /// Whether `p` touches the shape. `extent` is the rendered sprite's rectangle, used for
    /// shapes whose exact outline isn't known to the model (text, stickers).
    pub fn hit(&self, p: Pt, extent: Rect, tolerance: f32) -> bool {
        let reach = self.stroke * 0.5 + tolerance;
        match &self.mark {
            Mark::Line { from, to, .. } => dist_to_segment(p, *from, *to) <= reach,
            Mark::Pen { points, highlighter } => {
                let reach = if *highlighter { reach * 2.0 } else { reach };
                match points.as_slice() {
                    [only] => p.dist(*only) <= reach,
                    pts => pts.windows(2).any(|w| dist_to_segment(p, w[0], w[1]) <= reach),
                }
            }
            Mark::Rect { rect, fill } if *fill == 0.0 => {
                // Outline only: hit near the edge, not in the middle.
                let outer = rect.inflate(reach);
                let inner = rect.inflate(-reach);
                outer.contains(p) && (inner.is_empty() || !inner.contains(p))
            }
            Mark::Ellipse { rect, fill } if *fill == 0.0 => {
                // Outline only: test against the true ellipse ring, not its bounding box.
                let cx = (rect.x0 + rect.x1) * 0.5;
                let cy = (rect.y0 + rect.y1) * 0.5;
                let rx = rect.width() * 0.5;
                let ry = rect.height() * 0.5;
                let (dx, dy) = (p.x - cx, p.y - cy);
                let out_rx = (rx + reach).max(1.0);
                let out_ry = (ry + reach).max(1.0);
                let in_outer = (dx / out_rx).powi(2) + (dy / out_ry).powi(2) <= 1.0;
                if !in_outer {
                    return false;
                }
                let in_rx = rx - reach;
                let in_ry = ry - reach;
                if in_rx <= 0.0 || in_ry <= 0.0 {
                    true
                } else {
                    (dx / in_rx).powi(2) + (dy / in_ry).powi(2) >= 1.0
                }
            }
            _ => extent.inflate(tolerance).contains(p),
        }
    }
}

/// A shape (or selection) being drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Draft {
    pub tool: Tool,
    pub anchor: Pt,
    pub head: Pt,
    /// Shift held: squares/circles, 15° lines.
    pub constrain: bool,
    /// Freehand points (pen, highlighter, freeform selection).
    pub points: Vec<Pt>,
}

impl Draft {
    pub fn head(&self) -> Pt {
        if !self.constrain {
            return self.head;
        }
        match self.tool {
            Tool::Line | Tool::Arrow => snap_angle(self.anchor, self.head),
            _ => constrain_square(self.anchor, self.head),
        }
    }

    pub fn rect(&self) -> Rect {
        if self.points.len() > 1 {
            return bounds_of(&self.points);
        }
        Rect::from_corners(self.anchor, self.head())
    }
}

/// Text being typed, before it becomes a shape.
#[derive(Clone, Debug, PartialEq)]
pub struct TextDraft {
    pub at: Pt,
    pub text: String,
}

/// A selection edge or corner being dragged to adjust (crop) the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Handle {
    /// -1 = left/top edge, 0 = unchanged, 1 = right/bottom edge.
    pub dx: i8,
    pub dy: i8,
}

/// What to render into the final image.
#[derive(Clone, Debug)]
pub struct Composition {
    pub crop: Rect,
    pub shapes: Vec<Shape>,
    pub focus: bool,
    /// Freeform outline; pixels outside it become transparent.
    pub lasso: Option<Vec<Pt>>,
}

impl Composition {
    pub fn holes(&self) -> Vec<Hole> {
        if !self.focus {
            return Vec::new();
        }
        self.shapes.iter().filter_map(Shape::hole).collect()
    }
}

/// One undoable change to the shape list.
#[derive(Clone, Debug)]
enum Edit {
    /// Shapes now at these (ascending) indices were inserted.
    Inserted(Vec<usize>),
    /// These shapes were removed from these (ascending) indices.
    Removed(Vec<(usize, Shape)>),
}

/// Logical-pixel distances for keyboard motions.
const STEP: f32 = 1.0;
const FAST_STEP: f32 = 10.0;
const BIG_STEP: f32 = 50.0;
const DEFAULT_STROKE: f32 = 3.0;
const MAX_STROKE: f32 = 16.0;
/// Drafts smaller than this (logical px) are treated as accidental clicks.
const MIN_SIZE: f32 = 3.0;
/// How close (logical px) the pointer must be to a selection edge to grab it.
const HANDLE_REACH: f32 = 6.0;

#[derive(Debug)]
pub struct Editor {
    pub bounds: Rect,
    pub scale: f32,
    pub selection: Option<Rect>,
    /// Freeform outline of the selection, if it was drawn in freeform mode.
    pub lasso: Option<Vec<Pt>>,
    pub shapes: Vec<Shape>,
    undo: Vec<Edit>,
    redo: Vec<Edit>,
    next_id: u64,
    pub tool: Tool,
    /// The drawing tool to return to after a selection is made.
    last_draw_tool: Tool,
    pub color: u32,
    pub fill: usize,
    pub shadow: bool,
    pub sticker: usize,
    pub focus: bool,
    /// Outline width in logical pixels.
    pub stroke: f32,
    pub cursor: Pt,
    /// Whether the keyboard cursor should be shown (hidden again on mouse movement).
    pub keyboard_active: bool,
    pub draft: Option<Draft>,
    pub text: Option<TextDraft>,
    pub resizing: Option<Handle>,
    pub mode: SnipMode,
    /// Window rects for [`SnipMode::Window`], topmost first.
    windows: Vec<Rect>,
}

impl Editor {
    pub fn new(width: f32, height: f32, scale: f32) -> Self {
        let bounds = Rect::from_size(width, height);
        Self {
            bounds,
            scale: scale.max(0.1),
            selection: None,
            lasso: None,
            shapes: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            next_id: 1,
            tool: Tool::Select,
            last_draw_tool: Tool::Rect,
            color: PALETTE[0].0,
            fill: 0,
            shadow: false,
            sticker: 0,
            focus: true,
            stroke: DEFAULT_STROKE,
            cursor: bounds.center(),
            keyboard_active: false,
            draft: None,
            text: None,
            resizing: None,
            mode: SnipMode::Region,
            windows: Vec::new(),
        }
    }

    pub fn with_windows(mut self, windows: Vec<Rect>) -> Self {
        self.windows = windows;
        self
    }

    /// The region that will be exported: the selection, or the whole screen.
    pub fn canvas(&self) -> Rect {
        self.selection.unwrap_or(self.bounds)
    }

    /// The selection as it currently looks, including a selection being drawn and, in window
    /// mode, the window that a click would pick.
    pub fn visible_selection(&self) -> Option<Rect> {
        match &self.draft {
            Some(d) if d.tool == Tool::Select && !self.is_click(d) => {
                Some(d.rect().intersect(&self.bounds))
            }
            _ => self.window_preview().or(self.selection),
        }
    }

    /// The topmost window under `p`.
    pub fn window_at(&self, p: Pt) -> Option<Rect> {
        self.windows.iter().copied().find(|w| w.contains(p))
    }

    /// The window a click would pick right now, while choosing in window mode.
    pub fn window_preview(&self) -> Option<Rect> {
        let choosing = self.tool == Tool::Select && self.mode == SnipMode::Window;
        if !choosing || self.draft.as_ref().is_some_and(|d| !self.is_click(d)) {
            return None;
        }
        self.window_at(self.cursor)
    }

    /// Switches mode. Full screen selects everything at once; the others go back to choosing.
    pub fn set_mode(&mut self, mode: SnipMode) {
        self.commit_text();
        self.mode = mode;
        match mode {
            SnipMode::Screen => self.select_all(),
            SnipMode::Region | SnipMode::Freeform | SnipMode::Window => {
                self.draft = None;
                self.lasso = None;
                if self.selection == Some(self.bounds) {
                    self.selection = None;
                }
                self.tool = Tool::Select;
            }
        }
    }

    fn is_click(&self, d: &Draft) -> bool {
        let r = d.rect();
        let min = MIN_SIZE * self.scale;
        r.width() < min && r.height() < min
    }

    pub fn set_tool(&mut self, tool: Tool) {
        self.draft = None;
        self.commit_text();
        // Pressing the sticker tool again moves on to the next sticker.
        if tool == Tool::Sticker && self.tool == Tool::Sticker {
            self.sticker = (self.sticker + 1) % STICKERS.len();
        }
        self.tool = tool;
        if !matches!(tool, Tool::Select | Tool::Eraser | Tool::Picker) {
            self.last_draw_tool = tool;
        }
    }

    pub fn set_color(&mut self, rgb: u32) {
        self.color = rgb;
        if self.text.is_some() {
            return; // recolours the text being typed
        }
        // Choosing a colour implies you want to draw with it.
        if matches!(
            self.tool,
            Tool::Select
                | Tool::BlackBar
                | Tool::WhiteBar
                | Tool::Blur
                | Tool::Eraser
                | Tool::Picker
        ) {
            let tool = match self.last_draw_tool {
                Tool::BlackBar | Tool::WhiteBar | Tool::Blur | Tool::Sticker => Tool::Rect,
                t => t,
            };
            self.set_tool(tool);
        }
    }

    pub fn cycle_color(&mut self) {
        let i = PALETTE.iter().position(|(c, _)| *c == self.color).map_or(0, |i| i + 1);
        self.set_color(PALETTE[i % PALETTE.len()].0);
    }

    pub fn cycle_fill(&mut self) {
        self.fill = (self.fill + 1) % FILLS.len();
    }

    pub fn adjust_stroke(&mut self, delta: f32) {
        self.stroke = (self.stroke + delta).clamp(1.0, MAX_STROKE);
    }

    /// Text height in image pixels for the current stroke setting.
    pub fn text_size(&self) -> f32 {
        (8.0 + 4.0 * self.stroke) * self.scale
    }

    pub fn sticker_size(&self) -> f32 {
        (16.0 + 8.0 * self.stroke) * self.scale
    }

    // ---- shapes and history ----------------------------------------------------------------

    fn new_shape(&mut self, mark: Mark) -> Shape {
        let id = self.next_id;
        self.next_id += 1;
        let rgb = match mark {
            Mark::Bar { .. } if self.tool == Tool::WhiteBar => 0xFF_FF_FF,
            Mark::Bar { .. } => 0x00_00_00,
            _ => self.color,
        };
        Shape { id, mark, rgb, stroke: self.stroke * self.scale, shadow: self.shadow, auto: false }
    }

    /// Adds shapes as one undo step.
    pub fn add(&mut self, shapes: Vec<Shape>) {
        if shapes.is_empty() {
            return;
        }
        let start = self.shapes.len();
        let n = shapes.len();
        self.shapes.extend(shapes);
        self.undo.push(Edit::Inserted((start..start + n).collect()));
        self.redo.clear();
    }

    /// Removes the shapes with these ids as one undo step. Returns whether any were removed.
    pub fn remove(&mut self, ids: &[u64]) -> bool {
        let idx: Vec<usize> =
            (0..self.shapes.len()).filter(|&i| ids.contains(&self.shapes[i].id)).collect();
        if idx.is_empty() {
            return false;
        }
        let removed = self.take(&idx);
        self.undo.push(Edit::Removed(removed));
        self.redo.clear();
        true
    }

    /// Automatic-redaction shapes, newest first.
    pub fn auto_redactions(&self) -> Vec<u64> {
        self.shapes.iter().filter(|s| s.auto).map(|s| s.id).collect()
    }

    /// Makes a shape with a fresh id, for callers that build marks themselves (auto-redact).
    pub fn make_shape(&mut self, mark: Mark, auto: bool) -> Shape {
        let mut s = self.new_shape(mark);
        if auto {
            s.rgb = 0x00_00_00;
        }
        s.auto = auto;
        s
    }

    /// Removes the last `count` committed shapes as one undoable step.
    pub fn delete_last(&mut self, count: usize) -> bool {
        let n = count.max(1).min(self.shapes.len());
        if n == 0 {
            return false;
        }
        let ids: Vec<u64> = self.shapes[self.shapes.len() - n..].iter().map(|s| s.id).collect();
        self.remove(&ids)
    }

    pub fn can_undo(&self) -> bool {
        self.text.is_some() || !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Discards the active text draft without committing it.
    pub fn discard_text(&mut self) -> bool {
        self.text.take().is_some()
    }

    fn take(&mut self, idx: &[usize]) -> Vec<(usize, Shape)> {
        let mut out: Vec<(usize, Shape)> =
            idx.iter().rev().map(|&i| (i, self.shapes.remove(i))).collect();
        out.reverse();
        out
    }

    fn put(&mut self, items: Vec<(usize, Shape)>) -> Vec<usize> {
        let idx = items.iter().map(|(i, _)| *i).collect();
        for (i, s) in items {
            self.shapes.insert(i.min(self.shapes.len()), s);
        }
        idx
    }

    fn invert(&mut self, edit: Edit) -> Edit {
        match edit {
            Edit::Inserted(idx) => Edit::Removed(self.take(&idx)),
            Edit::Removed(items) => Edit::Inserted(self.put(items)),
        }
    }

    pub fn undo(&mut self) -> bool {
        if self.cancel_draft() {
            return true;
        }
        if self.text.take().is_some() {
            return true;
        }
        match self.undo.pop() {
            Some(e) => {
                let inv = self.invert(e);
                self.redo.push(inv);
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        match self.redo.pop() {
            Some(e) => {
                let inv = self.invert(e);
                self.undo.push(inv);
                true
            }
            None => false,
        }
    }

    /// Ids of every shape that undo/redo could bring back (sprites worth keeping).
    pub fn redo_ids(&self) -> impl Iterator<Item = u64> + '_ {
        self.redo.iter().flat_map(|e| match e {
            Edit::Removed(items) => items.iter().map(|(_, s)| s.id).collect::<Vec<_>>(),
            Edit::Inserted(_) => Vec::new(),
        })
    }

    // ---- drawing ---------------------------------------------------------------------------

    pub fn begin(&mut self, at: Pt) {
        let at = self.bounds.clamp_point(at);
        self.cursor = at;
        let freehand = self.tool.is_freehand()
            || (self.tool == Tool::Select && self.mode == SnipMode::Freeform);
        self.draft = Some(Draft {
            tool: self.tool,
            anchor: at,
            head: at,
            constrain: false,
            points: if freehand { vec![at] } else { Vec::new() },
        });
    }

    pub fn drag_to(&mut self, at: Pt, constrain: bool) {
        let at = self.bounds.clamp_point(at);
        self.cursor = at;
        if let Some(d) = &mut self.draft {
            d.head = at;
            d.constrain = constrain;
            if !d.points.is_empty() && d.points.last().is_none_or(|p| p.dist(at) >= 1.0) {
                d.points.push(at);
            }
        }
    }

    pub fn cancel_draft(&mut self) -> bool {
        self.draft.take().is_some()
    }

    fn finish_selection(&mut self, rect: Rect, lasso: Option<Vec<Pt>>) {
        self.selection = Some(rect);
        self.lasso = lasso;
        self.tool = self.last_draw_tool;
    }

    /// Finishes the draft. Returns `true` if something changed.
    pub fn commit(&mut self) -> bool {
        let Some(draft) = self.draft.take() else { return false };
        let min = MIN_SIZE * self.scale;
        let click = self.is_click(&draft);

        if draft.tool == Tool::Select {
            if self.mode == SnipMode::Window
                && click
                && let Some(w) = self.window_at(draft.anchor)
            {
                self.finish_selection(w, None);
                return true;
            }
            if click {
                return false;
            }
            let rect = draft.rect().intersect(&self.bounds);
            let lasso =
                (self.mode == SnipMode::Freeform && draft.points.len() > 2).then_some(draft.points);
            self.finish_selection(rect, lasso);
            return true;
        }

        let rect = draft.rect().intersect(&self.bounds);
        let mark = match draft.tool {
            Tool::Pen | Tool::Highlighter => {
                Mark::Pen { points: draft.points, highlighter: draft.tool == Tool::Highlighter }
            }
            Tool::Line | Tool::Arrow => {
                let to = draft.head();
                if draft.anchor.dist(to) < min {
                    return false;
                }
                Mark::Line { from: draft.anchor, to, arrow: draft.tool == Tool::Arrow }
            }
            Tool::Sticker => Mark::Sticker {
                center: draft.anchor,
                emoji: STICKERS[self.sticker % STICKERS.len()],
                size: self.sticker_size(),
            },
            _ if rect.width() < min || rect.height() < min => return false,
            Tool::Rect => Mark::Rect { rect, fill: FILLS[self.fill] },
            Tool::Ellipse => Mark::Ellipse { rect, fill: FILLS[self.fill] },
            Tool::BlackBar | Tool::WhiteBar => Mark::Bar { rect },
            Tool::Blur => Mark::Blur { rect },
            Tool::Select | Tool::Text | Tool::Eraser | Tool::Picker => return false,
        };
        let shape = self.new_shape(mark);
        self.add(vec![shape]);
        true
    }

    /// `v` / `space`: start at the cursor, or commit. In window mode, picks the window under
    /// the cursor straight away; stickers and text start immediately.
    pub fn anchor(&mut self) {
        if self.draft.is_some() {
            self.commit();
        } else if let Some(w) = self.window_preview() {
            self.finish_selection(w, None);
        } else if self.tool == Tool::Sticker {
            self.begin(self.cursor);
            self.commit();
        } else if self.tool == Tool::Text {
            self.start_text(self.cursor);
        } else {
            self.begin(self.cursor);
        }
    }

    /// `o`: continue the draft from its opposite corner.
    pub fn swap_anchor(&mut self) {
        if let Some(d) = &mut self.draft
            && d.points.is_empty()
        {
            std::mem::swap(&mut d.anchor, &mut d.head);
            self.cursor = d.head;
        }
    }

    pub fn select_all(&mut self) {
        self.draft = None;
        self.finish_selection(self.bounds, None);
    }

    // ---- text ------------------------------------------------------------------------------

    pub fn start_text(&mut self, at: Pt) {
        self.commit_text();
        self.text = Some(TextDraft { at: self.bounds.clamp_point(at), text: String::new() });
    }

    pub fn type_text(&mut self, s: &str) {
        if let Some(t) = &mut self.text {
            t.text.push_str(s);
        }
    }

    pub fn backspace_text(&mut self) {
        if let Some(t) = &mut self.text {
            t.text.pop();
        }
    }

    /// Turns the text being typed into a shape. Returns whether anything was added.
    pub fn commit_text(&mut self) -> bool {
        let Some(t) = self.text.take() else { return false };
        if t.text.trim().is_empty() {
            return false;
        }
        let mark = Mark::Text { at: t.at, text: t.text, size: self.text_size() };
        let shape = self.new_shape(mark);
        self.add(vec![shape]);
        true
    }

    // ---- selection handles (crop after the fact) -------------------------------------------

    pub fn handle_at(&self, p: Pt) -> Option<Handle> {
        let sel = self.selection?;
        if self.draft.is_some() || sel == self.bounds || self.window_preview().is_some() {
            return None;
        }
        let reach = HANDLE_REACH * self.scale;
        if !sel.inflate(reach).contains(p) {
            return None;
        }
        let near = |v: f32, edge: f32| (v - edge).abs() <= reach;
        let dx = if near(p.x, sel.x0) {
            -1
        } else if near(p.x, sel.x1) {
            1
        } else {
            0
        };
        let dy = if near(p.y, sel.y0) {
            -1
        } else if near(p.y, sel.y1) {
            1
        } else {
            0
        };
        (dx != 0 || dy != 0).then_some(Handle { dx, dy })
    }

    /// Moves the dragged edge(s). When an edge crosses the opposite one, the handle switches
    /// sides, so the selection is never inside out (which would misdraw the dimming).
    pub fn drag_handle(&mut self, h: Handle, p: Pt) {
        let Some(mut s) = self.selection else { return };
        let p = self.bounds.clamp_point(p);
        let mut h = h;
        match h.dx {
            -1 => s.x0 = p.x,
            1 => s.x1 = p.x,
            _ => {}
        }
        match h.dy {
            -1 => s.y0 = p.y,
            1 => s.y1 = p.y,
            _ => {}
        }
        if s.x0 > s.x1 {
            std::mem::swap(&mut s.x0, &mut s.x1);
            h.dx = -h.dx;
        }
        if s.y0 > s.y1 {
            std::mem::swap(&mut s.y0, &mut s.y1);
            h.dy = -h.dy;
        }
        self.cursor = p;
        self.lasso = None;
        self.selection = Some(s);
        if self.resizing.is_some() {
            self.resizing = Some(h);
        }
    }

    /// Normalizes the selection after a handle drag (edges may have crossed).
    pub fn end_handle_drag(&mut self) {
        self.resizing = None;
        if let Some(s) = self.selection {
            let mut r = Rect::from_corners(Pt::new(s.x0, s.y0), Pt::new(s.x1, s.y1));
            let min = MIN_SIZE * self.scale;
            if r.width() < min {
                r.x1 = (r.x0 + min).min(self.bounds.x1);
                r.x0 = (r.x1 - min).max(self.bounds.x0);
            }
            if r.height() < min {
                r.y1 = (r.y0 + min).min(self.bounds.y1);
                r.y0 = (r.y1 - min).max(self.bounds.y0);
            }
            self.selection = Some(r);
        }
    }

    // ---- keyboard cursor -------------------------------------------------------------------

    pub fn apply_motion(&mut self, motion: Motion, fast: bool, count: u32) {
        let n = count.max(1) as f32;
        let step = if fast { FAST_STEP } else { STEP } * self.scale * n;
        let big = BIG_STEP * self.scale * n;
        let half = self.bounds.height() * 0.5 * n;
        let b = self.bounds;
        // Keep the cursor on a real pixel so `$`/`G` don't land outside the image.
        let (max_x, max_y) = (b.x1 - 1.0, b.y1 - 1.0);
        let mut p = self.cursor;
        match motion {
            Motion::Left => p.x -= step,
            Motion::Right => p.x += step,
            Motion::Up => p.y -= step,
            Motion::Down => p.y += step,
            Motion::WordLeft => p.x -= big,
            Motion::WordRight => p.x += big,
            Motion::ParaUp => p.y -= big,
            Motion::ParaDown => p.y += big,
            Motion::HalfUp => p.y -= half,
            Motion::HalfDown => p.y += half,
            Motion::LineStart => p.x = b.x0,
            Motion::LineEnd => p.x = max_x,
            Motion::Top => p.y = b.y0,
            Motion::Bottom => p.y = max_y,
        }
        p = Pt::new(p.x.clamp(b.x0, max_x), p.y.clamp(b.y0, max_y));
        self.keyboard_active = true;
        self.cursor = p;
        if let Some(d) = &mut self.draft {
            d.head = p;
            if !d.points.is_empty() {
                d.points.push(p);
            }
        }
    }

    // ---- views of the state ----------------------------------------------------------------

    /// Holes for the spotlight mask, including a highlight being drawn.
    pub fn holes(&self) -> Vec<Hole> {
        if !self.focus {
            return Vec::new();
        }
        let canvas = self.canvas();
        let draft = self.draft.as_ref().filter(|d| !self.is_click(d)).and_then(|d| match d.tool {
            Tool::Rect => Some(Hole::Rect(d.rect())),
            Tool::Ellipse => Some(Hole::Ellipse(d.rect())),
            _ => None,
        });
        self.shapes
            .iter()
            .filter_map(Shape::hole)
            .chain(draft)
            .filter(|h| {
                let r = match h {
                    Hole::Rect(r) | Hole::Ellipse(r) => *r,
                };
                !r.intersect(&canvas).is_empty()
            })
            .collect()
    }

    pub fn composition(&self) -> Composition {
        Composition {
            crop: self.canvas(),
            shapes: self.shapes.clone(),
            focus: self.focus,
            lasso: self.lasso.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor() -> Editor {
        Editor::new(1000.0, 800.0, 1.0)
    }

    fn draw(e: &mut Editor, tool: Tool, a: (f32, f32), b: (f32, f32)) -> bool {
        e.set_tool(tool);
        e.begin(Pt::new(a.0, a.1));
        e.drag_to(Pt::new(b.0, b.1), false);
        e.commit()
    }

    #[test]
    fn selection_then_switches_to_draw_tool() {
        let mut e = editor();
        assert!(draw(&mut e, Tool::Select, (10.0, 10.0), (110.0, 60.0)));
        assert_eq!(e.selection, Some(Rect::new(10.0, 10.0, 110.0, 60.0)));
        assert_eq!(e.tool, Tool::Rect);
    }

    #[test]
    fn tiny_drafts_are_ignored() {
        let mut e = editor();
        assert!(!draw(&mut e, Tool::Select, (10.0, 10.0), (11.0, 11.0)));
        assert!(e.selection.is_none());
        assert!(!draw(&mut e, Tool::Rect, (10.0, 10.0), (11.0, 11.0)));
        assert!(e.shapes.is_empty());
    }

    #[test]
    fn keyboard_draws_with_counts() {
        let mut e = editor();
        e.set_tool(Tool::Ellipse);
        e.cursor = Pt::new(100.0, 100.0);
        e.anchor();
        e.apply_motion(Motion::Right, false, 40);
        e.apply_motion(Motion::Down, true, 3);
        e.anchor();
        assert_eq!(e.shapes.len(), 1);
        assert_eq!(
            e.shapes[0].mark,
            Mark::Ellipse { rect: Rect::new(100.0, 100.0, 140.0, 130.0), fill: 0.0 }
        );
    }

    #[test]
    fn motions_clamp_to_image() {
        let mut e = editor();
        e.apply_motion(Motion::LineEnd, false, 1);
        e.apply_motion(Motion::Bottom, false, 1);
        assert_eq!(e.cursor, Pt::new(999.0, 799.0));
        e.apply_motion(Motion::Right, true, 100);
        assert_eq!(e.cursor.x, 999.0);
    }

    #[test]
    fn undo_redo_roundtrip_and_new_shape_clears_redo() {
        let mut e = editor();
        for x in [0.0, 100.0] {
            draw(&mut e, Tool::BlackBar, (x, 0.0), (x + 50.0, 20.0));
        }
        assert!(e.undo());
        assert_eq!(e.shapes.len(), 1);
        assert!(e.redo());
        assert_eq!(e.shapes.len(), 2);
        e.undo();
        draw(&mut e, Tool::BlackBar, (300.0, 0.0), (350.0, 20.0));
        assert!(!e.redo());
    }

    #[test]
    fn erasing_is_undoable_and_keeps_order() {
        let mut e = editor();
        for x in [0.0, 100.0, 200.0] {
            draw(&mut e, Tool::Rect, (x, 0.0), (x + 50.0, 20.0));
        }
        let ids: Vec<u64> = e.shapes.iter().map(|s| s.id).collect();
        assert!(e.remove(&[ids[1]]));
        assert_eq!(e.shapes.iter().map(|s| s.id).collect::<Vec<_>>(), [ids[0], ids[2]]);
        assert_eq!(e.redo_ids().count(), 0);
        e.undo();
        assert_eq!(e.shapes.iter().map(|s| s.id).collect::<Vec<_>>(), ids);
        assert!(e.redo());
        assert_eq!(e.shapes.len(), 2);
    }

    #[test]
    fn auto_redactions_are_one_removable_group() {
        let mut e = editor();
        draw(&mut e, Tool::Rect, (0.0, 0.0), (50.0, 20.0));
        let a = e.make_shape(Mark::Bar { rect: Rect::new(0.0, 0.0, 9.0, 9.0) }, true);
        let b = e.make_shape(Mark::Bar { rect: Rect::new(20.0, 0.0, 29.0, 9.0) }, true);
        e.add(vec![a, b]);
        assert_eq!(e.auto_redactions().len(), 2);
        e.remove(&e.auto_redactions());
        assert_eq!(e.shapes.len(), 1);
        e.undo(); // brings both back
        assert_eq!(e.auto_redactions().len(), 2);
    }

    #[test]
    fn swap_anchor_continues_from_opposite_corner() {
        let mut e = editor();
        e.set_tool(Tool::Rect);
        e.cursor = Pt::new(50.0, 50.0);
        e.anchor();
        e.apply_motion(Motion::Right, true, 5); // head at (100, 50)
        e.apply_motion(Motion::Down, true, 5); // head at (100, 100)
        e.swap_anchor(); // now moving (50, 50)
        e.apply_motion(Motion::Left, true, 1);
        assert_eq!(e.draft.as_ref().unwrap().rect(), Rect::new(40.0, 50.0, 100.0, 100.0));
    }

    #[test]
    fn bars_do_not_punch_spotlight_holes() {
        let mut e = editor();
        draw(&mut e, Tool::BlackBar, (0.0, 0.0), (50.0, 50.0));
        assert!(e.holes().is_empty());
        assert!(e.shapes[0].is_redaction());
    }

    #[test]
    fn pen_and_arrow_shapes() {
        let mut e = editor();
        e.set_tool(Tool::Pen);
        e.begin(Pt::new(0.0, 0.0));
        for x in 1..=20 {
            e.drag_to(Pt::new(x as f32 * 2.0, 5.0), false);
        }
        assert!(e.commit());
        let Mark::Pen { points, highlighter: false } = &e.shapes[0].mark else { panic!() };
        assert_eq!(points.len(), 21);

        e.set_tool(Tool::Arrow);
        e.begin(Pt::new(0.0, 0.0));
        e.drag_to(Pt::new(100.0, 8.0), true); // shift snaps to 0°
        assert!(e.commit());
        let Mark::Line { to, arrow: true, .. } = e.shapes[1].mark else { panic!() };
        assert!(to.y.abs() < 1e-3);
    }

    #[test]
    fn text_typing_and_commit() {
        let mut e = editor();
        e.set_tool(Tool::Text);
        e.cursor = Pt::new(10.0, 10.0);
        e.anchor();
        e.type_text("hi");
        e.type_text("!");
        e.backspace_text();
        assert!(e.commit_text());
        assert!(matches!(&e.shapes[0].mark, Mark::Text { text, .. } if text == "hi"));
        e.start_text(Pt::new(0.0, 0.0));
        assert!(!e.commit_text(), "empty text is dropped");
    }

    #[test]
    fn line_hit_test() {
        let mut e = editor();
        draw(&mut e, Tool::Line, (0.0, 0.0), (100.0, 0.0));
        let s = &e.shapes[0];
        assert!(s.hit(Pt::new(50.0, 3.0), Rect::default(), 2.0));
        assert!(!s.hit(Pt::new(50.0, 30.0), Rect::default(), 2.0));
    }

    #[test]
    fn handles_crop_the_selection() {
        let mut e = editor();
        draw(&mut e, Tool::Select, (100.0, 100.0), (300.0, 200.0));
        let h = e.handle_at(Pt::new(300.0, 150.0)).unwrap();
        assert_eq!(h, Handle { dx: 1, dy: 0 });
        e.drag_handle(h, Pt::new(250.0, 400.0));
        e.end_handle_drag();
        assert_eq!(e.selection, Some(Rect::new(100.0, 100.0, 250.0, 200.0)));
        assert!(e.handle_at(Pt::new(180.0, 150.0)).is_none(), "interior is not a handle");
    }

    #[test]
    fn dragging_a_handle_past_the_opposite_edge_flips_it() {
        let mut e = editor();
        draw(&mut e, Tool::Select, (100.0, 100.0), (300.0, 200.0));
        let h = e.handle_at(Pt::new(300.0, 150.0)).unwrap();
        e.resizing = Some(h);
        e.drag_handle(h, Pt::new(50.0, 150.0)); // right edge dragged past the left one
        assert_eq!(e.selection, Some(Rect::new(50.0, 100.0, 100.0, 200.0)), "never inside out");
        let h = e.resizing.unwrap();
        assert_eq!(h, Handle { dx: -1, dy: 0 }, "now dragging the left edge");
        e.drag_handle(h, Pt::new(80.0, 150.0));
        assert_eq!(e.selection, Some(Rect::new(80.0, 100.0, 100.0, 200.0)));
    }

    #[test]
    fn freeform_selection_keeps_outline() {
        let mut e = editor();
        e.set_mode(SnipMode::Freeform);
        e.begin(Pt::new(10.0, 10.0));
        for p in [(100.0, 10.0), (100.0, 100.0), (10.0, 100.0)] {
            e.drag_to(Pt::new(p.0, p.1), false);
        }
        assert!(e.commit());
        assert_eq!(e.selection, Some(Rect::new(10.0, 10.0, 100.0, 100.0)));
        assert_eq!(e.lasso.as_ref().map(Vec::len), Some(4));
        e.select_all();
        assert!(e.lasso.is_none());
    }

    fn window_editor() -> Editor {
        // Topmost first: a small window over a big one.
        let mut e = editor().with_windows(vec![
            Rect::new(100.0, 100.0, 300.0, 200.0),
            Rect::new(0.0, 0.0, 600.0, 500.0),
        ]);
        e.set_mode(SnipMode::Window);
        e
    }

    #[test]
    fn window_mode_click_picks_topmost_window() {
        let mut e = window_editor();
        e.begin(Pt::new(150.0, 150.0));
        e.drag_to(Pt::new(151.0, 150.0), false); // jitter, still a click
        assert!(e.commit());
        assert_eq!(e.selection, Some(Rect::new(100.0, 100.0, 300.0, 200.0)));
        assert_eq!(e.tool, Tool::Rect);
    }

    #[test]
    fn window_mode_preview_follows_cursor_and_drag_still_draws_region() {
        let mut e = window_editor();
        e.cursor = Pt::new(400.0, 400.0);
        assert_eq!(e.visible_selection(), Some(Rect::new(0.0, 0.0, 600.0, 500.0)));
        e.begin(Pt::new(10.0, 10.0));
        e.drag_to(Pt::new(60.0, 40.0), false);
        assert_eq!(e.visible_selection(), Some(Rect::new(10.0, 10.0, 60.0, 40.0)));
        e.commit();
        assert_eq!(e.selection, Some(Rect::new(10.0, 10.0, 60.0, 40.0)));
    }

    #[test]
    fn window_mode_keyboard_anchor_picks_window() {
        let mut e = window_editor();
        e.cursor = Pt::new(120.0, 120.0);
        e.anchor();
        assert_eq!(e.selection, Some(Rect::new(100.0, 100.0, 300.0, 200.0)));
        assert!(e.draft.is_none());
    }

    #[test]
    fn screen_mode_selects_everything() {
        let mut e = editor();
        e.set_mode(SnipMode::Screen);
        assert_eq!(e.selection, Some(e.bounds));
        assert_ne!(e.tool, Tool::Select);
    }
}
