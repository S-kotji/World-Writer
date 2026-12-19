use writer_world_core::document::{Block, Document, ListKind};
use writer_world_core::editor::{CaretAffinity, Editor};
use writer_world_core::layout::{DocumentLayout, FixedMeasurer, LayoutConfig, PlacedItem};
use writer_world_core::models::{PageKind, PagePatch};
use writer_world_core::storage::ProjectDatabase;

const MEASURE: FixedMeasurer = FixedMeasurer {
    default_size_pt: 12.0, advance_em: 0.5, line_height_em: 1.2,
};

fn narrow_layout(doc: &Document, width: f32, height: f32) -> DocumentLayout {
    DocumentLayout::compute(doc, LayoutConfig {
        page_width: width, page_height: height, margin: 20.0, ..Default::default()
    }, &MEASURE)
}

#[test]
fn shared_offset_retains_its_line_across_a_page_break_without_losing_a_letter() {
    let source = "Ж".repeat(90);
    let doc = Document::from_html(&format!("<p>{source}</p>"));
    let layout = narrow_layout(&doc, 208.0, 60.0);
    let PlacedItem::Lines { lines: first, .. } = &layout.pages[0].items[0] else { panic!("first line") };
    let PlacedItem::Lines { lines: second, .. } = &layout.pages[1].items[0] else { panic!("next line") };
    let left = &first[0];
    let right = &second[0];

    let end = layout.visual_position_at(&doc, &MEASURE, 0, left.x + left.width + 3.0, left.y + 1.0).unwrap();
    let start = layout.visual_position_at(&doc, &MEASURE, 1, right.x + 0.1, right.y + 1.0).unwrap();
    assert_eq!(end.position, start.position);
    assert_eq!(end.position.offset, left.end);
    assert_eq!((end.affinity, start.affinity), (CaretAffinity::Upstream, CaretAffinity::Downstream));
    assert_eq!(layout.visual_caret(&doc, &MEASURE, end).unwrap().page, 0);
    assert_eq!(layout.visual_caret(&doc, &MEASURE, start).unwrap().page, 1);
    assert_eq!(layout.visual_line_bounds(end).unwrap().1, end);
    assert_eq!(layout.visual_line_bounds(start).unwrap().0, start);

    let (down, x) = layout.visual_vertical_move(&doc, &MEASURE, end, 1, None).unwrap();
    assert_eq!(down.position.offset, right.end);
    let (up, _) = layout.visual_vertical_move(&doc, &MEASURE, down, -1, Some(x)).unwrap();
    assert_eq!(up, end);

    let mut editor = Editor::new(doc);
    editor.set_visual_cursor(end, false);
    editor.insert_text("ы");
    assert_eq!(editor.document().plain_text().chars().position(|c| c == 'ы'), Some(end.position.offset));
    assert!(editor.undo());
    assert_eq!(editor.visual_cursor(), end);
    assert_eq!(editor.document().plain_text(), source);
    assert!(editor.redo());
    assert_eq!(editor.document().plain_text().chars().position(|c| c == 'ы'), Some(end.position.offset));
}

#[test]
fn soft_wrap_and_hit_testing_keep_combining_cyrillic_together() {
    let doc = Document::from_html("<p>Же\u{301}Же\u{301}</p>");
    let layout = narrow_layout(&doc, 56.0, 230.0);
    let PlacedItem::Lines { lines, .. } = &layout.pages[0].items[0] else { panic!("lines") };
    assert_eq!((lines[0].start, lines[0].end), (0, 1));
    let cluster = &lines[1];
    assert_eq!((cluster.start, cluster.end), (1, 3));
    let hit = |x: f32| layout.visual_position_at(&doc, &MEASURE, 0, cluster.x + x, cluster.y + 1.0).unwrap();
    assert_eq!(hit(cluster.width * 0.4).position.offset, 1);
    assert_eq!(hit(cluster.width * 0.6).position.offset, 3);
    let cursor = hit(cluster.width * 0.6);
    let mut editor = Editor::new(doc);
    editor.set_visual_cursor(cursor, false);
    editor.insert_text("!");
    assert_eq!(editor.document().plain_text(), "Же\u{301}!Же\u{301}");
}

