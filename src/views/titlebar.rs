//! The window frame aeris draws for itself when the compositor will not.
//!
//! An undecorated window has no way to move, resize or close itself, so this
//! module draws the controls in the header and adds a handle on each of the
//! eight edges. Smudge exposes no per-edge tiling state, so every edge gets a
//! handle even when the compositor has tiled it.

use smudge::commands::{self, ResizeEdge};
use smudge::core::style::{Edges, Length};
use smudge::image::load_svg_bytes;
use smudge::prelude::*;

use crate::assets::{CLOSE_ICON_BYTES, svg_with_color};
use crate::styles::{radius, spacing};

/// The width of a window edge that can be grabbed to resize it.
pub const GRAB: f32 = 6.0;

/// The size of a resize handle at a window corner.
pub const CORNER: f32 = 12.0;

/// Every edge and corner that gets a resize handle, in draw order.
pub const EDGES: [ResizeEdge; 8] = [
    ResizeEdge::North,
    ResizeEdge::South,
    ResizeEdge::West,
    ResizeEdge::East,
    ResizeEdge::NorthWest,
    ResizeEdge::NorthEast,
    ResizeEdge::SouthWest,
    ResizeEdge::SouthEast,
];

/// The cursor that shows the direction an edge resizes the window.
pub fn cursor_for(edge: ResizeEdge) -> Cursor {
    Cursor::Resize(edge)
}

/// Starts dragging the window from the header.
///
/// Called from the header's primary-pointer-down handler so the window system
/// receives the gesture while the press that began it is still being handled.
pub fn start_move() {
    commands::start_move();
}

/// The window controls drawn in the header of an undecorated window.
///
/// Close is the only control: minimising and maximising are the compositor's
/// to offer and mean nothing on a tiled window. The close button takes its
/// own press so a click on it never starts a header drag.
pub fn window_controls() -> impl IntoElement {
    row()
        .child(panel().width(px(spacing::SM)).height(px(1.0)))
        .child(
            panel()
                .width(px(26.0))
                .height(px(26.0))
                .corner_radius(radius::SM)
                .cursor(Cursor::Pointer)
                .align_items(Align::Center)
                .justify_content(Justify::Center)
                .text_color(ColorToken::TEXT_MUTED)
                .hover(|style| style.background(ColorToken::SURFACE_HOVER))
                .on_pointer_down(|_| {})
                .on_press(commands::close)
                .child(
                    image(load_svg_bytes(
                        svg_with_color(CLOSE_ICON_BYTES, "#8A8F98"),
                        16.0,
                    ))
                    .width(px(16.0))
                    .height(px(16.0)),
                ),
        )
}

/// The eight resize handles, mounted over everything else in the window.
///
/// Four strips cover the edges and four squares cover the corners. Each
/// handle queues a resize from its own edge on pointer down and shows the
/// cursor for that edge. The caller mounts them as direct children of the
/// window root so no covering node takes the pointer away from the content.
pub fn render_resize_edges() -> [AnyElement; 8] {
    EDGES.map(|edge| resize_handle(edge).into_any())
}

/// Builds one resize handle for `edge` with its geometry and cursor.
///
/// The opposite inset stays auto so taffy anchors the handle to the named
/// edge instead of stretching it from the start edge.
fn resize_handle(edge: ResizeEdge) -> impl IntoElement {
    let auto = Length::auto();
    let zero = px(0.0);
    let handle = panel()
        .absolute()
        .cursor(cursor_for(edge))
        .on_pointer_down(move |_| commands::start_resize(edge));
    match edge {
        ResizeEdge::North => handle
            .inset(Edges {
                top: zero,
                right: zero,
                bottom: auto,
                left: zero,
            })
            .height(px(GRAB)),
        ResizeEdge::South => handle
            .inset(Edges {
                top: auto,
                right: zero,
                bottom: zero,
                left: zero,
            })
            .height(px(GRAB)),
        ResizeEdge::West => handle
            .inset(Edges {
                top: zero,
                right: auto,
                bottom: zero,
                left: zero,
            })
            .width(px(GRAB)),
        ResizeEdge::East => handle
            .inset(Edges {
                top: zero,
                right: zero,
                bottom: zero,
                left: auto,
            })
            .width(px(GRAB)),
        ResizeEdge::NorthWest => handle
            .inset(Edges {
                top: zero,
                right: auto,
                bottom: auto,
                left: zero,
            })
            .width(px(CORNER))
            .height(px(CORNER)),
        ResizeEdge::NorthEast => handle
            .inset(Edges {
                top: zero,
                right: zero,
                bottom: auto,
                left: auto,
            })
            .width(px(CORNER))
            .height(px(CORNER)),
        ResizeEdge::SouthWest => handle
            .inset(Edges {
                top: auto,
                right: auto,
                bottom: zero,
                left: zero,
            })
            .width(px(CORNER))
            .height(px(CORNER)),
        ResizeEdge::SouthEast => handle
            .inset(Edges {
                top: auto,
                right: zero,
                bottom: zero,
                left: auto,
            })
            .width(px(CORNER))
            .height(px(CORNER)),
    }
}

