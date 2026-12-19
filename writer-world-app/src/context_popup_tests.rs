use super::*;
use iced::widget::canvas::Program;

fn send(app: &mut App, msg: Message) {
    let _ = app.update(msg);
}

fn fixture() -> (tempfile::TempDir, App, i64, Vec<i64>, i64) {
    let dir = tempfile::tempdir().unwrap();
    let db = ProjectDatabase::open(dir.path().join("Контекст.nw")).unwrap();
    let page_id = db.create_page("Рукопись", PageKind::Page, None).unwrap();
    let board = db.get_default_board().unwrap().unwrap().id;
    let cards: Vec<i64> = [
        ("scene", 40., 32.), ("ending", 600., 32.), ("jump", 40., 210.),
        ("choice", 600., 210.), ("note", 40., 400.),
    ].into_iter().map(|(kind,x,y)| db.create_board_card(board,kind,kind,x,y).unwrap()).collect();
    let edge = db.create_board_connection(board, cards[0], cards[1], &ConnectionSpec {
        connection_type: "next".into(), label: "К финалу".into(),
        source_anchor: "right".into(), target_anchor: "left".into(),
    }).unwrap();
    let (mut app, _) = App::new();
    app.project = Some(OpenProject { db, page_id });
    app.main_window_id = Some(iced::window::Id::unique());
    app.show_tab(TabKind::Board);
    (dir, app, board, cards, edge)
}

fn key(app: &mut App, named: Named) {
    let id = app.main_window_id.unwrap();
    send(app, Message::Key(id, Key::Named(named), Modifiers::default(), None));
}

fn board_right_press(app: &mut App, bounds: Rectangle, viewport_click: Point) {
    let canvas = GraphCanvas {
        cards: &app.graph_cards, edges: &app.graph_edges, selected: app.selected,
        zoom: app.board_zoom, viewport: &app.board_viewport, offset: app.graph_offset, pan_active: false,
        image_handles: &app.graph_image_handles, port_from: None, port_pointer: None,
        port_anchor: None, choice_label: None, pending_target_anchor: None, drag_active: false,
        link_mode: app.link_mode, selected_edge: app.selected_edge, multi: &app.board_multi, band: None,
    };
    let (status, msg) = canvas.update(
        &mut GraphCanvasState::default(),
        canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)),
        bounds, mouse::Cursor::Available(viewport_click),
    );
    assert_eq!(status, event::Status::Captured);
    send(app, msg.unwrap());
}

#[test]
fn board_actual_right_click_targets_cards_edges_and_empty_even_when_global_cursor_is_stale() {
    let (_dir, mut app, _board, cards, edge) = fixture();
    let bounds = Rectangle { x: 130., y: 94., width: 1100., height: 660. };
    app.cursor_pos = (2., 3.);
    app.graph_offset = (35., 25.);
    for zoom in [0.46, 0.71, 1.0, 1.25] {
        app.board_zoom = zoom;
        let screen = |model: Point| {
            let at = graph_model_to_screen(model, zoom, (35., 25.));
            Point::new(bounds.x + at.x, bounds.y + at.y)
        };
        for (i,id) in cards.iter().copied().enumerate() {
            let c = app.graph_cards.iter().find(|c| c.id == id).unwrap();
            let at = screen(Point::new(c.x as f32 + 35., c.y as f32 + 30.));
            board_right_press(&mut app, bounds, at);
            assert_eq!(app.ctx, Some(CtxMenu::BoardCard(id)));
            assert_eq!(app.ctx_pos, (at.x, at.y));
            assert_eq!(app.selected, Some(id));
            assert_eq!(app.selected_edge, None);
            let options = app.context_entries().unwrap();
            assert_eq!(options.iter().any(|(s,_)| s == "Добавить выбор"), matches!(i, 2 | 3));
            assert!(options.iter().any(|(s,_)| s == "Удалить карточку"));
            send(&mut app, Message::CtxClose);
        }
        let src = app.graph_cards.iter().find(|card| card.id == cards[0]).unwrap();
        let dst = app.graph_cards.iter().find(|card| card.id == cards[1]).unwrap();
        let start = graph_anchor_point(src, "right");
        let end = graph_anchor_point(dst, "left");
        let (c1,c2) = edge_curve_for_anchors(start,end,"right","left",40.);
        let at = screen(bezier_point(start,c1,c2,end,0.5));
        board_right_press(&mut app,bounds,at);
        assert_eq!(app.ctx,Some(CtxMenu::BoardEdge(edge)));
        assert_eq!(app.ctx_pos,(at.x,at.y));
        assert_eq!(app.selected_edge,Some(edge));
        assert_eq!(app.selected,None);
        assert!(app.board_multi.is_empty());
        send(&mut app,Message::CtxClose);

        let at = Point::new(bounds.x + bounds.width - 1., bounds.y + bounds.height - 1.);
        board_right_press(&mut app,bounds,at);
        assert_eq!(app.ctx,Some(CtxMenu::BoardEmpty));
        assert_eq!(app.ctx_pos,(at.x,at.y));
        send(&mut app,Message::CtxClose);
    }
}

