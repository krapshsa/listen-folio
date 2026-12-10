use super::super::{Palette, text_tooltip, toolbar_icon_button};
use crate::app::{VideoSize, Workspace, snap_playback_speed};
use crate::i18n::Text;
use gpui::{prelude::*, *};
use listenfolio_transcription::audio::{MAX_PLAYBACK_SPEED, MIN_PLAYBACK_SPEED};
use std::{cell::Cell, rc::Rc};

const SPEED_PRESETS: [(&str, f32); 6] = [
    ("1.0", 1.0),
    ("1.25", 1.25),
    ("1.5", 1.5),
    ("1.75", 1.75),
    ("2.0", 2.0),
    ("3.0", 3.0),
];
const SPEED_SLIDER_THUMB: f32 = 14.;
const SPEED_POPOVER_WIDTH: Pixels = px(336.);
const SPEED_EPSILON: f32 = 1e-3;

struct SpeedStepButton {
    id: &'static str,
    glyph: &'static str,
    tip: Text,
    delta_steps: i32,
    disabled: bool,
}

impl Workspace {
    pub(super) fn player_trailing_controls(&self, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap(px(6.))
            .child(self.playback_speed_control(cx))
            .when(self.has_video() && !self.is_fullscreen_video(), |row| {
                row.child(self.video_size_control(cx))
            })
            .when(self.is_fullscreen_video(), |row| {
                row.child(self.exit_fullscreen_button(cx))
            })
    }

    fn video_size_control(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        div()
            .h(px(32.))
            .p(px(2.))
            .flex_shrink_0()
            .flex()
            .items_center()
            .gap(px(2.))
            .rounded_md()
            .border_1()
            .border_color(rgb(palette.line))
            .bg(rgb(palette.panel))
            .children(
                VideoSize::ALL
                    .into_iter()
                    .map(|size| self.video_size_segment(size, cx)),
            )
    }

