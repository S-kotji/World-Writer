use serde_json::{json, Value};
use writer_world_core::{
    models::*,
    story_graph::{validate_story_flow, Level},
    story_play::{PlaySession, PlayStatus, MAX_TRANSITIONS},
    ProjectDatabase,
};

fn c(id: i64, kind: &str, data: Value) -> BoardCard {
    BoardCard {
        id,
        board_id: 1,
        card_type: kind.into(),
        title: format!("Узел {id}"),
        extra_json: data.to_string(),
        ..Default::default()
    }
}
fn edge(id: i64, src: i64, dst: i64, k: &str, text: &str) -> BoardConnection {
    BoardConnection {
        id,
        board_id: 1,
        source_card_id: src,
        target_card_id: dst,
        connection_type: k.into(),
        label: text.into(),
        ..Default::default()
    }
}
fn var(name: &str, k: &str, val: &str) -> StoryVariable {
    StoryVariable {
        board_id: 1,
        name: name.into(),
        value_type: k.into(),
        initial_value: val.into(),
        ..Default::default()
    }
}
fn outcomes(s: &PlaySession) -> Vec<i64> {
    s.frame().choices.iter().map(|c| c.edge_id).collect()
}

#[test]
fn branches_restore_exact_state_and_follow_the_authors_option_order() {
    let cards = vec![
        c(
            1,
            "choice",
            json!({"choice_prompt":"Как войти?", "choice_options":"Со служебного входа\nЧерез двор"}),
        ),
        c(
            2,
            "instruction",
            json!({"instruction_expression":"ключ = да"}),
        ),
        c(
            3,
            "condition",
            json!({"condition_expression":"ключ == true and (not тревога)"}),
        ),
        c(4, "ending", json!({"ending_result":"Внутри"})),
        c(5, "ending", json!({"ending_result":"Закрыто"})),
    ];
    let edges = vec![
        edge(10, 1, 3, "choice", "Через двор"),
        edge(11, 1, 2, "choice", "Со служебного входа"),
        edge(12, 2, 3, "next", ""),
        edge(13, 3, 4, "true", ""),
        edge(14, 3, 5, "false", ""),
    ];
    let vars = vec![
        var("Ключ", "boolean", "0"),
        var("тревога", "boolean", "ложь"),
    ];
    let orig = (cards.clone(), edges.clone(), vars.clone());
    let mut s = PlaySession::new(&cards, &edges, &vars, 1).unwrap();
    assert_eq!(s.frame().body, "Как войти?");
    assert_eq!(outcomes(&s), [11, 10]);
    assert!(!s.can_back());
    assert!(s.advance(13).is_err());
    assert_eq!(s.frame().card_id, 1);
    for id in [11, 12] {
        s.advance(id).unwrap();
    }
    assert_eq!(outcomes(&s), [13]);
    assert!(s.advance(14).is_err());
    s.advance(13).unwrap();
    assert_eq!(s.frame().status, PlayStatus::Ending);
    assert_eq!(s.frame().body, "Внутри");
    assert!(s.back() && s.back() && s.back());
    assert!(!s.back());
    s.advance(10).unwrap();
    assert_eq!(outcomes(&s), [14]);
    s.advance(14).unwrap();
    assert_eq!(s.frame().body, "Закрыто");
    s.restart();
    assert_eq!(s.frame().card_id, 1);
    assert!(!s.can_back());
    assert_eq!(orig, (cards, edges, vars));
}

#[test]
fn assignment_runs_once_even_when_read_many_times_or_restarting_from_an_instruction() {
    let cs = [
        c(
            1,
            "instruction",
            json!({"instruction_expression":"gold += reward_bonus"}),
        ),
        c(
            2,
            "condition",
            json!({"condition_expression":"gold == 2,5"}),
        ),
        c(3, "ending", json!({})),
        c(4, "ending", json!({})),
    ];
    let es = [
        edge(1, 1, 2, "next", ""),
        edge(2, 2, 3, "true", ""),
        edge(3, 2, 4, "false", ""),
    ];
    let mut s = PlaySession::new(
        &cs,
        &es,
        &[
            var("gold", "number", "1"),
            var("reward_bonus", "number", "1,5"),
        ],
        1,
    )
    .unwrap();
    for _ in 0..3 {
        assert_eq!(s.frame(), s.frame());
        s.advance(1).unwrap();
        assert_eq!(outcomes(&s), [2]);
        s.restart();
    }
}

#[test]
fn broken_code_is_not_assumed_false_and_not_applied() {
    let vars = [var("flag", "boolean", "true")];
    for (kind, key, src) in [
        ("condition", "condition_expression", "unknown"),
        ("condition", "condition_expression", "send()"),
        (
            "instruction",
            "instruction_expression",
            "flag = false; flag = true",
        ),
        ("instruction", "instruction_expression", "flag = 12"),
        ("condition", "condition_expression", "(flag"),
        ("condition", "condition_expression", "true or unknown"),
    ] {
        let cs = [c(1, kind, json!({key:src})), c(2, "ending", json!({}))];
        let mut s = PlaySession::new(&cs, &[edge(5, 1, 2, "false", "")], &vars, 1).unwrap();
        let f = s.frame();
        assert_eq!(f.status, PlayStatus::Blocked, "{src}");
        assert!(!f.warnings.is_empty());
        assert!(s.advance(5).is_err());
        assert!(f.choices.is_empty());
    }
}

