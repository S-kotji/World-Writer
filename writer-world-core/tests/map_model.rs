use serde_json::json;
use writer_world_core::map_model::{drawing_color, drawing_points, drawing_width, MapData, DRAWING_COLOR, DRAWING_WIDTH};

#[test]
fn drawing_stroke_round_trips_with_python_compatible_fields() {
    let mut map = MapData::default();
    map.add_drawing(&[(12.5, 24.0), (18.0, 31.5), (42.0, 50.0)]);

    let value = map.to_value();
    let drawings = value["drawings"].as_array().expect("drawings array");
    assert_eq!(drawings.len(), 1);
    assert_eq!(drawings[0]["color"], DRAWING_COLOR);
    assert_eq!(drawings[0]["width"], DRAWING_WIDTH);
    assert_eq!(drawings[0]["points"], json!([[12.5, 24.0], [18.0, 31.5], [42.0, 50.0]]));

    let restored = MapData::from_value(Some(value));
    assert_eq!(drawing_points(&restored.drawings[0]), vec![(12.5, 24.0), (18.0, 31.5), (42.0, 50.0)]);
}

#[test]
fn drawing_accepts_single_point_and_ignores_empty_strokes() {
    let mut map = MapData::default();
    map.add_drawing(&[]);
    assert!(map.drawings.is_empty());

    map.add_drawing(&[(7.0, 9.0)]);
    assert_eq!(drawing_points(&map.drawings[0]), vec![(7.0, 9.0)]);
}

#[test]
fn malformed_drawing_points_are_skipped_without_panicking() {
    let value = json!({
        "points": [[1.0, 2.0], ["bad", 3.0], [4.0], null, [5.0, 6.0]]
    });
    assert_eq!(drawing_points(&value), vec![(1.0, 2.0), (5.0, 6.0)]);
}


#[test]
fn marker_properties_round_trip_and_preserve_connections() {
    let mut map = MapData::default();
    let a = map.add_marker("Город", "location", 10.0, 20.0);
    let b = map.add_marker("Герой", "character", 30.0, 40.0);
    let edge = map.add_connection(&a, &b, "встречает").expect("valid edge");

    assert!(map.set_marker_kind(&a, "organization"));
    assert!(map.set_marker_color(&a, "#12aBcF"));
    assert!(map.set_marker_image(&a, "assets/map/city.png"));
    map.set_background_asset("assets/map/world.jpg");

    let value = map.to_value();
    assert_eq!(value["background_asset"], "assets/map/world.jpg");
    assert_eq!(value["markers"][0]["kind"], "organization");
    assert_eq!(value["markers"][0]["color"], "#12aBcF");
    assert_eq!(value["markers"][0]["image_path"], "assets/map/city.png");
    assert_eq!(value["connections"][0]["id"], edge);

    let restored = MapData::from_value(Some(value));
    assert_eq!(restored.marker(&a).unwrap().kind, "organization");
    assert_eq!(restored.marker(&a).unwrap().image_path, "assets/map/city.png");
    assert_eq!(restored.connections.len(), 1);
}

#[test]
fn marker_property_updates_validate_inputs_and_allow_reset() {
    let mut map = MapData::default();
    let id = map.add_marker("Метка", "location", 0.0, 0.0);

    assert!(!map.set_marker_color("missing", "#ffffff"));
    assert!(!map.set_marker_color(&id, "not-a-color"));
    assert!(map.set_marker_color(&id, "#ffffff"));
    assert_eq!(map.marker(&id).unwrap().color, "#ffffff");
    assert!(map.set_marker_color(&id, ""));
    assert_eq!(map.marker(&id).unwrap().color, "");

    assert!(map.set_marker_kind(&id, "unknown-kind"));
    assert_eq!(map.marker(&id).unwrap().kind, "location");
    assert!(map.set_marker_image(&id, ""));
    assert_eq!(map.marker(&id).unwrap().image_path, "");
}