    fn video_size_segment(&self, size: VideoSize, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let active = self.video_size == size;
        let label = self.locale.text(size.label());
        let tip = self.locale.text(size.tooltip());
        div()
            .id(("video-size", size as usize))
            .h_full()
            .px(px(8.))
            .rounded(px(4.))
            .cursor_default()
            .tab_index(0)
            .border_1()
            .border_color(if active {
                rgb(palette.line).into()
            } else {
                transparent_black()
            })
            .focus(move |style| style.border_color(rgb(palette.muted)))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(12.5))
            .tooltip(move |_, cx| text_tooltip(tip.into(), palette, cx))
            .when(active, |tab| {
                tab.bg(rgb(palette.surface))
                    .text_color(rgb(palette.ink))
                    .font_weight(FontWeight::MEDIUM)
            })
            .when(!active, |tab| {
                tab.text_color(rgb(palette.muted)).hover(move |style| {
                    style.bg(rgb(palette.hover)).text_color(rgb(palette.ink))
                })
            })
            .on_click(cx.listener(move |view, _, window, cx| {
                view.set_video_size(size, window, cx);
            }))
            .child(label)
    }

    fn playback_speed_control(&self, cx: &Context<Self>) -> Div {
        let palette = self.palette();
        let speed = self.playback_speed;
        let open = self.speed_menu_open;
        let non_default = (speed - 1.0).abs() > SPEED_EPSILON;
        let tip = self.locale.text(Text::PlaybackSpeed);

        div()
            .relative()
            .flex_shrink_0()
            .child(
                div()
                    .id("playback-speed-trigger")
                    .h(px(32.))
                    .min_w(px(46.))
                    .px_2()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(if open || non_default {
                        palette.outline
                    } else {
                        palette.line
                    }))
                    .bg(rgb(if open {
                        palette.highlight
                    } else {
                        palette.panel
                    }))
                    .text_size(px(12.5))
                    .font_weight(if open || non_default {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(if open || non_default {
                        palette.ink
                    } else {
                        palette.muted
                    }))
                    .cursor_default()
                    .track_focus(&self.speed_button_focus)
                    .tab_index(0)
                    .focus(move |style| style.border_color(rgb(palette.ink)))
                    .hover(move |style| {
                        style
                            .bg(rgb(palette.hover))
                            .text_color(rgb(palette.ink))
                    })
                    .when(!open, |trigger| {
                        trigger.tooltip(move |_, cx| text_tooltip(tip.into(), palette, cx))
                    })
                    .on_click(cx.listener(|view, _, window, cx| {
                        view.speed_menu_open = !view.speed_menu_open;
                        view.speed_slider_dragging = false;
                        if view.speed_menu_open {
                            view.export_menu_open = false;
                            window.focus(&view.speed_menu_focus);
                        } else {
                            window.focus(&view.speed_button_focus);
                        }
                        cx.notify();
                    }))
                    .child(format_speed_trigger(speed)),
            )
            .when(open, |trigger| {
                trigger.child(self.playback_speed_popover(cx))
            })
    }

    fn playback_speed_popover(&self, cx: &Context<Self>) -> Deferred {
        let palette = self.palette();
        let speed = self.playback_speed;
        let slider_bounds = Rc::new(Cell::<Bounds<Pixels>>::default());
        let drag_bounds = Rc::clone(&slider_bounds);

        deferred(
            div()
                .id("playback-speed-popover")
                .absolute()
                .bottom_0()
                .right_0()
                .w(SPEED_POPOVER_WIDTH)
                // Include the trigger so clicking it a second time toggles closed cleanly.
                .pb(px(38.))
                .track_focus(&self.speed_menu_focus)
                .tab_index(0)
                .tab_group()
                .tab_stop(false)
                .on_mouse_down_out(cx.listener(|view, _, _, cx| {
                    view.speed_menu_open = false;
                    view.speed_slider_dragging = false;
                    cx.notify();
                }))
                .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.key == "escape" {
                        view.close_speed_menu(window, cx);
                        cx.stop_propagation();
                    }
                }))
                .child(speed_slider_drag_events(drag_bounds, cx))
                .child(
                    div()
                        .occlude()
                        .p_4()
                        .rounded_xl()
                        .border_1()
                        .border_color(rgb(palette.outline))
                        .bg(rgb(palette.surface))
                        .shadow_md()
                        .flex()
                        .flex_col()
                        .gap_3()
                        .child(
                            div()
                                .text_center()
                                .text_size(px(18.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.ink))
                                .child(format!("{speed:.2}x")),
                        )
                        .child(self.speed_slider_row(palette, speed, slider_bounds, cx))
                        .child(self.speed_preset_row(palette, speed, cx)),
                ),
        )
    }

    fn speed_slider_row(
        &self,
        palette: Palette,
        speed: f32,
        slider_bounds: Rc<Cell<Bounds<Pixels>>>,
        cx: &Context<Self>,
    ) -> Div {
        let at_min = speed <= MIN_PLAYBACK_SPEED + SPEED_EPSILON;
        let at_max = speed >= MAX_PLAYBACK_SPEED - SPEED_EPSILON;
        div()
            .flex()
            .items_center()
            .gap_3()
            .child(self.speed_step_button(
                SpeedStepButton {
                    id: "speed-decrease",
                    glyph: "−",
                    tip: Text::DecreaseSpeed,
                    delta_steps: -1,
                    disabled: at_min,
                },
                cx,
            ))
            .child(self.speed_slider(palette, speed, slider_bounds, cx))
            .child(self.speed_step_button(
                SpeedStepButton {
                    id: "speed-increase",
                    glyph: "+",
                    tip: Text::IncreaseSpeed,
                    delta_steps: 1,
                    disabled: at_max,
                },
                cx,
            ))
    }

    fn speed_step_button(&self, spec: SpeedStepButton, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let tip = self.locale.text(spec.tip);
        div()
            .id(spec.id)
            .size(px(28.))
            .flex_shrink_0()
            .rounded_full()
            .border_1()
            .border_color(rgb(palette.line))
            .bg(rgb(palette.panel))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(16.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.ink))
            .cursor_default()
            .tab_index(0)
            .tab_stop(!spec.disabled)
            .focus(move |style| style.border_color(rgb(palette.ink)))
            .tooltip(move |_, cx| text_tooltip(tip.into(), palette, cx))
            .when(spec.disabled, |btn| btn.opacity(0.4))
            .when(!spec.disabled, |btn| {
                btn.hover(move |style| style.bg(rgb(palette.hover)))
                    .active(move |style| style.bg(rgb(palette.highlight)))
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.step_playback_speed(spec.delta_steps, cx);
                    }))
            })
            .child(spec.glyph)
    }

    fn speed_slider(
        &self,
        palette: Palette,
        speed: f32,
        bounds: Rc<Cell<Bounds<Pixels>>>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let ratio = speed_to_ratio(speed);
        let measured = Rc::clone(&bounds);
        let click_bounds = Rc::clone(&bounds);
        div()
            .on_children_prepainted(move |children, _, _| {
                if let Some(track) = children.first() {
                    measured.set(*track);
                }
            })
            .id("playback-speed-slider")
            .flex_1()
            .min_w_0()
            .h(px(24.))
            .flex()
            .items_center()
            .cursor_pointer()
            .rounded_md()
            .tab_index(0)
            .focus(move |style| style.bg(rgb(palette.hover)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |view, event: &MouseDownEvent, _, cx| {
                    view.speed_slider_dragging = true;
                    if let Some(next) = speed_from_pointer(event.position.x, click_bounds.get()) {
                        view.set_playback_speed(next, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, _, cx| {
                let delta = match event.keystroke.key.as_str() {
                    "left" => -1,
                    "right" => 1,
                    _ => return,
                };
                view.step_playback_speed(delta, cx);
                cx.stop_propagation();
            }))
            .child(
                div()
                    .relative()
                    .w_full()
                    .h(px(4.))
                    .rounded_full()
                    .bg(rgb(palette.line))
                    .child(
                        div()
                            .h_full()
                            .w(relative(ratio))
                            .rounded_full()
                            .bg(rgb(palette.ink)),
                    )
                    .child(
                        div()
                            .absolute()
                            .left(relative(ratio))
                            .top(px((4. - SPEED_SLIDER_THUMB) / 2.))
                            .ml(px(-SPEED_SLIDER_THUMB / 2.))
                            .size(px(SPEED_SLIDER_THUMB))
                            .rounded_full()
                            .bg(rgb(palette.ink))
                            .shadow_sm(),
                    ),
            )
    }

    fn speed_preset_row(&self, palette: Palette, speed: f32, cx: &Context<Self>) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .children(
                SPEED_PRESETS
                    .into_iter()
                    .enumerate()
                    .map(|(index, (label, preset))| {
                        let active = (speed - preset).abs() < SPEED_EPSILON;
                        div()
                            .id(("speed-preset", index))
                    .flex_1()
                    .h(px(28.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_default()
                    .tab_index(0)
                    .border_1()
                    .border_color(if active {
                        rgb(palette.ink)
                    } else {
                        rgb(palette.line)
                    })
                    .focus(move |style| style.border_color(rgb(palette.ink)))
                    .when(active, |pill| {
                        pill.bg(rgb(palette.ink))
                            .text_color(rgb(palette.surface))
                    })
                    .when(!active, |pill| {
                        pill.bg(rgb(palette.panel))
                            .text_color(rgb(palette.ink))
                            .hover(move |style| style.bg(rgb(palette.hover)))
                            .active(move |style| style.bg(rgb(palette.highlight)))
                    })
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.set_playback_speed(preset, cx);
                    }))
                    .child(label)
            }))
    }

    fn exit_fullscreen_button(&self, cx: &Context<Self>) -> Stateful<Div> {
        let palette = self.palette();
        let tip = self.locale.text(Text::ExitFullscreenTip);
        toolbar_icon_button(palette, "exit-fullscreen", tip)
            .tab_index(0)
            .focus(move |style| style.border_1().border_color(rgb(palette.ink)))
            .hover(move |style| style.bg(rgb(palette.hover)))
            .active(move |style| style.bg(rgb(palette.highlight)))
            .on_click(cx.listener(|view, _, window, cx| {
                view.exit_fullscreen_video(window, cx);
            }))
            .child(exit_fullscreen_icon(rgb(palette.ink).into()))
    }
}