#[test]
fn old_board_uses_ordinary_arrows_and_labelled_edges_without_new_fields() {
    let mut choice = c(3, "choice", json!({}));
    choice.extra_json = String::new();
    choice.content = "Куда?".into();
    let mut line = c(4, "line", json!({}));
    line.content = "Старая реплика в content".into();
    let cs = [
        choice,
        line,
        c(5, "ending", json!({})),
        c(6, "note", json!({})),
    ];
    let es = [
        edge(1, 3, 4, "", "Переговорить"),
        edge(2, 3, 5, "arrow", "Уйти"),
        edge(3, 4, 5, "arrow", ""),
        edge(4, 3, 6, "arrow", "Подсказка"),
    ];
    let mut s = PlaySession::new(&cs, &es, &[], 3).unwrap();
    assert_eq!(outcomes(&s), [1, 2]);
    assert_eq!(s.frame().body, "Куда?");
    assert!(s.frame().warnings.is_empty());
    assert_eq!(validate_story_flow(&cs, &es, &[])[0].level, Level::Success);
    s.advance(1).unwrap();
    assert_eq!(s.frame().body, "Старая реплика в content");
    s.advance(3).unwrap();
    assert_eq!(s.frame().status, PlayStatus::Ending);
}

#[test]
fn dead_ends_dangling_and_written_finals_are_distinct() {
    let cs = [
        c(1, "scene", json!({})),
        c(2, "ending", json!({})),
        c(3, "note", json!({})),
    ];
    let es = [
        edge(1, 1, 999, "next", "Пропала"),
        edge(2, 1, 3, "arrow", "Атлас"),
        edge(3, 2, 1, "next", ""),
    ];
    let mut dead = PlaySession::new(&cs, &es, &[], 1).unwrap();
    assert_eq!(dead.frame().status, PlayStatus::DeadEnd);
    assert!(dead.frame().warnings.iter().any(|w| w.contains("#1")));
    assert!(dead.advance(1).is_err());
    let end = PlaySession::new(&cs, &es, &[], 2).unwrap().frame();
    assert_eq!(end.status, PlayStatus::Ending);
    assert!(end.choices.is_empty());
    assert!(!end.warnings.is_empty());
    assert!(validate_story_flow(&cs, &es, &[])
        .iter()
        .any(|r| r.message.contains("999")));
    assert!(PlaySession::new(&cs, &es, &[], 3).is_err());
}

#[test]
fn manual_cycles_offer_a_start_and_bound_memory_and_backtracking() {
    let cs = [
        c(2, "hub", json!({})),
        c(1, "scene", json!({})),
        c(3, "note", json!({})),
    ];
    let es = [edge(1, 1, 2, "next", ""), edge(2, 2, 1, "loop", "")];
    assert_eq!(PlaySession::starts(&cs, &es), [1, 2]);
    let mut s = PlaySession::new(&cs, &es, &[], 1).unwrap();
    for i in 0..MAX_TRANSITIONS {
        s.advance((i % 2 + 1) as i64).unwrap();
    }
    assert_eq!(s.frame().status, PlayStatus::Limit);
    assert!(s.advance(1).is_err());
    assert!(s.back());
    assert_eq!(s.frame().status, PlayStatus::Playing);
    s.restart();
    assert_eq!(s.frame().card_id, 1);
    assert!(!s.can_back());
}

#[test]
fn long_acyclic_story_can_reach_its_real_ending() {
    let end = (MAX_TRANSITIONS + 10) as i64;
    let cs: Vec<_> = (1..=end)
        .map(|id| c(id, if id == end { "ending" } else { "scene" }, json!({})))
        .collect();
    let es: Vec<_> = (1..end)
        .map(|id| edge(id, id, id + 1, "next", ""))
        .collect();
    let mut s = PlaySession::new(&cs, &es, &[], 1).unwrap();
    for id in 1..end {
        s.advance(id).unwrap();
    }
    assert_eq!(s.frame().status, PlayStatus::Ending);
}

