//! The cached wrapping path must produce exactly the same geometry as the full reference layout.
use std::{cell::Cell, rc::Rc};
use writer_world_core::{document::{Block, CharStyle, Document, Paragraph}, editor::{Editor, Position}, layout::*};

#[derive(Clone)]
struct CountingMeasurer {
    fixed: FixedMeasurer,
    width_calls: Rc<Cell<usize>>,
    height_calls: Rc<Cell<usize>>,
}
impl CountingMeasurer {
    fn new(fixed: FixedMeasurer) -> Self {
        Self { fixed, width_calls: Rc::new(Cell::new(0)), height_calls: Rc::new(Cell::new(0)) }
    }
    fn reset(&self) { self.width_calls.set(0); self.height_calls.set(0); }
}
impl TextMeasurer for CountingMeasurer {
    fn text_width(&self, text: &str, style: &CharStyle) -> f32 {
        self.width_calls.set(self.width_calls.get() + 1);
        self.fixed.text_width(text, style)
    }
    fn line_height(&self, style: &CharStyle) -> f32 {
        self.height_calls.set(self.height_calls.get() + 1);
        self.fixed.line_height(style)
    }
}
fn pos(block: usize, offset: usize) -> Position { Position { block, offset } }
fn cache_match<M: TextMeasurer>(cache: &mut ParagraphLayoutCache<M>, doc: &Document, cfg: LayoutConfig, m: &dyn TextMeasurer) -> DocumentLayout {
    let cached = cache.compute(doc, cfg);
    let full = DocumentLayout::compute(doc, cfg, m);
    assert_eq!(cached, full);
    cached
}

#[test]
fn localized_edits_remeasure_only_changed_paragraph_and_shift_cached_suffix() {
    let html = (0..1000).map(|i| format!("<p>Запись {i}: {}</p>", "слово ".repeat(30))).collect::<String>();
    let mut ed = Editor::new(Document::from_html(&html));
    let m = CountingMeasurer::new(FixedMeasurer::default());
    let mut cache = ParagraphLayoutCache::new(m.clone());
    let cfg = LayoutConfig::default();
    let initial = cache.compute(ed.document(), cfg);
    let initial_width_calls = m.width_calls.get();
    assert_eq!(cache.stats().misses, 1000);
    assert_eq!(initial, DocumentLayout::compute(ed.document(), cfg, &m.fixed));
    assert!(initial_width_calls > 60_000);
    for index in [0, 500, 999] {
        ed.set_cursor(pos(index, 5), false);
        ed.insert_text("Ёж");
        m.reset();
        let cached = cache_match(&mut cache, ed.document(), cfg, &m.fixed);
        assert_eq!(cache.stats().hits, 999);
        assert_eq!(cache.stats().misses, 1);
        assert!(m.width_calls.get() < initial_width_calls / 100);
        let caret = cached.caret(ed.document(), &m.fixed, ed.cursor()).unwrap();
        assert_eq!(cached.position_at(ed.document(), &m.fixed, caret.page, caret.x, caret.y+1.0), Some(ed.cursor()));
    }
    ed.set_cursor(pos(501, 6), false);
    ed.split_paragraph();
    m.reset();
    cache_match(&mut cache, ed.document(), cfg, &m.fixed);
    assert_eq!((cache.stats().hits, cache.stats().misses), (999, 2));
    ed.delete_backward();
    cache_match(&mut cache, ed.document(), cfg, &m.fixed);
    assert_eq!((cache.stats().hits, cache.stats().misses), (999, 1));
    assert!(ed.undo());
    cache_match(&mut cache, ed.document(), cfg, &m.fixed);
    assert!(ed.redo());
    cache_match(&mut cache, ed.document(), cfg, &m.fixed);
}

