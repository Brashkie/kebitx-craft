//! Frame-time statistics: average FPS plus 1% / 0.1% lows (the numbers that
//! describe how smooth the game feels, not just how fast it is on average).

pub struct FrameStats {
    times: Vec<f32>,
    next: usize,
    cap: usize,
}

pub struct Summary {
    pub avg_fps: f32,
    pub avg_ms: f32,
    pub low1_fps: f32,
    pub low01_fps: f32,
    pub worst_ms: f32,
}

impl FrameStats {
    pub fn new(cap: usize) -> FrameStats {
        FrameStats {
            times: Vec::with_capacity(cap),
            next: 0,
            cap,
        }
    }

    pub fn push(&mut self, dt: f32) {
        if self.times.len() < self.cap {
            self.times.push(dt);
        } else {
            self.times[self.next] = dt;
            self.next = (self.next + 1) % self.cap;
        }
    }

    pub fn summary(&self) -> Summary {
        if self.times.is_empty() {
            return Summary {
                avg_fps: 0.0,
                avg_ms: 0.0,
                low1_fps: 0.0,
                low01_fps: 0.0,
                worst_ms: 0.0,
            };
        }
        let mut sorted = self.times.clone();
        sorted.sort_unstable_by(|a, b| b.total_cmp(a)); // slowest first
        let total: f32 = sorted.iter().sum();
        let avg = total / sorted.len() as f32;
        // "x% low" = average FPS over the slowest x% of frames.
        let low = |pct: f32| {
            let n = ((sorted.len() as f32 * pct).ceil() as usize).clamp(1, sorted.len());
            let t: f32 = sorted[..n].iter().sum::<f32>() / n as f32;
            1.0 / t
        };
        Summary {
            avg_fps: 1.0 / avg,
            avg_ms: avg * 1000.0,
            low1_fps: low(0.01),
            low01_fps: low(0.001),
            worst_ms: sorted[0] * 1000.0,
        }
    }
}
