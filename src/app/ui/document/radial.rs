use crate::app::{
    WordEdit, WordMenu, Workspace,
    theme::{Palette, Theme},
    ui::{RadialStyle, polar},
};
use crate::i18n::Text;
use gpui::{prelude::*, *};
use std::{
    f32::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4, PI},
    time::Duration,
};

const RADIAL_ARC_HALF_THICKNESS: f32 = 1.25;
const RADIAL_ARC_HALF_SPAN: f32 = 0.44;
const RADIAL_ICON_STROKE: Pixels = px(1.25);
const PRESS_SLOP: Pixels = px(7.);
const SHORT_DRAG: Pixels = px(16.);
const DIRECTION_HYSTERESIS: Pixels = px(3.);
const COPY_BUBBLE_DURATION: Duration = Duration::from_millis(950);
const COPY_BUBBLE_SLOT_WIDTH: Pixels = px(140.);
const COPY_BUBBLE_HEIGHT: Pixels = px(20.);
const COPY_BUBBLE_ABOVE_GAP: Pixels = px(5.);
const COPY_BUBBLE_TOP_MARGIN: Pixels = px(52.);
const COPY_BUBBLE_WORD_LINE_HEIGHT: Pixels = px(26.);

#[derive(Clone, Copy)]
struct RadialGeometry {
    radius: Pixels,
    center_radius: Pixels,
    command_offset: Pixels,
    slot: Size<Pixels>,
    sector_inset: f32,
    sector_gap: f32,
    outer_corner: f32,
    inner_corner: f32,
    divider_inner_inset: f32,
    divider_outer_inset: f32,
    arc_offset: f32,
    style: RadialStyle,
}

impl RadialGeometry {
    const fn for_style(style: RadialStyle) -> Self {
        match style {
            RadialStyle::Labeled => Self {
                radius: px(98.),
                center_radius: px(37.),
                command_offset: px(68.),
                slot: size(px(72.), px(44.)),
                sector_inset: 4.5,
                sector_gap: 3.5,
                outer_corner: 7.0,
                inner_corner: 5.5,
                divider_inner_inset: 4.5,
                divider_outer_inset: 6.0,
                arc_offset: 1.75,
                style,
            },
            RadialStyle::Compact => Self {
                radius: px(66.),
                center_radius: px(26.),
                command_offset: px(46.),
                slot: size(px(34.), px(34.)),
                sector_inset: 3.5,
                sector_gap: 3.0,
                outer_corner: 6.0,
                inner_corner: 4.5,
                divider_inner_inset: 3.5,
                divider_outer_inset: 5.0,
                arc_offset: 1.5,
                style,
            },
        }
    }

    fn command_offset(self, direction: WordDirection) -> Point<Pixels> {
        let axis = direction.axis();
        point(self.command_offset * axis.x, self.command_offset * axis.y)
    }

    fn hit(self, delta: Point<Pixels>) -> WordDirection {
        let distance = delta.magnitude();
        if distance <= self.center_radius.into() {
            WordDirection::Center
        } else if distance <= self.radius.into() {
            WordDirection::from_drag(delta, WordDirection::Center)
        } else {
            WordDirection::Outside
        }
    }

    fn clamp_center(self, position: Point<Pixels>, viewport: Size<Pixels>) -> Point<Pixels> {
        let margin = self.radius + px(8.);
        let x = margin.min(viewport.width / 2.);
        let y = margin.min(viewport.height / 2.);
        point(
            position.x.clamp(x, viewport.width - x).round(),
            position.y.clamp(y, viewport.height - y).round(),
        )
    }

    fn drag_direction(
        self,
        origin: Point<Pixels>,
        pointer: Point<Pixels>,
        viewport: Size<Pixels>,
        previous: WordDirection,
    ) -> WordDirection {
        let delta = pointer - origin;
        if within_press_slop(delta) {
            return WordDirection::Center;
        }

        // The larger center must not swallow flicks. Use the drawn sectors for direct targeting
        // when the menu has shifted far enough for its geometry to differ from the press origin.
        let center = self.clamp_center(origin, viewport);
        if delta.x.abs().max(delta.y.abs()) > SHORT_DRAG && (center - origin).magnitude() > 1. {
            let hit = self.hit(pointer - center);
            if hit != WordDirection::Outside
                && (hit != WordDirection::Center
                    || self.hit(origin - center) != WordDirection::Center)
            {
                return hit;
            }
        }

        WordDirection::from_drag(delta, previous)
    }

    fn center_hub_bounds(self, center: Point<Pixels>) -> Bounds<Pixels> {
        let radius = self.center_radius;
        Bounds::new(
            center - point(radius, radius),
            size(radius * 2., radius * 2.),
        )
    }