#[test]
fn end_does_not_consume_the_hard_break_or_wrap_whitespace() {
    let doc = Document::from_html("<p>ЖЖЖ абв<br>следующая</p>");
    let layout = narrow_layout(&doc, 80.0, 230.0);
    let PlacedItem::Lines { lines, .. } = &layout.pages[0].items[0] else { panic!("lines") };
    for (line, expected) in [(&lines[0], 3), (&lines[1], 7)] {
        let end = layout.visual_position_at(&doc, &MEASURE, 0, 200.0, line.y + 1.0).unwrap();
        assert_eq!(end.position.offset, expected);
        assert_eq!(end.affinity, CaretAffinity::Downstream);
        assert_eq!(layout.visual_caret(&doc, &MEASURE, end).unwrap().y, line.y);
        assert_eq!(layout.visual_line_bounds(end).unwrap().1, end);
    }
}

#[test]
fn wrapped_table_cell_keeps_both_visible_sides_and_restores_them_on_undo() {
    let doc = Document::from_html(&format!("<table><tr><td><p>{}</p></td></tr><tr><td>ряд 2</td></tr></table><p></p>", "Ж".repeat(90)));
    let layout = narrow_layout(&doc, 208.0, 530.0);
    let PlacedItem::Table { rows, .. } = &layout.pages[0].items[0] else { panic!("table") };
    let c = &rows[0].cells[0];
    let a = &c.blocks[0].lines[0];
    let b = &c.blocks[0].lines[1];
    let click = |x, y| layout.visual_cell_at(&doc, &MEASURE, 0, x, y).unwrap();
    let end = click((a.x + a.width + 1.0).min(c.x + c.width - 1.0), a.y + 1.0);
    let start = click(b.x + 0.1, b.y + 1.0);
    assert_eq!(end.position, start.position);
    assert_eq!(end.affinity, CaretAffinity::Upstream);
    assert_eq!((layout.visual_cell_caret(&doc, &MEASURE, end).unwrap().y,
                layout.visual_cell_caret(&doc, &MEASURE, start).unwrap().y), (a.y, b.y));
    assert_eq!(click(a.x + 0.1, c.y + 0.1).position.offset, 0);
    assert_eq!(layout.visual_cell_line_bounds(end).unwrap().1, end);
    assert_eq!(layout.visual_cell_line_bounds(start).unwrap().0, start);
    let (down, x) = layout.visual_cell_vertical_move(&doc, &MEASURE, end, 1, None).unwrap();
    assert_eq!(down.position.offset, b.end);
    assert_eq!(layout.visual_cell_vertical_move(&doc, &MEASURE, down, -1, Some(x)).unwrap().0, end);

    let mut editor = Editor::new(doc);
    editor.enter_visual_cell(end);
    editor.insert_text("ы");
    assert!(editor.document().plain_text().chars().nth(end.position.offset).is_some_and(|c| c == 'ы'));
    assert!(editor.undo());
    assert_eq!(editor.visual_cell(), Some(end));
    assert!(!editor.document().plain_text().contains('ы'));
    assert!(editor.redo());
    assert!(editor.document().plain_text().contains('ы'));
}

#[test]
fn headings_in_lists_survive_reopening_the_same_nw_and_legacy_lists_stay_lists() {
    let fixture = "<ol type=\"A\"><li>Глава Ё</li><li>Старый пункт</li></ol><ul><li data-ww-heading=\"7\">Ряд</li></ul>";
    let mut editor = Editor::new(Document::from_html(fixture));
    editor.set_heading(Some(2));
    let html = editor.document().to_html();
    assert_eq!(html.matches("data-ww-heading").count(), 1);
    assert!(html.contains("<li data-ww-heading=\"2\""));
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("QA заголовок списка.nw");
    let db = ProjectDatabase::open(&path).unwrap();
    let id = db.create_page("QA", PageKind::Page, None).unwrap();
    db.update_page(id, &PagePatch { content: Some(html.clone()), ..Default::default() }).unwrap();
    drop(db);
    let reopened = ProjectDatabase::open(path).unwrap().get_page(id).unwrap().unwrap();
    let doc = Document::from_html(&reopened.content);
    let Block::Paragraph(heading) = &doc.blocks[0] else { panic!("heading") };
    let Block::Paragraph(legacy) = &doc.blocks[1] else { panic!("legacy list") };
    let Block::Paragraph(invalid) = &doc.blocks[2] else { panic!("invalid attribute") };
    assert_eq!(heading.heading, Some(2));
    assert_eq!(heading.list.unwrap().kind, ListKind::UpperAlpha);
    assert_eq!(heading.plain_text(), "Глава Ё");
    assert_eq!(legacy.heading, None);
    assert_eq!(legacy.list, heading.list);
    assert_eq!(invalid.heading, None);
    assert_eq!(invalid.list.unwrap().kind, ListKind::Disc);
    assert_eq!(doc.to_html(), html);
}
