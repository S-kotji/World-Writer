use serde_json::json;
use tempfile::TempDir;
use writer_world_core::models::*;
use writer_world_core::storage::{ProjectDatabase, DEFAULT_CATEGORIES};
use writer_world_core::Error;

fn setup() -> (TempDir, ProjectDatabase) {
    let dir = tempfile::tempdir().unwrap();
    let db = ProjectDatabase::open(dir.path().join("test.storyproj")).unwrap();
    (dir, db)
}

fn root_order(db: &ProjectDatabase) -> Vec<i64> {
    db.list_pages()
        .unwrap()
        .into_iter()
        .filter(|p| p.parent_id.is_none())
        .map(|p| p.id)
        .collect()
}

fn is_validation(error: &Error) -> bool {
    matches!(error, Error::Validation(_))
}

#[test]
fn close_succeeds() {
    let (_dir, db) = setup();
    db.close().unwrap();
}

#[test]
fn invalid_project_is_not_overwritten_during_open() {
    let dir = tempfile::tempdir().unwrap();
    let damaged = dir.path().join("damaged.storyproj");
    let original = b"this is not a SQLite database".to_vec();
    std::fs::write(&damaged, &original).unwrap();

    let result = ProjectDatabase::open(&damaged);
    assert!(matches!(result, Err(Error::Sqlite(_))));
    assert_eq!(std::fs::read(&damaged).unwrap(), original);
}

#[test]
fn schema_version_is_written() {
    let (_dir, db) = setup();
    assert_eq!(db.get_project_setting("schema_version").unwrap(), Some(json!(2)));
}

#[test]
fn default_categories_created() {
    let (_dir, db) = setup();
    let names: Vec<String> = db.list_categories().unwrap().into_iter().map(|c| c.name).collect();
    let expected: Vec<String> = DEFAULT_CATEGORIES.iter().map(|s| s.to_string()).collect();
    assert_eq!(names, expected);
}

#[test]
fn project_settings_round_trip_nested_map_data() {
    let (_dir, db) = setup();
    let map_data = json!({
        "background_asset": "assets/world_map_ab12.png",
        "markers": [
            {"id": "north-port", "title": "Северный порт", "kind": "location", "x": 120.5, "y": -34.0},
            {"id": "battle", "title": "Битва", "kind": "event", "x": 420.0, "y": 95.0},
        ],
    });
    db.set_project_setting("map_workspace", &map_data).unwrap();
    assert_eq!(db.get_project_setting("map_workspace").unwrap(), Some(map_data));
    assert_eq!(db.get_project_setting("missing_key").unwrap(), None);
}

#[test]
fn page_and_folder_persist() {
    let (_dir, db) = setup();
    let folder = db.create_page("Материалы", PageKind::Folder, None).unwrap();
    let page = db.create_page("Пролог", PageKind::Page, Some(folder)).unwrap();
    db.update_page(page, &PagePatch { content: Some("<p>Текст</p>".into()), ..Default::default() })
        .unwrap();
    assert!(db.page_has_children(folder).unwrap());
    assert_eq!(db.get_page(page).unwrap().unwrap().content, "<p>Текст</p>");
}

#[test]
fn page_can_be_moved_into_and_out_of_a_folder() {
    let (_dir, db) = setup();
    let first_folder = db.create_page("Первый раздел", PageKind::Folder, None).unwrap();
    let second_folder = db.create_page("Второй раздел", PageKind::Folder, None).unwrap();
    let page = db.create_page("Сцена", PageKind::Page, Some(first_folder)).unwrap();

    db.move_page(page, Some(second_folder), None).unwrap();
    assert_eq!(db.get_page(page).unwrap().unwrap().parent_id, Some(second_folder));

    db.move_page(page, None, None).unwrap();
    assert_eq!(db.get_page(page).unwrap().unwrap().parent_id, None);
}

#[test]
fn folder_cannot_be_moved_into_itself_or_descendant() {
    let (_dir, db) = setup();
    let parent = db.create_page("Родитель", PageKind::Folder, None).unwrap();
    let child = db.create_page("Дочерняя папка", PageKind::Folder, Some(parent)).unwrap();
    let page = db.create_page("Страница", PageKind::Page, Some(child)).unwrap();

    assert!(is_validation(&db.move_page(parent, Some(child), None).unwrap_err()));
    assert!(is_validation(&db.move_page(child, Some(page), None).unwrap_err()));

    assert_eq!(db.get_page(parent).unwrap().unwrap().parent_id, None);
    assert_eq!(db.get_page(child).unwrap().unwrap().parent_id, Some(parent));
}

