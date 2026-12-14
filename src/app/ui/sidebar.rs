use super::{Palette, button, outline_button, text_tooltip};
use crate::{
    app::Workspace,
    i18n::Text,
    import::ToolStatus,
};
use gpui::{prelude::*, *};

mod callout;
mod history;
pub(super) mod status;

const SIDEBAR_WIDTH: f32 = 232.;
const SIDEBAR_WIDTH_COMPACT: f32 = 164.;
const SIDEBAR_PADDING_Y: f32 = 16.;
const FOOTER_ROW_HEIGHT: Pixels = px(32.);
const FOOTER_ROW_GAP: f32 = 2.;
const FOOTER_TERMINAL_OFFSET: f32 = 17.; // mt_2 (8) + pt_2 (8) + border_t_1 (1)
const FOOTER_ICON_SLOT: Pixels = px(16.);
const CHEVRON_SLOT: Pixels = px(12.);
const ICON_STROKE: Pixels = px(1.25);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsTab {
    General,
    Dictionary,
    Anki,
    Environment,
    Acceleration,
}

impl SettingsTab {
    pub(super) const ALL: [Self; 5] = [
        Self::General,
        Self::Dictionary,
        Self::Anki,
        Self::Environment,
        Self::Acceleration,
    ];

    pub(super) fn id(self) -> &'static str {
        match self {
            Self::General => "settings-tab-general",
            Self::Dictionary => "settings-tab-dictionary",
            Self::Anki => "settings-tab-anki",
            Self::Environment => "settings-tab-environment",
            Self::Acceleration => "settings-tab-acceleration",
        }
    }

    pub(super) fn title(self) -> Text {
        match self {
            Self::General => Text::General,
            Self::Dictionary => Text::Dictionary,
            Self::Anki => Text::AnkiTab,
            Self::Environment => Text::Environment,
            Self::Acceleration => Text::GpuAcceleration,
        }
    }
}

#[derive(Clone, Copy)]
struct FooterMetrics {
    row_padding: Pixels,
    row_gap: Pixels,
    trailing_gap: Pixels,
    badge_padding: Pixels,
    badge_gap: Pixels,
    badge_max_width: Pixels,
}

