pub mod commands;
pub mod objects;

use crate::drawing::commands::{CommandHistory, DrawCommand};
use crate::drawing::objects::{DrawColor, DrawObject, DrawObjectKind, DrawTool};
use crate::platform::d2d::{color_rgb, color_rgba, D2dLayeredSurface};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_POINT_2F, D2D_RECT_F};

pub struct DrawingEngine {
    pub objects: Vec<DrawObject>,
    pub preview: Option<DrawObject>,
    pub selected_id: Option<u64>,
    pub active_tool: DrawTool,
    pub active_color: DrawColor,
    pub active_width: f32,
    pub active_opacity: f32,
    history: CommandHistory,
    next_id: u64,
    next_z: i32,
    drag_start: Option<(f32, f32)>,
    drag_accum: (f32, f32),
}

impl DrawingEngine {
    pub fn new() -> Self {
        Self {
            objects: Vec::new(),
            preview: None,
            selected_id: None,
            active_tool: DrawTool::Pen,
            active_color: DrawColor::RED,
            active_width: 3.0,
            active_opacity: 1.0,
            history: CommandHistory::new(),
            next_id: 1,
            next_z: 1,
            drag_start: None,
            drag_accum: (0.0, 0.0),
        }
    }

    pub fn set_tool(&mut self, tool: DrawTool) {
        self.active_tool = tool;
        if tool != DrawTool::Select {
            self.selected_id = None;
        }
    }

    pub fn on_pointer_down(&mut self, x: f32, y: f32) {
        if self.active_tool == DrawTool::Select {
            let hit = self
                .objects
                .iter()
                .rev()
                .find(|o| !o.locked && o.hit_test(x, y, 8.0))
                .map(|o| o.id);
            self.selected_id = hit;
            self.drag_start = hit.map(|_| (x, y));
            self.drag_accum = (0.0, 0.0);
            return;
        }

        self.selected_id = None;
        let id = self.next_id;
        self.next_id += 1;
        let z_index = self.next_z;
        self.next_z += 1;

        let (kind, width, opacity) = match self.active_tool {
            DrawTool::Pen => (
                DrawObjectKind::Freehand {
                    points: vec![(x, y)],
                    is_highlighter: false,
                },
                self.active_width,
                self.active_opacity,
            ),
            DrawTool::Highlighter => (
                DrawObjectKind::Freehand {
                    points: vec![(x, y)],
                    is_highlighter: true,
                },
                (self.active_width * 4.5).max(14.0),
                0.38,
            ),
            DrawTool::Arrow => (
                DrawObjectKind::Line {
                    x0: x,
                    y0: y,
                    x1: x,
                    y1: y,
                    is_arrow: true,
                },
                self.active_width,
                self.active_opacity,
            ),
            DrawTool::Line => (
                DrawObjectKind::Line {
                    x0: x,
                    y0: y,
                    x1: x,
                    y1: y,
                    is_arrow: false,
                },
                self.active_width,
                self.active_opacity,
            ),
            DrawTool::Rectangle => (
                DrawObjectKind::Rect {
                    x0: x,
                    y0: y,
                    x1: x,
                    y1: y,
                },
                self.active_width,
                self.active_opacity,
            ),
            DrawTool::Ellipse => (
                DrawObjectKind::Ellipse {
                    x0: x,
                    y0: y,
                    x1: x,
                    y1: y,
                },
                self.active_width,
                self.active_opacity,
            ),
            DrawTool::Select => return,
        };

        self.preview = Some(DrawObject {
            id,
            kind,
            color: self.active_color,
            stroke_width: width,
            opacity,
            z_index,
            locked: false,
            visible: true,
        });
    }

    pub fn on_pointer_move(&mut self, x: f32, y: f32) {
        if self.active_tool == DrawTool::Select {
            if let (Some(sel_id), Some((lx, ly))) = (self.selected_id, self.drag_start) {
                let dx = x - lx;
                let dy = y - ly;
                if let Some(obj) = self.objects.iter_mut().find(|o| o.id == sel_id) {
                    obj.translate(dx, dy);
                    self.drag_accum.0 += dx;
                    self.drag_accum.1 += dy;
                }
                self.drag_start = Some((x, y));
            }
            return;
        }

        if let Some(prev) = &mut self.preview {
            match &mut prev.kind {
                DrawObjectKind::Freehand { points, .. } => {
                    if let Some(&(px, py)) = points.last() {
                        if (x - px).powi(2) + (y - py).powi(2) >= 4.0 {
                            points.push((x, y));
                        }
                    } else {
                        points.push((x, y));
                    }
                }
                DrawObjectKind::Line { x1, y1, .. }
                | DrawObjectKind::Rect { x1, y1, .. }
                | DrawObjectKind::Ellipse { x1, y1, .. } => {
                    *x1 = x;
                    *y1 = y;
                }
            }
        }
    }

    pub fn on_pointer_up(&mut self) {
        if self.active_tool == DrawTool::Select {
            if let Some(sel_id) = self.selected_id {
                let (dx, dy) = self.drag_accum;
                if dx.abs() > 0.5 || dy.abs() > 0.5 {
                    self.history.push(DrawCommand::Move { id: sel_id, dx, dy });
                }
            }
            self.drag_start = None;
            self.drag_accum = (0.0, 0.0);
            return;
        }

        if let Some(obj) = self.preview.take() {
            self.history.push(DrawCommand::Add(obj.clone()));
            self.objects.push(obj);
        }
    }