fn speed_slider_drag_events(
    bounds: Rc<Cell<Bounds<Pixels>>>,
    cx: &Context<Workspace>,
) -> impl IntoElement {
    let workspace = cx.entity().downgrade();
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            let move_workspace = workspace.clone();
            let move_bounds = Rc::clone(&bounds);
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture
                    && let Some(view) = move_workspace.upgrade()
                    && view.read(cx).speed_slider_dragging
                {
                    if event.pressed_button != Some(MouseButton::Left) {
                        view.update(cx, |view, _| view.speed_slider_dragging = false);
                    } else if let Some(next) = speed_from_pointer(event.position.x, move_bounds.get())
                    {
                        view.update(cx, |view, cx| view.set_playback_speed(next, cx));
                    }
                }
            });
            let up_workspace = workspace.clone();
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture
                    && let Some(view) = up_workspace.upgrade()
                    && view.read(cx).speed_slider_dragging
                {
                    view.update(cx, |view, _| view.speed_slider_dragging = false);
                }
            });
        },
    )
    .absolute()
    .size_0()
}

fn exit_fullscreen_icon(color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let origin = bounds.origin;
            let mut path = PathBuilder::stroke(px(1.5));
            // Four inward-pointing corners inside a 16x16 box.
            for (x_outer, x_inner, y_outer, y_inner) in [
                (1.5, 6.0, 1.5, 6.0),
                (14.5, 10.0, 1.5, 6.0),
                (1.5, 6.0, 14.5, 10.0),
                (14.5, 10.0, 14.5, 10.0),
            ] {
                path.move_to(origin + point(px(x_outer), px(y_inner)));
                path.line_to(origin + point(px(x_inner), px(y_inner)));
                path.line_to(origin + point(px(x_inner), px(y_outer)));
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(16.))
    .flex_shrink_0()
    .into_any_element()
}

