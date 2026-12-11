use std::time::{Duration, Instant};

const RECORDS_NUM: usize = 128;

pub struct Time {
    delta: Duration,
    elapsed: Duration,
    last: Instant,
    records: Vec<Duration>,
    cap: usize,
    sum: Duration,
    num: u32,
    ptr: u32,
}

impl Time {
    pub fn now() -> Time {
        Time {
            delta: Duration::ZERO,
            elapsed: Duration::ZERO,
            last: Instant::now(),
            records: Vec::new(),
            cap: RECORDS_NUM,
            sum: Duration::ZERO,
            num: 0,
            ptr: 0,
        }
    }

    pub fn fps_avg(&self) -> f32 {
        1.0 / self.avg().as_secs_f32()
    }

    pub fn ms_avg(&self) -> f32 {
        self.avg().as_secs_f32() * 1000.0
    }

    pub fn avg(&self) -> Duration {
        self.sum / self.num
    }

    pub fn elapsed(&self) -> Duration {
        self.elapsed
    }

    pub fn tick(&mut self) -> Duration {
        let now = Instant::now();

        let dt = now.duration_since(self.last);
        self.delta = dt;
        self.elapsed += dt;
        self.last = now;

        self.records.resize(self.cap, Duration::ZERO);
        let record = &mut self.records[self.ptr as usize];
        let last = std::mem::replace(record, dt);
        self.num = (self.num).max(self.ptr + 1);
        self.ptr = (self.ptr + 1) % RECORDS_NUM as u32;
        self.sum = self.sum + dt - last;

        self.delta
    }
}
