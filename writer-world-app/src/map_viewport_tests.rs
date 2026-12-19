use super::*;

fn canvas_click(app: &App, bounds: Rectangle, screen: Point, key: mouse::Button) -> Message {
    let board = MapCanvas {
        map: &app.map,
        selected: None,
        multi: &app.map_multi,
        zoom: app.map_zoom,
        offset: app.map_offset,
        show_labels: false,
        name_preview: None,
        placing: true,
        linking: false,
        link_from: None,
        selected_route: None,
        viewport: &app.map_studio.viewport,
        drawing_mode: false,
        drawing_preview: &[],
        image_handles: &app.map_image_handles,
        world_object_names: &app.map_world_object_names,
    };
    let (status, msg) = canvas::Program::update(
        &board,
        &mut MapCanvasState::default(),
        canvas::Event::Mouse(mouse::Event::ButtonPressed(key)),
        bounds,
        mouse::Cursor::Available(screen),
    );
    assert_eq!(status, event::Status::Captured);
    msg.expect("a canvas click should publish an action")
}

fn place_at(app: &App, bounds: Rectangle, screen: Point) -> (f64, f64) {
    match canvas_click(app, bounds, screen, mouse::Button::Left) {
        Message::MapAddMarkerAt { x, y } => (x, y),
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

#[test]
fn label_near_map_edges_flips_but_offscreen_labels_do_not_stick() {
    let offset = (-32., 20.);
    let viewport = Size::new(700., 540.);
    let right = marker_label_origin(Point::new(729., 280.), 106., 1., offset, viewport);
    assert!(right.x + offset.0 + 106. < 697.);
    let top = marker_label_origin(Point::new(80., -18.), 106., 1., offset, viewport);
    assert_eq!(top.y + offset.1, 4.);
    let bottom = marker_label_origin(Point::new(90., 517.), 106., 1., offset, viewport);
    assert_eq!(bottom.y + offset.1 + 20., 536.);
    let offscreen = marker_label_origin(Point::new(900., 270.), 106., 1., offset, viewport);
    assert!(offscreen.x + offset.0 > viewport.width);
}

#[test]
fn right_click_maps_both_popup_and_world_position_without_stale_global_cursor() {
    let (mut app, _) = App::new();
    app.cursor_pos = (630., 650.);
    app.map_zoom = 2.0;
    app.map_offset = (12., -8.);
    let bounds = Rectangle { x: 240., y: 120., width: 900., height: 740. };
    let screen = Point::new(840., 430.);
    let action = canvas_click(&app, bounds, screen, mouse::Button::Right);
    assert!(matches!(&action, Message::MapContextAt {
        menu: CtxMenu::MapEmpty { x, y }, screen: at,
    } if *x == 294. && *y == 159. && *at == screen));
    let _ = app.update(action);
    assert_eq!(app.ctx_pos, (840., 430.));
}