    fn paint_dividers(self, window: &mut Window, center: Point<Pixels>, palette: Palette) {
        let inner = f32::from(self.center_radius) + self.divider_inner_inset;
        let outer = f32::from(self.radius) - self.divider_outer_inset;
        let mut path = PathBuilder::stroke(px(1.));
        for (sx, sy) in [(1., -1.), (1., 1.), (-1., 1.), (-1., -1.)] {
            let dir = point(sx * FRAC_1_SQRT_2, sy * FRAC_1_SQRT_2);
            path.move_to(center + point(px(inner * dir.x), px(inner * dir.y)));
            path.line_to(center + point(px(outer * dir.x), px(outer * dir.y)));
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, Hsla::from(rgb(palette.line)).opacity(0.85));
        }
    }

    fn paint_active_sector(
        self,
        window: &mut Window,
        center: Point<Pixels>,
        angle: f32,
        highlight: RadialHighlight,
    ) {
        if let Some(fill_path) = self.rounded_sector_path(center, angle, PathBuilder::fill()) {
            window.paint_path(fill_path, highlight.fill);
        }
        if let Some(stroke_path) =
            self.rounded_sector_path(center, angle, PathBuilder::stroke(px(1.)))
        {
            window.paint_path(stroke_path, highlight.border);
        }
    }

    fn paint_active_center_hub(
        self,
        window: &mut Window,
        center: Point<Pixels>,
        palette: Palette,
        highlight: RadialHighlight,
    ) {
        let bounds = self.center_hub_bounds(center);
        window.paint_quad(fill(bounds, rgb(palette.surface)).corner_radii(self.center_radius));
        window.paint_quad(PaintQuad {
            bounds,
            corner_radii: self.center_radius.into(),
            background: highlight.fill.into(),
            border_widths: px(1.).into(),
            border_color: highlight.border,
            border_style: BorderStyle::Solid,
        });
    }

    fn paint_idle_center_hub(self, window: &mut Window, center: Point<Pixels>, palette: Palette) {
        window.paint_quad(PaintQuad {
            bounds: self.center_hub_bounds(center),
            corner_radii: self.center_radius.into(),
            background: rgb(palette.panel).into(),
            border_widths: px(1.).into(),
            border_color: Hsla::from(rgb(palette.outline)).opacity(0.55),
            border_style: BorderStyle::Solid,
        });
    }

    fn rounded_sector_path(
        self,
        center: Point<Pixels>,
        center_angle: f32,
        mut path: PathBuilder,
    ) -> Option<Path> {
        let r_out = f32::from(self.radius) - self.sector_inset;
        let r_in = f32::from(self.center_radius) + self.sector_inset;
        let diag_start = center_angle - FRAC_PI_4;
        let diag_end = center_angle + FRAC_PI_4;

        let os = sector_corner(
            center,
            SectorCornerSpec {
                radius: r_out,
                diagonal: diag_start,
                fillet: self.outer_corner,
                gap: self.sector_gap,
                inward_sign: 1.,
                radial_sign: -1.,
            },
        );
        let oe = sector_corner(
            center,
            SectorCornerSpec {
                radius: r_out,
                diagonal: diag_end,
                fillet: self.outer_corner,
                gap: self.sector_gap,
                inward_sign: -1.,
                radial_sign: -1.,
            },
        );
        let ie = sector_corner(
            center,
            SectorCornerSpec {
                radius: r_in,
                diagonal: diag_end,
                fillet: self.inner_corner,
                gap: self.sector_gap,
                inward_sign: -1.,
                radial_sign: 1.,
            },
        );
        let is = sector_corner(
            center,
            SectorCornerSpec {
                radius: r_in,
                diagonal: diag_start,
                fillet: self.inner_corner,
                gap: self.sector_gap,
                inward_sign: 1.,
                radial_sign: 1.,
            },
        );

        path.move_to(os.arc_edge);
        path.arc_to(point(px(r_out), px(r_out)), px(0.), false, true, oe.arc_edge);
        path.curve_to(oe.side_edge, oe.vertex);
        path.line_to(ie.side_edge);
        path.curve_to(ie.arc_edge, ie.vertex);
        path.arc_to(point(px(r_in), px(r_in)), px(0.), false, false, is.arc_edge);
        path.curve_to(is.side_edge, is.vertex);
        path.line_to(os.side_edge);
        path.curve_to(os.arc_edge, os.vertex);
        path.close();

        path.build()
            .map_err(|error| log::warn!("Failed to build radial menu sector path: {error}"))
            .ok()
    }

    fn indicator_arc_path(self, center: Point<Pixels>, center_angle: f32) -> Option<Path> {
        let r_mid = f32::from(self.center_radius) + self.arc_offset;
        let r_out = r_mid + RADIAL_ARC_HALF_THICKNESS;
        let r_in = r_mid - RADIAL_ARC_HALF_THICKNESS;
        let cap_r = px(RADIAL_ARC_HALF_THICKNESS);
        let a0 = center_angle - RADIAL_ARC_HALF_SPAN;
        let a1 = center_angle + RADIAL_ARC_HALF_SPAN;

        let p_out_0 = polar(center, r_out, a0);
        let p_out_1 = polar(center, r_out, a1);
        let p_in_1 = polar(center, r_in, a1);
        let p_in_0 = polar(center, r_in, a0);

        let mut path = PathBuilder::fill();
        path.move_to(p_out_0);
        path.arc_to(point(px(r_out), px(r_out)), px(0.), false, true, p_out_1);
        path.arc_to(point(cap_r, cap_r), px(0.), false, true, p_in_1);
        path.arc_to(point(px(r_in), px(r_in)), px(0.), false, false, p_in_0);
        path.arc_to(point(cap_r, cap_r), px(0.), false, true, p_out_0);
        path.close();

        path.build()
            .map_err(|error| log::warn!("Failed to build radial menu indicator arc path: {error}"))
            .ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WordDirection {
    Center,
    Up,
    Right,
    Down,
    Left,
    Outside,
}

impl WordDirection {
    const COMMANDS: [Self; 5] = [Self::Center, Self::Up, Self::Right, Self::Down, Self::Left];

    fn from_drag(delta: Point<Pixels>, previous: Self) -> Self {
        let horizontal = if delta.x < px(0.) {
            Self::Left
        } else {
            Self::Right
        };
        let vertical = if delta.y > px(0.) {
            Self::Down
        } else {
            Self::Up
        };
        let axis_difference = delta.x.abs() - delta.y.abs();
        if axis_difference.abs() <= DIRECTION_HYSTERESIS
            && (previous == horizontal || previous == vertical)
        {
            previous
        } else if axis_difference > px(0.) {
            horizontal
        } else {
            vertical
        }
    }

    fn label(self) -> Option<Text> {
        match self {
            Self::Center => Some(Text::PlayHere),
            Self::Up => Some(Text::Copy),
            Self::Left => Some(Text::Edit),
            Self::Right => Some(Text::LookUp),
            Self::Down => Some(Text::Cancel),
            Self::Outside => None,
        }
    }

    fn axis(self) -> Point<f32> {
        match self {
            Self::Up => point(0., -1.),
            Self::Right => point(1., 0.),
            Self::Down => point(0., 1.),
            Self::Left => point(-1., 0.),
            Self::Center | Self::Outside => point(0., 0.),
        }
    }

    fn center_angle(self) -> Option<f32> {
        match self {
            Self::Up => Some(-FRAC_PI_2),
            Self::Right => Some(0.),
            Self::Down => Some(FRAC_PI_2),
            Self::Left => Some(PI),
            Self::Center | Self::Outside => None,
        }
    }
}

fn copyable_word(text: &str) -> Option<&str> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let word = trimmed.trim_matches(|ch: char| !ch.is_alphanumeric());
    Some(if word.is_empty() { trimmed } else { word })
}

