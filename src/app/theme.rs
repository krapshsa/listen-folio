use crate::app_dirs;
use gpui::{BoxShadow, Hsla, WindowAppearance, point, px};
use std::{
    f32::consts::PI,
    time::{Duration, Instant},
};

const TRANSITION_DURATION: Duration = Duration::from_millis(240);
const MIN_INTERRUPTED_DURATION: Duration = Duration::from_millis(80);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Theme {
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Palette {
    pub ink: u32,
    pub muted: u32,
    pub line: u32,
    pub panel: u32,
    pub surface: u32,
    pub callout: u32,
    pub hover: u32,
    pub highlight: u32,
    pub review: u32,
    pub vocabulary_number: u32,
    pub ready: u32,
    pub danger: u32,
    pub danger_fill: u32,
    pub danger_hover: u32,
    pub danger_active: u32,
    pub danger_ink: u32,
    pub outline: u32,
    pub primary_hover: u32,
    pub youtube_red: u32,
    pub youtube_play: u32,
    pub video_stage: u32,
    pub caption_backdrop: u32,
    pub caption_ink: u32,
    pub caption_highlight_bg: u32,
    pub caption_highlight_ink: u32,
    pub caption_review: u32,
    pub caption_vocabulary_number: u32,
}

impl Palette {
    fn lerp(from: Self, to: Self, t: f32) -> Self {
        Self {
            ink: lerp_rgb(from.ink, to.ink, t),
            muted: lerp_rgb(from.muted, to.muted, t),
            line: lerp_rgb(from.line, to.line, t),
            panel: lerp_rgb(from.panel, to.panel, t),
            surface: lerp_rgb(from.surface, to.surface, t),
            callout: lerp_rgb(from.callout, to.callout, t),
            hover: lerp_rgb(from.hover, to.hover, t),
            highlight: lerp_rgb(from.highlight, to.highlight, t),
            review: lerp_rgb(from.review, to.review, t),
            vocabulary_number: lerp_rgb(from.vocabulary_number, to.vocabulary_number, t),
            ready: lerp_rgb(from.ready, to.ready, t),
            danger: lerp_rgb(from.danger, to.danger, t),
            danger_fill: lerp_rgb(from.danger_fill, to.danger_fill, t),
            danger_hover: lerp_rgb(from.danger_hover, to.danger_hover, t),
            danger_active: lerp_rgb(from.danger_active, to.danger_active, t),
            danger_ink: lerp_rgb(from.danger_ink, to.danger_ink, t),
            outline: lerp_rgb(from.outline, to.outline, t),
            primary_hover: lerp_rgb(from.primary_hover, to.primary_hover, t),
            youtube_red: lerp_rgb(from.youtube_red, to.youtube_red, t),
            youtube_play: lerp_rgb(from.youtube_play, to.youtube_play, t),
            video_stage: lerp_rgb(from.video_stage, to.video_stage, t),
            caption_backdrop: lerp_rgb(from.caption_backdrop, to.caption_backdrop, t),
            caption_ink: lerp_rgb(from.caption_ink, to.caption_ink, t),
            caption_highlight_bg: lerp_rgb(from.caption_highlight_bg, to.caption_highlight_bg, t),
            caption_highlight_ink: lerp_rgb(
                from.caption_highlight_ink,
                to.caption_highlight_ink,
                t,
            ),
            caption_review: lerp_rgb(from.caption_review, to.caption_review, t),
            caption_vocabulary_number: lerp_rgb(
                from.caption_vocabulary_number,
                to.caption_vocabulary_number,
                t,
            ),
        }
    }
}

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
struct ThemeTransition {
    start: f32,
    target: f32,
    started_at: Instant,
    duration: Duration,
}

impl ThemeTransition {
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

pub(super) struct ThemeAnimator {
    darkness: f32,
    transition: Option<ThemeTransition>,
    frame_scheduled: bool,
}

impl ThemeAnimator {
    pub(super) fn new(theme: Theme) -> Self {
        Self {
            darkness: theme.darkness(),
            transition: None,
            frame_scheduled: false,
        }
    }

    pub(super) fn darkness(&self) -> f32 {
        self.darkness
    }

    pub(super) fn palette(&self) -> Palette {
        Theme::palette_for_darkness(self.darkness)
    }

    pub(super) fn icon_angle(&self) -> f32 {
        self.darkness * PI
    }

    pub(super) fn is_animating(&self) -> bool {
        self.transition.is_some()
    }

    pub(super) fn is_frame_scheduled(&self) -> bool {
        self.frame_scheduled
    }

    pub(super) fn snap(&mut self, target: Theme) {
        self.darkness = target.darkness();
        self.transition = None;
    }

    pub(super) fn transition_to(&mut self, target: Theme, now: Instant) {
        let target_darkness = target.darkness();
        if let Some(active) = self.transition {
            let (sampled, _) = active.sample(now);
            self.darkness = sampled;
        }
        let distance = (target_darkness - self.darkness).abs();
        if distance <= f32::EPSILON {
            self.snap(target);
            return;
        }
        let duration = TRANSITION_DURATION
            .mul_f32(distance)
            .max(MIN_INTERRUPTED_DURATION);
        self.transition = Some(ThemeTransition {
            start: self.darkness,
            target: target_darkness,
            started_at: now,
            duration,
        });
    }

    pub(super) fn advance(&mut self, now: Instant) {
        let Some(active) = self.transition else {
            return;
        };
        let (sampled, finished) = active.sample(now);
        self.darkness = sampled;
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

impl Theme {
    pub fn preferred(appearance: WindowAppearance) -> Self {
        let saved =
            app_dirs::config_dir().and_then(|dir| std::fs::read_to_string(dir.join("theme")));
        let saved = match saved {
            Ok(saved) => Some(saved),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                log::warn!(target: "外觀", "無法讀取外觀設定：{error}");
                None
            }
        };
        match (saved.as_deref().map(str::trim), appearance) {
            (Some("dark"), _) => Self::Dark,
            (Some("light"), _) => Self::Light,
            (_, WindowAppearance::Dark | WindowAppearance::VibrantDark) => Self::Dark,
            _ => Self::Light,
        }
    }

    pub fn toggle(self) -> Self {
        match self {
            Self::Light => Self::Dark,
            Self::Dark => Self::Light,
        }
    }

    pub(super) const fn darkness(self) -> f32 {
        match self {
            Self::Light => 0.,
            Self::Dark => 1.,
        }
    }

    pub fn save(self) -> std::io::Result<()> {
        app_dirs::write_config(
            "theme",
            if matches!(self, Self::Dark) {
                "dark"
            } else {
                "light"
            },
        )
    }

    pub(super) fn palette_for_darkness(darkness: f32) -> Palette {
        if darkness <= 0. {
            Self::Light.palette()
        } else if darkness >= 1. {
            Self::Dark.palette()
        } else {
            Palette::lerp(Self::Light.palette(), Self::Dark.palette(), darkness)
        }
    }

    pub(super) fn palette(self) -> Palette {
        match self {
            Self::Light => Palette {
                ink: 0x262626,
                muted: 0x6b6b6b,
                line: 0xe8e8e8,
                panel: 0xf7f7f7,
                surface: 0xffffff,
                callout: 0xffffff,
                hover: 0xefefef,
                highlight: 0xe5e5e5,
                review: 0x9c7400,
                vocabulary_number: 0x285e96,
                ready: 0x2b734a,
                danger: 0xb43e47,
                danger_fill: 0xb43e47,
                danger_hover: 0x9c323b,
                danger_active: 0x872931,
                danger_ink: 0xffffff,
                outline: 0xc0c0c0,
                primary_hover: 0x404040,
                youtube_red: 0xff0033,
                youtube_play: 0xffffff,
                video_stage: 0x0e0e10,
                caption_backdrop: 0x101012,
                caption_ink: 0xf5f5f5,
                caption_highlight_bg: 0xffffff,
                caption_highlight_ink: 0x161616,
                caption_review: 0xf0c14b,
                caption_vocabulary_number: 0x94bdf2,
            },
            Self::Dark => Palette {
                ink: 0xe9e9e9,
                muted: 0xa3a3a3,
                line: 0x333333,
                panel: 0x222222,
                surface: 0x191919,
                callout: 0x222222,
                hover: 0x303030,
                highlight: 0x3c3c3c,
                review: 0xf0c14b,
                vocabulary_number: 0x94bdf2,
                ready: 0x76d19e,
                danger: 0xf07a82,
                danger_fill: 0xc23842,
                danger_hover: 0xd1444e,
                danger_active: 0xa82e37,
                danger_ink: 0xffffff,
                outline: 0x575757,
                primary_hover: 0xcdcdcd,
                youtube_red: 0xff0033,
                youtube_play: 0xffffff,
                video_stage: 0x0b0b0c,
                caption_backdrop: 0x101012,
                caption_ink: 0xf5f5f5,
                caption_highlight_bg: 0xffffff,
                caption_highlight_ink: 0x161616,
                caption_review: 0xf0c14b,
                caption_vocabulary_number: 0x94bdf2,
            },
        }
    }

    pub(super) fn radial_shadows_for_darkness(darkness: f32) -> Vec<BoxShadow> {
        let t = darkness.clamp(0., 1.);
        let ambient = 0.14 + (0.50 - 0.14) * t;
        let contact = 0.08 + (0.30 - 0.08) * t;
        vec![
            BoxShadow {
                color: Hsla::black().opacity(ambient),
                offset: point(px(0.), px(8.)),
                blur_radius: px(24.),
                spread_radius: px(-2.),
            },
            BoxShadow {
                color: Hsla::black().opacity(contact),
                offset: point(px(0.), px(2.)),
                blur_radius: px(6.),
                spread_radius: px(0.),
            },
        ]
    }
}

fn ease_out_cubic(t: f32) -> f32 {
    let inverse = 1. - t.clamp(0., 1.);
    1. - inverse * inverse * inverse
}

fn lerp_channel(from: u8, to: u8, t: f32) -> u8 {
    let from = f32::from(from);
    let to = f32::from(to);
    (from + (to - from) * t).round().clamp(0., 255.) as u8
}

fn lerp_rgb(from: u32, to: u32, t: f32) -> u32 {
    if from == to {
        return from;
    }
    let r = lerp_channel(((from >> 16) & 0xff) as u8, ((to >> 16) & 0xff) as u8, t);
    let g = lerp_channel(((from >> 8) & 0xff) as u8, ((to >> 8) & 0xff) as u8, t);
    let b = lerp_channel((from & 0xff) as u8, (to & 0xff) as u8, t);
    (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn palette_for_darkness_matches_exact_theme_endpoints() {
        assert_eq!(Theme::palette_for_darkness(0.), Theme::Light.palette());
        assert_eq!(Theme::palette_for_darkness(-0.5), Theme::Light.palette());
        assert_eq!(Theme::palette_for_darkness(1.), Theme::Dark.palette());
        assert_eq!(Theme::palette_for_darkness(1.5), Theme::Dark.palette());
    }

    #[test]
    fn lerp_rgb_interpolates_channels_and_preserves_equal_colors() {
        assert_eq!(lerp_rgb(0xff0033, 0xff0033, 0.5), 0xff0033);
        assert_eq!(lerp_rgb(0x000000, 0xffffff, 0.), 0x000000);
        assert_eq!(lerp_rgb(0x000000, 0xffffff, 1.), 0xffffff);
        assert_eq!(lerp_rgb(0x002040, 0x406080, 0.5), 0x204060);
    }

    #[test]
    fn animator_advances_smoothly_and_finishes_at_target() {
        let start = Instant::now();
        let mut animator = ThemeAnimator::new(Theme::Light);
        animator.transition_to(Theme::Dark, start);
        assert!(animator.is_animating());
        assert_eq!(animator.darkness(), 0.);
        assert_eq!(animator.icon_angle(), 0.);

        animator.advance(start + Duration::from_millis(120));
        assert!(animator.is_animating());
        let midpoint = animator.darkness();
        assert!(midpoint > 0.5 && midpoint < 1.);
        assert!((animator.icon_angle() - midpoint * PI).abs() < 1e-6);

        animator.advance(start + TRANSITION_DURATION);
        assert!(!animator.is_animating());
        assert_eq!(animator.darkness(), 1.);
        assert!((animator.icon_angle() - PI).abs() < 1e-6);
        assert_eq!(animator.palette(), Theme::Dark.palette());
    }

    #[test]
    fn animator_reverses_from_sampled_value_when_interrupted() {
        let start = Instant::now();
        let mut animator = ThemeAnimator::new(Theme::Light);
        animator.transition_to(Theme::Dark, start);

        let interrupt_at = start + Duration::from_millis(60);
        animator.transition_to(Theme::Light, interrupt_at);
        assert!(animator.is_animating());
        let sampled_at_interrupt = animator.darkness();
        assert!(sampled_at_interrupt > 0. && sampled_at_interrupt < 1.);

        animator.advance(interrupt_at + Duration::from_millis(30));
        assert!(animator.is_animating());
        assert!(animator.darkness() < sampled_at_interrupt);

        animator.advance(interrupt_at + TRANSITION_DURATION);
        assert!(!animator.is_animating());
        assert_eq!(animator.darkness(), 0.);
    }

    #[test]
    fn animator_snap_updates_immediately_without_animating() {
        let start = Instant::now();
        let mut animator = ThemeAnimator::new(Theme::Light);
        animator.snap(Theme::Dark);
        assert!(!animator.is_animating());
        assert_eq!(animator.darkness(), 1.);
        assert_eq!(animator.palette(), Theme::Dark.palette());
        animator.advance(start + Duration::from_millis(16));
        assert!(!animator.is_animating());
    }
}