#[test]
fn old_page_can_be_moved_into_a_newer_folder() {
    let (_dir, db) = setup();
    let page = db.create_page("Старая страница", PageKind::Page, None).unwrap();
    let folder = db.create_page("Новая папка", PageKind::Folder, None).unwrap();

    db.move_page(page, Some(folder), None).unwrap();
    assert_eq!(db.get_page(page).unwrap().unwrap().parent_id, Some(folder));
    assert_eq!(db.list_pages().unwrap()[0].id, folder);
}

#[test]
fn page_sibling_order_can_be_changed() {
    let (_dir, db) = setup();
    let first = db.create_page("Первый", PageKind::Page, None).unwrap();
    let second = db.create_page("Второй", PageKind::Page, None).unwrap();
    let third = db.create_page("Третий", PageKind::Page, None).unwrap();

    db.move_page(third, None, Some(0)).unwrap();
    assert_eq!(root_order(&db), vec![third, first, second]);
}

#[test]
fn page_can_be_moved_down_without_skipping_a_sibling() {
    let (_dir, db) = setup();
    let first = db.create_page("Первый", PageKind::Page, None).unwrap();
    let second = db.create_page("Второй", PageKind::Page, None).unwrap();
    let third = db.create_page("Третий", PageKind::Page, None).unwrap();

    // Индекс — итоговая позиция после изъятия перемещаемого элемента.
    db.move_page(first, None, Some(1)).unwrap();
    assert_eq!(root_order(&db), vec![second, first, third]);
}

#[test]
fn world_custom_category_and_object() {
    let (_dir, db) = setup();
    let category = db.create_category("События").unwrap();
    let object = db.create_world_object(category, "Инцидент").unwrap();
    db.update_world_object(
        object,
        &WorldObjectPatch { short_description: Some("Первое событие".into()), ..Default::default() },
    )
    .unwrap();
    assert_eq!(db.get_world_object(object).unwrap().unwrap().short_description, "Первое событие");
}

#[test]
fn default_category_cannot_be_deleted_but_custom_can() {
    let (_dir, db) = setup();
    let default_id = db.list_categories().unwrap()[0].id;
    assert!(!db.delete_category(default_id).unwrap());
    let custom = db.create_category("События").unwrap();
    assert!(db.delete_category(custom).unwrap());
}

#[test]
fn asset_is_copied_next_to_project() {
    let (dir, db) = setup();
    let source = dir.path().join("portrait.png");
    std::fs::write(&source, b"fake-image-data").unwrap();
    let stored = db.add_asset(&source).unwrap();
    let resolved = db.resolve_asset_path(&stored);
    assert!(resolved.exists());
    assert_eq!(std::fs::read(resolved).unwrap(), b"fake-image-data");
}