#[cfg(test)]
mod tests {
    //! The geometry constants, the edge table, and the cursor mapping.

    use super::{
        CORNER, EDGES, GRAB, ResizeEdge, cursor_for, render_resize_edges, window_controls,
    };
    use smudge::commands::WindowCommand;
    use smudge::core::app::{App, AppConfig, RepaintMode};
    use smudge::core::geometry::{Color, Point, Rect, Size};
    use smudge::core::input::{InputEvent, PointerButton};
    use smudge::core::style::Edges;
    use smudge::prelude::{Cursor, Get, Justify, RwSignal, Update, button, column, pct, px};
    use std::cell::RefCell;

    /// The edge grab width and the corner size match the source.
    #[test]
    fn geometry_constants_match_the_source() {
        assert_eq!(GRAB, 6.0);
        assert_eq!(CORNER, 12.0);
        assert_eq!(CORNER, GRAB * 2.0);
    }

    /// All eight edges and corners are present exactly once.
    #[test]
    fn all_eight_edges_are_enumerated() {
        assert_eq!(EDGES.len(), 8);
        for edge in [
            ResizeEdge::North,
            ResizeEdge::South,
            ResizeEdge::East,
            ResizeEdge::West,
            ResizeEdge::NorthEast,
            ResizeEdge::NorthWest,
            ResizeEdge::SouthEast,
            ResizeEdge::SouthWest,
        ] {
            assert_eq!(EDGES.iter().filter(|item| **item == edge).count(), 1);
        }
    }

    /// Every edge maps to a resize cursor for that exact edge.
    #[test]
    fn cursor_for_maps_each_edge_to_its_resize_cursor() {
        for edge in EDGES {
            assert_eq!(cursor_for(edge), Cursor::Resize(edge));
        }
    }

    /// A queued resize command names the edge it came from.
    #[test]
    fn resize_command_names_the_edge() {
        assert_eq!(
            WindowCommand::Resize(ResizeEdge::NorthWest),
            WindowCommand::Resize(EDGES[4])
        );
    }

    thread_local! {
        /// The press counter of the center button in the layout probe.
        static CENTER_PRESSES: RefCell<Option<RwSignal<u32>>> = const { RefCell::new(None) };
    }

    /// Builds a full-window root with one center button and the eight handles.
    ///
    /// The probe reads the layout the app actually computed, not the insets
    /// passed to the builders, and drives real pointer events through it.
    fn layout_probe() -> App {
        let app = App::new(
            AppConfig {
                viewport: Size {
                    width: 200.0,
                    height: 100.0,
                },
                scale: 1.0,
                clear_color: Color::BLACK,
                repaint: RepaintMode::Damage,
            },
            || {
                let presses = RwSignal::new(0u32);
                let held = presses.clone();
                let counter = presses.clone();
                CENTER_PRESSES.with(|cell| *cell.borrow_mut() = Some(held));
                column()
                    .width(pct(100.0))
                    .height(pct(100.0))
                    .child(
                        button("center")
                            .absolute()
                            .inset(Edges {
                                top: px(40.0),
                                right: px(0.0),
                                bottom: px(40.0),
                                left: px(90.0),
                            })
                            .justify_content(Justify::Center)
                            .on_press(move || counter.update(|count| *count += 1)),
                    )
                    .children(render_resize_edges())
            },
        );
        app
    }

    /// Builds a full-window root holding only the eight handles.
    fn edge_probe() -> App {
        App::new(
            AppConfig {
                viewport: Size {
                    width: 200.0,
                    height: 100.0,
                },
                scale: 1.0,
                clear_color: Color::BLACK,
                repaint: RepaintMode::Damage,
            },
            || {
                column()
                    .width(pct(100.0))
                    .height(pct(100.0))
                    .children(render_resize_edges())
            },
        )
    }

    /// The rectangles of the eight handles in the probe's layout, in edge order.
    fn handle_rects(app: &App) -> Vec<Rect> {
        let mut rects = Vec::new();
        app.visit_nodes(|_, _, rect| rects.push(rect));
        rects[1..9].to_vec()
    }

