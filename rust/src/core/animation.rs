use std::collections::HashMap;
use std::time::{Duration, Instant};
use super::model::Rect;

// ─── Easing ───────────────────────────────────────────────────────────────────

/// Interpolation curve applied to the normalised time `t ∈ [0, 1]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    #[default]
    EaseInOut,
}

impl Easing {
    /// Map normalised time `t` through the curve.  Output is also in `[0, 1]`.
    pub fn apply(self, t: f32) -> f32 {
        match self {
            Self::Linear    => t,
            Self::EaseIn    => t * t * t,                   // cubic ease-in
            Self::EaseOut   => 1.0 - (1.0 - t).powi(3),    // cubic ease-out
            Self::EaseInOut => t * t * (3.0 - 2.0 * t),    // smoothstep
        }
    }

    /// Parse from a TOML string.  Unknown values default to `EaseInOut`.
    pub fn from_str(s: &str) -> Self {
        match s {
            "linear"       => Self::Linear,
            "ease_in"      => Self::EaseIn,
            "ease_out"     => Self::EaseOut,
            "ease_in_out"  => Self::EaseInOut,
            other => {
                tracing::warn!("unknown animation_easing \"{other}\", using ease_in_out");
                Self::EaseInOut
            }
        }
    }
}

// ─── Animation ────────────────────────────────────────────────────────────────

/// Active animation for a single window.
#[derive(Debug, Clone)]
pub struct Animation {
    pub start: Rect,
    pub target: Rect,
    start_time: Instant,
    duration: Duration,
    easing: Easing,
}

impl Animation {
    pub fn new(start: Rect, target: Rect, duration: Duration, easing: Easing) -> Self {
        Self { start, target, start_time: Instant::now(), duration, easing }
    }

    /// Return the interpolated rect at `now`.  Returns `target` once finished.
    pub fn sample(&self, now: Instant) -> Rect {
        let elapsed = now.duration_since(self.start_time).as_secs_f32();
        let total   = self.duration.as_secs_f32();
        if total <= 0.0 || elapsed >= total { return self.target; }
        let t = self.easing.apply((elapsed / total).clamp(0.0, 1.0));
        Rect::lerp(self.start, self.target, t)
    }

    pub fn is_done(&self, now: Instant) -> bool {
        now.duration_since(self.start_time) >= self.duration
    }

    /// Redirect toward a new target, starting from the current interpolated position.
    pub fn redirect(&mut self, new_target: Rect, now: Instant) {
        self.start      = self.sample(now);
        self.target     = new_target;
        self.start_time = now;
        // Keep duration and easing — speed stays consistent.
    }
}

// ─── AnimationEngine ──────────────────────────────────────────────────────────

/// Manages all in-flight window animations.
pub struct AnimationEngine {
    active: HashMap<u64, Animation>,
    pub duration: Duration,
    pub easing:   Easing,
}

impl AnimationEngine {
    pub fn new(duration: Duration, easing: Easing) -> Self {
        Self { active: HashMap::new(), duration, easing }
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
            self.active.insert(id, Animation::new(from, target, self.duration, self.easing));
        }
    }

    /// Remove any animation for `id` (window parked, removed, or snapped).
    pub fn clear(&mut self, id: u64) { self.active.remove(&id); }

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

    pub fn is_idle(&self)             -> bool         { self.active.is_empty() }
    pub fn is_animating(&self, id: u64) -> bool       { self.active.contains_key(&id) }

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
    fn anim(start: i32, end: i32) -> Animation {
        Animation::new(rect(start), rect(end), Duration::from_millis(200), Easing::EaseInOut)
    }

    #[test]
    fn starts_at_start() {
        let a = anim(0, 1000);
        assert_eq!(a.sample(a.start_time), rect(0));
    }

    #[test]
    fn ends_at_target() {
        let a = anim(0, 1000);
        assert_eq!(a.sample(a.start_time + Duration::from_millis(300)), rect(1000));
    }

    #[test]
    fn midpoint_is_roughly_half() {
        let a = anim(0, 1000);
        let mid = a.start_time + Duration::from_millis(100);
        let r = a.sample(mid);
        // smoothstep(0.5) = 0.5 → x ≈ 500
        assert!((r.x - 500).abs() < 2, "mid x={}", r.x);
    }

    #[test]
    fn redirect_starts_from_current_position() {
        let mut a = anim(0, 1000);
        let mid = a.start_time + Duration::from_millis(100);
        a.redirect(rect(2000), mid);
        assert!((a.start.x - 500).abs() < 2);
        assert_eq!(a.target, rect(2000));
    }

    #[test]
    fn linear_easing_midpoint() {
        let a = Animation::new(rect(0), rect(1000), Duration::from_millis(200), Easing::Linear);
        let mid = a.start_time + Duration::from_millis(100);
        let r = a.sample(mid);
        assert!((r.x - 500).abs() < 2, "linear mid x={}", r.x);
    }

    #[test]
    fn ease_in_slower_than_linear_at_start() {
        let d = Duration::from_millis(200);
        let lin = Animation::new(rect(0), rect(1000), d, Easing::Linear);
        let ein = Animation::new(rect(0), rect(1000), d, Easing::EaseIn);
        let t   = lin.start_time + Duration::from_millis(50); // t=0.25
        assert!(ein.sample(t).x < lin.sample(t).x, "ease_in should be slower at t=0.25");
    }

    #[test]
    fn ease_out_faster_than_linear_at_start() {
        let d   = Duration::from_millis(200);
        let lin = Animation::new(rect(0), rect(1000), d, Easing::Linear);
        let eo  = Animation::new(rect(0), rect(1000), d, Easing::EaseOut);
        let t   = lin.start_time + Duration::from_millis(50); // t=0.25
        assert!(eo.sample(t).x > lin.sample(t).x, "ease_out should be faster at t=0.25");
    }
}
