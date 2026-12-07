use crate::app::{
    theme::Theme,
    ui::{Palette, polar},
};
use gpui::{prelude::*, *};
use std::f32::consts::TAU;

const CARD_WIDTH: f32 = 320.;
const CARD_HEIGHT: f32 = 138.;
const FAN_BLADES: usize = 13;

#[derive(Clone, Debug, PartialEq, Eq)]
struct GpuBadge {
    header: String,
    series: String,
    model: String,
    suffix: Option<String>,
}

impl GpuBadge {
    fn from_name(name: &str) -> Self {
        let trimmed = name.trim();
        let (header, (series, remainder)) = parse_vendor_and_series(trimmed);

        let tokens: Vec<&str> = remainder
            .split_whitespace()
            .filter(|token| {
                !token.eq_ignore_ascii_case("GPU") && !token.eq_ignore_ascii_case("Graphics")
            })
            .collect();

        let (model, suffix) = match tokens.as_slice() {
            [] => (series.to_owned(), None),
            [first] => ((*first).to_owned(), None),
            [first, tail @ ..] => {
                let tail_text = format_suffix(tail);
                (
                    (*first).to_owned(),
                    (!tail_text.is_empty()).then_some(tail_text),
                )
            }
        };

        Self {
            header: header.to_owned(),
            series: series.to_owned(),
            model,
            suffix,
        }
    }
}

fn parse_vendor_and_series(name: &str) -> (&'static str, (&'static str, &str)) {
    if let Some(without_nvidia) = strip_prefix_ignore_ascii_case(name, "NVIDIA") {
        return parse_nvidia_series(without_nvidia);
    }
    if let Some(rest) = strip_prefix_ignore_ascii_case(name, "GeForce RTX") {
        return ("NVIDIA GEFORCE RTX", ("RTX", rest));
    }
    if let Some(rest) = strip_prefix_ignore_ascii_case(name, "GeForce GTX") {
        return ("NVIDIA GEFORCE GTX", ("GTX", rest));
    }
    if let Some(without_amd) = strip_prefix_ignore_ascii_case(name, "AMD") {
        return parse_amd_series(without_amd);
    }
    if let Some(rest) = strip_prefix_ignore_ascii_case(name, "Radeon RX") {
        return ("AMD RADEON RX", ("RX", rest));
    }
    if let Some(rest) = strip_prefix_ignore_ascii_case(name, "Radeon") {
        return ("AMD RADEON", ("RADEON", rest));
    }
    if let Some(without_intel) = strip_prefix_ignore_ascii_case(name, "Intel(R)")
        .or_else(|| strip_prefix_ignore_ascii_case(name, "Intel"))
    {
        return parse_intel_series(without_intel);
    }
    ("GPU", ("GPU", name))
}

fn parse_nvidia_series(name: &str) -> (&'static str, (&'static str, &str)) {
    if let Some(rest) = strip_prefix_ignore_ascii_case(name, "GeForce RTX") {
        ("NVIDIA GEFORCE RTX", ("RTX", rest))
    } else if let Some(rest) = strip_prefix_ignore_ascii_case(name, "GeForce GTX") {
        ("NVIDIA GEFORCE GTX", ("GTX", rest))
    } else if let Some(rest) = strip_prefix_ignore_ascii_case(name, "GeForce") {
        ("NVIDIA GEFORCE", ("GEFORCE", rest))
    } else if let Some(rest) = strip_prefix_ignore_ascii_case(name, "RTX") {
        ("NVIDIA RTX", ("RTX", rest))
    } else if let Some(rest) = strip_prefix_ignore_ascii_case(name, "Quadro") {
        ("NVIDIA QUADRO", ("QUADRO", rest))
    } else if let Some(rest) = strip_prefix_ignore_ascii_case(name, "TITAN") {
        ("NVIDIA TITAN", ("TITAN", rest))
    } else {
        ("NVIDIA", ("NVIDIA", name))
    }
}