    /// Each handle sits on the edge it represents, not piled at the origin.
    #[test]
    fn handle_rects_sit_on_their_real_edges() {
        let mut app = edge_probe();
        app.frame();
        let rects = handle_rects(&app);
        assert_eq!(rects.len(), 8);

        assert_eq!(rects[0], Rect::new(0.0, 0.0, 200.0, GRAB));
        assert_eq!(rects[1], Rect::new(0.0, 100.0 - GRAB, 200.0, 100.0));
        assert_eq!(rects[2], Rect::new(0.0, 0.0, GRAB, 100.0));
        assert_eq!(rects[3], Rect::new(200.0 - GRAB, 0.0, 200.0, 100.0));
        assert_eq!(rects[4], Rect::new(0.0, 0.0, CORNER, CORNER));
        assert_eq!(rects[5], Rect::new(200.0 - CORNER, 0.0, 200.0, CORNER));
        assert_eq!(rects[6], Rect::new(0.0, 100.0 - CORNER, CORNER, 100.0));
        assert_eq!(
            rects[7],
            Rect::new(200.0 - CORNER, 100.0 - CORNER, 200.0, 100.0)
        );
    }

    /// A press on each real edge queues the resize command naming that edge.
    #[test]
    fn pressing_each_edge_queues_its_own_resize_command() {
        let points = [
            (ResizeEdge::North, Point { x: 100.0, y: 2.0 }),
            (ResizeEdge::South, Point { x: 100.0, y: 98.0 }),
            (ResizeEdge::West, Point { x: 2.0, y: 50.0 }),
            (ResizeEdge::East, Point { x: 198.0, y: 50.0 }),
            (ResizeEdge::NorthWest, Point { x: 2.0, y: 2.0 }),
            (ResizeEdge::NorthEast, Point { x: 198.0, y: 2.0 }),
            (ResizeEdge::SouthWest, Point { x: 2.0, y: 98.0 }),
            (ResizeEdge::SouthEast, Point { x: 198.0, y: 98.0 }),
        ];
        for (edge, point) in points {
            let mut app = layout_probe();
            app.frame();
            let _ = app.take_window_commands();
            app.handle_event(InputEvent::PointerDown {
                position: point,
                button: PointerButton::Primary,
            });
            assert_eq!(
                app.take_window_commands(),
                vec![WindowCommand::Resize(edge)],
                "press at {point:?} must resize {edge:?}"
            );
        }
    }

    /// A press away from the edges reaches the content, not a covering node.
    #[test]
    fn a_press_in_the_center_reaches_the_content_and_queues_no_resize() {
        let mut app = layout_probe();
        app.frame();
        let _ = app.take_window_commands();
        let center = Point { x: 100.0, y: 50.0 };
        app.handle_event(InputEvent::PointerDown {
            position: center,
            button: PointerButton::Primary,
        });
        app.handle_event(InputEvent::PointerUp {
            position: center,
            button: PointerButton::Primary,
        });
        assert!(app.take_window_commands().is_empty());
        assert_eq!(
            CENTER_PRESSES.with(|cell| cell.borrow().as_ref().unwrap().get()),
            1
        );
    }

    /// The close icon is a 16 by 16 image centered in the 26 pixel button.
    #[test]
    fn close_icon_is_centered_in_the_button() {
        let mut app = App::new(
            AppConfig {
                viewport: Size {
                    width: 200.0,
                    height: 100.0,
                },
                scale: 1.0,
                clear_color: Color::BLACK,
                repaint: RepaintMode::Damage,
            },
            || {
                column()
                    .width(pct(100.0))
                    .height(pct(100.0))
                    .child(window_controls())
            },
        );
        app.frame();
        let mut rects = Vec::new();
        app.visit_nodes(|_, _, rect| rects.push(rect));
        let button = rects[3];
        let icon = rects[4];
        assert_eq!(button, Rect::new(8.0, 0.0, 34.0, 26.0));
        assert_eq!(icon, Rect::new(13.0, 5.0, 29.0, 21.0));
        assert_eq!(icon.x0 - button.x0, button.x1 - icon.x1);
        assert_eq!(icon.y0 - button.y0, button.y1 - icon.y1);
    }

    /// Hovering an edge shows that edge's resize cursor.
    #[test]
    fn hovering_an_edge_shows_its_resize_cursor() {
        let mut app = layout_probe();
        app.frame();
        app.handle_event(InputEvent::PointerMoved {
            position: Point { x: 100.0, y: 2.0 },
        });
        app.frame();
        assert_eq!(app.cursor(), Cursor::Resize(ResizeEdge::North));
    }
}