    pub fn undo(&mut self) -> bool {
        self.selected_id = None;
        self.history.undo(&mut self.objects)
    }

    pub fn redo(&mut self) -> bool {
        self.selected_id = None;
        self.history.redo(&mut self.objects)
    }

    pub fn clear_all(&mut self) {
        if self.objects.is_empty() {
            return;
        }
        let prev = std::mem::take(&mut self.objects);
        self.history.push(DrawCommand::Clear(prev));
        self.selected_id = None;
    }

    pub fn delete_selected(&mut self) -> bool {
        let Some(sel_id) = self.selected_id else {
            return false;
        };
        if let Some(pos) = self.objects.iter().position(|o| o.id == sel_id) {
            let removed = self.objects.remove(pos);
            self.history.push(DrawCommand::Delete(removed));
            self.selected_id = None;
            return true;
        }
        false
    }

    pub fn render_to_surface(&self, surface: &D2dLayeredSurface, capture_mouse_bg: bool) {
        if surface.begin_draw().is_err() {
            return;
        }
        let s = surface.dpi_scale;
        let logical_w = surface.width as f32 / s;
        let logical_h = surface.height as f32 / s;

        // Nền alpha 1/255 để cửa sổ nhận click chuột khi đang ở Draw Mode
        if capture_mouse_bg {
            if let Ok(hit_b) = surface.brush(D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 1.0 / 255.0,
            }) {
                surface.fill_rounded_rect(
                    D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: logical_w,
                        bottom: logical_h,
                    },
                    0.0,
                    &hit_b,
                );
            }
        }

        for obj in &self.objects {
            if obj.visible {
                draw_single_object(surface, obj);
            }
        }
        if let Some(prev) = &self.preview {
            draw_single_object(surface, prev);
        }

        // Vẽ khung chọn bounding box cho chế độ Edit/Select
        if let Some(sel_id) = self.selected_id {
            if let Some(obj) = self.objects.iter().find(|o| o.id == sel_id) {
                let (l, t, r, b) = obj.bounding_box();
                let pad = 6.0;
                let box_rc = D2D_RECT_F {
                    left: l - pad,
                    top: t - pad,
                    right: r + pad,
                    bottom: b + pad,
                };
                if let Ok(sel_b) = surface.brush(color_rgb(37, 99, 235)) {
                    surface.draw_rounded_rect(box_rc, 2.0, 1.5, &sel_b);
                    for (hx, hy) in [
                        (box_rc.left, box_rc.top),
                        (box_rc.right, box_rc.top),
                        (box_rc.left, box_rc.bottom),
                        (box_rc.right, box_rc.bottom),
                    ] {
                        if let Ok(white_b) = surface.brush(color_rgb(255, 255, 255)) {
                            surface.fill_circle(hx, hy, 4.0, &white_b);
                            surface.draw_circle(hx, hy, 4.0, 1.5, &sel_b);
                        }
                    }
                }
            }
        }

        surface.end_draw();
    }
}

fn draw_single_object(surface: &D2dLayeredSurface, obj: &DrawObject) {
    let col = color_rgba(obj.color.r, obj.color.g, obj.color.b, obj.opacity);
    let Ok(brush) = surface.brush(col) else {
        return;
    };

    match &obj.kind {
        DrawObjectKind::Freehand { points, .. } => {
            if points.len() == 1 {
                surface.fill_circle(points[0].0, points[0].1, obj.stroke_width * 0.5, &brush);
            } else {
                for w in points.windows(2) {
                    surface.draw_line(
                        w[0].0,
                        w[0].1,
                        w[1].0,
                        w[1].1,
                        obj.stroke_width,
                        &brush,
                    );
                }
            }
        }
        DrawObjectKind::Line {
            x0,
            y0,
            x1,
            y1,
            is_arrow,
        } => {
            surface.draw_line(*x0, *y0, *x1, *y1, obj.stroke_width, &brush);
            if *is_arrow {
                let dx = x1 - x0;
                let dy = y1 - y0;
                let len = (dx * dx + dy * dy).sqrt();
                if len > 4.0 {
                    let ux = dx / len;
                    let uy = dy / len;
                    let head = (obj.stroke_width * 4.0).clamp(12.0, 26.0);
                    let wing = head * 0.48;
                    let bx = x1 - ux * head;
                    let by = y1 - uy * head;
                    let p1 = (bx - uy * wing, by + ux * wing);
                    let p2 = (bx + uy * wing, by - ux * wing);
                    surface.fill_polygon(&[(*x1, *y1), p1, p2], &brush);
                }
            }
        }
        DrawObjectKind::Rect { x0, y0, x1, y1 } => {
            let rc = D2D_RECT_F {
                left: x0.min(*x1),
                top: y0.min(*y1),
                right: x0.max(*x1),
                bottom: y0.max(*y1),
            };
            surface.draw_rounded_rect(rc, 2.0, obj.stroke_width, &brush);
        }
        DrawObjectKind::Ellipse { x0, y0, x1, y1 } => {
            let cx = (*x0 + *x1) * 0.5;
            let cy = (*y0 + *y1) * 0.5;
            let rx = ((*x1 - *x0) * 0.5).abs();
            let ry = ((*y1 - *y0) * 0.5).abs();
            let _ = D2D_POINT_2F { x: cx, y: cy };
            // Sử dụng draw_ellipse nếu kích thước hợp lệ
            surface.draw_ellipse(cx, cy, rx.max(1.0), ry.max(1.0), obj.stroke_width, &brush);
        }
    }
}