fn speed_to_ratio(speed: f32) -> f32 {
    let span = MAX_PLAYBACK_SPEED - MIN_PLAYBACK_SPEED;
    ((speed - MIN_PLAYBACK_SPEED) / span).clamp(0., 1.)
}

fn speed_from_pointer(x: Pixels, bounds: Bounds<Pixels>) -> Option<f32> {
    if bounds.size.width <= px(0.) {
        return None;
    }
    let ratio = ((x - bounds.origin.x) / bounds.size.width).clamp(0., 1.);
    let raw = MIN_PLAYBACK_SPEED + ratio * (MAX_PLAYBACK_SPEED - MIN_PLAYBACK_SPEED);
    Some(snap_playback_speed(raw))
}

fn format_speed_trigger(speed: f32) -> String {
    let hundredths = (speed * 100.0).round() as i32;
    if hundredths % 10 == 0 {
        format!("{speed:.1}x")
    } else {
        format!("{speed:.2}x")
    }
}

#[cfg(test)]
mod tests {
    use super::{format_speed_trigger, speed_from_pointer};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn formats_compact_speed_labels_and_maps_slider_bounds() {
        assert_eq!(format_speed_trigger(1.0), "1.0x");
        assert_eq!(format_speed_trigger(1.25), "1.25x");
        assert_eq!(format_speed_trigger(1.5), "1.5x");
        assert_eq!(format_speed_trigger(3.0), "3.0x");

        let track = Bounds::new(point(px(100.), px(0.)), size(px(250.), px(4.)));
        assert_eq!(speed_from_pointer(px(100.), track), Some(0.5));
        assert_eq!(speed_from_pointer(px(150.), track), Some(1.0));
        assert_eq!(speed_from_pointer(px(350.), track), Some(3.0));
        assert_eq!(speed_from_pointer(px(50.), track), Some(0.5));
        assert_eq!(speed_from_pointer(px(500.), track), Some(3.0));
    }
}
