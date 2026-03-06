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

// ─── AnimationEngine ──────────────────────────────────────────────────────────

use std::collections::HashMap;

/// Manages all in-flight window animations.
pub struct AnimationEngine {
    active: HashMap<u64, Animation>,
    pub duration: Duration,
}

impl AnimationEngine {
    pub fn new(duration: Duration) -> Self {
        Self { active: HashMap::new(), duration }
    }

    /// Start or redirect the animation for `id`.
    /// * Already animating toward `target` → no-op.
    /// * Already animating toward something else → redirect from current position.
    /// * Not animating → start from `from`.
    pub fn set_target(&mut self, id: u64, from: Rect, target: Rect) {
        if self.duration.is_zero() { return; }
        if let Some(anim) = self.active.get_mut(&id) {
            if anim.target != target {
                anim.redirect(target, Instant::now());
            }
        } else if from != target {
            self.active.insert(id, Animation::new(from, target, self.duration));
        }
    }

    /// Remove any animation for `id` (window parked, removed, or snapped).
    pub fn clear(&mut self, id: u64) {
        self.active.remove(&id);
    }

    /// Advance all animations, returning interpolated `(id, rect)` for each.
    /// Finished animations are removed.
    pub fn tick(&mut self) -> Vec<(u64, Rect)> {
        let now = Instant::now();
        let mut out = Vec::with_capacity(self.active.len());
        self.active.retain(|&id, anim| {
            out.push((id, anim.sample(now)));
            !anim.is_done(now)
        });
        out
    }

    pub fn is_idle(&self) -> bool { self.active.is_empty() }

    pub fn is_animating(&self, id: u64) -> bool { self.active.contains_key(&id) }

    /// Current interpolated position for `id`, or `None` if not animating.
    pub fn current_rect(&self, id: u64) -> Option<Rect> {
        self.active.get(&id).map(|a| a.sample(Instant::now()))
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
