use crate::app::Workspace;
use gpui::{prelude::*, *};

const SCROLLBAR_LANE_WIDTH: f32 = 14.;
const TRACK_PADDING_Y: f32 = 4.;
const MIN_THUMB_HEIGHT: f32 = 32.;
const IDLE_THUMB_WIDTH: f32 = 6.;
const ACTIVE_THUMB_WIDTH: f32 = 8.;
const THUMB_CENTER_FROM_RIGHT: f32 = 7.;
const MIN_SCROLLABLE_OFFSET: f32 = 0.5;

#[derive(Clone, Copy, Default)]
pub(in crate::app) struct TranscriptScrollbarState {
    dragging: Option<Pixels>,
    hovered: bool,
    thumb_hovered: bool,
}

impl TranscriptScrollbarState {
    pub(in crate::app) fn reset(&mut self, list: &ListState) {
        if self.dragging.take().is_some() || list.is_scrollbar_dragging() {
            list.scrollbar_drag_ended();
        }
        self.hovered = false;
        self.thumb_hovered = false;
    }

    fn end_drag(&mut self, list: &ListState) -> bool {
        let was_dragging = self.dragging.take().is_some();
        if was_dragging || list.is_scrollbar_dragging() {
            list.scrollbar_drag_ended();
        }
        was_dragging
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct ThumbMetrics {
    track_top: Pixels,
    track_height: Pixels,
    thumb_top: Pixels,
    thumb_height: Pixels,
    max_scroll: Pixels,
}

impl ThumbMetrics {
    fn travel(self) -> Pixels {
        (self.track_height - self.thumb_height).max(px(0.))
    }

    fn contains_y(self, y: Pixels) -> bool {
        y >= self.thumb_top && y <= self.thumb_top + self.thumb_height
    }
}

fn compute_thumb_metrics(
    bounds: Bounds<Pixels>,
    viewport_height: Pixels,
    max_scroll: Pixels,
    scroll_y: Pixels,
) -> Option<ThumbMetrics> {
    if max_scroll <= px(MIN_SCROLLABLE_OFFSET) || viewport_height <= px(0.) {
        return None;
    }
    let track_top = bounds.top() + px(TRACK_PADDING_Y);
    let track_height = (bounds.size.height - px(TRACK_PADDING_Y * 2.)).max(px(0.));
    if track_height <= px(0.) {
        return None;
    }
    let content_height = viewport_height + max_scroll;
    let proportional = track_height * (viewport_height / content_height);
    let thumb_height = proportional.clamp(px(MIN_THUMB_HEIGHT).min(track_height), track_height);
    let travel = (track_height - thumb_height).max(px(0.));
    let progress = (scroll_y / max_scroll).clamp(0., 1.);
    let thumb_top = track_top + travel * progress;
    Some(ThumbMetrics {
        track_top,
        track_height,
        thumb_top,
        thumb_height,
        max_scroll,
    })
}

fn scroll_offset_for_pointer(
    pointer_y: Pixels,
    grab_offset: Pixels,
    metrics: ThumbMetrics,
) -> Pixels {
    let travel = metrics.travel();
    if travel <= px(0.) {
        return px(0.);
    }
    let desired_top = (pointer_y - grab_offset - metrics.track_top).clamp(px(0.), travel);
    let ratio = (desired_top / travel).clamp(0., 1.);
    metrics.max_scroll * ratio
}

impl Workspace {
    pub(super) fn transcript_scrollbar(&self, cx: &Context<Self>) -> impl IntoElement {
        let palette = self.palette();
        let list = self.list.clone();
        let workspace = cx.entity().downgrade();
        let state = self.transcript_scrollbar;
        let search_markers = self.transcript_search.scrollbar_markers();
        let total_rows = self
            .transcript
            .as_ref()
            .map_or(0, |doc| doc.paragraphs.len());
        let prepaint_list = list.clone();

        canvas(
            move |bounds, window, _| {
                let viewport_height = prepaint_list.viewport_bounds().size.height;
                let max_scroll = prepaint_list.max_offset_for_scrollbar().y;
                let scroll_y = (-prepaint_list.scroll_px_offset_for_scrollbar().y)
                    .clamp(px(0.), max_scroll.max(px(0.)));
                let metrics =
                    compute_thumb_metrics(bounds, viewport_height, max_scroll, scroll_y)?;
                let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                Some((metrics, hitbox))
            },
            move |bounds, prepaint, window, _| {
                let Some((metrics, hitbox)) = prepaint else {
                    return;
                };

                let dragging = state.dragging.is_some();
                let active = dragging || state.thumb_hovered;

                if state.hovered || dragging {
                    window.paint_quad(fill(
                        bounds,
                        Hsla::from(rgb(palette.hover)).opacity(0.45),
                    ));
                }

                if !search_markers.is_empty() && total_rows > 0 {
                    let marker_color = Hsla::from(rgb(palette.search_active));
                    for &(row, is_active) in &search_markers {
                        let ratio = ((row as f32 + 0.5) / total_rows as f32).clamp(0., 1.);
                        let height = px(if is_active { 3. } else { 2. });
                        let y = (metrics.track_top + metrics.track_height * ratio - height / 2.)
                            .clamp(metrics.track_top, metrics.track_top + metrics.track_height - height);
                        let color = if is_active {
                            marker_color
                        } else {
                            marker_color.opacity(0.55)
                        };
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(bounds.left() + px(3.), y),
                                    size(px(8.), height),
                                ),
                                color,
                            )
                            .corner_radii(px(1.)),
                        );
                    }
                }

                let thumb_width = px(if active {
                    ACTIVE_THUMB_WIDTH
                } else {
                    IDLE_THUMB_WIDTH
                });
                let thumb_left =
                    bounds.right() - px(THUMB_CENTER_FROM_RIGHT) - thumb_width / 2.;
                let thumb_bounds = Bounds::new(
                    point(thumb_left, metrics.thumb_top),
                    size(thumb_width, metrics.thumb_height),
                );
                let thumb_opacity = if dragging {
                    0.80
                } else if state.thumb_hovered {
                    0.62
                } else if state.hovered {
                    0.48
                } else {
                    0.32
                };
                window.paint_quad(
                    fill(
                        thumb_bounds,
                        Hsla::from(rgb(palette.muted)).opacity(thumb_opacity),
                    )
                    .corner_radii(thumb_width / 2.),
                );

                let down_workspace = workspace.clone();
                let down_list = list.clone();
                let down_hitbox = hitbox.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || event.button != MouseButton::Left
                        || !down_hitbox.is_hovered(window)
                    {
                        return;
                    }
                    let Some(view) = down_workspace.upgrade() else {
                        return;
                    };
                    let grab_offset = if metrics.contains_y(event.position.y) {
                        event.position.y - metrics.thumb_top
                    } else {
                        metrics.thumb_height / 2.
                    };
                    down_list.scrollbar_drag_started();
                    if !metrics.contains_y(event.position.y) {
                        let target = scroll_offset_for_pointer(event.position.y, grab_offset, metrics);
                        down_list.set_offset_from_scrollbar(point(px(0.), -target));
                    }
                    view.update(cx, |view, cx| {
                        view.transcript_scrollbar.dragging = Some(grab_offset);
                        view.transcript_scrollbar.hovered = true;
                        view.transcript_scrollbar.thumb_hovered = true;
                        view.word_copy_bubble = None;
                        view.dismiss_phrase_popover(cx);
                        view.dismiss_word_radial(window, cx);
                        if !view.saving_document {
                            view.cancel_word_edit(window, cx);
                        }
                        cx.notify();
                    });
                    cx.stop_propagation();
                });

