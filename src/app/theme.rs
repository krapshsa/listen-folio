use crate::app_dirs;
use gpui::{BoxShadow, Hsla, WindowAppearance, point, px};

#[derive(Clone, Copy)]
pub enum Theme {
    Light,
    Dark,
}

#[derive(Clone, Copy)]
pub(super) struct Palette {
    pub ink: u32,
    pub muted: u32,
    pub line: u32,
    pub panel: u32,
    pub surface: u32,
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

    pub(super) fn palette(self) -> Palette {
        match self {
            Self::Light => Palette {
                ink: 0x262626,
                muted: 0x6b6b6b,
                line: 0xe8e8e8,
                panel: 0xf7f7f7,
                surface: 0xffffff,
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

    pub(super) fn radial_shadows(self) -> Vec<BoxShadow> {
        let (ambient, contact) = match self {
            Self::Light => (0.14, 0.08),
            Self::Dark => (0.50, 0.30),
        };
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