fn parse_amd_series(name: &str) -> (&'static str, (&'static str, &str)) {
    if let Some(rest) = strip_prefix_ignore_ascii_case(name, "Radeon RX") {
        ("AMD RADEON RX", ("RX", rest))
    } else if let Some(rest) = strip_prefix_ignore_ascii_case(name, "Radeon PRO") {
        ("AMD RADEON PRO", ("PRO", rest))
    } else if let Some(rest) = strip_prefix_ignore_ascii_case(name, "Radeon(TM)")
        .or_else(|| strip_prefix_ignore_ascii_case(name, "Radeon"))
    {
        ("AMD RADEON", ("RADEON", rest))
    } else {
        ("AMD", ("AMD", name))
    }
}

fn parse_intel_series(name: &str) -> (&'static str, (&'static str, &str)) {
    if let Some(rest) = strip_prefix_ignore_ascii_case(name, "Arc(TM)")
        .or_else(|| strip_prefix_ignore_ascii_case(name, "Arc"))
    {
        ("INTEL ARC", ("ARC", rest))
    } else if let Some(rest) = strip_prefix_ignore_ascii_case(name, "Iris(R) Xe")
        .or_else(|| strip_prefix_ignore_ascii_case(name, "Iris Xe"))
    {
        ("INTEL IRIS XE", ("IRIS", rest))
    } else if let Some(rest) = strip_prefix_ignore_ascii_case(name, "UHD") {
        ("INTEL UHD", ("UHD", rest))
    } else {
        ("INTEL", ("INTEL", name))
    }
}