impl FooterMetrics {
    fn for_sidebar(compact: bool) -> Self {
        if compact {
            Self {
                row_padding: px(8.),
                row_gap: px(6.),
                trailing_gap: px(4.),
                badge_padding: px(5.),
                badge_gap: px(4.),
                badge_max_width: px(64.),
            }
        } else {
            Self {
                row_padding: px(12.),
                row_gap: px(8.),
                trailing_gap: px(6.),
                badge_padding: px(6.),
                badge_gap: px(5.),
                badge_max_width: px(96.),
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Trigger {
    Environment,
    Acceleration,
}

impl Trigger {
    fn title(self) -> Text {
        match self {
            Self::Environment => Text::Environment,
            Self::Acceleration => Text::Acceleration,
        }
    }

    fn icon(self, color: Hsla) -> AnyElement {
        match self {
            Self::Environment => pulse_icon(color),
            Self::Acceleration => chip_icon(color),
        }
    }

    pub(super) fn center_from_bottom(self) -> f32 {
        let row_height = f32::from(FOOTER_ROW_HEIGHT);
        let terminal_block = SIDEBAR_PADDING_Y + row_height + FOOTER_TERMINAL_OFFSET;
        match self {
            Self::Acceleration => terminal_block + row_height / 2.,
            Self::Environment => terminal_block + row_height + FOOTER_ROW_GAP + row_height / 2.,
        }
    }
}

pub(in crate::app) struct SidebarStatus {
    open_tab: Option<SettingsTab>,
    return_focus: Option<FocusHandle>,
    dismissed_callouts: [bool; callout::COUNT],
    environment_focus: FocusHandle,
    acceleration_focus: FocusHandle,
    panel_focus: FocusHandle,
}

impl SidebarStatus {
    pub(in crate::app) fn new(cx: &App) -> Self {
        Self {
            open_tab: None,
            return_focus: None,
            dismissed_callouts: [false; callout::COUNT],
            environment_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            acceleration_focus: cx.focus_handle().tab_index(0).tab_stop(true),
            panel_focus: cx.focus_handle(),
        }
    }

    pub(super) fn active_tab(&self) -> Option<SettingsTab> {
        self.open_tab
    }

    pub(super) fn panel_focus(&self) -> &FocusHandle {
        &self.panel_focus
    }

    fn trigger_focus(&self, trigger: Trigger) -> &FocusHandle {
        match trigger {
            Trigger::Environment => &self.environment_focus,
            Trigger::Acceleration => &self.acceleration_focus,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum Tone {
    Neutral,
    Ready,
    Attention,
}

impl Tone {
    pub(super) fn color(self, palette: Palette) -> Hsla {
        rgb(match self {
            Self::Neutral => palette.muted,
            Self::Ready => palette.ready,
            Self::Attention => palette.review,
        })
        .into()
    }

    pub(super) fn badge_bg(self, palette: Palette) -> Hsla {
        match self {
            Self::Neutral => Hsla::from(rgb(palette.ink)).opacity(0.06),
            Self::Ready => Hsla::from(rgb(palette.ready)).opacity(0.12),
            Self::Attention => Hsla::from(rgb(palette.review)).opacity(0.12),
        }
    }

    pub(super) fn has_dot(self) -> bool {
        !matches!(self, Self::Neutral)
    }
}

impl Workspace {
    pub(super) fn sidebar(&self, compact: bool, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        div()
            .id("workspace-sidebar")
            .tab_group()
            .h_full()
            .w(px(sidebar_width(compact)))
            .flex_shrink_0()
            .flex()
            .flex_col()
            .px(px(if compact { 10. } else { 16. }))
            .py_4()
            .bg(rgb(palette.panel))
            .border_r_1()
            .border_color(rgb(palette.line))
            .overflow_y_scroll()
            .child(self.transcript_navigation(cx))
            .child(self.sidebar_status_controls(FooterMetrics::for_sidebar(compact), cx))
    }

    fn sidebar_status_controls(&self, metrics: FooterMetrics, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        div()
            .w_full()
            .flex_shrink_0()
            .pt_2()
            .border_t_1()
            .border_color(rgb(palette.line))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(self.settings_trigger(
                        Trigger::Environment,
                        self.environment_summary(),
                        metrics,
                        cx,
                    ))
                    .child(self.settings_trigger(
                        Trigger::Acceleration,
                        self.acceleration_summary(),
                        metrics,
                        cx,
                    )),
            )
            .child(
                div()
                    .mt_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(rgb(palette.line))
                    .child(self.terminal_toggle(metrics, cx)),
            )
    }

    fn settings_trigger(
        &self,
        trigger: Trigger,
        (summary, tone): (SharedString, Tone),
        metrics: FooterMetrics,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = self.palette();
        let title = self.locale.text(trigger.title());
        let tooltip = SharedString::from(format!("{title} · {summary}"));
        let id = match trigger {
            Trigger::Environment => "environment-check",
            Trigger::Acceleration => "transcription-acceleration",
        };
        let chrome_color: Hsla = rgb(palette.muted).into();
        let leading = div()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .gap(metrics.row_gap)
            .child(trigger.icon(chrome_color))
            .child(div().min_w_0().truncate().child(title));

        footer_row(id, palette, metrics)
            .gap(metrics.trailing_gap)
            .track_focus(self.sidebar_status.trigger_focus(trigger))
            .child(leading)
            .child(status_badge(summary, tone, palette, metrics))
            .child(chevron_icon(chrome_color))
            .tooltip(move |_, cx| text_tooltip(tooltip.clone(), palette, cx))
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                let target_tab = match trigger {
                    Trigger::Environment => SettingsTab::Environment,
                    Trigger::Acceleration => SettingsTab::Acceleration,
                };
                let return_focus = matches!(event, ClickEvent::Keyboard(_))
                    .then(|| view.sidebar_status.trigger_focus(trigger).clone());
                view.open_settings(target_tab, return_focus, window, cx);
            }))
    }

    pub(in crate::app::ui) fn open_settings(
        &mut self,
        tab: SettingsTab,
        return_focus: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.phrase_popover = None;
        self.sidebar_status.open_tab = Some(tab);
        self.sidebar_status.return_focus = return_focus;
        window.focus(&self.sidebar_status.panel_focus, cx);
        cx.notify();
    }

    pub(in crate::app::ui) fn select_settings_tab(
        &mut self,
        tab: SettingsTab,
        cx: &mut Context<Self>,
    ) {
        self.sidebar_status.open_tab = Some(tab);
        cx.notify();
    }

    pub(in crate::app) fn close_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.sidebar_status.open_tab.take().is_some() {
            self.language_save_failed = false;
            self.radial_style_save_failed = false;
            self.video_ocr_save_failed = false;
            self.auto_check_updates_save_failed = false;
            self.dictionary_language_save_failed = false;
            self.dictionary_pack_remove_error = None;
            self.anki_settings_save_failed = false;
            let saved_deck = self.anki_settings.effective_deck_name().to_owned();
            self.anki_deck_input.update(cx, |input, cx| {
                if input.text() != saved_deck {
                    input.edit_text(&saved_deck, cx);
                }
            });
            let target = self
                .sidebar_status
                .return_focus
                .take()
                .unwrap_or_else(|| self.focus.clone());
            window.focus(&target, cx);
            cx.notify();
        }
    }

    fn terminal_toggle(&self, metrics: FooterMetrics, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let active = self.terminal;
        let text_color = rgb(if active { palette.ink } else { palette.muted });
        footer_row("terminal-toggle", palette, metrics)
            .gap(metrics.row_gap)
            .when(active, |row| row.bg(rgb(palette.highlight)))
            .text_color(text_color)
            .child(terminal_icon(text_color.into()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.locale.text(Text::DiagnosticLog)),
            )
            .on_click(cx.listener(|view, _, window, cx| {
                view.close_settings(window, cx);
                view.toggle_terminal(cx);
            }))
    }

    pub(in crate::app::ui) fn recheck_tools_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let checking = self.import_tools.contains(&ToolStatus::Checking);
        let disabled = checking || self.import_tools.iter().all(|status| status.is_busy());
        let label = if checking {
            Text::Checking
        } else {
            Text::RecheckTools
        };
        outline_button(palette, "check-import-tools", self.locale.text(label))
            .h(px(30.))
            .px_3()
            .text_size(px(12.))
            .tab_stop(!disabled)
            .when(disabled, |button| button.opacity(0.5))
            .when(!disabled, |button| {
                button.on_click(cx.listener(|view, _, _, cx| view.recheck_import_tools(cx)))
            })
    }
}

pub(super) fn sidebar_width(compact: bool) -> f32 {
    if compact {
        SIDEBAR_WIDTH_COMPACT
    } else {
        SIDEBAR_WIDTH
    }
}

fn footer_row(id: &'static str, palette: Palette, metrics: FooterMetrics) -> Stateful<Div> {
    sidebar_focus(
        div()
            .id(id)
            .w_full()
            .h(FOOTER_ROW_HEIGHT)
            .px(metrics.row_padding)
            .flex()
            .flex_shrink_0()
            .items_center()
            .rounded_md()
            .cursor_default()
            .text_size(px(13.))
            .line_height(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.ink))
            .hover(|style| style.bg(rgb(palette.hover)))
            .active(|style| style.bg(rgb(palette.highlight))),
        palette,
    )
}