#[test]
fn text_comparison_numeric_order_and_boolean_precedence() {
    let vars = [var("глава", "text", "вход"), var("счёт", "number", "4")];
    for (src, want) in [
        (r#"глава == "вход" и счёт >= 3"#, true),
        (r#"глава == "выход" or not счёт < 3"#, true),
        ("не (ложь или истина) и да", false),
        ("счёт меньше -7", false),
        ("счёт != 9", true),
    ] {
        let cs = [
            c(1, "condition", json!({"condition_expression":src})),
            c(2, "ending", json!({})),
            c(3, "ending", json!({})),
        ];
        let s = PlaySession::new(
            &cs,
            &[edge(10, 1, 2, "true", ""), edge(11, 1, 3, "false", "")],
            &vars,
            1,
        )
        .unwrap();
        assert_eq!(outcomes(&s), [if want { 10 } else { 11 }], "{src}");
    }
}
#[test]
fn ambiguous_conditions_unknown_variables_and_corrupt_json_report_a_reason() {
    let cs = [
        c(1, "condition", json!({"condition_expression":"flag"})),
        c(2, "ending", json!({})),
        c(3, "ending", json!({})),
    ];
    let es = [edge(1, 1, 2, "true", ""), edge(2, 1, 3, "true", "")];
    for vs in [
        vec![var("flag", "boolean", "true")],
        vec![],
        vec![var("flag", "boolean", "invalid")],
        vec![
            var("flag", "boolean", "true"),
            var("FLAG", "boolean", "false"),
        ],
    ] {
        let f = PlaySession::new(&cs, &es, &vs, 1).unwrap().frame();
        assert_eq!(f.status, PlayStatus::Blocked);
        assert!(!f.warnings.is_empty());
    }
    let missing = PlaySession::new(&cs, &es, &[var("flag", "boolean", "false")], 1)
        .unwrap()
        .frame();
    assert_eq!(missing.status, PlayStatus::DeadEnd);
    assert!(missing.warnings.iter().any(|w| w.contains("Нет»")));
    let mut malformed = c(4, "scene", json!({}));
    malformed.extra_json = "{".into();
    malformed.content = "Текст на месте".into();
    let f = PlaySession::new(&[malformed], &[], &[], 4).unwrap().frame();
    assert_eq!(f.body, "Текст на месте");
    assert!(f.warnings.iter().any(|w| w.contains("прочитать")));
}

#[test]
fn missing_declared_options_and_jump_wiring_are_visible() {
    let cs = [
        c(1, "choice", json!({"choice_options":["Остаться","Уйти"]})),
        c(2, "jump", json!({})),
        c(3, "ending", json!({})),
    ];
    let es = [edge(10, 1, 2, "choice", "Уйти"), edge(11, 2, 3, "next", "")];
    let mut s = PlaySession::new(&cs, &es, &[], 1).unwrap();
    assert!(s.frame().warnings.iter().any(|w| w.contains("Остаться")));
    s.advance(10).unwrap();
    assert_eq!(s.frame().status, PlayStatus::DeadEnd);
    assert!(s.advance(11).is_err());
    let mut es2 = es.clone();
    es2[1].connection_type = "jump".into();
    let mut s = PlaySession::new(&cs, &es2, &[], 2).unwrap();
    s.advance(11).unwrap();
    assert_eq!(s.frame().status, PlayStatus::Ending);
}

#[test]
fn opened_nw_snapshot_is_byte_identical_after_preview() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("dialogue.nw");
    let db = ProjectDatabase::open(&path).unwrap();
    let id = db.get_default_board().unwrap().unwrap().id;
    let a = db
        .create_board_card(id, "Получить ключ", "instruction", 0., 0.)
        .unwrap();
    let b = db
        .create_board_card(id, "Конец", "ending", 10., 0.)
        .unwrap();
    db.update_board_card(
        a,
        &BoardCardPatch {
            extra_json: Some(json!({"instruction_expression":"ключ = true"}).to_string()),
            ..Default::default()
        },
    )
    .unwrap();
    let e = db
        .create_board_connection(id, a, b, &ConnectionSpec::default())
        .unwrap();
    db.create_story_variable(id, "ключ", "boolean", "false", "")
        .unwrap();
    db.close().unwrap();
    let db = ProjectDatabase::open(&path).unwrap();
    let cards = db.list_board_cards(id).unwrap();
    let edges = db.list_board_connections(id).unwrap();
    let vars = db.list_story_variables(id).unwrap();
    // Opening/closing SQLite performs its own schema bookkeeping and WAL checkpoint.
    // Isolate actual preview I/O from app-level open mutations; include the WAL, too.
    let bytes = || {
        (
            std::fs::read(&path).unwrap(),
            std::fs::read(path.with_extension("nw-wal")).ok(),
        )
    };
    let before = bytes();
    let mut s = PlaySession::new(&cards, &edges, &vars, a).unwrap();
    s.advance(e).unwrap();
    s.restart();
    drop(s);
    assert_eq!(
        db.list_story_variables(id).unwrap()[0].initial_value,
        "false"
    );
    assert!(
        bytes() == before,
        "preview modified the open database or its WAL"
    );
    db.close().unwrap();
}

#[test]
fn bounds_and_unsupported_operators_block_without_hanging() {
    for expression in [
        "(".repeat(18) + "true" + &")".repeat(18),
        "!".repeat(130) + "true",
        "x".repeat(8192),
        "flag(1)".into(),
        "999e999 > 0".into(),
    ] {
        let cs = [c(
            1,
            "condition",
            json!({"condition_expression":expression}),
        )];
        let f = PlaySession::new(&cs, &[], &[], 1).unwrap().frame();
        assert_eq!(f.status, PlayStatus::Blocked);
        assert!(f.choices.is_empty() && !f.warnings.is_empty());
    }
}