fn strip_prefix_ignore_ascii_case<'a>(value: &'a str, prefix: &str) -> Option<&'a str> {
    let head = value.get(..prefix.len())?;
    if !head.eq_ignore_ascii_case(prefix) {
        return None;
    }
    let rest = &value[prefix.len()..];
    if rest.is_empty() || rest.starts_with(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

fn format_suffix(tokens: &[&str]) -> String {
    let mut parts = Vec::new();
    for &token in tokens {
        if token.eq_ignore_ascii_case("Generation") {
            continue;
        }
        if token.eq_ignore_ascii_case("Ti") {
            parts.push("Ti".to_owned());
        } else {
            parts.push(token.to_ascii_uppercase());
        }
    }
    parts.join(" ")
}

pub(super) fn gpu_showcase_card(
    gpu_name: &str,
    gpu_active: bool,
    palette: Palette,
    theme: Theme,
) -> Div {
    let badge = GpuBadge::from_name(gpu_name);
    let accent = if gpu_active {
        rgb(palette.ready)
    } else {
        rgb(palette.muted)
    };
    let dark_theme = matches!(theme, Theme::Dark);

    div()
        .w_full()
        .px_6()
        .py_5()
        .rounded_lg()
        .bg(rgb(palette.panel))
        .border_1()
        .border_color(rgb(palette.line))
        .flex()
        .flex_col()
        .items_center()
        .gap_3()
        .child(
            div()
                .text_size(px(11.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(accent)
                .child(badge.header.clone()),
        )
        .child(
            div()
                .relative()
                .w(px(CARD_WIDTH))
                .h(px(CARD_HEIGHT))
                .child(gpu_vector_canvas(gpu_active, dark_theme, palette))
                .child(center_badge_overlay(badge, gpu_active, palette)),
        )
}

fn center_badge_overlay(badge: GpuBadge, gpu_active: bool, palette: Palette) -> Div {
    let model_text_size = if badge.model.len() <= 5 {
        px(18.)
    } else if badge.model.len() <= 7 {
        px(14.)
    } else {
        px(12.)
    };
    div()
        .absolute()
        .left(px(124.))
        .top(px(14.))
        .w(px(84.))
        .h(px(74.))
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(1.))
        .child(
            div()
                .text_size(px(9.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(0x9ca3af))
                .child(badge.series),
        )
        .child(
            div()
                .text_size(model_text_size)
                .line_height(px(20.))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(0xf4f6f9))
                .child(badge.model),
        )
        .when_some(badge.suffix, |center, suffix| {
            center.child(
                div()
                    .text_size(px(9.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(if gpu_active {
                        rgb(palette.ready)
                    } else {
                        rgb(0xb8bec8)
                    })
                    .child(suffix),
            )
        })
}

fn gpu_vector_canvas(gpu_active: bool, dark_theme: bool, palette: Palette) -> Canvas<()> {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut painter = GpuPainter {
                origin: bounds.origin,
                window,
            };
            painter.shadow(dark_theme);
            painter.pcie_bracket(dark_theme);
            painter.pcie_connector();
            painter.shroud(dark_theme, gpu_active, palette);
            painter.fan(point(px(82.), px(54.)));
            painter.fan(point(px(250.), px(54.)));
        },
    )
    .size_full()
}

struct GpuPainter<'a> {
    origin: Point<Pixels>,
    window: &'a mut Window,
}

impl GpuPainter<'_> {
    fn shadow(&mut self, dark_theme: bool) {
        let opacity = if dark_theme { 0.34 } else { 0.14 };
        self.ellipse(
            point(px(166.), px(130.)),
            point(px(118.), px(5.5)),
            Hsla::black().opacity(opacity),
        );
    }

    fn pcie_bracket(&mut self, dark_theme: bool) {
        let metal_dark = if dark_theme { rgb(0x9aa0aa) } else { rgb(0x7c838e) };
        let metal_light = if dark_theme { rgb(0xd7dbe1) } else { rgb(0xb8bec8) };
        let outline = if dark_theme { rgb(0x0b0c0e) } else { rgb(0x4b515b) };

        self.rect((12., 14., 22., 3.5), 1., metal_light);
        self.rect((12., 14., 22., 1.2), 0.5, outline);

        let mut spine = PathBuilder::fill();
        spine.move_to(self.origin + point(px(27.5), px(14.)));
        spine.line_to(self.origin + point(px(32.5), px(14.)));
        spine.line_to(self.origin + point(px(32.5), px(120.)));
        spine.line_to(self.origin + point(px(30.8), px(126.)));
        spine.line_to(self.origin + point(px(28.2), px(126.)));
        spine.line_to(self.origin + point(px(27.5), px(121.)));
        spine.close();
        if let Ok(path) = spine.build() {
            self.window.paint_path(
                path,
                linear_gradient(
                    90.,
                    linear_color_stop(metal_light, 0.),
                    linear_color_stop(metal_dark, 1.),
                ),
            );
        }

        self.rect((28., 95., 18., 7.), 1.5, outline);
        self.rect((29.5, 96.5, 15., 4.), 1., metal_dark);
    }

    fn pcie_connector(&mut self) {
        let pcb = rgb(0x1b1d22);
        let gold = linear_gradient(
            180.,
            linear_color_stop(rgb(0xe8c474), 0.),
            linear_color_stop(rgb(0xc69442), 1.),
        );

        self.rect((64., 100., 13., 12.), 1., pcb);
        self.rect((77., 100., 4., 6.), 0., pcb);
        self.rect((81., 100., 88., 12.), 1., pcb);
        self.rect((169., 100., 3., 5.), 0., pcb);
        self.rect((172., 100., 11., 10.5), 1., pcb);

        self.pin_row(65.5, 4, 7.5, gold);
        self.pin_row(82.5, 28, 7.5, gold);
        self.pin_row(173.5, 3, 6.2, gold);
    }

    fn pin_row(&mut self, start_x: f32, count: usize, height: f32, color: Background) {
        for index in 0..count {
            let x = start_x + (index as f32) * 3.0;
            self.rect((x, 103.5, 1.8, height), 0.4, color);
        }
    }

    fn shroud(&mut self, dark_theme: bool, gpu_active: bool, palette: Palette) {
        let border = if dark_theme { rgb(0x0c0d10) } else { rgb(0x9ca3af) };
        let body_fill = linear_gradient(
            180.,
            linear_color_stop(rgb(0xedeff2), 0.),
            linear_color_stop(rgb(0xcfd4dc), 1.),
        );

        let outer_bounds =
            Bounds::new(self.origin + point(px(32.), px(8.)), size(px(268.), px(92.)));
        self.window.paint_quad(PaintQuad {
            bounds: outer_bounds,
            corner_radii: px(5.).into(),
            background: body_fill,
            border_widths: px(1.).into(),
            border_color: border.into(),
            border_style: BorderStyle::Solid,
        });

        let wing_fill = linear_gradient(
            180.,
            linear_color_stop(rgb(0xf5f7fa), 0.),
            linear_color_stop(rgb(0xdbe0e7), 1.),
        );
        self.rect((36., 12., 68., 84.), 2.5, wing_fill);
        self.rect((228., 12., 68., 84.), 2.5, wing_fill);

        let center_fill = linear_gradient(
            180.,
            linear_color_stop(rgb(0x1b1d22), 0.),
            linear_color_stop(rgb(0x101114), 1.),
        );
        self.rect((104., 10., 124., 88.), 1.5, center_fill);
        self.rect((104., 9.5, 124., 2.2), 0., rgb(0xe6e9ee));
        self.rect((104., 96.3, 124., 2.2), 0., rgb(0xcbd0d8));

        let led_color = if gpu_active {
            rgb(palette.ready)
        } else {
            rgb(0x343842)
        };
        self.rect((152., 87.5, 28., 2.2), 1.1, led_color);
    }

    fn fan(&mut self, center: Point<Pixels>) {
        self.circle(center, px(40.5), rgb(0x0d0e11));
        self.fan_blades(center);
        self.stroke_circle(center, px(39.3), px(1.4), rgb(0x090a0c));
        self.stroke_circle(center, px(40.6), px(2.3), rgb(0xedf0f4));
        self.stroke_circle(
            center,
            px(41.9),
            px(0.9),
            Hsla::from(rgb(0x88909c)).opacity(0.45),
        );
        self.fan_hub(center);
    }

    fn fan_blades(&mut self, center: Point<Pixels>) {
        let step = TAU / FAN_BLADES as f32;
        let twist = 0.42_f32;
        for index in 0..FAN_BLADES {
            let base = index as f32 * step;
            self.blade(
                center,
                (base, base + step * 0.62, twist),
                (13.5, 26.5, 38.8),
                rgb(0x23262d),
            );
            self.blade(
                center,
                (base, base + step * 0.24, twist),
                (14.0, 26.5, 38.4),
                rgb(0x393e48),
            );
        }
    }

    fn fan_hub(&mut self, center: Point<Pixels>) {
        self.circle(center, px(14.6), rgb(0x16181d));
        self.circle(
            center,
            px(13.3),
            linear_gradient(
                135.,
                linear_color_stop(rgb(0xf6f8fb), 0.),
                linear_color_stop(rgb(0xb8c0ca), 1.),
            ),
        );
        self.stroke_circle(
            center,
            px(9.8),
            px(0.9),
            Hsla::from(rgb(0x88909c)).opacity(0.55),
        );
        self.circle(
            center,
            px(9.0),
            linear_gradient(
                150.,
                linear_color_stop(rgb(0xffffff), 0.),
                linear_color_stop(rgb(0xd7dce4), 1.),
            ),
        );
    }

    fn blade(
        &mut self,
        center: Point<Pixels>,
        angles: (f32, f32, f32),
        radii: (f32, f32, f32),
        color: impl Into<Background>,
    ) {
        let abs_center = self.origin + center;
        let (a0, a1, twist) = angles;
        let (r_in, r_mid, r_out) = radii;
        let p_in0 = polar(abs_center, r_in, a0);
        let p_in1 = polar(abs_center, r_in, a1);
        let p_out0 = polar(abs_center, r_out, a0 + twist);
        let p_out1 = polar(abs_center, r_out, a1 + twist);
        let ctrl_outer = polar(abs_center, r_mid, a1 + twist * 0.42);
        let ctrl_inner = polar(abs_center, r_mid, a0 + twist * 0.42);

        let mut path = PathBuilder::fill();
        path.move_to(p_in0);
        path.line_to(p_in1);
        path.curve_to(p_out1, ctrl_outer);
        path.line_to(p_out0);
        path.curve_to(p_in0, ctrl_inner);
        path.close();
        if let Ok(path) = path.build() {
            self.window.paint_path(path, color);
        }
    }

    fn rect(&mut self, (x, y, width, height): (f32, f32, f32, f32), radius: f32, color: impl Into<Background>) {
        let bounds = Bounds::new(self.origin + point(px(x), px(y)), size(px(width), px(height)));
        self.window.paint_quad(fill(bounds, color).corner_radii(px(radius)));
    }

    fn circle(&mut self, center: Point<Pixels>, radius: Pixels, color: impl Into<Background>) {
        self.ellipse(center, point(radius, radius), color);
    }

    fn ellipse(&mut self, center: Point<Pixels>, radii: Point<Pixels>, color: impl Into<Background>) {
        let abs = self.origin + center;
        let left = point(abs.x - radii.x, abs.y);
        let right = point(abs.x + radii.x, abs.y);
        let mut path = PathBuilder::fill();
        path.move_to(left);
        path.arc_to(radii, px(0.), false, true, right);
        path.arc_to(radii, px(0.), false, true, left);
        path.close();
        if let Ok(path) = path.build() {
            self.window.paint_path(path, color);
        }
    }

    fn stroke_circle(
        &mut self,
        center: Point<Pixels>,
        radius: Pixels,
        width: Pixels,
        color: impl Into<Background>,
    ) {
        let abs = self.origin + center;
        let left = point(abs.x - radius, abs.y);
        let right = point(abs.x + radius, abs.y);
        let mut path = PathBuilder::stroke(width);
        path.move_to(left);
        path.arc_to(point(radius, radius), px(0.), false, true, right);
        path.arc_to(point(radius, radius), px(0.), false, true, left);
        path.close();
        if let Ok(path) = path.build() {
            self.window.paint_path(path, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::GpuBadge;

    #[test]
    fn parses_geforce_rtx_and_suffix_variants() {
        assert_eq!(
            GpuBadge::from_name("NVIDIA GeForce RTX 4080"),
            GpuBadge {
                header: "NVIDIA GEFORCE RTX".into(),
                series: "RTX".into(),
                model: "4080".into(),
                suffix: None,
            }
        );
        assert_eq!(
            GpuBadge::from_name("NVIDIA GeForce RTX 4070 Ti SUPER"),
            GpuBadge {
                header: "NVIDIA GEFORCE RTX".into(),
                series: "RTX".into(),
                model: "4070".into(),
                suffix: Some("Ti SUPER".into()),
            }
        );
        assert_eq!(
            GpuBadge::from_name("NVIDIA GeForce RTX 2080 Ti"),
            GpuBadge {
                header: "NVIDIA GEFORCE RTX".into(),
                series: "RTX".into(),
                model: "2080".into(),
                suffix: Some("Ti".into()),
            }
        );
        assert_eq!(
            GpuBadge::from_name("NVIDIA GeForce RTX 4060 Laptop GPU"),
            GpuBadge {
                header: "NVIDIA GEFORCE RTX".into(),
                series: "RTX".into(),
                model: "4060".into(),
                suffix: Some("LAPTOP".into()),
            }
        );
    }

    #[test]
    fn parses_gtx_workstation_and_generic_nvidia_models() {
        assert_eq!(
            GpuBadge::from_name("NVIDIA GeForce GTX 1660 SUPER"),
            GpuBadge {
                header: "NVIDIA GEFORCE GTX".into(),
                series: "GTX".into(),
                model: "1660".into(),
                suffix: Some("SUPER".into()),
            }
        );
        assert_eq!(
            GpuBadge::from_name("NVIDIA RTX 4000 Ada Generation"),
            GpuBadge {
                header: "NVIDIA RTX".into(),
                series: "RTX".into(),
                model: "4000".into(),
                suffix: Some("ADA".into()),
            }
        );
        assert_eq!(
            GpuBadge::from_name("NVIDIA Quadro P5000"),
            GpuBadge {
                header: "NVIDIA QUADRO".into(),
                series: "QUADRO".into(),
                model: "P5000".into(),
                suffix: None,
            }
        );
    }

    #[test]
    fn parses_amd_and_intel_gpu_models() {
        assert_eq!(
            GpuBadge::from_name("AMD Radeon RX 7800 XT"),
            GpuBadge {
                header: "AMD RADEON RX".into(),
                series: "RX".into(),
                model: "7800".into(),
                suffix: Some("XT".into()),
            }
        );
        assert_eq!(
            GpuBadge::from_name("Intel(R) Arc(TM) A770 Graphics"),
            GpuBadge {
                header: "INTEL ARC".into(),
                series: "ARC".into(),
                model: "A770".into(),
                suffix: None,
            }
        );
        assert_eq!(
            GpuBadge::from_name("Intel(R) UHD Graphics 770"),
            GpuBadge {
                header: "INTEL UHD".into(),
                series: "UHD".into(),
                model: "770".into(),
                suffix: None,
            }
        );
    }
}
