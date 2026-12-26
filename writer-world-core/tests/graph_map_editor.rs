//! Integration coverage for the actual editor, board storage and story snapshot APIs.
//! Viewport geometry belongs to the desktop canvas (writer-world-app map_workspace tests).
use writer_world_core::{
    document::Document,
    editor::{Editor, Position},
    models::{BoardCard, BoardConnection, ConnectionSpec},
    story_graph::{calculate_flow_layout, validate_story_flow, FlowLayoutOptions, Level},
    story_play::{PlaySession, PlayStatus},
    ProjectDatabase,
};

fn pos(block: usize, offset: usize) -> Position {
    Position { block, offset }
}

fn node(id: i64, kind: &str) -> BoardCard {
    BoardCard {
        id,
        board_id: 1,
        title: format!("Scene {id}"),
        card_type: kind.into(),
        ..BoardCard::default()
    }
}

fn edge(id: i64, from: i64, to: i64) -> BoardConnection {
    BoardConnection {
        id,
        board_id: 1,
        source_card_id: from,
        target_card_id: to,
        connection_type: "next".into(),
        ..BoardConnection::default()
    }
}

fn project() -> (tempfile::TempDir, ProjectDatabase, i64) {
    let dir = tempfile::tempdir().unwrap();
    let db = ProjectDatabase::open(dir.path().join("board.nw")).unwrap();
    let board_id = db.get_default_board().unwrap().unwrap().id;
    (dir, db, board_id)
}

#[test]
fn rehearsal_rejects_duplicate_card_and_connection_ids() {
    let first = node(1, "scene");
    let last = node(2, "ending");
    assert!(PlaySession::new(&[first.clone(), first.clone()], &[], &[], 1).is_err());
    let a = edge(7, 1, 2);
    assert!(PlaySession::new(&[first, last], &[a.clone(), a], &[], 1).is_err());
}

#[test]
fn board_storage_rejects_edges_with_missing_endpoints() {
    let (_dir, db, board_id) = project();
    let first = db
        .create_board_card(board_id, "A", "scene", 0., 0.)
        .unwrap();
    let missing = first + 100;
    let spec = ConnectionSpec::default();
    assert!(db
        .create_board_connection(board_id, first, missing, &spec)
        .is_err());
    assert!(db
        .create_board_connection(board_id, missing, first, &spec)
        .is_err());
    assert!(db.list_board_connections(board_id).unwrap().is_empty());
}

#[test]
fn story_validation_finds_a_reachable_chain_and_warns_about_a_closed_cycle() {
    let mut cards = [node(1, "scene"), node(2, "scene"), node(3, "ending")];
    let mut edges = vec![edge(1, 1, 2), edge(2, 2, 3)];
    assert_eq!(PlaySession::starts(&cards, &edges), vec![1]);
    let mut chain = PlaySession::new(&cards, &edges, &[], 1).unwrap();
    for (id, exit) in [(1, 1), (2, 2)] {
        assert_eq!(chain.frame().card_id, id);
        chain.advance(exit).unwrap();
    }
    assert_eq!(chain.frame().card_id, 3);
    assert_eq!(chain.frame().status, PlayStatus::Ending);
    assert_eq!(
        validate_story_flow(&cards, &edges, &[])[0].level,
        Level::Success
    );

    cards[2].card_type = "scene".into();
    edges.push(edge(3, 3, 1));
    let findings = validate_story_flow(&cards, &edges, &[]);
    assert!(findings
        .iter()
        .any(|f| f.level == Level::Warning && f.message.contains("начальной точки")));
    // A completely closed board is still available for manual rehearsal.
    let mut cycle = PlaySession::new(&cards, &edges, &[], 1).unwrap();
    for exit in 1..=3 {
        cycle.advance(exit).unwrap();
    }
    assert_eq!(cycle.frame().card_id, 1);
    assert_eq!(cycle.frame().status, PlayStatus::Playing);
}