fn status_badge(
    summary: SharedString,
    tone: Tone,
    palette: Palette,
    metrics: FooterMetrics,
) -> Div {
    let color = tone.color(palette);
    div()
        .h(px(20.))
        .max_w(metrics.badge_max_width)
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(metrics.badge_gap)
        .px(metrics.badge_padding)
        .rounded(px(4.))
        .bg(tone.badge_bg(palette))
        .when(tone.has_dot(), |badge| {
            badge.child(div().size(px(5.)).flex_shrink_0().rounded_full().bg(color))
        })
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(px(12.))
                .line_height(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .child(summary),
        )
}

fn stroke_icon(
    slot: Pixels,
    color: Hsla,
    draw: impl Fn(&mut PathBuilder, Point<Pixels>) + 'static,
) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut path = PathBuilder::stroke(ICON_STROKE);
            draw(&mut path, bounds.origin);
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(slot)
    .flex_shrink_0()
    .into_any_element()
}

fn pulse_icon(color: Hsla) -> AnyElement {
    stroke_icon(FOOTER_ICON_SLOT, color, |path, origin| {
        path.move_to(origin + point(px(1.5), px(8.)));
        for (x, y) in [
            (4.25, 8.),
            (6.25, 2.75),
            (9.75, 13.25),
            (11.75, 8.),
            (14.5, 8.),
        ] {
            path.line_to(origin + point(px(x), px(y)));
        }
    })
}

fn chip_icon(color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut path = PathBuilder::stroke(ICON_STROKE);
            draw_chip_outline(&mut path, bounds.origin);
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
            let die = Bounds::new(
                bounds.origin + point(px(6.75), px(6.75)),
                size(px(2.5), px(2.5)),
            );
            window.paint_quad(fill(die, color).corner_radii(px(0.5)));
        },
    )
    .size(FOOTER_ICON_SLOT)
    .flex_shrink_0()
    .into_any_element()
}

fn draw_chip_outline(path: &mut PathBuilder, origin: Point<Pixels>) {
    path.add_polygon(
        &[
            origin + point(px(4.5), px(4.5)),
            origin + point(px(11.5), px(4.5)),
            origin + point(px(11.5), px(11.5)),
            origin + point(px(4.5), px(11.5)),
        ],
        true,
    );
    for offset in [6.25, 9.75] {
        for (start, end) in [
            ((offset, 2.), (offset, 4.5)),
            ((offset, 11.5), (offset, 14.)),
            ((2., offset), (4.5, offset)),
            ((11.5, offset), (14., offset)),
        ] {
            path.move_to(origin + point(px(start.0), px(start.1)));
            path.line_to(origin + point(px(end.0), px(end.1)));
        }
    }
}

fn terminal_icon(color: Hsla) -> AnyElement {
    stroke_icon(FOOTER_ICON_SLOT, color, |path, origin| {
        path.move_to(origin + point(px(2.5), px(4.5)));
        path.line_to(origin + point(px(6.5), px(8.)));
        path.line_to(origin + point(px(2.5), px(11.5)));
        path.move_to(origin + point(px(8.), px(11.5)));
        path.line_to(origin + point(px(13.5), px(11.5)));
    })
}

fn chevron_icon(color: Hsla) -> AnyElement {
    stroke_icon(CHEVRON_SLOT, color, move |path, origin| {
        path.move_to(origin + point(px(4.5), px(2.75)));
        path.line_to(origin + point(px(7.75), px(6.)));
        path.line_to(origin + point(px(4.5), px(9.25)));
    })
}

fn sidebar_focus(button: Stateful<Div>, palette: Palette) -> Stateful<Div> {
    button
        .tab_index(0)
        .border_1()
        .border_color(gpui::transparent_black())
        .focus(move |style| style.border_color(rgb(palette.muted)))
}
