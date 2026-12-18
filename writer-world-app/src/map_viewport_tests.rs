use super::*;

fn place_at(app: &App, bounds: Rectangle, screen: Point) -> (f64, f64) {
    let board = MapCanvas {
        map: &app.map,
        selected: None,
        multi: &app.map_multi,
        zoom: app.map_zoom,
        offset: app.map_offset,
        show_labels: false,
        placing: true,
        linking: false,
        link_from: None,
        selected_route: None,
        viewport: &app.map_studio.viewport,
        drawing_mode: false,
        drawing_preview: &[],
        image_handles: &app.map_image_handles,
        image_sizes: &app.map_image_sizes,
        world_object_names: &app.map_world_object_names,
    };
    let (status, msg) = canvas::Program::update(
        &board,
        &mut MapCanvasState::default(),
        canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)),
        bounds,
        mouse::Cursor::Available(screen),
    );
    assert_eq!(status, event::Status::Captured);
    match msg {
        Some(Message::MapAddMarkerAt { x, y }) => (x, y),
        _ => panic!("a click in the map canvas should produce a map-coordinate placement"),
    }
}

#[test]
fn placement_reverses_the_view_transform_even_in_an_offset_pane() {
    let (mut app, _) = App::new();
    app.map_zoom = 2.0;
    app.map_offset = (100.0, 50.0);
    let bounds = Rectangle::new(Point::new(37.0, 71.0), Size::new(800.0, 600.0));

    // World (230, 140), rendered to canvas-local (560, 330), then translated by the pane.
    let world = place_at(&app, bounds, Point::new(597.0, 401.0));
    assert_eq!(world, (230.0, 140.0));
}

#[test]
fn a_zoom_event_keeps_the_same_world_point_under_the_cursor() {
    let (mut app, _) = App::new();
    app.map_view = true;
    app.map_offset = (10.0, 20.0);
    let bounds = Rectangle::new(Point::new(12.0, 34.0), Size::new(800.0, 600.0));
    let cursor = Point::new(252.0, 214.0);
    let before = place_at(&app, bounds, cursor);
    let _ = app.update(Message::MapZoomAt {
        x: 240.0,
        y: 180.0,
        factor: 1.5,
    });
    let after = place_at(&app, bounds, cursor);
    assert_eq!(app.map_zoom, 1.5);
    assert_eq!(before, after);
}

#[test]
fn fitting_an_empty_map_restores_a_safe_default_camera() {
    let (mut app, _) = App::new();
    app.map_zoom = f32::NAN;
    app.map_offset = (100.0, 50.0);
    app.fit_map_content();
    assert_eq!(app.map_zoom, 1.0);
    assert_eq!(app.map_offset, (0.0, 0.0));
}
