use writer_world_core::document::*;

const QT_SAMPLE: &str = r#"<!DOCTYPE HTML PUBLIC "-//W3C//DTD HTML 4.0//EN" "http://www.w3.org/TR/REC-html40/strict.dtd">
<html><head><meta name="qrichtext" content="1" /><meta charset="utf-8" /><style type="text/css">
p, li { white-space: pre-wrap; }
hr { height: 1px; border-width: 0; }
</style></head><body style=" font-family:'Arial'; font-size:12pt; font-weight:400; font-style:normal;">
<p style=" margin-top:0px; margin-bottom:5px; margin-left:0px; margin-right:0px; -qt-block-indent:0; text-indent:24px;">Обычный <span style=" font-weight:700;">жирный</span> и <span style=" font-style:italic;">курсив</span> &amp; &lt;тег&gt;.</p>
<p align="center" style=" margin-top:0px; margin-bottom:5px; margin-left:0px; margin-right:0px; -qt-block-indent:0; text-indent:24px;"><span style=" font-family:'Times New Roman'; font-size:16pt; color:#3975b7; text-decoration: underline;">Центр</span></p>
<p style="-qt-paragraph-type:empty; margin-top:0px; margin-bottom:5px; margin-left:0px; margin-right:0px; -qt-block-indent:0; text-indent:24px;"><br /></p>
<p style=" margin-top:0px; margin-bottom:5px; margin-left:0px; margin-right:0px; -qt-block-indent:0; text-indent:24px;">Ссылка: <a href="writerworld-page://3"><span style=" text-decoration: underline; color:#3975b7;">Глава</span></a></p>
<ul style="margin-top: 0px; margin-bottom: 0px; margin-left: 0px; margin-right: 0px; -qt-list-indent: 1;"><li style=" margin-top:12px; margin-bottom:0px; margin-left:0px; margin-right:0px; -qt-block-indent:0; text-indent:0px;">Один</li>
<li style=" margin-top:0px; margin-bottom:0px; margin-left:0px; margin-right:0px; -qt-block-indent:0; text-indent:0px;">Два</li></ul>
<table border="1" style=" margin-top:10px; margin-bottom:10px; margin-left:0px; margin-right:0px;" cellspacing="2" cellpadding="0">
<tr>
<td style=" vertical-align:top;"><p style=" margin-top:0px; margin-bottom:5px; margin-left:0px; margin-right:0px; -qt-block-indent:0; text-indent:24px;">A</p></td>
<td style=" vertical-align:top;"><p style=" margin-top:0px; margin-bottom:5px; margin-left:0px; margin-right:0px; -qt-block-indent:0; text-indent:24px;"> </p></td></tr></table>
<p style=" margin-top:0px; margin-bottom:5px; margin-left:0px; margin-right:0px; -qt-block-indent:0; text-indent:24px; page-break-before:always;"> </p>
<div data-ww-manual-page-break="1"></div>
</body></html>"#;

fn paragraph(doc: &Document, index: usize) -> &Paragraph {
    match &doc.blocks[index] {
        Block::Paragraph(p) => p,
        other => panic!("ожидался абзац, получено {other:?}"),
    }
}

fn run(text: &str, bold: bool, italic: bool) -> (String, bool, bool) {
    (text.to_string(), bold, italic)
}

fn runs(p: &Paragraph) -> Vec<(String, bool, bool)> {
    p.inlines
        .iter()
        .map(|inline| match inline {
            Inline::Text { text, style } => (text.clone(), style.bold, style.italic),
            other => panic!("ожидался текст, получено {other:?}"),
        })
        .collect()
}

