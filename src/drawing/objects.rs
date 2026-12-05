#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DrawTool {
    Select,
    Pen,
    Highlighter,
    Arrow,
    Line,
    Rectangle,
    Ellipse,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct DrawColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

#[allow(dead_code)]
impl DrawColor {
    pub const RED: Self = Self { r: 239, g: 68, b: 68 };
    pub const YELLOW: Self = Self { r: 234, g: 179, b: 8 };
    pub const GREEN: Self = Self { r: 34, g: 197, b: 94 };
    pub const BLUE: Self = Self { r: 59, g: 130, b: 246 };
    pub const WHITE: Self = Self { r: 255, g: 255, b: 255 };
    pub const BLACK: Self = Self { r: 24, g: 24, b: 27 };
}

#[derive(Clone, Debug)]
pub enum DrawObjectKind {
    Freehand {
        points: Vec<(f32, f32)>,
        #[allow(dead_code)]
        is_highlighter: bool,
    },
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        is_arrow: bool,
    },
    Rect {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    },
    Ellipse {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
    },
}

#[derive(Clone, Debug)]
pub struct DrawObject {
    pub id: u64,
    pub kind: DrawObjectKind,
    pub color: DrawColor,
    pub stroke_width: f32,
    pub opacity: f32,
    pub z_index: i32,
    pub locked: bool,
    pub visible: bool,
}

impl DrawObject {
    pub fn bounding_box(&self) -> (f32, f32, f32, f32) {
        match &self.kind {
            DrawObjectKind::Freehand { points, .. } => {
                if points.is_empty() {
                    return (0.0, 0.0, 0.0, 0.0);
                }
                let mut min_x = f32::MAX;
                let mut min_y = f32::MAX;
                let mut max_x = f32::MIN;
                let mut max_y = f32::MIN;
                for &(x, y) in points {
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
                (min_x, min_y, max_x, max_y)
            }
            DrawObjectKind::Line { x0, y0, x1, y1, .. }
            | DrawObjectKind::Rect { x0, y0, x1, y1 }
            | DrawObjectKind::Ellipse { x0, y0, x1, y1 } => {
                (x0.min(*x1), y0.min(*y1), x0.max(*x1), y0.max(*y1))
            }
        }
    }

    pub fn hit_test(&self, px: f32, py: f32, pad: f32) -> bool {
        if !self.visible {
            return false;
        }
        let (l, t, r, b) = self.bounding_box();
        let m = pad + self.stroke_width * 0.5;
        px >= l - m && px <= r + m && py >= t - m && py <= b + m
    }

    pub fn translate(&mut self, dx: f32, dy: f32) {
        match &mut self.kind {
            DrawObjectKind::Freehand { points, .. } => {
                for p in points.iter_mut() {
                    p.0 += dx;
                    p.1 += dy;
                }
            }
            DrawObjectKind::Line { x0, y0, x1, y1, .. }
            | DrawObjectKind::Rect { x0, y0, x1, y1 }
            | DrawObjectKind::Ellipse { x0, y0, x1, y1 } => {
                *x0 += dx;
                *y0 += dy;
                *x1 += dx;
                *y1 += dy;
            }
        }
    }
}