#[test]
fn removing_board_card_also_removes_its_incoming_and_outgoing_connections() {
    let (_dir, db, board_id) = project();
    let create = |title| {
        db.create_board_card(board_id, title, "scene", 0., 0.)
            .unwrap()
    };
    let (a, b, c) = (create("A"), create("B"), create("C"));
    let spec = ConnectionSpec::default();
    for (from, to) in [(a, b), (b, c), (a, c)] {
        db.create_board_connection(board_id, from, to, &spec)
            .unwrap();
    }
    db.delete_board_card(b).unwrap();
    let cards = db.list_board_cards(board_id).unwrap();
    assert_eq!(
        cards.iter().map(|card| card.id).collect::<Vec<_>>(),
        vec![a, c]
    );
    let edges = db.list_board_connections(board_id).unwrap();
    assert_eq!(edges.len(), 1);
    assert_eq!((edges[0].source_card_id, edges[0].target_card_id), (a, c));
}

#[test]
fn cursor_moves_across_paragraph_boundaries() {
    let mut editor = Editor::new(Document::from_html("<p>Я🌍ё</p><p>Бы</p>"));
    editor.set_cursor(pos(0, 3), false);
    editor.move_right(false);
    assert_eq!(editor.cursor(), pos(1, 0));
    editor.move_left(false);
    assert_eq!(editor.cursor(), pos(0, 3));
}

#[test]
fn cursor_positions_are_clamped_to_document_bounds() {
    let mut editor = Editor::new(Document::from_html("<p>abc</p><p>до</p>"));
    editor.set_cursor(pos(9, 99), false);
    assert_eq!(editor.cursor(), pos(1, 2));

    let mut empty = Editor::new(Document::empty());
    empty.set_cursor(pos(0, 10), false);
    assert_eq!(empty.cursor(), Position::default());
}

#[test]
fn selection_reports_order_independently_of_drag_direction() {
    let mut editor = Editor::new(Document::from_html("<p>abcd</p><p>де</p>"));
    let (start, end) = (pos(0, 4), pos(1, 2));
    for (anchor, focus) in [(end, start), (start, end)] {
        editor.set_cursor(anchor, false);
        assert!(editor.selection_range().is_none());
        editor.set_cursor(focus, true);
        assert_eq!(editor.selection_range(), Some((start, end)));
        assert_eq!(editor.cursor(), focus);
    }
}

#[test]
fn graph_preserves_unique_ids_and_distinct_parallel_edges() {
    let (_dir, db, board) = project();
    let a = db.create_board_card(board, "Сцена", "scene", 0.0, 0.0).unwrap();
    let b = db.create_board_card(board, "Сцена", "scene", 500.0, 0.0).unwrap();
    // Same visible title does not imply the same node. SQLite allocates and enforces IDs.
    assert_ne!(a, b);
    assert!(db.connection().execute(
        "INSERT INTO board_cards(id, board_id) VALUES (?1, ?2)", rusqlite::params![a, board]
    ).is_err());
    let first = db.create_board_connection(board, a, b, &ConnectionSpec {
        connection_type: "choice".into(), label: "Первый вариант".into(), ..Default::default()
    }).unwrap();
    // Distinct choice labels between the same endpoints are supported by the current board.
    let second = db.create_board_connection(board, a, b, &ConnectionSpec {
        connection_type: "choice".into(), label: "Второй вариант".into(),
        source_anchor: "bottom".into(), target_anchor: "top".into(), ..Default::default()
    }).unwrap();
    assert_ne!(first, second);
    assert!(db.connection().execute(
        "INSERT INTO board_connections(id, board_id, source_card_id, target_card_id) VALUES (?1, ?2, ?3, ?4)",
        rusqlite::params![first, board, a, b]
    ).is_err());
    let cards = db.list_board_cards(board).unwrap();
    let edges = db.list_board_connections(board).unwrap();
    assert_eq!(cards.len(), 2);
    assert_eq!(edges.len(), 2);
    assert_eq!(edges[0].label, "Первый вариант");
    assert_eq!(edges[1].label, "Второй вариант");
    // A second path to the same target must not produce an extra placement or change depth.
    let single = calculate_flow_layout(&cards, &edges[..1], FlowLayoutOptions::default());
    let parallel = calculate_flow_layout(&cards, &edges, FlowLayoutOptions::default());
    assert_eq!(single, parallel);
    assert_eq!(parallel.len(), 2);
}