#[test]
fn qt_document_is_parsed_into_blocks() {
    let doc = Document::from_html(QT_SAMPLE);
    assert_eq!(doc.blocks.len(), 9);
    assert_eq!((doc.default_font_family.as_str(), doc.default_font_size_pt), ("Arial", 12.0));

    let first = paragraph(&doc, 0);
    // В исходном Qt HTML явно указано 24px, хотя новые абзацы теперь создаются без красной строки.
    assert_eq!(first.style, ParagraphStyle {
        text_indent: Some(24.0),
        ..Paragraph::with_defaults().style
    });
    assert_eq!(
        runs(first),
        vec![
            run("Обычный ", false, false),
            run("жирный", true, false),
            run(" и ", false, false),
            run("курсив", false, true),
            run(" & <тег>.", false, false),
        ]
    );

    let centered = paragraph(&doc, 1);
    assert_eq!(centered.style.align, Some(Align::Center));
    match &centered.inlines[0] {
        Inline::Text { text, style } => {
            assert_eq!(text, "Центр");
            assert_eq!(style.font_family.as_deref(), Some("Times New Roman"));
            assert_eq!(style.font_size_pt, Some(16.0));
            assert_eq!(style.color.as_deref(), Some("#3975b7"));
            assert!(style.underline);
        }
        other => panic!("{other:?}"),
    }

    assert!(paragraph(&doc, 2).inlines.is_empty());
}


#[test]
fn imported_explicit_text_indent_and_absent_indent_survive_html_round_trip() {
    let doc = Document::from_html(r#"<p style="text-indent:24px;">Старый</p><p style="text-indent:0px;">Нулевой</p><p>Не задан</p>"#);
    let expected = [Some(24.0), Some(0.0), None];
    let indent_values = |doc: &Document| (0..3).map(|i| paragraph(doc, i).style.text_indent).collect::<Vec<_>>();
    assert_eq!(indent_values(&doc), expected);
    let html = doc.to_html();
    assert_eq!(html.matches("text-indent:24px;").count(), 1);
    assert_eq!(html.matches("text-indent:0px;").count(), 1);
    assert_eq!(html.matches("text-indent:").count(), 2);
    let restored = Document::from_html(&html);
    assert_eq!(indent_values(&restored), expected);
    assert_eq!(restored, doc);
    let new_doc = Document::empty();
    assert_eq!(paragraph(&new_doc, 0).style.text_indent, Some(0.0));
    assert_eq!(paragraph(&Document::from_html(&new_doc.to_html()), 0).style.text_indent, Some(0.0));
}

#[test]
fn links_lists_tables_and_page_breaks_are_recognised() {
    let doc = Document::from_html(QT_SAMPLE);

    match &paragraph(&doc, 3).inlines[1] {
        Inline::Text { text, style } => {
            assert_eq!(text, "Глава");
            assert_eq!(style.link.as_deref(), Some("writerworld-page://3"));
        }
        other => panic!("{other:?}"),
    }

    for index in [4, 5] {
        assert_eq!(
            paragraph(&doc, index).list,
            Some(ListInfo { kind: ListKind::Disc, level: 1 })
        );
    }
    assert_eq!(paragraph(&doc, 4).plain_text(), "Один");

    match &doc.blocks[6] {
        Block::Table(table) => {
            assert_eq!(table.rows.len(), 1);
            assert_eq!(table.rows[0].len(), 2);
            assert!(table.attrs.iter().any(|(k, v)| k == "border" && v == "1"));
            match &table.rows[0][0].blocks[0] {
                Block::Paragraph(p) => assert_eq!(p.plain_text(), "A"),
                other => panic!("{other:?}"),
            }
            match &table.rows[0][1].blocks[0] {
                Block::Paragraph(p) => assert_eq!(p.plain_text(), " "),
                other => panic!("{other:?}"),
            }
        }
        other => panic!("{other:?}"),
    }

    assert!(paragraph(&doc, 7).style.page_break_before);
    assert_eq!(doc.blocks[8], Block::PageBreak);
    assert_eq!(doc.manual_page_break_count(), 2);
}

#[test]
fn qt_document_survives_a_write_and_read_cycle() {
    let doc = Document::from_html(QT_SAMPLE);
    let again = Document::from_html(&doc.to_html());
    assert_eq!(again, doc);
}

#[test]
fn written_html_uses_markers_the_python_editor_understands() {
    let html = Document::from_html(QT_SAMPLE).to_html();
    assert!(html.contains("qrichtext"));
    assert!(html.contains("data-ww-manual-page-break=\"1\""));
    assert!(html.contains("font-weight:700;"));
    assert!(html.contains("href=\"writerworld-page://3\""));
    assert!(html.contains("page-break-before:always;"));
}

#[test]
fn legacy_div_html_becomes_paragraphs_and_page_breaks() {
    let doc = Document::from_html(
        "<div>Привет, <b>мир</b></div><div><br></div>\
         <div data-ww-manual-page-break=\"1\"></div><p>Конец</p>",
    );
    assert_eq!(doc.blocks.len(), 4);
    assert_eq!(runs(paragraph(&doc, 0)), vec![run("Привет, ", false, false), run("мир", true, false)]);
    assert!(paragraph(&doc, 1).inlines.is_empty());
    assert_eq!(doc.blocks[2], Block::PageBreak);
    assert_eq!(paragraph(&doc, 3).plain_text(), "Конец");
}

#[test]
fn bold_is_read_from_tags_and_font_weight() {
    let doc = Document::from_html(
        "<p><strong>x</strong> <span style=\"font-weight:600\">y</span> <span style=\"font-weight:400\">z</span></p>",
    );
    assert_eq!(
        runs(paragraph(&doc, 0)),
        vec![run("x", true, false), run(" ", false, false), run("y", true, false), run(" z", false, false)]
    );
}

#[test]
fn empty_source_gives_one_empty_paragraph() {
    for source in ["", "   ", "<html><head></head><body></body></html>"] {
        let doc = Document::from_html(source);
        assert_eq!(doc.blocks.len(), 1, "источник: {source:?}");
        assert!(paragraph(&doc, 0).inlines.is_empty());
    }
}

#[test]
fn nested_lists_keep_levels_and_survive_a_round_trip() {
    let doc = Document::from_html("<ul><li>A</li><ul><li>B</li></ul><li>C</li></ul>");
    let levels: Vec<u8> = doc
        .blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => p.list.expect("элемент списка").level,
            other => panic!("{other:?}"),
        })
        .collect();
    assert_eq!(levels, vec![1, 2, 1]);
    assert_eq!(Document::from_html(&doc.to_html()), doc);
}

