//! Text metrics shared with the manuscript canvas.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use iced::advanced::graphics::text::Paragraph;
use iced::advanced::text::{LineHeight, Paragraph as _, Shaping, Text, Wrapping};
use iced::{alignment, Font, Pixels, Size};
use writer_world_core::document::{CharStyle, DEFAULT_FONT_SIZE_PT};
use writer_world_core::font_measure::{FontMeasurer, FontSet};
use writer_world_core::layout::TextMeasurer;

pub const DOC_SHAPING: Shaping = Shaping::Basic;
const MAX_CACHED_RUNS: usize = 4096;
const MAX_CACHED_BYTES: usize = 1024;

pub fn doc_size(style: &CharStyle) -> f32 {
    (style.font_size_pt.unwrap_or(DEFAULT_FONT_SIZE_PT) * 4.0 / 3.0).max(1.0)
}

pub struct ManuscriptMeasurer(FontMeasurer);

pub fn measurer() -> ManuscriptMeasurer {
    // Preserve the established vertical page spacing; widths come from Iced, not Fontdue.
    static FONTS: OnceLock<Arc<FontSet>> = OnceLock::new();
    ManuscriptMeasurer(FontMeasurer::new(FONTS.get_or_init(|| Arc::new(FontSet::load())).clone()))
}

#[derive(Default)]
struct RunMetrics {
    width: f32,
    advances: Vec<f32>,
}

fn measure_run(text: &str, font: Font, size: f32) -> RunMetrics {
    let paragraph = Paragraph::with_text(Text {
        content: text,
        bounds: Size::INFINITY,
        size: Pixels(size),
        line_height: LineHeight::Relative(1.2),
        font,
        horizontal_alignment: alignment::Horizontal::Left,
        vertical_alignment: alignment::Vertical::Top,
        shaping: DOC_SHAPING,
        wrapping: Wrapping::None,
    });
    let count = text.chars().count();
    let width = paragraph.min_width();
    if let Some(run) = paragraph.buffer().layout_runs().next() {
        // With Basic shaping an ordinary LTR run has a glyph per scalar, in order.
        if run.glyphs.len() == count && run.glyphs.iter().all(|glyph| !glyph.level.is_rtl()) {
            return RunMetrics { width, advances: run.glyphs.iter().map(|glyph| glyph.w).collect() };
        }
    }
    // Complex/RTL text has no reliable scalar-to-glyph map under Basic shaping.
    // Keep logical edit order; where possible retain each character's own advance.
    let advances = if count > 1 {
        let mut raw = text.chars().map(|ch| measure_run(ch.encode_utf8(&mut [0; 4]), font, size).width)
            .collect::<Vec<_>>();
        let total: f32 = raw.iter().sum();
        if total > 0.0 {
            raw.iter_mut().for_each(|advance| *advance *= width / total);
        }
        raw
    } else {
        vec![width; count]
    };
    RunMetrics { width, advances }
}

fn metrics(text: &str, style: &CharStyle) -> Arc<RunMetrics> {
    type Cache = HashMap<(Font, u32, String), Arc<RunMetrics>>;
    static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
    let font = super::doc_font(style);
    let size = doc_size(style);
    if text.is_empty() || text.len() > MAX_CACHED_BYTES {
        return Arc::new(if text.is_empty() { RunMetrics::default() } else { measure_run(text, font, size) });
    }
    let key = (font, size.to_bits(), text.to_owned());
    let mut cache = CACHE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(measured) = cache.get(&key) {
        return measured.clone();
    }
    if cache.len() >= MAX_CACHED_RUNS {
        cache.clear();
    }
    cache.entry(key).or_insert_with(|| Arc::new(measure_run(text, font, size))).clone()
}

impl TextMeasurer for ManuscriptMeasurer {
    fn text_width(&self, text: &str, style: &CharStyle) -> f32 {
        metrics(text, style).width
    }

    fn text_advances(&self, text: &str, style: &CharStyle) -> Vec<f32> {
        metrics(text, style).advances.clone()
    }

    fn line_height(&self, style: &CharStyle) -> f32 {
        self.0.line_height(style)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::advanced::graphics::text::{cache, font_system};
    use writer_world_core::document::Document;
    use writer_world_core::editor::{Editor, Position};
    use writer_world_core::layout::{DocumentLayout, LayoutConfig};

    // Canvas draws through this Iced cache, at the effective (possibly fractional) zoom.
    fn canvas_width(text: &str, style: &CharStyle, scale: f32) -> f32 {
        let size = doc_size(style) * scale;
        let mut font_system = font_system().write().unwrap();
        let mut canvas_cache = cache::Cache::new();
        canvas_cache.allocate(font_system.raw(), cache::Key {
            content: text,
            size,
            line_height: size * 1.2,
            font: super::super::doc_font(style),
            bounds: Size::INFINITY,
            shaping: DOC_SHAPING,
        }).1.min_bounds.width
    }

    fn assert_close(a: f32, b: f32, label: &str) {
        assert!((a - b).abs() < 0.1, "{label}: {a} versus {b}");
    }

    #[test]
    fn russian_latin_and_styled_runs_match_the_canvas_at_both_zooms() {
        let m = measurer();
        for font_family in ["Arial", "DejaVu Sans", "Courier New", "Missing family for fallback test"] {
            for (bold, italic) in [(false, false), (true, true)] {
                let style = CharStyle { bold, italic, font_family: Some(font_family.into()), ..Default::default() };
                for text in ["iiii WWWW", "AV To ffi", "мир Привет ШШШ"] {
                    let advance = m.text_advances(text, &style);
                    assert_eq!(advance.len(), text.chars().count());
                    assert!(m.text_width(text, &style) > 1.0);
                    for s in [0.9, 1.35] {
                        assert_close(advance.iter().sum::<f32>() * s, canvas_width(text, &style, s), text);
                    }
                }
            }
        }
    }

    #[test]
    fn typing_and_click_follow_the_same_styled_run_boundaries() {
        let mut editor = Editor::new(Document::from_html("<p></p>"));
        let m = measurer();
        let config = LayoutConfig::default();
        for input in ["М", "и", "нимум ", "iii ", "AV To ШШШ"] {
            editor.insert_text(input);
            let doc = editor.document();
            let layout = DocumentLayout::compute(doc, config, &m);
            let cursor = editor.cursor();
            let origin = layout.caret(doc, &m, Position { block: cursor.block, offset: 0 }).unwrap();
            let caret = layout.caret(doc, &m, cursor).unwrap();
            assert!(caret.x > origin.x);
            assert_eq!(layout.position_at(doc, &m, caret.page, caret.x, caret.y + 1.0), Some(cursor));
        }

        let doc = Document::from_html("<p>мир <b>ШШШ</b> AV To</p>");
        let layout = DocumentLayout::compute(&doc, config, &m);
        let x = |offset| layout.caret(&doc, &m, Position { block: 0, offset }).unwrap().x;
        let regular = CharStyle::default();
        let emphasis = CharStyle { bold: true, ..regular.clone() };
        assert_close(x(4) - x(0), canvas_width("мир ", &regular, 1.0), "first run");
        assert_close(x(7) - x(4), canvas_width("ШШШ", &emphasis, 1.0), "bold run");
        assert_close(x(13) - x(7), canvas_width(" AV To", &regular, 1.0), "last run");
    }
}