#[test]
fn map_connection_metadata_round_trips_with_python_field_names() {
    let mut map = MapData::default();
    let a = map.add_marker("A", "location", 0.0, 0.0);
    let b = map.add_marker("B", "event", 20.0, 20.0);
    let id = map.add_connection_with_metadata(&a, &b, "  Переход  ", "#4C91C7", Some(42)).unwrap();
    let edge = map.connection(&id).unwrap();
    assert_eq!(edge["title"], "Переход");
    assert_eq!(edge["color"], "#4C91C7");
    assert_eq!(edge["world_object_id"], 42);
    let restored = MapData::from_value(Some(map.to_value()));
    assert_eq!(restored.connection(&id).unwrap()["world_object_id"], 42);
}

#[test]
fn map_connection_can_be_renamed_recolored_and_unlinked() {
    let mut map = MapData::default();
    let a = map.add_marker("A", "location", 0.0, 0.0);
    let b = map.add_marker("B", "location", 10.0, 10.0);
    let id = map.add_connection(&a, &b, "Старая").unwrap();
    assert!(map.rename_connection(&id, "Новая"));
    assert!(!map.rename_connection(&id, "  "));
    assert!(map.set_connection_color(&id, "#aabbcc"));
    assert!(!map.set_connection_color(&id, "bad"));
    assert!(map.set_connection_world_object(&id, Some(7)));
    assert!(map.set_connection_world_object(&id, None));
    let edge = map.connection(&id).unwrap();
    assert_eq!(edge["title"], "Новая");
    assert_eq!(edge["color"], "#aabbcc");
    assert!(edge["world_object_id"].is_null());
}

#[test]
fn map_connection_can_be_retargeted_removed_and_queried_by_marker() {
    let mut map = MapData::default();
    let a = map.add_marker("A", "location", 0.0, 0.0);
    let b = map.add_marker("B", "location", 10.0, 10.0);
    let c = map.add_marker("C", "location", 20.0, 20.0);
    let id = map.add_connection(&a, &b, "Связь").unwrap();
    assert_eq!(map.connections_for_marker(&a).len(), 1);
    assert!(map.retarget_connection(&id, &a, &c));
    assert_eq!(map.connection(&id).unwrap()["target_id"], c);
    assert!(!map.retarget_connection(&id, &a, &a));
    assert_eq!(map.connections_for_marker(&b).len(), 0);
    assert!(map.remove_connection(&id));
    assert!(!map.remove_connection(&id));
}

#[test]
fn map_can_clear_connections_and_manage_individual_drawings() {
    let mut map = MapData::default();
    let a = map.add_marker("A", "location", 0.0, 0.0);
    let b = map.add_marker("B", "location", 10.0, 10.0);
    map.add_connection(&a, &b, "Связь").unwrap();
    map.add_connection(&b, &a, "Обратно").unwrap();
    assert_eq!(map.clear_connections(), 2);
    assert_eq!(map.clear_connections(), 0);

    map.add_drawing(&[(1.0, 2.0)]);
    map.add_drawing(&[(3.0, 4.0)]);
    assert!(map.remove_drawing(0));
    assert_eq!(drawing_points(&map.drawings[0]), vec![(3.0, 4.0)]);
    assert!(!map.remove_drawing(5));
    map.replace_drawings(vec![json!({"points": []}), json!({"points": [[8.0, 9.0]]})]);
    assert_eq!(map.drawings.len(), 1);
}


#[test]
fn retargeting_map_connection_preserves_title_color_and_world_link() {
    let mut map = MapData::default();
    let a = map.add_marker("A", "location", 0.0, 0.0);
    let b = map.add_marker("B", "location", 10.0, 10.0);
    let c = map.add_marker("C", "event", 20.0, 20.0);
    let id = map.add_connection_with_metadata(&a, &b, "Переход", "#aabbcc", Some(77)).unwrap();

    assert!(map.retarget_connection(&id, &c, &b));
    let connection = map.connection(&id).unwrap();
    assert_eq!(connection["source_id"], c);
    assert_eq!(connection["target_id"], b);
    assert_eq!(connection["title"], "Переход");
    assert_eq!(connection["color"], "#aabbcc");
    assert_eq!(connection["world_object_id"], 77);
    assert!(!map.retarget_connection(&id, &c, &c));
    assert!(!map.retarget_connection("missing", &a, &b));
}


