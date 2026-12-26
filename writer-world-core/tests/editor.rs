use writer_world_core::document::*;
use writer_world_core::editor::{paragraph_len, Editor, Position};

fn pos(block: usize, offset: usize) -> Position {
    Position { block, offset }
}

fn editor(html: &str) -> Editor {
    Editor::new(Document::from_html(html))
}

fn text(editor: &Editor) -> String {
    editor.document().plain_text()
}

fn paragraph(editor: &Editor, index: usize) -> &Paragraph {
    match &editor.document().blocks[index] {
        Block::Paragraph(p) => p,
        other => panic!("ожидался абзац, получено {other:?}"),
    }
}

fn select(editor: &mut Editor, from: Position, to: Position) {
    editor.set_cursor(from, false);
    editor.set_cursor(to, true);
}

#[test]
fn typing_is_coalesced_into_one_undo_step() {
    let mut ed = Editor::new(Document::empty());
    ed.insert_text("При");
    ed.insert_text("вет");
    assert_eq!(text(&ed), "Привет");
    assert_eq!(ed.cursor(), pos(0, 6));
    assert!(ed.undo());
    assert_eq!(text(&ed), "");
    assert!(!ed.undo());
    assert!(ed.redo());
    assert_eq!(text(&ed), "Привет");
    assert_eq!(ed.cursor(), pos(0, 6));
}

#[test]
fn enter_splits_the_paragraph_and_backspace_merges_it_back() {
    let mut ed = editor("<p>Привет мир</p>");
    ed.set_cursor(pos(0, 7), false);
    ed.split_paragraph();
    assert_eq!(text(&ed), "Привет \nмир");
    assert_eq!(ed.cursor(), pos(1, 0));
    ed.delete_backward();
    assert_eq!(text(&ed), "Привет мир");
    assert_eq!(ed.cursor(), pos(0, 7));
    assert_eq!(ed.document().blocks.len(), 1);
}

#[test]
fn undo_reverts_a_paragraph_split() {
    let mut ed = editor("<p>Привет мир</p>");
    ed.set_cursor(pos(0, 7), false);
    ed.split_paragraph();
    assert!(ed.undo());
    assert_eq!(text(&ed), "Привет мир");
    assert_eq!(ed.cursor(), pos(0, 7));
}

#[test]
fn deleting_a_selection_across_paragraphs_merges_the_ends() {
    let mut ed = editor("<p>Один</p><p>Два</p><p>Три</p>");
    select(&mut ed, pos(0, 2), pos(2, 1));
    assert_eq!(ed.selected_text(), "ин\nДва\nТ");
    assert!(ed.delete_selection());
    assert_eq!(text(&ed), "Одри");
    assert_eq!(ed.cursor(), pos(0, 2));
    assert_eq!(ed.document().blocks.len(), 1);
}

#[test]
fn typing_replaces_the_selection() {
    let mut ed = editor("<p>Один</p><p>Два</p>");
    select(&mut ed, pos(1, 0), pos(1, 3));
    ed.insert_text("X");
    assert_eq!(text(&ed), "Один\nX");
    assert_eq!(ed.cursor(), pos(1, 1));
}

#[test]
fn pasted_text_with_newlines_makes_paragraphs() {
    let mut ed = Editor::new(Document::empty());
    ed.insert_text("а\r\nб\nв");
    assert_eq!(text(&ed), "а\nб\nв");
    assert_eq!(ed.document().blocks.len(), 3);
    assert_eq!(ed.cursor(), pos(2, 1));
}

