use std::time::{Duration, Instant};
use super::model::Rect;

/// Smooth easing: starts slow, ends slow (cubic smoothstep).
fn ease_in_out(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

/// Active animation for a single window.
#[derive(Debug, Clone)]
pub struct Animation {
    pub start: Rect,
    pub target: Rect,
    start_time: Instant,
    duration: Duration,
}

impl Animation {
    pub fn new(start: Rect, target: Rect, duration: Duration) -> Self {
        Self { start, target, start_time: Instant::now(), duration }
    }

    /// Return the interpolated rect at `now`. Returns `target` once finished.
    pub fn sample(&self, now: Instant) -> Rect {
        let elapsed = now.duration_since(self.start_time).as_secs_f32();
        let total = self.duration.as_secs_f32();
        if total <= 0.0 || elapsed >= total {
            return self.target;
        }
        let t = ease_in_out((elapsed / total).clamp(0.0, 1.0));
        Rect::lerp(self.start, self.target, t)
    }

    pub fn is_done(&self, now: Instant) -> bool {
        now.duration_since(self.start_time) >= self.duration
    }

    /// Interrupt this animation and restart toward a new target,
    /// using the current interpolated position as the new start.
    pub fn redirect(&mut self, new_target: Rect, now: Instant) {
        let current = self.sample(now);
        self.start = current;
        self.target = new_target;
        self.start_time = now;
        // Keep the same duration so speed feels consistent
    }
}

// ─── tests ────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32) -> Rect { Rect::new(x, 0, 100, 100) }

    #[test]
    fn starts_at_start() {
        let anim = Animation::new(rect(0), rect(1000), Duration::from_millis(200));
        let r = anim.sample(anim.start_time);
        assert_eq!(r, rect(0));
    }

    #[test]
    fn ends_at_target() {
        let anim = Animation::new(rect(0), rect(1000), Duration::from_millis(200));
        let future = anim.start_time + Duration::from_millis(300);
        assert_eq!(anim.sample(future), rect(1000));
    }

    #[test]
    fn midpoint_is_roughly_half() {
        let anim = Animation::new(rect(0), rect(1000), Duration::from_millis(200));
        let mid = anim.start_time + Duration::from_millis(100);
        let r = anim.sample(mid);
        // smoothstep(0.5) = 0.5 → x should be ~500
        assert!((r.x - 500).abs() < 2, "mid x={}", r.x);
    }

    #[test]
    fn redirect_starts_from_current_position() {
        let mut anim = Animation::new(rect(0), rect(1000), Duration::from_millis(200));
        let mid = anim.start_time + Duration::from_millis(100);
        anim.redirect(rect(2000), mid);
        // After redirect the start should be the mid-point position (~500)
        assert!((anim.start.x - 500).abs() < 2);
        assert_eq!(anim.target, rect(2000));
    }
}
