use gilrs::PowerInfo;
use glam::Vec2;

const JUMP_BUFFER: f32 = 0.15;

pub struct Input {
    pub w: bool,
    pub a: bool,
    pub s: bool,
    pub d: bool,
    pub q: bool,
    pub e: bool,
    pub r: bool,
    pub f: bool,
    pub z: bool,
    pub x: bool,
    pub space: bool,
    pub stick: Vec2,
    pub look: Vec2,
    pub lift: f32,
    pub roll: f32,
    pub day: f32,
    pub pad_jump: bool,
    pub pad_focus: bool,
    pub pad: Option<(String, PowerInfo)>,
    jump_buffer: CommandBuffer,
}

impl Input {
    pub fn update(&mut self, dt: f32, enabled: bool) {
        self.jump_buffer
            .update(enabled && (self.space || self.pad_jump), dt);
    }

    pub fn jump(&mut self, ready: bool) -> bool {
        self.jump_buffer.take(ready)
    }

    pub fn reset(&mut self) {
        self.pad = None;
        self.stick = Vec2::ZERO;
        self.look = Vec2::ZERO;
        self.lift = 0.0;
        self.roll = 0.0;
        self.day = 0.0;
        self.pad_jump = false;
        self.pad_focus = false;
    }
}

pub struct CommandBuffer {
    duration: f32,
    remaining: f32,
    held: bool,
}

impl CommandBuffer {
    pub fn new(duration: f32) -> Self {
        Self {
            duration,
            remaining: 0.0,
            held: false,
        }
    }

    pub fn update(&mut self, pressed: bool, dt: f32) {
        self.remaining = (self.remaining - dt).max(0.0);
        if pressed && !self.held {
            self.remaining = self.duration;
        }
        self.held = pressed;
    }

    pub fn take(&mut self, ready: bool) -> bool {
        let taken = ready && self.remaining > 0.0;
        if taken {
            self.remaining = 0.0;
        }
        taken
    }
}

impl Default for Input {
    fn default() -> Self {
        Self {
            w: false,
            a: false,
            s: false,
            d: false,
            q: false,
            e: false,
            r: false,
            f: false,
            z: false,
            x: false,
            space: false,
            stick: Vec2::ZERO,
            look: Vec2::ZERO,
            lift: 0.0,
            roll: 0.0,
            day: 0.0,
            pad_jump: false,
            pad_focus: false,
            pad: None,
            jump_buffer: CommandBuffer::new(JUMP_BUFFER),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buffer_can_have_distinct_durations() {
        let mut short = CommandBuffer::new(0.1);
        let mut long = CommandBuffer::new(0.2);
        short.update(true, 0.0);
        long.update(true, 0.0);
        short.update(false, 0.15);
        long.update(false, 0.15);
        assert!(!short.take(true));
        assert!(long.take(true));
    }

    #[test]
    fn buffer_waits_until_ready() {
        let mut buffer = CommandBuffer::new(0.15);
        buffer.update(true, 0.0);
        assert!(!buffer.take(false));
        assert!(buffer.take(true));
        assert!(!buffer.take(true));
    }

    #[test]
    fn buffer_expires() {
        let mut buffer = CommandBuffer::new(0.15);
        buffer.update(true, 0.0);
        buffer.update(false, 0.15);
        assert!(!buffer.take(true));
    }

    #[test]
    fn held_input_does_not_retrigger() {
        let mut buffer = CommandBuffer::new(0.15);
        buffer.update(true, 0.01);
        assert!(buffer.take(true));
        buffer.update(true, 0.01);
        assert!(!buffer.take(true));
    }
}
