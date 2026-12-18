//! Clip workspace drawing to its pane. Iced 0.13's Canvas only uses a
//! translation for geometry, and ignores the viewport it receives from parents.
use iced::advanced::widget::{tree, Tree};
use iced::advanced::{layout, renderer, Clipboard, Layout, Renderer as _, Shell, Widget};
use iced::widget::canvas::{Canvas, Program};
use iced::{event, mouse, Element, Event, Length, Rectangle, Renderer, Size, Theme};

pub(super) fn clipped_canvas<'a, P, M>(program: P) -> Element<'a, M>
where
    P: Program<M, Theme, Renderer> + 'a,
    M: 'a,
{
    Element::new(ClippedCanvas(
        Canvas::new(program)
            .width(Length::Fill)
            .height(Length::Fill)
            .into(),
    ))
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

struct ClippedCanvas<'a, M>(Element<'a, M>);

impl<M> Widget<M, Theme, Renderer> for ClippedCanvas<'_, M> {
    fn size(&self) -> Size<Length> {
        self.0.as_widget().size()
    }

    fn tag(&self) -> tree::Tag {
        self.0.as_widget().tag()
    }

    fn state(&self) -> tree::State {
        self.0.as_widget().state()
    }

    fn layout(&self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        self.0.as_widget().layout(tree, renderer, limits)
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
        let Some(clip) = layout.bounds().intersection(viewport) else {
            return;
        };
        // Apply the renderer's scissor before Canvas adds its local translation.
        // This clips paths, images, text, tooltips and previews on both backends.
        renderer.with_layer(clip, |renderer| {
            self.0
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
        self.0.as_widget_mut().on_event(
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
            self.0
                .as_widget()
                .mouse_interaction(tree, layout, cursor, viewport, renderer)
        } else {
            mouse::Interaction::None
        }
    }
}