#[test]
fn removing_marker_also_removes_connections_and_their_world_object_links() {
    let mut map = MapData::default();
    let source = map.add_marker("Источник", "location", 1.0, 2.0);
    let target = map.add_marker("Цель", "event", 3.0, 4.0);
    let connection = map.add_connection_with_metadata(
        &source, &target, "Связано", "#4C91C7", Some(123),
    ).expect("valid connection");

    assert_eq!(map.connections_for_marker(&source).len(), 1);
    assert!(map.remove_marker(&source));
    assert!(map.marker(&source).is_none());
    assert!(map.marker(&target).is_some());
    assert!(map.connection(&connection).is_none());
    assert!(map.connections_for_marker(&target).is_empty());
}

#[test]
fn unlinking_world_object_keeps_map_connection_and_marker_endpoints() {
    let mut map = MapData::default();
    let source = map.add_marker("Источник", "location", 1.0, 2.0);
    let target = map.add_marker("Цель", "event", 3.0, 4.0);
    let connection = map.add_connection_with_metadata(
        &source, &target, "Связано", "#4C91C7", Some(123),
    ).expect("valid connection");

    assert!(map.set_connection_world_object(&connection, None));
    let stored = map.connection(&connection).expect("connection remains");
    assert_eq!(stored["source_id"], source);
    assert_eq!(stored["target_id"], target);
    assert!(stored["world_object_id"].is_null());
    assert_eq!(map.markers.len(), 2);
}


#[test]
fn drawing_style_reads_python_compatible_color_and_width() {
    let drawing = json!({"points": [[0.0, 0.0], [1.0, 1.0]], "color": "#12aBcF", "width": 7.5});
    assert_eq!(drawing_color(&drawing), "#12aBcF");
    assert_eq!(drawing_width(&drawing), 7.5);
}

#[test]
fn malformed_drawing_style_uses_safe_defaults() {
    let drawing = json!({"color": "red", "width": -2.0});
    assert_eq!(drawing_color(&drawing), DRAWING_COLOR);
    assert_eq!(drawing_width(&drawing), DRAWING_WIDTH);
}

#[test]
fn drawing_width_is_clamped_to_a_reasonable_range() {
    assert_eq!(drawing_width(&json!({"width": 0.01})), 0.5);
    assert_eq!(drawing_width(&json!({"width": 1000.0})), 40.0);
}

#[test]
fn undo_last_drawing_removes_only_the_most_recent_stroke() {
    let mut map = MapData::default();
    map.add_drawing(&[(1.0, 2.0)]);
    map.add_drawing(&[(3.0, 4.0), (5.0, 6.0)]);
    assert!(map.remove_last_drawing());
    assert_eq!(map.drawings.len(), 1);
    assert_eq!(drawing_points(&map.drawings[0]), vec![(1.0, 2.0)]);
    // Точка — тоже штрих. Следующая отмена удаляет её, затем отменять больше нечего.
    assert!(map.remove_last_drawing());
    assert!(map.drawings.is_empty());
    assert!(!map.remove_last_drawing());
    assert!(!map.remove_last_drawing());
}

#[test]
fn undo_saved_strokes_preserves_older_stroke_metadata_and_other_map_content() {
    use writer_world_core::storage::ProjectDatabase;
    let dir = tempfile::tempdir().unwrap();
    let db = ProjectDatabase::open(dir.path().join("map.nw")).unwrap();
    let mut map = MapData::default();
    map.set_background_asset("assets/world.jpg");
    let a = map.add_marker("Город", "location", 20.0, 30.0);
    let b = map.add_marker("Лес", "location", 50.0, 60.0);
    map.add_connection_with_metadata(&a, &b, "Дорога", "#abcdef", Some(42)).unwrap();
    map.drawings.push(json!({"points": [[1.0, 2.0]], "color": "#123456", "width": 8.5, "custom": "legacy"}));
    map.add_drawing(&[(3.0, 4.0), (5.0, 6.0)]);
    map.add_drawing(&[(7.0, 8.0)]);
    map.save(&db).unwrap();

    let mut expected = map.clone();
    let mut map = MapData::load(&db).unwrap();
    // Each undo preserves every earlier stroke byte-for-byte, including additional metadata.
    for _ in 0..3 {
        expected.drawings.pop();
        assert!(map.remove_last_drawing());
        assert_eq!(map, expected);
        map.save(&db).unwrap();
        map = MapData::load(&db).unwrap();
        assert_eq!(map, expected);
    }
    assert!(!map.remove_last_drawing());
    assert_eq!(map, expected);
}