#[test]
fn mixed_documents_match_full_layout_for_formats_lists_tables_images_and_page_breaks() {
    let html = format!("<p>{}</p><ol><li>Первый</li><ul><li>Внутри</li></ul><li>Второй</li></ol><p style=\"margin-left:24px; text-indent:24px; text-align:center;\"><span style=\"font-size:18pt\">Шрифт</span><br><img src=\"a.png\" width=\"100\" height=\"150\" /></p><table><tr><td><p>Ячейка</p></td><td><p>Вторая</p></td></tr><tr><td colspan=\"2\"><p>{}</p></td></tr></table><div data-ww-manual-page-break=\"1\"></div><p>Конец</p>", "слово ".repeat(200), "ячейка ".repeat(90));
    let mut ed = Editor::new(Document::from_html(&html));
    let m = FixedMeasurer::default();
    let mut cache = ParagraphLayoutCache::new(m);
    let cfg = LayoutConfig::default();
    cache_match(&mut cache, ed.document(), cfg, &m);
    ed.set_cursor(pos(0, 5), false);
    ed.set_cursor(pos(0, 30), true);
    ed.set_font_size(30.0);
    cache_match(&mut cache, ed.document(), cfg, &m);
    ed.set_alignment(writer_world_core::document::Align::Right);
    cache_match(&mut cache, ed.document(), cfg, &m);
    ed.set_cursor(pos(1, 0), false);
    ed.split_paragraph(); // creates an earlier ordered item; all following markers may change
    cache_match(&mut cache, ed.document(), cfg, &m);
    let table_block = ed.document().blocks.iter().position(|b| matches!(b, Block::Table(_))).unwrap();
    ed.enter_cell(writer_world_core::editor::CellPos { block: table_block, row: 0, col: 0, offset: 1 });
    ed.insert_text(" длинная ячейка ");
    cache_match(&mut cache, ed.document(), cfg, &m);
    ed.table_add_row();
    cache_match(&mut cache, ed.document(), cfg, &m);
    ed.table_add_column();
    cache_match(&mut cache, ed.document(), cfg, &m);
    ed.move_to_document_end(false);
    ed.insert_image("b.png", Some(640.0), Some(320.0));
    cache_match(&mut cache, ed.document(), cfg, &m);
    ed.delete_backward();
    cache_match(&mut cache, ed.document(), cfg, &m);
    ed.insert_page_break();
    cache_match(&mut cache, ed.document(), cfg, &m);
    let a5 = LayoutConfig { page_width: 559.0, page_height: 794.0, margin: 72.0, ..cfg };
    cache_match(&mut cache, ed.document(), a5, &m);
    assert_eq!(cache.stats().hits, 0);
    let changed = LayoutConfig { list_indent: 42.0, ..a5 };
    cache_match(&mut cache, ed.document(), changed, &m);
    assert_eq!(cache.stats().hits, 0);
    cache.clear();
    cache_match(&mut cache, ed.document(), changed, &m);
    assert_eq!(cache.stats().hits, 0);
    let different_m = FixedMeasurer { advance_em: 0.9, ..m };
    let mut new_cache = ParagraphLayoutCache::new(different_m);
    let different = cache_match(&mut new_cache, ed.document(), changed, &different_m);
    assert_ne!(different, DocumentLayout::compute(ed.document(), changed, &m));
}

#[test]
fn memory_budget_includes_snapshots_and_lines_and_falls_back_without_wrong_geometry() {
    let m = FixedMeasurer::default();
    let cfg = LayoutConfig::default();
    let mut doc = Document::from_html(&format!("<p>Короткий</p><p>{}</p><p>Последний</p>", "текст ".repeat(3000)));
    let budget = 4096;
    let mut cache = ParagraphLayoutCache::with_budget(m, budget);
    cache_match(&mut cache, &doc, cfg, &m);
    assert!(cache.stats().allocated_bytes <= budget);
    cache_match(&mut cache, &doc, cfg, &m);
    assert!(cache.stats().hits > 0);
    assert!(cache.stats().misses > 0, "oversized paragraph should not be retained");
    assert!(cache.stats().allocated_bytes <= budget);
    doc.blocks.insert(0, Block::Paragraph(Paragraph::with_defaults()));
    cache_match(&mut cache, &doc, cfg, &m);
    assert!(cache.stats().allocated_bytes <= budget);
    doc.blocks.extend((0..1000).map(|_| Block::Paragraph(Paragraph::with_defaults())));
    cache_match(&mut cache, &doc, cfg, &m);
    assert_eq!(cache.stats().allocated_bytes, 0, "even index storage exceeds budget");
    let mut disabled = ParagraphLayoutCache::with_budget(m, 0);
    cache_match(&mut disabled, &doc, cfg, &m);
    assert_eq!(disabled.stats().allocated_bytes, 0);
}

