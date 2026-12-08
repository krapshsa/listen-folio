use std::time::{Duration, Instant};

const MIN_INTERRUPTED_DURATION: Duration = Duration::from_millis(80);

#[cfg(windows)]
const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn SystemParametersInfoW(
        ui_action: u32,
        ui_param: u32,
        pv_param: *mut std::ffi::c_void,
        f_win_ini: u32,
    ) -> i32;
}

#[derive(Clone, Copy)]
struct ScalarTransition {
    start: f32,
    target: f32,
    started_at: Instant,
    duration: Duration,
}

impl ScalarTransition {
    fn sample(self, now: Instant) -> (f32, bool) {
        let elapsed = now.saturating_duration_since(self.started_at);
        if elapsed >= self.duration {
            return (self.target, true);
        }
        let linear = (elapsed.as_secs_f32() / self.duration.as_secs_f32()).clamp(0., 1.);
        let eased = ease_out_cubic(linear);
        (self.start + (self.target - self.start) * eased, false)
    }
}

pub(super) struct ScalarAnimator {
    value: f32,
    transition: Option<ScalarTransition>,
    duration: Duration,
    frame_scheduled: bool,
}

impl ScalarAnimator {
    pub(super) fn new(initial: f32, duration: Duration) -> Self {
        Self {
            value: initial.clamp(0., 1.),
            transition: None,
            duration,
            frame_scheduled: false,
        }
    }

    pub(super) fn value(&self) -> f32 {
        self.value
    }

    pub(super) fn is_animating(&self) -> bool {
        self.transition.is_some()
    }

    pub(super) fn is_frame_scheduled(&self) -> bool {
        self.frame_scheduled
    }

    pub(super) fn snap(&mut self, target: f32) {
        self.value = target.clamp(0., 1.);
        self.transition = None;
    }

    pub(super) fn animate_to(&mut self, target: f32, now: Instant) {
        if animations_enabled() {
            self.transition_to(target, now);
        } else {
            self.snap(target);
        }
    }

    pub(super) fn transition_to(&mut self, target: f32, now: Instant) {
        let target = target.clamp(0., 1.);
        if let Some(active) = self.transition {
            let (sampled, _) = active.sample(now);
            self.value = sampled;
        }
        let distance = (target - self.value).abs();
        if distance <= f32::EPSILON {
            self.snap(target);
            return;
        }
        let duration = self
            .duration
            .mul_f32(distance)
            .max(MIN_INTERRUPTED_DURATION);
        self.transition = Some(ScalarTransition {
            start: self.value,
            target,
            started_at: now,
            duration,
        });
    }

    pub(super) fn advance(&mut self, now: Instant) {
        let Some(active) = self.transition else {
            return;
        };
        let (sampled, finished) = active.sample(now);
        self.value = sampled;
        if finished {
            self.transition = None;
        }
    }

    pub(super) fn mark_frame_scheduled(&mut self) {
        self.frame_scheduled = true;
    }

    pub(super) fn clear_frame_scheduled(&mut self) {
        self.frame_scheduled = false;
    }
}

pub(super) fn animations_enabled() -> bool {
    #[cfg(windows)]
    {
        let mut enabled: i32 = 1;
        // SAFETY: `enabled` is an initialized `i32` matching Win32's `BOOL` out-parameter.
        let ok = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                (&raw mut enabled).cast::<std::ffi::c_void>(),
                0,
            )
        };
        ok == 0 || enabled != 0
    }
    #[cfg(not(windows))]
    {
        true
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let inverse = 1. - t.clamp(0., 1.);
    1. - inverse * inverse * inverse
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEST_DURATION: Duration = Duration::from_millis(240);

    #[test]
    fn animator_advances_smoothly_and_finishes_at_target() {
        let start = Instant::now();
        let mut animator = ScalarAnimator::new(0., TEST_DURATION);
        animator.transition_to(1., start);
        assert!(animator.is_animating());
        assert_eq!(animator.value(), 0.);

        animator.advance(start + Duration::from_millis(120));
        assert!(animator.is_animating());
        let midpoint = animator.value();
        assert!(midpoint > 0.5 && midpoint < 1.);

        animator.advance(start + TEST_DURATION);
        assert!(!animator.is_animating());
        assert_eq!(animator.value(), 1.);
    }

    #[test]
    fn animator_reverses_from_sampled_value_when_interrupted() {
        let start = Instant::now();
        let mut animator = ScalarAnimator::new(0., TEST_DURATION);
        animator.transition_to(1., start);

        let interrupt_at = start + Duration::from_millis(60);
        animator.transition_to(0., interrupt_at);
        assert!(animator.is_animating());
        let sampled_at_interrupt = animator.value();
        assert!(sampled_at_interrupt > 0. && sampled_at_interrupt < 1.);

        animator.advance(interrupt_at + Duration::from_millis(30));
        assert!(animator.is_animating());
        assert!(animator.value() < sampled_at_interrupt);

        animator.advance(interrupt_at + TEST_DURATION);
        assert!(!animator.is_animating());
        assert_eq!(animator.value(), 0.);
    }

    #[test]
    fn animator_snap_updates_immediately_without_animating() {
        let start = Instant::now();
        let mut animator = ScalarAnimator::new(0., TEST_DURATION);
        animator.snap(1.);
        assert!(!animator.is_animating());
        assert_eq!(animator.value(), 1.);
        animator.advance(start + Duration::from_millis(16));
        assert!(!animator.is_animating());
    }
}