#[test]
fn clearing_drawings_removes_every_stroke() {
    let mut map = MapData::default();
    map.add_drawing(&[(1.0, 2.0)]);
    map.add_drawing(&[(3.0, 4.0)]);
    map.clear_drawings();
    assert!(map.drawings.is_empty());
}

#[test]
fn custom_drawing_style_survives_map_workspace_round_trip() {
    let value = json!({
        "background_asset": "",
        "markers": [],
        "connections": [],
        "drawings": [{"points": [[2.0, 3.0], [4.0, 5.0]], "color": "#abcdef", "width": 6.25}]
    });
    let map = MapData::from_value(Some(value));
    let serialized = map.to_value();
    assert_eq!(serialized["drawings"][0]["color"], "#abcdef");
    assert_eq!(serialized["drawings"][0]["width"], 6.25);
}

#[test]
fn map_save_rejects_ignored_and_rewritten_rows_atomically() {
    use writer_world_core::storage::ProjectDatabase;
    let temp = tempfile::tempdir().unwrap();
    let db = ProjectDatabase::open(temp.path().join("checked-map.nw")).unwrap();
    let mut other = MapData::default();
    other.add_drawing(&[(9.0, 10.0)]);
    other.save(&db).unwrap();
    db.set_active_map(":2");
    let mut original = MapData::default();
    original.add_drawing(&[(1.0, 2.0)]);
    original.save(&db).unwrap();
    let mut changed = original.clone();
    changed.add_drawing(&[(3.0, 4.0)]);
    for sql in [
        "CREATE TRIGGER reject_map BEFORE UPDATE ON project_meta WHEN NEW.key='map_workspace:2' BEGIN SELECT RAISE(ABORT,'test failure'); END;",
        "CREATE TRIGGER reject_map BEFORE UPDATE ON project_meta WHEN NEW.key='map_workspace:2' BEGIN SELECT RAISE(IGNORE); END;",
        "CREATE TRIGGER reject_map AFTER UPDATE ON project_meta WHEN NEW.key='map_workspace:2' BEGIN UPDATE project_meta SET value='{}' WHERE key=NEW.key; END;",
        "CREATE TRIGGER reject_map AFTER UPDATE ON project_meta WHEN NEW.key='map_workspace:2' BEGIN UPDATE project_meta SET value='{}' WHERE key='map_workspace'; END;",
    ] {
        db.connection().execute_batch(sql).unwrap();
        assert!(changed.save(&db).is_err());
        assert_eq!(MapData::load(&db).unwrap(), original);
        db.set_active_map("");
        assert_eq!(MapData::load(&db).unwrap(), other);
        db.set_active_map(":2");
        db.connection().execute_batch("DROP TRIGGER reject_map").unwrap();
    }
    db.set_active_map(":3");
    db.connection().execute_batch("CREATE TRIGGER reject_map BEFORE INSERT ON project_meta WHEN NEW.key='map_workspace:3' BEGIN SELECT RAISE(IGNORE); END;").unwrap();
    assert!(changed.save(&db).is_err());
    assert!(db.get_project_setting("map_workspace:3").unwrap().is_none());
    db.connection().execute_batch("DROP TRIGGER reject_map").unwrap();
    db.set_active_map(":2");
    changed.save(&db).unwrap();
    assert_eq!(MapData::load(&db).unwrap(), changed);
    db.set_active_map("");
    assert_eq!(MapData::load(&db).unwrap(), other);
}

