use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
pub struct Time {
    pub delta: Duration,
    pub last: Instant,
}

impl Time {
    pub fn now() -> Time {
        Time {
            delta: Duration::ZERO,
            last: Instant::now(),
        }
    }

    pub fn fps(&self) -> f32 {
        1.0 / self.delta.as_secs_f32()
    }

    pub fn ms(&self) -> f32 {
        self.delta.as_secs_f32() / 1000.0
    }

    pub fn tick(&mut self) -> Duration {
        let now = Instant::now();

        self.delta = now.duration_since(self.last);
        self.last = now;

        self.delta
    }
}