#[test]
fn list_marker_styles_are_read_from_type_and_css() {
    let ordered = Document::from_html("<ol type=\"a\"><li>x</li></ol>");
    assert_eq!(paragraph(&ordered, 0).list.map(|l| l.kind), Some(ListKind::LowerAlpha));
    let square = Document::from_html("<ul style=\"list-style-type: square\"><li>x</li></ul>");
    assert_eq!(paragraph(&square, 0).list.map(|l| l.kind), Some(ListKind::Square));
    let decimal = Document::from_html("<ol><li>x</li></ol>");
    assert_eq!(paragraph(&decimal, 0).list.map(|l| l.kind), Some(ListKind::Decimal));
    assert_eq!(Document::from_html(&ordered.to_html()), ordered);
    assert_eq!(Document::from_html(&square.to_html()), square);
}

#[test]
fn headings_and_images_round_trip() {
    let doc = Document::from_html(
        "<h2>Заголовок</h2><p><img src=\"file:///C:/a/b.png\" width=\"300\" height=\"200\" /></p>",
    );
    assert_eq!(paragraph(&doc, 0).heading, Some(2));
    assert_eq!(
        paragraph(&doc, 1).inlines,
        vec![Inline::Image { src: "file:///C:/a/b.png".into(), width: Some(300.0), height: Some(200.0) }]
    );
    assert_eq!(Document::from_html(&doc.to_html()), doc);
}

#[test]
fn special_characters_survive_a_round_trip() {
    let mut p = Paragraph::with_defaults();
    p.inlines.push(Inline::Text {
        text: "a < b && \"c\" > d\u{a0}e".into(),
        style: CharStyle::default(),
    });
    let doc = Document { blocks: vec![Block::Paragraph(p)], ..Document::default() };
    assert_eq!(Document::from_html(&doc.to_html()), doc);
}

#[test]
fn plain_text_preview_and_counts() {
    let doc = Document::from_html("<p>Раз   два</p><p>три</p>");
    assert_eq!(doc.plain_text(), "Раз два\nтри");
    assert_eq!(doc.word_count(), 3);
    assert_eq!(doc.preview_text(480), "Раз два три");
    assert_eq!(doc.preview_text(5), "Раз…");

    let sample = Document::from_html(QT_SAMPLE);
    assert_eq!(sample.plain_text().lines().next(), Some("Обычный жирный и курсив & <тег>."));
}