                let move_workspace = workspace.clone();
                let move_list = list.clone();
                let move_hitbox = hitbox;
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let Some(view) = move_workspace.upgrade() else {
                        return;
                    };
                    let current = view.read(cx).transcript_scrollbar;
                    if let Some(grab_offset) = current.dragging {
                        if event.pressed_button != Some(MouseButton::Left) {
                            view.update(cx, |view, cx| {
                                if view.transcript_scrollbar.end_drag(&move_list) {
                                    cx.notify();
                                }
                            });
                            return;
                        }
                        let target =
                            scroll_offset_for_pointer(event.position.y, grab_offset, metrics);
                        move_list.set_offset_from_scrollbar(point(px(0.), -target));
                        view.update(cx, |_, cx| cx.notify());
                        return;
                    }
                    let next_hovered = move_hitbox.is_hovered(window);
                    let next_thumb = next_hovered && metrics.contains_y(event.position.y);
                    if current.hovered != next_hovered || current.thumb_hovered != next_thumb {
                        view.update(cx, |view, cx| {
                            view.transcript_scrollbar.hovered = next_hovered;
                            view.transcript_scrollbar.thumb_hovered = next_thumb;
                            cx.notify();
                        });
                    }
                });

                let up_workspace = workspace;
                let up_list = list;
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let Some(view) = up_workspace.upgrade() else {
                        return;
                    };
                    if view.read(cx).transcript_scrollbar.dragging.is_some() {
                        view.update(cx, |view, cx| {
                            if view.transcript_scrollbar.end_drag(&up_list) {
                                cx.notify();
                            }
                        });
                    }
                });
            },
        )
        .absolute()
        .top_0()
        .bottom_0()
        .right_0()
        .w(px(SCROLLBAR_LANE_WIDTH))
    }
}