#[test]
fn board_popup_owns_delete_backspace_and_escape_without_changing_selection_or_link_mode() {
    let (_dir, mut app, board, cards, edge) = fixture();
    for menu in [CtxMenu::BoardEmpty, CtxMenu::BoardCard(cards[2]), CtxMenu::BoardEdge(edge)] {
        send(&mut app, Message::CtxOpen(CtxMenu::BoardCard(cards[0])));
        send(&mut app, Message::CtxOpen(menu.clone()));
        let selection = (app.selected, app.selected_edge, app.board_multi.clone());
        app.link_mode = true;
        app.link_from = Some(cards[0]);
        key(&mut app, Named::Delete);
        key(&mut app, Named::Backspace);
        let db = &app.project.as_ref().unwrap().db;
        assert_eq!(db.list_board_cards(board).unwrap().len(),cards.len());
        assert_eq!(db.list_board_connections(board).unwrap().len(),1);
        assert_eq!(app.ctx,Some(menu));
        key(&mut app, Named::Escape);
        assert_eq!(app.ctx,None);
        assert_eq!((app.selected,app.selected_edge,app.board_multi.clone()),selection);
        assert!(app.link_mode);
        assert_eq!(app.link_from,Some(cards[0]));
    }
    app.cancel_board_link();
    send(&mut app, Message::CtxOpen(CtxMenu::BoardCard(cards[3])));
    send(&mut app, Message::CtxClose);
    key(&mut app, Named::Delete);
    let db = &app.project.as_ref().unwrap().db;
    let remaining = db.list_board_cards(board).unwrap();
    assert_eq!(remaining.len(),cards.len()-1);
    assert!(!remaining.iter().any(|c| c.id == cards[3]));
    assert_eq!(db.list_board_connections(board).unwrap().len(),1);
}

#[test]
fn map_popup_owns_destructive_keys_and_escape_preserves_existing_tool() {
    let (_dir,mut app,_board,_cards,_edge) = fixture();
    app.show_tab(TabKind::Map);
    let marker = app.map.add_marker("Архив","place",30.,28.);
    let target = app.map.add_marker("Ворота","place",210.,28.);
    let route = app.map.add_connection(&marker,&target,"Путь").unwrap();
    for menu in [CtxMenu::MapEmpty {x: 400., y:350.}, CtxMenu::MapMarker(marker.clone()),
                 CtxMenu::MapConnection(route.clone()), CtxMenu::MapCluster(vec![marker.clone(), target.clone()])] {
        app.map_selected = Some(marker.clone());
        send(&mut app, Message::MapContextAt {menu: menu.clone(), screen: Point::new(222.,333.)});
        app.map_studio.placing = true;
        let before = app.map.to_value();
        key(&mut app,Named::Delete);
        key(&mut app,Named::Backspace);
        assert!(app.map_studio.confirm.is_none());
        assert_eq!(app.ctx,Some(menu));
        assert_eq!(app.map.to_value(),before);
        key(&mut app,Named::Escape);
        assert_eq!(app.ctx,None);
        assert!(app.map_studio.placing);
        assert_eq!(app.map.to_value(),before);
    }
    key(&mut app,Named::Escape);
    assert!(!app.map_studio.placing);
}

#[test]
fn board_edge_label_switches_from_popup_to_the_exact_edge_editor_and_saves() {
    let (_dir,mut app,board,cards,edge) = fixture();
    send(&mut app,Message::CtxOpen(CtxMenu::BoardCard(cards[2])));
    send(&mut app,Message::CtxOpen(CtxMenu::BoardEdge(edge)));
    let msg = app.context_entries().unwrap().into_iter().find(|(s,_)|s == "Подпись…").unwrap().1;
    send(&mut app,msg);
    assert_eq!(app.ctx,None);
    let editor = app.edge_edit.as_ref().unwrap();
    assert_eq!(editor.id,edge);
    assert_eq!(editor.label,"К финалу");
    send(&mut app,Message::EdgeLabelInput("Открыть архив".into()));
    send(&mut app,Message::EdgeLabelSave);
    let db = &app.project.as_ref().unwrap().db;
    let got = db.list_board_connections(board).unwrap();
    assert_eq!(got.len(),1);
    assert_eq!(got[0].id,edge);
    assert_eq!(got[0].label,"Открыть архив");
}
