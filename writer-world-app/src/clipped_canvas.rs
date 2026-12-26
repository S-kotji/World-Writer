//! Clip workspace drawing to its pane. Iced 0.13's Canvas only uses a
//! translation for geometry, and ignores the viewport it receives from parents.
use iced::advanced::graphics::geometry::Renderer as _;
use iced::advanced::widget::{tree, Tree};
use iced::advanced::{layout, renderer, Clipboard, Layout, Renderer as _, Shell, Widget};
use iced::widget::canvas::{Canvas, Program};
use iced::{event, mouse, Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector};

pub(super) fn clipped_canvas<'a, P, M>(program: P) -> Element<'a, M>
where
    P: Program<M, Theme, Renderer> + 'a,
    M: 'a,
{
    Element::new(ClippedCanvas {
        inner: Canvas::new(program).width(Length::Fill).height(Length::Fill).into(),
        draw_layered: None,
    })
}

/// The Board needs an actual renderer layer for each paint batch. A regular
/// Canvas submits every Geometry into one layer, where shapes, images and
/// text are grouped by kind instead of by card (older text can bleed through).
pub(super) fn ordered_clipped_canvas<'a, P, M>(program: P) -> Element<'a, M>
where
    P: Program<M, Theme, Renderer> + Copy + 'a,
    M: 'a,
{
    ordered_clipped_canvas_with_viewport(program, |program,state,renderer,theme,bounds,cursor,_|
        program.draw(state,renderer,theme,bounds,cursor))
}

/// Only programs with explicit viewport-aware drawing opt into this; the
/// ordinary Canvas event state, clipping and ordered paint layers stay intact.
pub(super) fn ordered_clipped_canvas_with_viewport<'a, P, M, F>(program: P, draw: F) -> Element<'a, M>
where
    P: Program<M, Theme, Renderer> + Copy + 'a,
    M: 'a,
    F: Fn(&P, &P::State, &Renderer, &Theme, Rectangle, mouse::Cursor, Rectangle)
        -> Vec<iced::widget::canvas::Geometry> + 'a,
{
    let draw_layered: Box<LayeredDraw<'a>> = Box::new(move |tree, renderer, theme, bounds, cursor, clip| {
        let state = tree.state.downcast_ref::<P::State>();
        for geometry in draw(&program,state,renderer,theme,bounds,cursor,clip) {
            renderer.with_layer(clip, |renderer| {
                renderer.with_translation(Vector::new(bounds.x, bounds.y), |renderer| {
                    renderer.draw_geometry(geometry);
                });
            });
        }
    });
    Element::new(ClippedCanvas {
        inner: Canvas::new(program).width(Length::Fill).height(Length::Fill).into(),
        draw_layered: Some(draw_layered),
    })
}

/// The tiny-skia backend of Iced 0.13 leaves a Frame's primitive mask at
/// window origin even though Canvas translates the geometry into its pane.
/// Extend that mask to the pane's far edge; the widget layer still enforces
/// the exact clip. Draw coordinates and viewport measurements stay canvas-local.
pub(super) fn clipped_frame(renderer: &Renderer, bounds: Rectangle) -> iced::widget::canvas::Frame {
    let mask_size = if matches!(renderer, Renderer::Secondary(_)) {
        Size::new(
            bounds.width + bounds.x.max(0.0),
            bounds.height + bounds.y.max(0.0),
        )
    } else {
        bounds.size()
    };
    iced::widget::canvas::Frame::new(renderer, mask_size)
}

type LayeredDraw<'a> = dyn Fn(&Tree, &mut Renderer, &Theme, Rectangle, mouse::Cursor, Rectangle) + 'a;

struct ClippedCanvas<'a, M> {
    inner: Element<'a, M>,
    draw_layered: Option<Box<LayeredDraw<'a>>>,
}

impl<M> Widget<M, Theme, Renderer> for ClippedCanvas<'_, M> {
    fn size(&self) -> Size<Length> {
        self.inner.as_widget().size()
    }

    fn tag(&self) -> tree::Tag {
        self.inner.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.inner.as_widget().state()
    }

    fn layout(&self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        self.inner.as_widget().layout(tree, renderer, limits)
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        let Some(clip) = bounds.intersection(viewport) else {
            return;
        };
        if let Some(draw_layered) = &self.draw_layered {
            if bounds.width >= 1.0 && bounds.height >= 1.0 {
                draw_layered(tree, renderer, theme, bounds, cursor, clip);
            }
            return;
        }
        // Apply the renderer's scissor before Canvas adds its local translation.
        // This clips paths, images, text, tooltips and previews on both backends.
        renderer.with_layer(clip, |renderer| {
            self.inner
                .as_widget()
                .draw(tree, renderer, theme, style, layout, cursor, &clip);
        });
    }

    fn on_event(
        &mut self,
        tree: &mut Tree,
        event: Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, M>,
        viewport: &Rectangle,
    ) -> event::Status {
        let cursor = if cursor.is_over(*viewport) {
            cursor
        } else {
            mouse::Cursor::Unavailable
        };
        // Preserve releases outside the visible pane so an in-progress drag can cancel.
        self.inner.as_widget_mut().on_event(
            tree, event, layout, cursor, renderer, clipboard, shell, viewport,
        )
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if cursor.is_over(*viewport) {
            self.inner
                .as_widget()
                .mouse_interaction(tree, layout, cursor, viewport, renderer)
        } else {
            mouse::Interaction::None
        }
    }
}
