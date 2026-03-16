use std::collections::HashMap;
use std::time::{Duration, Instant};
use super::model::Rect;

// ─── Easing ───────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    #[default]
    EaseInOut,
}

impl Easing {
    pub fn apply(self, t: f32) -> f32 {
        match self {
            Self::Linear    => t,
            Self::EaseIn    => t * t * t,
            Self::EaseOut   => 1.0 - (1.0 - t).powi(3),
            Self::EaseInOut => t * t * (3.0 - 2.0 * t),
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "linear"      => Self::Linear,
            "ease_in"     => Self::EaseIn,
            "ease_out"    => Self::EaseOut,
            "ease_in_out" => Self::EaseInOut,
            other => {
                tracing::warn!("unknown animation_easing \"{other}\", using ease_in_out");
                Self::EaseInOut
            }
        }
    }
}

// ─── Animation ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
pub struct Animation {
    pub start:  Rect,
    pub target: Rect,
    start_time: Instant,
    duration:   Duration,
    easing:     Easing,
}

impl Animation {
    pub fn new(start: Rect, target: Rect, duration: Duration, easing: Easing) -> Self {
        Self { start, target, start_time: Instant::now(), duration, easing }
    }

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

    /// Redirect from current position toward a new target, preserving the
    /// original duration so speed stays consistent.
    pub fn redirect(&mut self, new_target: Rect, now: Instant) {
        self.start      = self.sample(now);
        self.target     = new_target;
        self.start_time = now;
    }
}

// ─── AnimationEngine ──────────────────────────────────────────────────────────

pub struct AnimationEngine {
    active:       HashMap<u64, Animation>,
    pub duration: Duration,
    pub easing:   Easing,
    /// When true, set_target() is a no-op — windows snap via snap_batch.
    pub snap:     bool,
}

impl AnimationEngine {
    pub fn new(duration: Duration, easing: Easing) -> Self {
        Self { active: HashMap::new(), duration, easing, snap: false }
    }

    pub fn set_target(&mut self, id: u64, from: Rect, target: Rect) {
        if self.snap || self.duration.is_zero() { return; }
        if let Some(anim) = self.active.get_mut(&id) {
            if anim.target != target {
                anim.redirect(target, Instant::now());
            }
        } else if from != target {
            self.active.insert(id, Animation::new(from, target, self.duration, self.easing));
        }
    }

    pub fn clear(&mut self, id: u64) { self.active.remove(&id); }

    /// Returns `(ongoing, finished)` where `ongoing` is every active animation's
    /// current interpolated rect (including the final-frame rect for animations
    /// that just completed), and `finished` is the IDs of animations that
    /// completed on this tick and have been removed from the active set.
    pub fn tick(&mut self) -> (Vec<(u64, Rect)>, Vec<u64>) {
        let now = Instant::now();
        let mut ongoing  = Vec::with_capacity(self.active.len());
        let mut finished = Vec::new();
        self.active.retain(|&id, anim| {
            let done = anim.is_done(now);
            ongoing.push((id, anim.sample(now)));
            if done { finished.push(id); }
            !done
        });
        (ongoing, finished)
    }

    pub fn is_animating(&self, id: u64) -> bool { self.active.contains_key(&id) }

    pub fn current_rect(&self, id: u64) -> Option<Rect> {
        self.active.get(&id).map(|a| a.sample(Instant::now()))
    }

    pub fn is_idle(&self) -> bool { self.active.is_empty() }
}