#[cfg(test)]
mod tests {
    use super::{MIN_THUMB_HEIGHT, TRACK_PADDING_Y, compute_thumb_metrics, scroll_offset_for_pointer};
    use gpui::{Bounds, point, px, size};

    #[test]
    fn hides_scrollbar_when_content_fits_in_viewport() {
        let bounds = Bounds::new(point(px(700.), px(100.)), size(px(14.), px(500.)));
        assert_eq!(
            compute_thumb_metrics(bounds, px(500.), px(0.), px(0.)),
            None
        );
        assert_eq!(
            compute_thumb_metrics(bounds, px(500.), px(0.4), px(0.)),
            None
        );
    }

    #[test]
    fn computes_proportional_and_clamped_thumb_metrics() {
        let bounds = Bounds::new(point(px(700.), px(100.)), size(px(14.), px(508.)));
        // viewport = 500, max_scroll = 500 -> content = 1000 -> half track height (250px)
        let top = compute_thumb_metrics(bounds, px(500.), px(500.), px(0.)).unwrap();
        assert_eq!(top.track_top, px(100. + TRACK_PADDING_Y));
        assert_eq!(top.track_height, px(500.));
        assert_eq!(top.thumb_height, px(250.));
        assert_eq!(top.thumb_top, top.track_top);

        let mid = compute_thumb_metrics(bounds, px(500.), px(500.), px(250.)).unwrap();
        assert_eq!(mid.thumb_top, top.track_top + px(125.));

        let bottom = compute_thumb_metrics(bounds, px(500.), px(500.), px(500.)).unwrap();
        assert_eq!(bottom.thumb_top, top.track_top + px(250.));

        // Very long document clamps thumb height to MIN_THUMB_HEIGHT.
        let huge = compute_thumb_metrics(bounds, px(500.), px(50_000.), px(25_000.)).unwrap();
        assert_eq!(huge.thumb_height, px(MIN_THUMB_HEIGHT));
    }

    #[test]
    fn maps_pointer_drag_to_clamped_scroll_offset() {
        let bounds = Bounds::new(point(px(700.), px(100.)), size(px(14.), px(508.)));
        let metrics = compute_thumb_metrics(bounds, px(500.), px(1000.), px(0.)).unwrap();
        let grab = px(20.);
        assert_eq!(
            scroll_offset_for_pointer(metrics.track_top + grab, grab, metrics),
            px(0.)
        );
        assert_eq!(
            scroll_offset_for_pointer(metrics.track_top + grab - px(50.), grab, metrics),
            px(0.)
        );
        assert_eq!(
            scroll_offset_for_pointer(
                metrics.track_top + metrics.travel() + grab,
                grab,
                metrics
            ),
            px(1000.)
        );
        assert_eq!(
            scroll_offset_for_pointer(
                metrics.track_top + metrics.travel() / 2. + grab,
                grab,
                metrics
            ),
            px(500.)
        );
    }
}