#[test]
fn bold_toggles_on_a_selection_and_back() {
    let mut ed = editor("<p>Привет мир</p>");
    select(&mut ed, pos(0, 0), pos(0, 6));
    assert!(!ed.is_bold());
    ed.toggle_bold();
    assert!(ed.is_bold());
    let runs: Vec<(String, bool)> = paragraph(&ed, 0)
        .inlines
        .iter()
        .map(|i| match i {
            Inline::Text { text, style } => (text.clone(), style.bold),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(runs, vec![("Привет".to_string(), true), (" мир".to_string(), false)]);
    ed.toggle_bold();
    assert_eq!(paragraph(&ed, 0).inlines.len(), 1);
    assert!(ed.undo());
    assert!(ed.is_bold());
}

#[test]
fn typing_style_applies_to_the_next_characters() {
    let mut ed = Editor::new(Document::empty());
    ed.toggle_bold();
    ed.insert_text("a");
    ed.insert_text("b");
    ed.toggle_bold();
    ed.insert_text("c");
    let runs: Vec<(String, bool)> = paragraph(&ed, 0)
        .inlines
        .iter()
        .map(|i| match i {
            Inline::Text { text, style } => (text.clone(), style.bold),
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(runs, vec![("ab".to_string(), true), ("c".to_string(), false)]);
}

#[test]
fn font_size_and_color_apply_to_the_selection() {
    let mut ed = editor("<p>Привет</p>");
    select(&mut ed, pos(0, 0), pos(0, 3));
    ed.set_font_size(200.0);
    ed.set_color(Some("#ff0000"));
    match &paragraph(&ed, 0).inlines[0] {
        Inline::Text { text, style } => {
            assert_eq!(text, "При");
            assert_eq!(style.font_size_pt, Some(96.0));
            assert_eq!(style.color.as_deref(), Some("#ff0000"));
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn lists_toggle_and_enter_on_an_empty_item_leaves_the_list() {
    let mut ed = editor("<p>Один</p><p>Два</p>");
    select(&mut ed, pos(0, 0), pos(1, 2));
    ed.toggle_list(ListKind::Decimal);
    for block in 0..2 {
        assert_eq!(paragraph(&ed, block).list, Some(ListInfo { kind: ListKind::Decimal, level: 1 }));
    }
    ed.toggle_list(ListKind::Decimal);
    for block in 0..2 {
        assert_eq!(paragraph(&ed, block).list, None);
    }

    let mut empty = Editor::new(Document::empty());
    empty.toggle_list(ListKind::Disc);
    assert!(paragraph(&empty, 0).list.is_some());
    empty.split_paragraph();
    assert_eq!(empty.document().blocks.len(), 1);
    assert_eq!(paragraph(&empty, 0).list, None);
}

#[test]
fn list_level_can_be_changed() {
    let mut ed = editor("<ul><li>A</li></ul>");
    ed.change_list_level(1);
    assert_eq!(paragraph(&ed, 0).list.map(|l| l.level), Some(2));
    ed.change_list_level(-5);
    assert_eq!(paragraph(&ed, 0).list.map(|l| l.level), Some(1));
}

#[test]
fn page_break_starts_a_new_page_at_the_cursor() {
    let mut ed = editor("<p>Первая страница вторая</p>");
    ed.set_cursor(pos(0, 16), false);
    ed.insert_page_break();
    assert_eq!(text(&ed), "Первая страница \nвторая");
    assert!(!paragraph(&ed, 0).style.page_break_before);
    assert!(paragraph(&ed, 1).style.page_break_before);
    assert_eq!(ed.document().manual_page_break_count(), 1);
    // Backspace в начале абзаца сначала убирает разрыв страницы.
    ed.set_cursor(pos(1, 0), false);
    ed.delete_backward();
    assert!(!paragraph(&ed, 1).style.page_break_before);
    assert_eq!(ed.document().blocks.len(), 2);
}

#[test]
fn table_is_inserted_after_the_current_paragraph() {
    let mut ed = Editor::new(Document::empty());
    ed.insert_table(2, 3);
    let blocks = &ed.document().blocks;
    assert_eq!(blocks.len(), 3);
    match &blocks[1] {
        Block::Table(table) => {
            assert_eq!(table.rows.len(), 2);
            assert_eq!(table.rows[0].len(), 3);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(ed.cursor(), pos(2, 0));
    ed.insert_text("после таблицы");
    assert_eq!(paragraph(&ed, 2).plain_text(), "после таблицы");
}

#[test]
fn word_movement_skips_whole_words() {
    let mut ed = editor("<p>alpha beta gamma</p>");
    ed.move_to_paragraph_end(false);
    assert_eq!(ed.cursor(), pos(0, 16));
    ed.move_word_left(false);
    assert_eq!(ed.cursor(), pos(0, 11));
    ed.move_word_left(false);
    assert_eq!(ed.cursor(), pos(0, 6));
    ed.move_word_left(false);
    assert_eq!(ed.cursor(), pos(0, 0));
    ed.move_word_right(false);
    assert_eq!(ed.cursor(), pos(0, 6));
    ed.move_word_right(false);
    assert_eq!(ed.cursor(), pos(0, 11));
}

#[test]
fn arrow_keys_cross_paragraph_boundaries_and_collapse_selection() {
    let mut ed = editor("<p>ab</p><p>cd</p>");
    ed.set_cursor(pos(0, 2), false);
    ed.move_right(false);
    assert_eq!(ed.cursor(), pos(1, 0));
    ed.move_left(false);
    assert_eq!(ed.cursor(), pos(0, 2));
    select(&mut ed, pos(0, 0), pos(0, 2));
    ed.move_left(false);
    assert_eq!(ed.cursor(), pos(0, 0));
    assert!(ed.selection_range().is_none());
}

#[test]
fn select_all_covers_every_paragraph() {
    let mut ed = editor("<p>а</p><p>б</p>");
    ed.select_all();
    assert_eq!(ed.selected_text(), "а\nб");
}

#[test]
fn links_apply_to_selection_but_typing_after_them_is_plain() {
    let mut ed = editor("<p>Глава</p>");
    select(&mut ed, pos(0, 0), pos(0, 5));
    ed.insert_link("writerworld-page://3", "");
    match &paragraph(&ed, 0).inlines[0] {
        Inline::Text { style, .. } => assert_eq!(style.link.as_deref(), Some("writerworld-page://3")),
        other => panic!("{other:?}"),
    }
    ed.move_to_paragraph_end(false);
    ed.insert_text("!");
    match paragraph(&ed, 0).inlines.last().unwrap() {
        Inline::Text { text, style } => {
            assert_eq!(text, "!");
            assert_eq!(style.link, None);
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn images_and_line_breaks_count_as_one_position_each() {
    let mut ed = Editor::new(Document::empty());
    ed.insert_text("ab");
    ed.insert_image("assets/a.png", Some(100.0), Some(50.0));
    ed.insert_line_break();
    assert_eq!(paragraph_len(paragraph(&ed, 0)), 4);
    assert_eq!(ed.cursor(), pos(0, 4));
}

#[test]
fn quote_formatting_round_trips() {
    let mut ed = editor("<p>Цитата</p>");
    ed.set_quote(true);
    assert_eq!(paragraph(&ed, 0).style.margin_left, Some(24.0));
    assert_eq!(paragraph(&ed, 0).style.background.as_deref(), Some("#f0f0f0"));
    ed.set_quote(false);
    assert_eq!(paragraph(&ed, 0).style.background, None);
}

#[test]
fn edited_document_survives_html_round_trip() {
    let mut ed = editor("<p>Один</p>");
    ed.move_to_paragraph_end(false);
    ed.split_paragraph();
    ed.insert_text("Два");
    ed.set_alignment(Align::Center);
    let doc = ed.into_document();
    assert_eq!(Document::from_html(&doc.to_html()), doc);
}

#[test]
fn cursor_color_reflects_pending_typing_color_without_rewriting_existing_text() {
    use writer_world_core::{document::Document, editor::{Editor, Position}};
    let mut editor = Editor::new(Document::from_html("<p>Plain</p>"));
    let old_text = editor.document().to_html();
    assert_eq!(editor.cursor_color(), None);
    editor.set_color(Some("#e53935"));
    assert_eq!(editor.cursor_color().as_deref(), Some("#e53935"));
    assert_eq!(editor.document().to_html(), old_text);
    editor.set_color(None);
    assert_eq!(editor.cursor_color(), None);
    editor.set_color(Some("#e53935"));
    editor.insert_text("A");
    assert!(editor.document().to_html().contains("#e53935"));
    editor.set_cursor(Position { block: 0, offset: 4 }, false);
    assert_eq!(editor.cursor_color(), None);
}

#[test]
fn document_revision_tracks_mutations_and_replacement_but_not_cursor_or_pending_style() {
    let mut ed = editor("<p>АБВ</p><p>ГД</p>");
    let initial = ed.document_revision();
    let instance = ed.document_instance();
    ed.set_cursor(pos(0, 1), false);
    ed.move_right(true);
    ed.move_left(false);
    ed.toggle_bold(); // No selection: only the pending typing style changes.
    assert_eq!(ed.document_revision(), initial);
    assert!(!ed.undo());
    assert_eq!(ed.document_revision(), initial);

    ed.insert_text("X");
    let typed = ed.document_revision();
    assert_ne!(typed, initial);
    ed.insert_text("Y"); // Coalesced typing still invalidates the layout on each edit.
    let coalesced = ed.document_revision();
    assert_ne!(coalesced, typed);
    assert!(ed.undo());
    let undone = ed.document_revision();
    assert_ne!(undone, coalesced);
    assert!(ed.redo());
    assert_ne!(ed.document_revision(), undone);

    ed.set_cursor(pos(0, 0), false);
    ed.set_cursor(pos(0, 2), true);
    let before_format = ed.document_revision();
    ed.set_font_size(24.0);
    assert_ne!(ed.document_revision(), before_format);
    ed.move_to_document_end(false);
    ed.insert_link("https://example.com", "Ссылка");
    let before_color = ed.document_revision();
    ed.color_last_link(6, "#123456");
    assert_ne!(ed.document_revision(), before_color);
    assert_eq!(ed.document_instance(), instance);
    let replacement = Editor::new(ed.document().clone());
    assert_ne!(ed.document_revision(), replacement.document_revision());
    assert_ne!(instance, replacement.document_instance());
}