/// Deterministic non-uniform run metrics exercise the tag's shaped advance API
/// without requiring a window/font renderer in the core test environment.
#[derive(Clone, Copy)]
struct RunMeasurer;
impl TextMeasurer for RunMeasurer {
    fn text_width(&self, text: &str, style: &CharStyle) -> f32 {
        self.text_advances(text, style).iter().sum()
    }
    fn text_advances(&self, text: &str, style: &CharStyle) -> Vec<f32> {
        let scale = style.font_size_pt.unwrap_or(12.0) / 12.0;
        let mut previous = None;
        text.chars().map(|ch| {
            let advance = match ch {
                '\u{301}' => 0.0,
                ' ' => 4.0,
                'A' | 'Ж' => 10.0,
                'V' if previous == Some('A') => 6.0,
                'V' => 9.0,
                _ => 8.0,
            };
            previous = Some(ch);
            advance * scale
        }).collect()
    }
    fn line_height(&self, style: &CharStyle) -> f32 {
        style.font_size_pt.unwrap_or(12.0) * 1.6
    }
}

#[test]
fn cache_keeps_tag_visible_wrap_bounds_graphemes_and_visual_caret_affinity_exact() {
    use writer_world_core::editor::{CaretAffinity, VisualCaret};
    let html = format!("<p>{}</p><p>Же\u{301}Же\u{301} AV <br>следующая</p><table><tr><td><p>{}</p></td></tr></table><p>Конец</p>",
        "Ж".repeat(90), "AV Же\u{301} ".repeat(20));
    let mut ed = Editor::new(Document::from_html(&html));
    let cfg = LayoutConfig { page_width: 208.0, page_height: 220.0, margin: 20.0, ..Default::default() };
    let m = RunMeasurer;
    let mut cache = ParagraphLayoutCache::new(m);
    for step in 0..4 {
        let cached = cache_match(&mut cache, ed.document(), cfg, &m);
        let full = DocumentLayout::compute(ed.document(), cfg, &m);
        for (page, p) in cached.pages.iter().enumerate() {
            for item in &p.items {
                match item {
                    PlacedItem::Lines { block, lines } => for line in lines {
                        let Block::Paragraph(paragraph) = &ed.document().blocks[*block] else { panic!("paragraph") };
                        let offsets = line_atom_offsets(paragraph, line, &m);
                        assert_eq!(offsets.len(), line.end - line.start + 1);
                        for x in [line.x + 0.1, line.x + line.width * 0.37, line.x + line.width + 2.0] {
                            let a = cached.visual_position_at(ed.document(), &m, page, x, line.y + 1.0);
                            let b = full.visual_position_at(ed.document(), &m, page, x, line.y + 1.0);
                            assert_eq!(a,b);
                            if let Some(caret) = a {
                                assert_eq!(cached.visual_caret(ed.document(), &m, caret), full.visual_caret(ed.document(), &m, caret));
                                assert_eq!(cached.visual_line_bounds(caret), full.visual_line_bounds(caret));
                            }
                        }
                    },
                    PlacedItem::Table { rows, .. } => for row in rows {
                        for cell in &row.cells { for block in &cell.blocks { for line in &block.lines {
                            let x = line.x + line.width * 0.4;
                            let a = cached.visual_cell_at(ed.document(), &m, page, x, line.y + 1.);
                            let b = full.visual_cell_at(ed.document(), &m, page, x, line.y + 1.);
                            assert_eq!(a,b);
                            if let Some(caret) = a {
                                assert_eq!(cached.visual_cell_caret(ed.document(), &m, caret), full.visual_cell_caret(ed.document(), &m, caret));
                                assert_eq!(cached.visual_cell_line_bounds(caret), full.visual_cell_line_bounds(caret));
                            }
                        } } }
                    },
                }
            }
        }
        match step {
            0 => ed.set_visual_cursor(VisualCaret { position: pos(0, 10), affinity: CaretAffinity::Upstream }, false),
            1 => ed.insert_text("Ё"),
            2 => { assert!(ed.undo()); },
            _ => {}
        }
    }
}

#[test]
fn cache_never_reuses_paragraph_after_signed_zero_metadata_changes() {
    let mut doc = Document::from_html("<p>Текст</p>");
    let Block::Paragraph(p) = &mut doc.blocks[0] else { panic!("paragraph") };
    p.style.margin_top = Some(-0.0);
    let mut cache = ParagraphLayoutCache::new(FixedMeasurer::default());
    let cfg = LayoutConfig::default();
    let m = FixedMeasurer::default();
    cache_match(&mut cache, &doc, cfg, &m);
    let Block::Paragraph(p) = &mut doc.blocks[0] else { panic!("paragraph") };
    p.style.margin_top = Some(0.0);
    cache_match(&mut cache, &doc, cfg, &m);
    assert_eq!((cache.stats().hits, cache.stats().misses), (0, 1));
}
