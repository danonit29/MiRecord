use crate::drawing::objects::DrawObject;

#[derive(Clone, Debug)]
pub enum DrawCommand {
    Add(DrawObject),
    Delete(DrawObject),
    Clear(Vec<DrawObject>),
    Move { id: u64, dx: f32, dy: f32 },
}

pub struct CommandHistory {
    undo_stack: Vec<DrawCommand>,
    redo_stack: Vec<DrawCommand>,
}

impl CommandHistory {
    pub fn new() -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
        }
    }

    pub fn push(&mut self, cmd: DrawCommand) {
        self.undo_stack.push(cmd);
        self.redo_stack.clear();
    }

    pub fn undo(&mut self, objects: &mut Vec<DrawObject>) -> bool {
        let Some(cmd) = self.undo_stack.pop() else {
            return false;
        };
        match &cmd {
            DrawCommand::Add(obj) => {
                objects.retain(|o| o.id != obj.id);
            }
            DrawCommand::Delete(obj) => {
                objects.push(obj.clone());
                objects.sort_by_key(|o| o.z_index);
            }
            DrawCommand::Clear(prev) => {
                *objects = prev.clone();
            }
            DrawCommand::Move { id, dx, dy } => {
                if let Some(obj) = objects.iter_mut().find(|o| o.id == *id) {
                    obj.translate(-*dx, -*dy);
                }
            }
        }
        self.redo_stack.push(cmd);
        true
    }

    pub fn redo(&mut self, objects: &mut Vec<DrawObject>) -> bool {
        let Some(cmd) = self.redo_stack.pop() else {
            return false;
        };
        match &cmd {
            DrawCommand::Add(obj) => {
                objects.push(obj.clone());
                objects.sort_by_key(|o| o.z_index);
            }
            DrawCommand::Delete(obj) => {
                objects.retain(|o| o.id != obj.id);
            }
            DrawCommand::Clear(_) => {
                objects.clear();
            }
            DrawCommand::Move { id, dx, dy } => {
                if let Some(obj) = objects.iter_mut().find(|o| o.id == *id) {
                    obj.translate(*dx, *dy);
                }
            }
        }
        self.undo_stack.push(cmd);
        true
    }
}