#[derive(Clone, Copy)]
pub(in crate::app) struct WordGesture {
    target: WordMenu,
    button: MouseButton,
    preview: WordDirection,
}

impl WordGesture {
    fn direction_at(
        &self,
        pointer: Point<Pixels>,
        viewport: Size<Pixels>,
        geometry: RadialGeometry,
    ) -> WordDirection {
        geometry.drag_direction(self.target.position, pointer, viewport, self.preview)
    }
}

#[derive(Clone, Copy)]
pub(in crate::app) struct WordCopyBubble {
    id: u64,
    anchor: Point<Pixels>,
}

#[derive(Clone, Copy)]
struct WordRadial {
    target: WordMenu,
    center: Point<Pixels>,
    preview: Option<WordDirection>,
    geometry: RadialGeometry,
}

impl WordRadial {
    fn hit(&self, pointer: Point<Pixels>) -> WordDirection {
        self.geometry.hit(pointer - self.center)
    }
}

fn within_press_slop(delta: Point<Pixels>) -> bool {
    delta.x.abs().max(delta.y.abs()) < PRESS_SLOP
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CommandState {
    Disabled,
    Idle,
    Selected,
}

impl CommandState {
    fn from_flags(available: bool, selected: bool) -> Self {
        if !available {
            Self::Disabled
        } else if selected {
            Self::Selected
        } else {
            Self::Idle
        }
    }
}

impl Workspace {
    fn radial_geometry(&self) -> RadialGeometry {
        RadialGeometry::for_style(self.radial_style)
    }

    pub(super) fn begin_word_gesture(
        &mut self,
        target: WordMenu,
        button: MouseButton,
        cx: &mut Context<Self>,
    ) {
        self.word_gesture = Some(WordGesture {
            target,
            button,
            preview: WordDirection::Center,
        });
        self.word_copy_bubble = None;
        self.phrase_popover = None;
        self.export_menu_open = false;
        cx.notify();
    }

    pub(in crate::app::ui) fn word_gesture_events(&self, cx: &Context<Self>) -> impl IntoElement {
        let workspace = cx.entity().downgrade();
        canvas(
            |_, _, _| (),
            move |_, _, window, _| {
                register_word_motion(window, workspace.clone());
                register_word_release(window, workspace.clone());
                window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture
                        && let Some(view) = workspace.upgrade()
                    {
                        let state = view.read(cx);
                        if should_dismiss_word_overlays_on_scroll(
                            state.transcript_bounds.get(),
                            event.position,
                        ) && (state.word_menu.is_some()
                            || state.word_gesture.is_some()
                            || state.word_copy_bubble.is_some()
                            || state.phrase_popover.is_some()
                            || (state.editing_word.is_some() && !state.saving_document))
                        {
                            view.update(cx, |view, cx| {
                                view.word_copy_bubble = None;
                                view.dismiss_phrase_popover(cx);
                                view.dismiss_word_radial(window, cx);
                                view.cancel_word_edit(window, cx);
                            });
                        }
                    }
                });
            },
        )
        .absolute()
        .size_0()
    }

    fn release_word_gesture(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(gesture) = self.word_gesture.take() else {
            return;
        };
        let direction =
            gesture.direction_at(position, window.viewport_size(), self.radial_geometry());
        if direction == WordDirection::Center && gesture.button == MouseButton::Right {
            self.word_menu = Some(gesture.target);
            window.focus(&self.word_menu_focus, cx);
        } else {
            self.perform_word_action(gesture.target, direction, window, cx);
        }
        cx.notify();
    }

    pub(in crate::app::ui) fn dismiss_word_radial(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.word_gesture = None;
        self.word_menu = None;
        if self.word_menu_focus.contains_focused(window, cx) {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    fn perform_word_action(
        &mut self,
        target: WordMenu,
        direction: WordDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let word = target.word;
        if !self.word_action_available(word, direction) {
            return;
        }
        match direction {
            WordDirection::Center => {
                if let Some(start) = self
                    .transcript
                    .as_ref()
                    .and_then(|document| document.word_at(word.span.row, word.span.start_column))
                    .map(|item| item.start)
                {
                    self.play(Some(start), cx);
                }
            }
            WordDirection::Up => {
                if let Some(text) = self.word_copy_text(word) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text.to_owned()));
                    self.show_word_copy_bubble(word.anchor, cx);
                }
            }
            WordDirection::Left => self.start_word_edit(word, window, cx),
            WordDirection::Right => {
                self.lookup_word(word.span.row, word.span.start_column, window, cx);
                self.open_phrase_popover(word, cx);
            }
            WordDirection::Down | WordDirection::Outside => {}
        }
    }

    fn show_word_copy_bubble(&mut self, anchor: Point<Pixels>, cx: &mut Context<Self>) {
        self.word_copy_bubble_id = self.word_copy_bubble_id.wrapping_add(1);
        let bubble_id = self.word_copy_bubble_id;
        self.word_copy_bubble = Some(WordCopyBubble {
            id: bubble_id,
            anchor,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(COPY_BUBBLE_DURATION).await;
            let _ = this.update(cx, |view, cx| {
                if view
                    .word_copy_bubble
                    .is_some_and(|current| current.id == bubble_id)
                {
                    view.word_copy_bubble = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn word_copy_bubble(&self, window: &Window) -> Option<impl IntoElement> {
        let bubble = self.word_copy_bubble?;
        let layout = copy_bubble_layout(bubble.anchor, window.viewport_size());
        let base_pill = copy_bubble_pill(self.palette(), self.locale.text(Text::Copied));
        let pill = if crate::app::motion::animations_enabled() {
            base_pill
                .with_animation(
                    ("word-copy-bubble", bubble.id),
                    Animation::new(COPY_BUBBLE_DURATION),
                    move |pill, progress| {
                        let frame = copy_bubble_frame(progress);
                        let offset_y = if layout.placed_below {
                            -frame.lift
                        } else {
                            frame.lift
                        };
                        pill.mt(px(offset_y)).opacity(frame.opacity)
                    },
                )
                .into_any_element()
        } else {
            base_pill.into_any_element()
        };
        Some(
            div().absolute().child(deferred(
                anchored().position(layout.origin).child(
                    div()
                        .w(COPY_BUBBLE_SLOT_WIDTH)
                        .flex()
                        .justify_center()
                        .child(pill),
                ),
            )),
        )
    }

    fn word_copy_text(&self, word: WordEdit) -> Option<&str> {
        self.transcript
            .as_ref()?
            .word_at(word.span.row, word.span.start_column)
            .and_then(|item| copyable_word(&item.text))
    }

    fn word_action_available(&self, word: WordEdit, direction: WordDirection) -> bool {
        match direction {
            WordDirection::Up => self.word_copy_text(word).is_some(),
            WordDirection::Left => self.can_edit_document(),
            WordDirection::Right => {
                self.dictionary_word(word.span.row, word.span.start_column)
                    .is_some()
            }
            WordDirection::Center | WordDirection::Down => true,
            WordDirection::Outside => false,
        }
    }

    pub(super) fn word_radial(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let menu = self
            .word_gesture
            .map(|gesture| gesture.target)
            .or(self.word_menu)?;
        let geometry = self.radial_geometry();
        let radial = WordRadial {
            target: menu,
            center: geometry.clamp_center(menu.position, window.viewport_size()),
            preview: self.word_gesture.map(|gesture| gesture.preview),
            geometry,
        };
        Some(
            div().absolute().child(deferred(
                anchored()
                    .position(radial.center - point(geometry.radius, geometry.radius))
                    .child(self.word_radial_disk(radial, window.mouse_position(), cx)),
            )),
        )
    }

    fn word_radial_disk(
        &self,
        radial: WordRadial,
        pointer: Point<Pixels>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = self.palette();
        let darkness = self.theme_darkness();
        let hovered = radial.hit(pointer);
        let selected = radial.preview.unwrap_or(hovered);
        let selected = if self.word_action_available(radial.target.word, selected) {
            selected
        } else {
            WordDirection::Outside
        };
        div()
            .id("word-radial")
            .relative()
            .size(radial.geometry.radius * 2.)
            .rounded_full()
            .bg(Hsla::from(rgb(palette.surface)).opacity(0.97))
            .border_1()
            .border_color(Hsla::from(rgb(palette.outline)).opacity(0.85))
            .shadow(Theme::radial_shadows_for_darkness(darkness))
            .block_mouse_except_scroll()
            .child(radial_chrome(palette, darkness, radial.geometry, selected))
            .when(radial.preview.is_none(), |disk| {
                self.interactive_word_radial(disk, radial, hovered, cx)
            })
            .children(
                WordDirection::COMMANDS
                    .map(|direction| self.word_radial_command(radial, direction, selected, cx)),
            )
    }

    fn interactive_word_radial(
        &self,
        disk: Stateful<Div>,
        radial: WordRadial,
        hovered: WordDirection,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        disk.track_focus(&self.word_menu_focus)
            .tab_group()
            .on_mouse_down_out(cx.listener(|view, _, window, cx| {
                view.dismiss_word_radial(window, cx);
                cx.stop_propagation();
            }))
            .child(radial_hover_events(radial, hovered))
            .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                if let ClickEvent::Mouse(click) = event {
                    let direction = radial.hit(click.up.position);
                    if direction == radial.hit(click.down.position) {
                        view.activate_word_menu(radial.target, direction, window, cx);
                    }
                }
            }))
    }

    fn activate_word_menu(
        &mut self,
        target: WordMenu,
        direction: WordDirection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.word_menu.is_some()
            && (direction == WordDirection::Outside
                || self.word_action_available(target.word, direction))
        {
            self.dismiss_word_radial(window, cx);
            self.perform_word_action(target, direction, window, cx);
        }
    }

    fn word_radial_command(
        &self,
        radial: WordRadial,
        direction: WordDirection,
        selected: WordDirection,
        cx: &Context<Self>,
    ) -> impl IntoElement {
        let geometry = radial.geometry;
        let offset = geometry.command_offset(direction);
        div()
            .absolute()
            .left(geometry.radius + offset.x - geometry.slot.width / 2.)
            .top(geometry.radius + offset.y - geometry.slot.height / 2.)
            .w(geometry.slot.width)
            .h(geometry.slot.height)
            .flex()
            .items_center()
            .justify_center()
            .child(self.radial_command_button(radial, direction, selected, cx))
    }

    fn radial_command_button(
        &self,
        radial: WordRadial,
        direction: WordDirection,
        selected: WordDirection,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let palette = self.palette();
        let style = radial.geometry.style;
        let state = CommandState::from_flags(
            self.word_action_available(radial.target.word, direction),
            direction == selected,
        );
        let foreground = command_foreground(palette, direction, state);
        let focus_color = if state == CommandState::Selected {
            palette.vocabulary_number
        } else {
            palette.ink
        };
        let label = match style {
            RadialStyle::Compact => None,
            RadialStyle::Labeled => direction.label().map(|text| self.locale.text(text)),
        };
        let (pad_x, pad_y) = match style {
            RadialStyle::Compact => (px(6.), px(6.)),
            RadialStyle::Labeled => (px(5.), px(3.)),
        };
        div()
            .id(direction as usize)
            .px(pad_x)
            .py(pad_y)
            .rounded_md()
            .border_1()
            .border_color(transparent_black())
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .text_color(foreground)
            .when(state == CommandState::Disabled, |command| {
                command.opacity(0.35)
            })
            .when(
                state != CommandState::Disabled && radial.preview.is_none(),
                |command| {
                    command
                        .tab_index(0)
                        .focus(move |style| style.border_color(rgb(focus_color)))
                        .on_click(cx.listener(move |view, event: &ClickEvent, window, cx| {
                            if matches!(event, ClickEvent::Keyboard(_)) {
                                view.activate_word_menu(radial.target, direction, window, cx);
                            }
                        }))
                },
            )
            .child(radial_icon(direction, style, foreground))
            .when_some(label, |button, label| {
                button.child(command_label(direction, label, state))
            })
    }
}

fn command_label(direction: WordDirection, label: &'static str, state: CommandState) -> Div {
    let label_size = if direction == WordDirection::Center {
        px(10.5)
    } else {
        px(11.)
    };
    div()
        .whitespace_nowrap()
        .text_size(label_size)
        .line_height(px(13.))
        .font_weight(if state == CommandState::Selected {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .child(label)
}

fn command_foreground(palette: Palette, direction: WordDirection, state: CommandState) -> Hsla {
    match (direction, state) {
        (_, CommandState::Disabled) => rgb(palette.muted).into(),
        (_, CommandState::Selected) => rgb(palette.vocabulary_number).into(),
        (WordDirection::Down, CommandState::Idle) => rgb(palette.muted).into(),
        _ => rgb(palette.ink).into(),
    }
}

#[derive(Clone, Copy)]
struct RadialHighlight {
    fill: Hsla,
    border: Hsla,
    accent: Hsla,
}

fn radial_highlight(palette: Palette, darkness: f32) -> RadialHighlight {
    let t = darkness.clamp(0., 1.);
    let fill_opacity = 0.11 + (0.17 - 0.11) * t;
    let border_opacity = 0.30 + (0.38 - 0.30) * t;
    let blue: Hsla = rgb(palette.vocabulary_number).into();
    RadialHighlight {
        fill: blue.opacity(fill_opacity),
        border: blue.opacity(border_opacity),
        accent: blue,
    }
}

fn radial_hover_events(radial: WordRadial, hovered: WordDirection) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, _| {
                if phase == DispatchPhase::Capture && radial.hit(event.position) != hovered {
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .size_0()
}

fn radial_chrome(
    palette: Palette,
    darkness: f32,
    geometry: RadialGeometry,
    selected: WordDirection,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let center = bounds.center();
            let highlight = radial_highlight(palette, darkness);
            let active_angle = selected.center_angle();
            geometry.paint_dividers(window, center, palette);
            if let Some(angle) = active_angle {
                geometry.paint_active_sector(window, center, angle, highlight);
            }
            if selected == WordDirection::Center {
                geometry.paint_active_center_hub(window, center, palette, highlight);
            } else {
                geometry.paint_idle_center_hub(window, center, palette);
            }
            if let Some(angle) = active_angle
                && let Some(arc) = geometry.indicator_arc_path(center, angle)
            {
                window.paint_path(arc, highlight.accent);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

struct RoundedCorner {
    vertex: Point<Pixels>,
    arc_edge: Point<Pixels>,
    side_edge: Point<Pixels>,
}

#[derive(Clone, Copy)]
struct SectorCornerSpec {
    radius: f32,
    diagonal: f32,
    fillet: f32,
    gap: f32,
    inward_sign: f32,
    radial_sign: f32,
}

fn sector_corner(center: Point<Pixels>, spec: SectorCornerSpec) -> RoundedCorner {
    let angle_at = |r: f32| spec.diagonal + spec.inward_sign * (spec.gap / r).asin();
    let corner_angle = angle_at(spec.radius);
    let side_radius = spec.radius + spec.radial_sign * spec.fillet;
    RoundedCorner {
        vertex: polar(center, spec.radius, corner_angle),
        arc_edge: polar(
            center,
            spec.radius,
            corner_angle + spec.inward_sign * spec.fillet / spec.radius,
        ),
        side_edge: polar(center, side_radius, angle_at(side_radius)),
    }
}

fn radial_icon(direction: WordDirection, style: RadialStyle, color: Hsla) -> AnyElement {
    match direction {
        WordDirection::Center => play_icon(
            match style {
                RadialStyle::Labeled => px(12.),
                RadialStyle::Compact => px(14.),
            },
            color,
        ),
        WordDirection::Up => stroke_icon(px(15.), color, draw_copy_icon),
        WordDirection::Left => stroke_icon(px(15.), color, draw_edit_icon),
        WordDirection::Right => stroke_icon(px(15.), color, draw_book_icon),
        WordDirection::Down => stroke_icon(px(14.), color, draw_cancel_icon),
        WordDirection::Outside => div().into_any_element(),
    }
}

fn play_icon(dimension: Pixels, color: Hsla) -> AnyElement {
    let scale = f32::from(dimension) / 12.;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let origin = bounds.origin;
            let mut path = PathBuilder::fill();
            path.add_polygon(
                &[
                    origin + point(px(3.5 * scale), px(2.0 * scale)),
                    origin + point(px(10.25 * scale), px(6.0 * scale)),
                    origin + point(px(3.5 * scale), px(10.0 * scale)),
                ],
                true,
            );
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(dimension)
    .flex_shrink_0()
    .into_any_element()
}

fn stroke_icon(
    dimension: Pixels,
    color: Hsla,
    draw: fn(&mut PathBuilder, Point<Pixels>),
) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let mut path = PathBuilder::stroke(RADIAL_ICON_STROKE);
            draw(&mut path, bounds.origin);
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(dimension)
    .flex_shrink_0()
    .into_any_element()
}

fn draw_copy_icon(path: &mut PathBuilder, origin: Point<Pixels>) {
    let pt = |x: f32, y: f32| origin + point(px(x), px(y));
    path.move_to(pt(9.5, 4.0));
    path.line_to(pt(9.5, 3.75));
    path.curve_to(pt(8.25, 2.5), pt(9.5, 2.5));
    path.line_to(pt(3.75, 2.5));
    path.curve_to(pt(2.5, 3.75), pt(2.5, 2.5));
    path.line_to(pt(2.5, 8.25));
    path.curve_to(pt(3.75, 9.5), pt(2.5, 9.5));
    path.line_to(pt(4.0, 9.5));
    path.move_to(pt(6.5, 5.25));
    path.line_to(pt(11.25, 5.25));
    path.curve_to(pt(12.5, 6.5), pt(12.5, 5.25));
    path.line_to(pt(12.5, 11.25));
    path.curve_to(pt(11.25, 12.5), pt(12.5, 12.5));
    path.line_to(pt(6.5, 12.5));
    path.curve_to(pt(5.25, 11.25), pt(5.25, 12.5));
    path.line_to(pt(5.25, 6.5));
    path.curve_to(pt(6.5, 5.25), pt(5.25, 5.25));
    path.close();
}

fn draw_edit_icon(path: &mut PathBuilder, origin: Point<Pixels>) {
    let pt = |x: f32, y: f32| origin + point(px(x), px(y));
    path.add_polygon(
        &[
            pt(2.5, 12.5),
            pt(3.3, 9.5),
            pt(9.8, 3.0),
            pt(12.0, 5.2),
            pt(5.5, 11.7),
        ],
        true,
    );
    path.move_to(pt(8.4, 4.4));
    path.line_to(pt(10.6, 6.6));
}

fn draw_book_icon(path: &mut PathBuilder, origin: Point<Pixels>) {
    let pt = |x: f32, y: f32| origin + point(px(x), px(y));
    path.move_to(pt(7.5, 4.5));
    path.curve_to(pt(2.25, 3.25), pt(5.25, 3.25));
    path.line_to(pt(2.25, 11.0));
    path.curve_to(pt(7.5, 12.25), pt(5.25, 11.0));
    path.move_to(pt(7.5, 4.5));
    path.curve_to(pt(12.75, 3.25), pt(9.75, 3.25));
    path.line_to(pt(12.75, 11.0));
    path.curve_to(pt(7.5, 12.25), pt(9.75, 11.0));
    path.move_to(pt(7.5, 4.5));
    path.line_to(pt(7.5, 12.25));
}

fn draw_cancel_icon(path: &mut PathBuilder, origin: Point<Pixels>) {
    let pt = |x: f32, y: f32| origin + point(px(x), px(y));
    path.move_to(pt(4.0, 4.0));
    path.line_to(pt(10.0, 10.0));
    path.move_to(pt(10.0, 4.0));
    path.line_to(pt(4.0, 10.0));
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct CopyBubbleLayout {
    origin: Point<Pixels>,
    placed_below: bool,
}

fn should_dismiss_word_overlays_on_scroll(
    transcript_bounds: Bounds<Pixels>,
    position: Point<Pixels>,
) -> bool {
    transcript_bounds.size.width > px(0.)
        && transcript_bounds.size.height > px(0.)
        && transcript_bounds.contains(&position)
}

fn copy_bubble_layout(anchor: Point<Pixels>, viewport: Size<Pixels>) -> CopyBubbleLayout {
    let margin = px(8.);
    let max_x = (viewport.width - COPY_BUBBLE_SLOT_WIDTH - margin).max(margin);
    let max_y = (viewport.height - COPY_BUBBLE_HEIGHT - margin).max(margin);
    let x = (anchor.x - COPY_BUBBLE_SLOT_WIDTH / 2.)
        .clamp(margin, max_x)
        .round();
    let above_y = anchor.y - COPY_BUBBLE_HEIGHT - COPY_BUBBLE_ABOVE_GAP;
    if above_y >= COPY_BUBBLE_TOP_MARGIN {
        CopyBubbleLayout {
            origin: point(x, above_y.min(max_y).round()),
            placed_below: false,
        }
    } else {
        CopyBubbleLayout {
            origin: point(
                x,
                (anchor.y + COPY_BUBBLE_WORD_LINE_HEIGHT + px(1.))
                    .min(max_y)
                    .round(),
            ),
            placed_below: true,
        }
    }
}

#[derive(Clone, Copy)]
struct CopyBubbleFrame {
    opacity: f32,
    lift: f32,
}

fn copy_bubble_frame(progress: f32) -> CopyBubbleFrame {
    let t = progress.clamp(0., 1.);
    if t < 0.14 {
        let step = t / 0.14;
        let eased = 1. - (1. - step).powi(2);
        CopyBubbleFrame {
            opacity: eased,
            lift: 4. * (1. - eased),
        }
    } else if t < 0.72 {
        CopyBubbleFrame {
            opacity: 1.,
            lift: 0.,
        }
    } else {
        let step = ((t - 0.72) / (1. - 0.72)).clamp(0., 1.);
        CopyBubbleFrame {
            opacity: 1. - step,
            lift: -2. * step,
        }
    }
}

fn copy_bubble_pill(palette: Palette, label: &'static str) -> Div {
    let ink: Hsla = rgb(palette.ink).into();
    let surface: Hsla = rgb(palette.surface).into();
    div()
        .px(px(9.))
        .py(px(3.5))
        .rounded_full()
        .bg(ink)
        .text_color(surface)
        .shadow_md()
        .flex()
        .items_center()
        .gap(px(4.))
        .child(copy_check_icon(surface))
        .child(
            div()
                .whitespace_nowrap()
                .text_size(px(11.))
                .line_height(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .child(label),
        )
}

fn copy_check_icon(color: Hsla) -> AnyElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let pt = |x: f32, y: f32| bounds.origin + point(px(x), px(y));
            let mut path = PathBuilder::stroke(px(1.35));
            path.move_to(pt(2.0, 5.75));
            path.line_to(pt(4.5, 8.25));
            path.line_to(pt(9.0, 3.0));
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    )
    .size(px(11.))
    .flex_shrink_0()
    .into_any_element()
}

fn register_word_motion(window: &mut Window, workspace: WeakEntity<Workspace>) {
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture {
            return;
        }
        let Some(view) = workspace.upgrade() else {
            return;
        };
        let (gesture, geometry) = {
            let state = view.read(cx);
            (state.word_gesture, state.radial_geometry())
        };
        let Some(gesture) = gesture else {
            return;
        };
        if event.pressed_button != Some(gesture.button) {
            view.update(cx, |view, cx| {
                view.word_gesture = None;
                cx.notify();
            });
            return;
        }
        let direction = gesture.direction_at(event.position, window.viewport_size(), geometry);
        if gesture.preview != direction {
            view.update(cx, |view, cx| {
                view.word_gesture = Some(WordGesture {
                    preview: direction,
                    ..gesture
                });
                cx.notify();
            });
        }
    });
}

fn register_word_release(window: &mut Window, workspace: WeakEntity<Workspace>) {
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture
            && let Some(view) = workspace.upgrade()
            && let Some(gesture) = view.read(cx).word_gesture
            && gesture.button == event.button
        {
            view.update(cx, |view, cx| {
                view.release_word_gesture(event.position, window, cx);
                cx.stop_propagation();
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{
        COPY_BUBBLE_ABOVE_GAP, COPY_BUBBLE_HEIGHT, COPY_BUBBLE_SLOT_WIDTH, COPY_BUBBLE_TOP_MARGIN,
        RadialGeometry, RadialStyle, WordDirection, copy_bubble_frame, copy_bubble_layout,
        copyable_word, point, px, size,
    };
    use WordDirection::{Center, Down, Left, Outside, Right, Up};
    use gpui::PathBuilder;

    #[test]
    fn radial_gesture_supports_all_four_directions() {
        let origin = point(px(300.), px(200.));
        let viewport = size(px(800.), px(560.));
        for style in RadialStyle::ALL {
            let geometry = RadialGeometry::for_style(style);
            for (x, y, expected) in [
                (0., 0., Center),
                (6., -5., Center),
                (-7., 0., Left),
                (7., 0., Right),
                (0., 7., Down),
                (0., -7., Up),
                (24., 0., Right),
                (0., 24., Down),
                (17., 17., Down),
                (9., -22., Up),
            ] {
                assert_eq!(
                    geometry.drag_direction(origin, origin + point(px(x), px(y)), viewport, Center),
                    expected
                );
            }
        }
    }

    #[test]
    fn short_drags_stay_relative_to_the_press_when_the_disk_shifts() {
        let viewport = size(px(740.), px(560.));
        for style in RadialStyle::ALL {
            let geometry = RadialGeometry::for_style(style);
            for origin in [point(px(45.), px(535.)), point(px(695.), px(40.))] {
                for (x, y, expected) in
                    [(-8., 0., Left), (8., 0., Right), (0., 8., Down), (0., -8., Up)]
                {
                    assert_eq!(
                        geometry.drag_direction(
                            origin,
                            origin + point(px(x), px(y)),
                            viewport,
                            Center
                        ),
                        expected
                    );
                }
            }
        }
    }

    #[test]
    fn shifted_sectors_remain_reachable_in_the_narrow_viewport() {
        let viewport = size(px(740.), px(560.));
        for style in RadialStyle::ALL {
            let geometry = RadialGeometry::for_style(style);
            for origin in [point(px(45.), px(535.)), point(px(695.), px(40.))] {
                let center = geometry.clamp_center(origin, viewport);
                assert!(center.x - geometry.radius >= px(0.));
                assert!(center.x + geometry.radius <= viewport.width);
                assert!(center.y - geometry.radius >= px(0.));
                assert!(center.y + geometry.radius <= viewport.height);
                for direction in WordDirection::COMMANDS {
                    let pointer = center + geometry.command_offset(direction);
                    assert_eq!(
                        geometry.drag_direction(origin, pointer, viewport, Center),
                        direction
                    );
                }
            }
        }
    }

    #[test]
    fn radial_hit_uses_the_circle_and_all_four_outer_sectors() {
        let labeled = RadialGeometry::for_style(RadialStyle::Labeled);
        for (x, y, expected) in [
            (37., 0., Center),
            (38., 0., Right),
            (45., -30., Right),
            (-50., 32., Left),
            (45., 45., Down),
            (0., 98., Down),
            (0., -68., Up),
            (96., 25., Outside),
        ] {
            assert_eq!(labeled.hit(point(px(x), px(y))), expected);
        }

        let compact = RadialGeometry::for_style(RadialStyle::Compact);
        for (x, y, expected) in [
            (26., 0., Center),
            (27., 0., Right),
            (0., -46., Up),
            (0., 66., Down),
            (67., 0., Outside),
        ] {
            assert_eq!(compact.hit(point(px(x), px(y))), expected);
        }
    }

    #[test]
    fn diagonal_jitter_keeps_the_previous_sector_until_crossing_the_buffer() {
        let origin = point(px(300.), px(200.));
        let viewport = size(px(800.), px(560.));
        let geometry = RadialGeometry::for_style(RadialStyle::Labeled);
        for (x, y, previous, expected) in [
            (11., 12., Right, Right),
            (10., 14., Right, Down),
            (12., 11., Down, Down),
            (14., 10., Down, Right),
            (-11., -12., Left, Left),
            (-10., -14., Left, Up),
        ] {
            assert_eq!(
                geometry.drag_direction(origin, origin + point(px(x), px(y)), viewport, previous),
                expected
            );
        }
    }

    #[test]
    fn copyable_word_trims_surrounding_punctuation_and_preserves_inner_marks() {
        assert_eq!(copyable_word("hello,"), Some("hello"));
        assert_eq!(copyable_word("\"don't!\""), Some("don't"));
        assert_eq!(copyable_word("測試。"), Some("測試"));
        assert_eq!(copyable_word("..."), Some("..."));
        assert_eq!(copyable_word("   "), None);
    }

    #[test]
    fn sector_and_indicator_paths_build_for_all_outer_directions_and_styles() {
        let center = point(px(100.), px(100.));
        for style in RadialStyle::ALL {
            let geometry = RadialGeometry::for_style(style);
            for direction in [Up, Right, Down, Left] {
                let angle = direction.center_angle().expect("outer direction angle");
                assert!(
                    geometry
                        .rounded_sector_path(center, angle, PathBuilder::fill())
                        .is_some()
                );
                assert!(
                    geometry
                        .rounded_sector_path(center, angle, PathBuilder::stroke(px(1.)))
                        .is_some()
                );
                assert!(geometry.indicator_arc_path(center, angle).is_some());
            }
        }
    }

    #[test]
    fn copy_bubble_places_above_word_and_flips_below_near_top_edge() {
        let viewport = size(px(800.), px(600.));
        let normal = copy_bubble_layout(point(px(300.), px(220.)), viewport);
        assert!(!normal.placed_below);
        assert_eq!(normal.origin.x, px(300.) - COPY_BUBBLE_SLOT_WIDTH / 2.);
        assert_eq!(
            normal.origin.y,
            px(220.) - COPY_BUBBLE_HEIGHT - COPY_BUBBLE_ABOVE_GAP
        );

        let near_top = copy_bubble_layout(point(px(20.), px(60.)), viewport);
        assert!(near_top.placed_below);
        assert_eq!(near_top.origin.x, px(8.));
        assert!(near_top.origin.y > COPY_BUBBLE_TOP_MARGIN);
    }

    #[test]
    fn copy_bubble_frame_fades_in_holds_and_fades_out() {
        let start = copy_bubble_frame(0.);
        let hold = copy_bubble_frame(0.4);
        let end = copy_bubble_frame(1.);
        assert_eq!(start.opacity, 0.);
        assert_eq!(hold.opacity, 1.);
        assert_eq!(hold.lift, 0.);
        assert_eq!(end.opacity, 0.);
    }

    #[test]
    fn scroll_dismissal_only_applies_inside_transcript_bounds() {
        let bounds = gpui::Bounds::new(point(px(240.), px(90.)), size(px(640.), px(520.)));
        assert!(super::should_dismiss_word_overlays_on_scroll(
            bounds,
            point(px(400.), px(250.))
        ));
        assert!(!super::should_dismiss_word_overlays_on_scroll(
            bounds,
            point(px(120.), px(250.))
        ));
        assert!(!super::should_dismiss_word_overlays_on_scroll(
            bounds,
            point(px(960.), px(250.))
        ));
        assert!(!super::should_dismiss_word_overlays_on_scroll(
            gpui::Bounds::default(),
            point(px(400.), px(250.))
        ));
    }

    #[test]
    fn copy_bubble_clamps_y_inside_short_viewport() {
        let layout = copy_bubble_layout(point(px(300.), px(520.)), size(px(800.), px(200.)));
        assert!(layout.origin.y + COPY_BUBBLE_HEIGHT <= px(200.));
    }
}