#[test]
fn board_card_persists() {
    let (_dir, db) = setup();
    let board = db.get_default_board().unwrap().unwrap();
    let card_id = db.create_board_card(board.id, "Начало", "note", 120.0, 230.0).unwrap();
    db.update_board_card(
        card_id,
        &BoardCardPatch {
            title: Some("Первое событие".into()),
            content: Some("Описание".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let card = db.list_board_cards(board.id).unwrap().remove(0);
    assert_eq!(card.title, "Первое событие");
    assert_eq!(card.x, 120.0);
    assert_eq!(card.y, 230.0);
    assert_eq!(card.width, 360.0);
    assert_eq!(card.height, 230.0);
}

#[test]
fn board_card_extra_fields_round_trip() {
    let (_dir, db) = setup();
    let board = db.get_default_board().unwrap().unwrap();
    let card_id = db.create_board_card(board.id, "Астра", "character", 0.0, 0.0).unwrap();
    let fields = json!({
        "short_description": "Капитан экспедиции",
        "description": "Полная биография персонажа.",
        "image_path": "test_assets/astra.png",
    });
    db.update_board_card(
        card_id,
        &BoardCardPatch { extra_json: Some(fields.to_string()), ..Default::default() },
    )
    .unwrap();
    let row = db
        .list_board_cards(board.id)
        .unwrap()
        .into_iter()
        .find(|c| c.id == card_id)
        .unwrap();
    let parsed: serde_json::Value = serde_json::from_str(&row.extra_json).unwrap();
    assert_eq!(parsed, fields);
}

#[test]
fn board_card_type_and_color_persist() {
    let (_dir, db) = setup();
    let board = db.get_default_board().unwrap().unwrap();
    let card_id = db.create_board_card(board.id, "Спайк", "note", 0.0, 0.0).unwrap();
    db.update_board_card(
        card_id,
        &BoardCardPatch {
            card_type: Some("character".into()),
            color: Some("#DCE8F4".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let card = db
        .list_board_cards(board.id)
        .unwrap()
        .into_iter()
        .find(|c| c.id == card_id)
        .unwrap();
    assert_eq!(card.card_type, "character");
    assert_eq!(card.color, "#DCE8F4");
}

#[test]
fn legacy_board_connections_gain_anchor_columns() {
    let dir = tempfile::tempdir().unwrap();
    let legacy = dir.path().join("legacy.storyproj");
    {
        let raw = rusqlite::Connection::open(&legacy).unwrap();
        raw.execute_batch(
            "CREATE TABLE board_connections (\
             id INTEGER PRIMARY KEY AUTOINCREMENT, \
             board_id INTEGER NOT NULL, source_card_id INTEGER NOT NULL, \
             target_card_id INTEGER NOT NULL, connection_type TEXT NOT NULL DEFAULT 'arrow', \
             label TEXT NOT NULL DEFAULT '');\
             INSERT INTO board_connections(board_id, source_card_id, target_card_id, label) \
             VALUES(1, 1, 2, 'legacy');",
        )
        .unwrap();
    }

    let migrated = ProjectDatabase::open(&legacy).unwrap();
    let (source_anchor, target_anchor, label): (String, String, String) = migrated
        .connection()
        .query_row(
            "SELECT source_anchor, target_anchor, label FROM board_connections WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!((source_anchor.as_str(), target_anchor.as_str(), label.as_str()), ("right", "left", "legacy"));
    migrated.close().unwrap();
}

#[test]
fn deleting_board_card_removes_all_attached_connections() {
    let (_dir, db) = setup();
    let board = db.get_default_board().unwrap().unwrap();
    let first = db.create_board_card(board.id, "Первая", "note", 0.0, 0.0).unwrap();
    let middle = db.create_board_card(board.id, "Средняя", "note", 0.0, 0.0).unwrap();
    let last = db.create_board_card(board.id, "Последняя", "note", 0.0, 0.0).unwrap();
    let spec = ConnectionSpec::default();
    db.create_board_connection(board.id, first, middle, &spec).unwrap();
    db.create_board_connection(board.id, middle, last, &spec).unwrap();

    // Имитируем старую базу без каскадов.
    db.connection().execute_batch("PRAGMA foreign_keys = OFF").unwrap();
    db.delete_board_card(middle).unwrap();

    assert!(db.list_board_connections(board.id).unwrap().is_empty());
    let mut remaining: Vec<i64> = db.list_board_cards(board.id).unwrap().iter().map(|c| c.id).collect();
    remaining.sort();
    let mut expected = vec![first, last];
    expected.sort();
    assert_eq!(remaining, expected);
}

#[test]
fn board_arrow_connection_persists_and_can_be_removed() {
    let (_dir, db) = setup();
    let board = db.get_default_board().unwrap().unwrap();
    let source = db.create_board_card(board.id, "Начало", "note", 0.0, 0.0).unwrap();
    let target = db.create_board_card(board.id, "Продолжение", "note", 0.0, 0.0).unwrap();
    let spec = ConnectionSpec {
        label: "Далее".into(),
        source_anchor: "bottom".into(),
        target_anchor: "top".into(),
        ..Default::default()
    };
    let connection_id = db.create_board_connection(board.id, source, target, &spec).unwrap();
    let rows = db.list_board_connections(board.id).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].source_card_id, source);
    assert_eq!(rows[0].target_card_id, target);
    assert_eq!(rows[0].label, "Далее");
    assert_eq!(rows[0].source_anchor, "bottom");
    assert_eq!(rows[0].target_anchor, "top");
    db.delete_board_connection(connection_id).unwrap();
    assert!(db.list_board_connections(board.id).unwrap().is_empty());
}

#[test]
fn board_connections_round_trip_all_four_anchor_positions() {
    let (_dir, db) = setup();
    let board = db.get_default_board().unwrap().unwrap();
    let source = db.create_board_card(board.id, "Исходная заметка", "note", 0.0, 0.0).unwrap();
    let target = db.create_board_card(board.id, "Целевая заметка", "note", 0.0, 0.0).unwrap();
    let anchors = ["left", "right", "top", "bottom"];
    let mut created = Vec::new();
    for source_anchor in anchors {
        for target_anchor in anchors {
            let spec = ConnectionSpec {
                source_anchor: source_anchor.into(),
                target_anchor: target_anchor.into(),
                ..Default::default()
            };
            created.push(db.create_board_connection(board.id, source, target, &spec).unwrap());
        }
    }
    let rows = db.list_board_connections(board.id).unwrap();
    assert_eq!(rows.len(), 16);
    let mut ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    ids.sort();
    created.sort();
    assert_eq!(ids, created);
    let mut pairs: Vec<(String, String)> =
        rows.iter().map(|r| (r.source_anchor.clone(), r.target_anchor.clone())).collect();
    pairs.sort();
    pairs.dedup();
    assert_eq!(pairs.len(), 16);
}

#[test]
fn board_connection_rejects_self_link() {
    let (_dir, db) = setup();
    let board = db.get_default_board().unwrap().unwrap();
    let note = db.create_board_card(board.id, "Заметка", "note", 0.0, 0.0).unwrap();
    let error = db
        .create_board_connection(board.id, note, note, &ConnectionSpec::default())
        .unwrap_err();
    assert!(error.to_string().contains("саму с собой"));
    assert!(db.list_board_connections(board.id).unwrap().is_empty());
}

#[test]
fn board_connections_allow_reverse_direction_and_multiple_anchor_pairs() {
    let (_dir, db) = setup();
    let board = db.get_default_board().unwrap().unwrap();
    let first = db.create_board_card(board.id, "А", "note", 0.0, 0.0).unwrap();
    let second = db.create_board_card(board.id, "Б", "note", 0.0, 0.0).unwrap();
    let forward = db
        .create_board_connection(board.id, first, second, &ConnectionSpec::default())
        .unwrap();
    let reverse_spec = ConnectionSpec {
        source_anchor: "left".into(),
        target_anchor: "right".into(),
        ..Default::default()
    };
    let reverse = db.create_board_connection(board.id, second, first, &reverse_spec).unwrap();
    let rows = db.list_board_connections(board.id).unwrap();
    let mut ids: Vec<i64> = rows.iter().map(|r| r.id).collect();
    ids.sort();
    let mut expected = vec![forward, reverse];
    expected.sort();
    assert_eq!(ids, expected);
}

#[test]
fn story_variables_and_typed_connections_round_trip() {
    let (_dir, db) = setup();
    let board = db.get_default_board().unwrap().unwrap();
    let source = db.create_board_card(board.id, "Выбор", "choice", 0.0, 0.0).unwrap();
    let target = db.create_board_card(board.id, "Ветка", "scene", 0.0, 0.0).unwrap();
    let spec = ConnectionSpec {
        connection_type: "choice".into(),
        label: "Открыть дверь".into(),
        ..Default::default()
    };
    let connection_id = db.create_board_connection(board.id, source, target, &spec).unwrap();
    db.update_board_connection(
        connection_id,
        &ConnectionPatch {
            label: Some("Войти".into()),
            connection_type: Some("choice".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let connection = db.list_board_connections(board.id).unwrap().remove(0);
    assert_eq!(connection.connection_type, "choice");
    assert_eq!(connection.label, "Войти");

    let variable_id = db
        .create_story_variable(board.id, "has_key", "boolean", "true", "Есть ли у героя ключ")
        .unwrap();
    let variable = db.list_story_variables(board.id).unwrap().remove(0);
    assert_eq!(variable.id, variable_id);
    assert_eq!(variable.name, "has_key");
    assert_eq!(variable.initial_value, "true");
    db.update_story_variable(
        variable_id,
        &StoryVariablePatch {
            initial_value: Some("false".into()),
            description: Some("Ключ отсутствует".into()),
            ..Default::default()
        },
    )
    .unwrap();
    let changed = db.list_story_variables(board.id).unwrap().remove(0);
    assert_eq!(changed.initial_value, "false");
    assert_eq!(changed.description, "Ключ отсутствует");
    db.delete_story_variable(variable_id).unwrap();
    assert!(db.list_story_variables(board.id).unwrap().is_empty());
}

#[test]
fn story_variable_validation() {
    let (_dir, db) = setup();
    let board = db.get_default_board().unwrap().unwrap();
    assert!(is_validation(&db.create_story_variable(board.id, "  ", "boolean", "false", "").unwrap_err()));
    assert!(is_validation(&db.create_story_variable(board.id, "x", "color", "false", "").unwrap_err()));
}


#[test]
fn dialogue_sequence_is_created_atomically_with_fields_and_next_edges() {
    use writer_world_core::story_graph::Utterance;
    let (_dir, db) = setup();
    let board = db.get_default_board().unwrap().unwrap();
    let utterances = vec![
        Utterance {
            speaker: "Арина".into(),
            dialogue_text: "Где ты был?".into(),
            stage_direction: "Арина отворачивается".into(),
        },
        Utterance {
            speaker: "Илья".into(),
            dialogue_text: "В старом порту.".into(),
            stage_direction: String::new(),
        },
    ];
    let (dialogue_id, line_ids) = db.create_dialogue_sequence(
        board.id, "Разговор у порта", "Герой выясняет правду", &utterances, 100.0, 140.0,
    ).unwrap();

    assert_eq!(line_ids.len(), 2);
    let cards = db.list_board_cards(board.id).unwrap();
    let dialogue = cards.iter().find(|card| card.id == dialogue_id).unwrap();
    assert_eq!(dialogue.card_type, "dialogue");
    assert_eq!(dialogue.title, "Разговор у порта");
    let dialogue_extra: serde_json::Value = serde_json::from_str(&dialogue.extra_json).unwrap();
    assert_eq!(dialogue_extra["dialogue_purpose"], "Герой выясняет правду");

    let first = cards.iter().find(|card| card.id == line_ids[0]).unwrap();
    let first_extra: serde_json::Value = serde_json::from_str(&first.extra_json).unwrap();
    assert_eq!(first.card_type, "line");
    assert_eq!(first_extra["speaker"], "Арина");
    assert_eq!(first_extra["dialogue_text"], "Где ты был?");
    assert_eq!(first_extra["stage_direction"], "Арина отворачивается");
    assert_eq!(first.x, 570.0);

    let edges = db.list_board_connections(board.id).unwrap();
    assert_eq!(edges.len(), 2);
    assert_eq!(edges[0].source_card_id, dialogue_id);
    assert_eq!(edges[0].target_card_id, line_ids[0]);
    assert_eq!(edges[1].source_card_id, line_ids[0]);
    assert_eq!(edges[1].target_card_id, line_ids[1]);
    assert!(edges.iter().all(|edge| edge.connection_type == "next"));
}

#[test]
fn dialogue_sequence_rejects_empty_title_or_utterances_without_partial_rows() {
    use writer_world_core::story_graph::Utterance;
    let (_dir, db) = setup();
    let board = db.get_default_board().unwrap().unwrap();
    assert!(db.create_dialogue_sequence(board.id, " ", "", &[Utterance::default()], 0.0, 0.0).is_err());
    assert!(db.create_dialogue_sequence(board.id, "Название", "", &[], 0.0, 0.0).is_err());
    assert!(db.list_board_cards(board.id).unwrap().is_empty());
    assert!(db.list_board_connections(board.id).unwrap().is_empty());
}

#[test]
fn renaming_custom_category_keeps_its_objects_and_identifier() {
    let (_dir, db) = setup();
    let category = db.create_category("Черновики").unwrap();
    let object = db.create_world_object(category, "Старая башня").unwrap();
    db.update_world_object(object, &WorldObjectPatch {
        description: Some("История башни".into()), ..Default::default()
    }).unwrap();
    let category_before = db.list_categories().unwrap().into_iter().find(|item| item.id == category).unwrap();
    let objects_before = db.list_world_objects(category).unwrap();
    let path = db.path().to_path_buf();

    // «Локации» уже является встроенной категорией; для успешного переименования имя должно быть свободным.
    db.rename_category(category, "  Архив локаций  ").unwrap();
    db.rename_category(category, "Архив локаций").unwrap(); // собственное имя менять не запрещено
    db.close().unwrap();
    let db = ProjectDatabase::open(path).unwrap();

    let renamed = db.list_categories().unwrap().into_iter().find(|item| item.id == category).unwrap();
    assert_eq!(renamed, Category { name: "Архив локаций".into(), ..category_before });
    assert_eq!(db.list_world_objects(category).unwrap(), objects_before);
    assert_eq!(db.get_world_object(object).unwrap().unwrap().category_id, category);
}

#[test]
fn renaming_category_rejects_duplicate_builtin_and_custom_names_without_changing_records() {
    let (_dir, db) = setup();
    let builtin = db.list_categories().unwrap().into_iter().find(|item| item.name == "Локации").unwrap().id;
    let source = db.create_category("Черновики").unwrap();
    let custom = db.create_category("Архив").unwrap();
    for (id, name) in [(builtin, "Город"), (source, "Старая башня"), (custom, "Документ")] {
        db.create_world_object(id, name).unwrap();
    }
    let categories_before = db.list_categories().unwrap();
    let objects_before: Vec<_> = [builtin, source, custom].into_iter()
        .map(|id| db.list_world_objects(id).unwrap()).collect();

    for name in ["  Локации  ", "Архив"] {
        let error = db.rename_category(source, name).unwrap_err();
        assert!(is_validation(&error), "{error}");
        assert_eq!(error.to_string(), "Категория с таким названием уже существует");
    }
    let path = db.path().to_path_buf();
    db.close().unwrap();
    let db = ProjectDatabase::open(path).unwrap();
    assert_eq!(db.list_categories().unwrap(), categories_before);
    for (id, expected) in [builtin, source, custom].into_iter().zip(objects_before) {
        assert_eq!(db.list_world_objects(id).unwrap(), expected);
    }
}

#[test]
fn creating_category_rejects_existing_builtin_and_custom_names_without_duplicates() {
    let (_dir, db) = setup();
    db.create_category("Архив").unwrap();
    let categories_before = db.list_categories().unwrap();
    for name in ["Локации", "  Архив  "] {
        let error = db.create_category(name).unwrap_err();
        assert!(is_validation(&error), "{error}");
        assert_eq!(error.to_string(), "Категория с таким названием уже существует");
    }
    assert_eq!(db.list_categories().unwrap(), categories_before);
}

#[test]
fn built_in_category_cannot_be_renamed() {
    let (_dir, db) = setup();
    let category = db.list_categories().unwrap()[0].clone();

    db.rename_category(category.id, "Изменённая встроенная").unwrap();

    let unchanged = db.list_categories().unwrap().into_iter().find(|item| item.id == category.id).unwrap();
    assert_eq!(unchanged.name, category.name);
    assert!(unchanged.is_default);
}

#[test]
fn deleting_custom_category_cascades_to_its_objects() {
    let (_dir, db) = setup();
    let category = db.create_category("Временные").unwrap();
    let object = db.create_world_object(category, "Временный объект").unwrap();

    assert!(db.delete_category(category).unwrap());
    assert!(db.get_world_object(object).unwrap().is_none());
    assert!(!db.list_categories().unwrap().iter().any(|item| item.id == category));
}


#[test]
fn renaming_category_rejects_blank_name() {
    let (_dir, db) = setup();
    let category = db.create_category("Заметки").unwrap();
    assert!(is_validation(&db.rename_category(category, "   ").unwrap_err()));
    let unchanged = db.list_categories().unwrap().into_iter().find(|item| item.id == category).unwrap();
    assert_eq!(unchanged.name, "Заметки");
}

#[test]
fn page_updates_require_an_affected_row_but_empty_and_other_patches_keep_existing_semantics() {
    let (_dir, db) = setup();
    let id = db.create_page("Текст", PageKind::Page, None).unwrap();
    let patch = PagePatch { content: Some("<p>Текст</p>".into()), ..Default::default() };
    db.update_page(id, &patch).unwrap();
    db.update_page(id, &patch).unwrap(); // same values still match a row
    db.connection().execute_batch("CREATE TRIGGER ignore_page BEFORE UPDATE ON pages BEGIN SELECT RAISE(IGNORE); END;").unwrap();
    assert!(is_validation(&db.update_page(id, &PagePatch { content: Some("Не записано".into()), ..Default::default() }).unwrap_err()));
    assert_eq!(db.get_page(id).unwrap().unwrap().content, "<p>Текст</p>");
    db.connection().execute_batch("DROP TRIGGER ignore_page;").unwrap();
    db.delete_page(id).unwrap();
    assert!(!db.page_exists(id).unwrap());
    assert!(is_validation(&db.update_page(id, &patch).unwrap_err()));
    db.update_page(id, &PagePatch::default()).unwrap();
    // Non-page SetClause callers retain their old result semantics.
    db.update_world_object(9999, &WorldObjectPatch { name: Some("Не существует".into()), ..Default::default() }).unwrap();
}

#[test]
fn recovery_is_explicit_atomic_checked_and_never_redirects_to_existing_page() {
    let (_dir, db) = setup();
    let old = db.create_page("Старый", PageKind::Page, None).unwrap();
    let other = db.create_page("Другой", PageKind::Page, None).unwrap();
    let html = "<h1>Восстановлено</h1><p><b>Ёж</b> <img src='assets/pic.png'/></p>";
    assert!(db.recover_deleted_page(old, "Копия", html).is_err());
    db.delete_page(old).unwrap();
    let before = db.list_pages().unwrap();
    db.connection().execute_batch("CREATE TRIGGER ignore_recovery BEFORE INSERT ON pages BEGIN SELECT RAISE(IGNORE); END;").unwrap();
    assert!(db.recover_deleted_page(old, "Копия", html).is_err());
    assert_eq!(db.list_pages().unwrap(), before);
    db.connection().execute_batch("DROP TRIGGER ignore_recovery; CREATE TRIGGER alter_recovery AFTER INSERT ON pages BEGIN UPDATE pages SET content='different' WHERE id=NEW.id; END;").unwrap();
    assert!(db.recover_deleted_page(old, "Копия", html).is_err());
    assert_eq!(db.list_pages().unwrap(), before);
    db.connection().execute_batch("DROP TRIGGER alter_recovery;").unwrap();
    let id = db.recover_deleted_page(old, "Копия", html).unwrap();
    assert_ne!(id, old);
    assert_ne!(id, other);
    assert_eq!(db.get_page(id).unwrap().unwrap().content, html);
    assert_eq!(db.get_page(other).unwrap().unwrap(), before[0]);
}

#[test]
fn deliberate_tree_delete_never_removes_last_text_page_and_returns_verified_replacement() {
    let (_dir, db) = setup();
    let folder = db.create_page("Папка", PageKind::Folder, None).unwrap();
    let active = db.create_page("Текст", PageKind::Page, Some(folder)).unwrap();
    let board = db.create_page("Доска", PageKind::Page, None).unwrap();
    db.update_page(board, &PagePatch { content: Some("ww:space:1".into()), ..Default::default() }).unwrap();
    let before = db.list_pages().unwrap();
    assert!(db.delete_page_preserving_editor(active, active).is_err());
    assert!(db.delete_page_preserving_editor(folder, active).is_err());
    assert_eq!(db.list_pages().unwrap(), before);
    let next = db.create_page("Следующий", PageKind::Page, None).unwrap();
    let replacement = db.delete_page_preserving_editor(folder, active).unwrap().unwrap();
    assert_eq!(replacement.id, next);
    assert!(!db.page_exists(active).unwrap());
    assert!(!db.page_exists(folder).unwrap());
    assert!(db.page_exists(board).unwrap());
    assert!(db.delete_page_preserving_editor(board, active).is_err());
    assert!(db.page_exists(board).unwrap());
    assert!(db.delete_page_preserving_editor(board, next).unwrap().is_none());
}

#[test]
fn lazy_map_file_and_workspace_are_atomic_and_retired_maps_not_revived() {
    use serde_json::json;
    use writer_world_core::{map_model::SETTING_KEY, models::PageKind, storage::ProjectDatabase};
    let d=tempfile::tempdir().unwrap();
    let db=ProjectDatabase::open(d.path().join("lazy.nw")).unwrap();
    db.create_page("Text",PageKind::Page,None).unwrap();
    let value=json!({"markers":[{"id":"a","extension":"keep"}],"connections":[],"drawings":[],"extension":{"unknown":true}});
    for (name, trigger) in [
        ("aborted",format!("CREATE TRIGGER aborted BEFORE INSERT ON project_meta WHEN NEW.key='{SETTING_KEY}' BEGIN SELECT RAISE(ABORT,'no'); END;")),
        ("ignored",format!("CREATE TRIGGER ignored BEFORE INSERT ON project_meta WHEN NEW.key='{SETTING_KEY}' BEGIN SELECT RAISE(IGNORE); END;")),
        ("rewritten",format!("CREATE TRIGGER rewritten AFTER INSERT ON project_meta WHEN NEW.key='{SETTING_KEY}' BEGIN UPDATE project_meta SET value='{{}}' WHERE key=NEW.key; END;")),
        ("flag", "CREATE TRIGGER flag BEFORE INSERT ON project_meta WHEN NEW.key='ww_first_map' BEGIN SELECT RAISE(IGNORE); END;".into()),
        ("page", "CREATE TRIGGER page BEFORE UPDATE OF content ON pages WHEN NEW.content LIKE 'ww:map:%' BEGIN SELECT RAISE(IGNORE); END;".into()),
    ] {
        db.connection().execute_batch(&trigger).unwrap();
        assert!(db.create_map_file_verified(None,Some(value.clone())).is_err());
        assert_eq!(db.list_pages().unwrap().len(),1);
        assert!(db.get_project_setting("ww_first_map").unwrap().is_none());
        assert!(db.get_project_setting(SETTING_KEY).unwrap().is_none());
        db.connection().execute_batch(&format!("DROP TRIGGER {name}")).unwrap();
    }
    let (id,suffix)=db.create_map_file_verified(None,Some(value.clone())).unwrap();
    assert_eq!(suffix,"");
    assert_eq!(db.get_page(id).unwrap().unwrap().content,"ww:map:");
    assert_eq!(db.get_project_setting(SETTING_KEY).unwrap(),Some(value.clone()));
    assert!(db.create_map_file_verified(None,Some(value.clone())).is_err());
    db.delete_page(id).unwrap();
    let second_value=json!({"markers":[],"connections":[],"drawings":[]});
    let (new_id,suffix)=db.create_map_file_verified(None,Some(second_value.clone())).unwrap();
    assert_ne!(id,new_id);
    assert_eq!(suffix,format!(":{new_id}"));
    assert_eq!(db.get_project_setting(SETTING_KEY).unwrap(),Some(value));
    assert_eq!(db.get_project_setting(&format!("{SETTING_KEY}{suffix}")).unwrap(),Some(second_value));
    let reopen=ProjectDatabase::open(db.path()).unwrap();
    assert_eq!(reopen.get_page(new_id).unwrap().unwrap().content,format!("ww:map:{suffix}"));
}

#[test]
fn legacy_map_update_requires_live_unbound_atlas_and_explicit_file_preserves_legacy() {
    use serde_json::json;
    use writer_world_core::{map_model::SETTING_KEY, models::PageKind, storage::ProjectDatabase};
    let d=tempfile::tempdir().unwrap();
    let db=ProjectDatabase::open(d.path().join("legacy.nw")).unwrap();
    db.create_page("Text",PageKind::Page,None).unwrap();
    let old=json!({"markers":[],"connections":[],"drawings":[],"extension":42});
    let new=json!({"markers":[],"connections":[],"drawings":[],"extension":43});
    assert!(db.write_legacy_map_workspace_verified(new.clone(),|v,_|Ok(v)).is_err());
    db.set_project_setting(SETTING_KEY,&old).unwrap();
    assert!(db.create_map_file_verified(None,Some(new.clone())).is_err());
    db.write_legacy_map_workspace_verified(new.clone(),|v,p|{assert_eq!(p,Some(&old));Ok(v)}).unwrap();
    let (f,suffix)=db.create_map_file_verified(None,None).unwrap();
    assert_eq!(suffix,"");
    assert_eq!(db.get_project_setting(SETTING_KEY).unwrap(),Some(new.clone()));
    assert!(db.write_legacy_map_workspace_verified(old.clone(),|v,_|Ok(v)).is_err());
    assert_eq!(db.get_project_setting(SETTING_KEY).unwrap(),Some(new));
    assert_eq!(db.get_page(f).unwrap().unwrap().content,"ww:map:");
}