#[test]
fn editor_map_save_requires_exact_file_workspace_binding() {
    use writer_world_core::{storage::ProjectDatabase, models::{PageKind, PagePatch}};
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("bound-map.nw");
    let db = ProjectDatabase::open(&path).unwrap();
    let file = db.create_page("Карта", PageKind::Page, None).unwrap();
    let suffix = format!(":{file}");
    db.update_page(file, &PagePatch { content: Some(format!("ww:map:{suffix}")), ..Default::default() }).unwrap();
    let mut other = MapData::default();
    other.add_drawing(&[(99.0, 100.0)]);
    other.save(&db).unwrap();
    db.set_active_map(&suffix);
    let mut original = MapData::default();
    original.add_drawing(&[(1.0, 2.0)]);
    original.save_for_file(&db, file).unwrap();
    let mut changed = original.clone();
    changed.add_drawing(&[(3.0, 4.0)]);
    let external = ProjectDatabase::open(&path).unwrap();
    external.update_page(file, &PagePatch { content: Some("ww:map:".into()), ..Default::default() }).unwrap();
    assert!(changed.save_for_file(&db, file).is_err());
    assert_eq!(MapData::load(&db).unwrap(), original);
    external.update_page(file, &PagePatch { content: Some(format!("ww:map:{suffix}")), node_type: Some(PageKind::Folder), ..Default::default() }).unwrap();
    assert!(changed.save_for_file(&db, file).is_err());
    external.update_page(file, &PagePatch { node_type: Some(PageKind::Page), ..Default::default() }).unwrap();
    changed.save_for_file(&db, file).unwrap();
    assert_eq!(MapData::load(&db).unwrap(), changed);
    external.delete_page(file).unwrap();
    assert!(original.save_for_file(&db, file).is_err());
    assert_eq!(MapData::load(&db).unwrap(), changed);
    external.set_active_map("");
    assert_eq!(MapData::load(&external).unwrap(), other);
}

#[test]
fn verified_workspace_merge_sees_legacy_json_inside_transaction() {
    use writer_world_core::{storage::ProjectDatabase, models::{PageKind, PagePatch}};
    let temp = tempfile::tempdir().unwrap();
    let db = ProjectDatabase::open(temp.path().join("legacy-merge.nw")).unwrap();
    let file = db.create_page("Карта", PageKind::Page, None).unwrap();
    let suffix = format!(":{file}");
    db.update_page(file, &PagePatch { content: Some(format!("ww:map:{suffix}")), ..Default::default() }).unwrap();
    db.set_active_map(&suffix);
    let key = format!("map_workspace{suffix}");
    let mut original = MapData::default();
    let id = original.add_marker("Метка", "location", 1.0, 2.0);
    let mut raw = original.to_value();
    raw["legacy"] = json!({"unknown": [1,2,3]});
    raw["markers"][0]["extension"] = json!("preserve marker field");
    db.set_project_setting(&key, &raw).unwrap();
    let mut changed = MapData::load(&db).unwrap();
    changed.rename_marker(&id, "Новое имя");
    let merge = |mut value: serde_json::Value, previous: Option<&serde_json::Value>| {
        let old = previous.expect("existing raw record");
        value["legacy"] = old["legacy"].clone();
        value["markers"][0]["extension"] = old["markers"][0]["extension"].clone();
        Ok(value)
    };
    db.connection().execute_batch(&format!("CREATE TRIGGER reject_merged BEFORE UPDATE ON project_meta WHEN NEW.key='{key}' BEGIN SELECT RAISE(IGNORE); END;")).unwrap();
    assert!(db.write_map_workspace_verified(Some(file), changed.to_value(), merge).is_err());
    assert_eq!(db.get_project_setting(&key).unwrap(), Some(raw.clone()));
    db.connection().execute_batch("DROP TRIGGER reject_merged;").unwrap();
    db.write_map_workspace_verified(Some(file), changed.to_value(), merge).unwrap();
    let saved = db.get_project_setting(&key).unwrap().unwrap();
    assert_eq!(saved["legacy"], raw["legacy"]);
    assert_eq!(saved["markers"][0]["extension"], raw["markers"][0]["extension"]);
    assert_eq!(MapData::load(&db).unwrap(), changed);
}
