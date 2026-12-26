//! Раскладка документа по листам A4: переносы строк, абзацы, списки, таблицы, разрывы страниц.
//!
//! Размеры текста даёт `TextMeasurer`: в приложении это измеритель на реальном шрифте,
//! в тестах — `FixedMeasurer`. Единицы — px при 96 dpi (1 pt = 4/3 px), как в `a4_layout`.

use crate::a4_layout::{A4_HEIGHT_PX, A4_PAGE_MARGIN_PX, A4_WIDTH_PX};
use crate::document::*;
use crate::editor::{paragraph_len, same_paragraph_bits, CaretAffinity, CellPos, Position, VisualCaret};
use unicode_segmentation::UnicodeSegmentation;
use crate::html::attr;

pub trait TextMeasurer {
    /// Ширина текста в px.
    fn text_width(&self, text: &str, style: &CharStyle) -> f32;
    /// One advance per text atom, in logical order, measured in the full visible run.
    fn text_advances(&self, text: &str, style: &CharStyle) -> Vec<f32> {
        text.chars().map(|ch| self.text_width(ch.encode_utf8(&mut [0; 4]), style)).collect()
    }
    /// Высота строки в px.
    fn line_height(&self, style: &CharStyle) -> f32;
}

/// Измеритель с одинаковой шириной всех символов: для тестов и как запасной вариант.
#[derive(Debug, Clone, Copy)]
pub struct FixedMeasurer {
    pub default_size_pt: f32,
    /// Ширина символа в долях размера шрифта.
    pub advance_em: f32,
    pub line_height_em: f32,
}

impl Default for FixedMeasurer {
    fn default() -> Self {
        FixedMeasurer { default_size_pt: DEFAULT_FONT_SIZE_PT, advance_em: 0.5, line_height_em: 1.2 }
    }
}

impl FixedMeasurer {
    fn size_px(&self, style: &CharStyle) -> f32 {
        style.font_size_pt.unwrap_or(self.default_size_pt) * 4.0 / 3.0
    }
}

impl TextMeasurer for FixedMeasurer {
    fn text_width(&self, text: &str, style: &CharStyle) -> f32 {
        text.chars().count() as f32 * self.size_px(style) * self.advance_em
    }

    fn line_height(&self, style: &CharStyle) -> f32 {
        self.size_px(style) * self.line_height_em
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayoutConfig {
    pub page_width: f32,
    pub page_height: f32,
    pub margin: f32,
    /// Отступ списка на один уровень.
    pub list_indent: f32,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        LayoutConfig {
            page_width: A4_WIDTH_PX as f32,
            page_height: A4_HEIGHT_PX as f32,
            margin: A4_PAGE_MARGIN_PX as f32,
            list_indent: 24.0,
        }
    }
}

const TABLE_MARGIN: f32 = 10.0;

/// Одна строка текста. Все координаты — в px от левого верхнего угла листа.
#[derive(Debug, Clone, PartialEq)]
pub struct LineLayout {
    /// Диапазон атомов абзаца `[start, end)`.
    pub start: usize,
    pub end: usize,
    /// Конец видимого текста, не включая невидимый перенос и хвостовые пробелы.
    visible_end: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Доступная ширина абзаца (нужна для размера картинок).
    pub avail: f32,
    /// Маркер списка у первой строки пункта.
    pub marker: Option<String>,
    pub last_in_paragraph: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CellBlockLayout {
    /// Номер блока внутри ячейки.
    pub block: usize,
    pub lines: Vec<LineLayout>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct CellLayout {
    /// Индекс исходной строки и ячейки в `Table::rows`; сохраняется при разбиении таблицы по страницам.
    pub source_cell: usize,
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub blocks: Vec<CellBlockLayout>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RowLayout {
    /// Индекс исходной строки в `Table::rows`.
    pub source_row: usize,
    pub y: f32,
    pub height: f32,
    pub cells: Vec<CellLayout>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PlacedItem {
    /// Подряд идущие строки абзаца верхнего уровня на этом листе.
    Lines { block: usize, lines: Vec<LineLayout> },
    /// Таблица или её часть (строки, поместившиеся на этот лист).
    Table { block: usize, x: f32, y: f32, width: f32, height: f32, rows: Vec<RowLayout> },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PageLayout {
    pub items: Vec<PlacedItem>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DocumentLayout {
    pub pages: Vec<PageLayout>,
    pub config: LayoutConfig,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CaretRect {
    pub page: usize,
    pub x: f32,
    pub y: f32,
    pub height: f32,
}

// ---- Маркеры списков ------------------------------------------------------------------------

fn alpha_label(mut n: usize, upper: bool) -> String {
    let base = if upper { b'A' } else { b'a' };
    let mut letters = Vec::new();
    while n > 0 {
        n -= 1;
        letters.push((base + (n % 26) as u8) as char);
        n /= 26;
    }
    letters.iter().rev().collect()
}

fn roman_label(mut n: usize, upper: bool) -> String {
    const TABLE: [(usize, &str); 13] = [
        (1000, "m"), (900, "cm"), (500, "d"), (400, "cd"), (100, "c"), (90, "xc"),
        (50, "l"), (40, "xl"), (10, "x"), (9, "ix"), (5, "v"), (4, "iv"), (1, "i"),
    ];
    let mut out = String::new();
    for (value, text) in TABLE {
        while n >= value {
            out.push_str(text);
            n -= value;
        }
    }
    if upper { out.to_uppercase() } else { out }
}

/// Маркер пункта списка: «•», «1.», «a.», «IV.» и т. д.; `None`, если блок не пункт списка.
pub fn list_marker(blocks: &[Block], index: usize) -> Option<String> {
    let Some(Block::Paragraph(paragraph)) = blocks.get(index) else {
        return None;
    };
    let info = paragraph.list?;
    if !info.kind.is_ordered() {
        let bullet = match info.kind {
            ListKind::Circle => "◦",
            ListKind::Square => "▪",
            _ => "•",
        };
        return Some(bullet.to_string());
    }
    let mut number = 1usize;
    let mut i = index;
    while i > 0 {
        i -= 1;
        let Block::Paragraph(other) = &blocks[i] else {
            break;
        };
        match other.list {
            Some(l) if l.level > info.level => continue,
            Some(l) if l.level == info.level && l.kind == info.kind => number += 1,
            _ => break,
        }
    }
    let label = match info.kind {
        ListKind::LowerAlpha => alpha_label(number, false),
        ListKind::UpperAlpha => alpha_label(number, true),
        ListKind::LowerRoman => roman_label(number, false),
        ListKind::UpperRoman => roman_label(number, true),
        _ => number.to_string(),
    };
    Some(format!("{label}."))
}

// ---- Строки абзаца ----------------------------------------------------------------------------

enum ItemKind {
    Word,
    Image,
    Break,
}

struct Item {
    kind: ItemKind,
    len: usize,
    visible_len: usize,
    full: f32,
    fit: f32,
    height: f32,
}

struct RawLine {
    start: usize,
    end: usize,
    visible_end: usize,
    text_width: f32,
    height: f32,
}

/// Размер картинки: без заданных размеров — 200 px по ширине, слишком широкая сжимается.
pub fn image_dims(width: Option<f32>, height: Option<f32>, max_width: f32) -> (f32, f32) {
    let mut w = width.unwrap_or(200.0).max(1.0);
    let mut h = height.unwrap_or(w * 0.75).max(1.0);
    if w > max_width && max_width > 0.0 {
        let scale = max_width / w;
        w = max_width;
        h *= scale;
    }
    (w, h)
}

fn split_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut in_spaces = false;
    for cluster in text.graphemes(true) {
        if cluster.chars().all(char::is_whitespace) {
            current.push_str(cluster);
            in_spaces = true;
        } else {
            if in_spaces {
                tokens.push(std::mem::take(&mut current));
                in_spaces = false;
            }
            current.push_str(cluster);
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

fn split_long_word(word: &str, style: &CharStyle, avail: f32, m: &dyn TextMeasurer) -> Vec<String> {
    let mut chunks = Vec::new();
    let mut current = String::new();
    for cluster in word.graphemes(true) {
        let mut probe = current.clone();
        probe.push_str(cluster);
        if !current.is_empty() && m.text_width(&probe, style) > avail {
            chunks.push(std::mem::take(&mut current));
        }
        current.push_str(cluster);
    }
    if !current.is_empty() {
        chunks.push(current);
    }
    chunks
}

fn build_items(paragraph: &Paragraph, avail: f32, m: &dyn TextMeasurer) -> Vec<Item> {
    let mut items = Vec::new();
    for inline in &paragraph.inlines {
        match inline {
            Inline::Text { text, style } => {
                let height = m.line_height(style);
                for token in split_tokens(text) {
                    let trimmed = token.trim_end();
                    let fit = m.text_width(trimmed, style);
                    if avail > 0.0 && fit > avail {
                        let spaces = token[trimmed.len()..].to_string();
                        let chunks = split_long_word(trimmed, style, avail, m);
                        let count = chunks.len();
                        for (i, mut piece) in chunks.into_iter().enumerate() {
                            if i + 1 == count {
                                piece.push_str(&spaces);
                            }
                            items.push(Item {
                                kind: ItemKind::Word,
                                len: piece.chars().count(),
                                visible_len: piece.trim_end().chars().count(),
                                full: m.text_width(&piece, style),
                                fit: m.text_width(piece.trim_end(), style),
                                height,
                            });
                        }
                    } else {
                        items.push(Item {
                            kind: ItemKind::Word,
                            len: token.chars().count(),
                            visible_len: trimmed.chars().count(),
                            full: m.text_width(&token, style),
                            fit,
                            height,
                        });
                    }
                }
            }
            Inline::Image { width, height, .. } => {
                let (w, h) = image_dims(*width, *height, avail);
                items.push(Item { kind: ItemKind::Image, len: 1, visible_len: 1, full: w, fit: w, height: h });
            }
            Inline::LineBreak => {
                items.push(Item {
                    kind: ItemKind::Break,
                    len: 1,
                    visible_len: 0,
                    full: 0.0,
                    fit: 0.0,
                    height: m.line_height(&CharStyle::default()),
                });
            }
        }
    }
    items
}

fn break_lines(items: &[Item], avail: f32, first_indent: f32, default_height: f32) -> Vec<RawLine> {
    let mut lines: Vec<RawLine> = Vec::new();
    let mut offset = 0usize;
    let mut line_start = 0usize;
    let mut visible_end = 0usize;
    let mut full = 0.0f32;
    let mut trailing = 0.0f32;
    let mut height = 0.0f32;
    let mut count = 0usize;
    for item in items {
        let line_avail = if lines.is_empty() { avail - first_indent } else { avail };
        if let ItemKind::Break = item.kind {
            height = height.max(item.height);
            offset += item.len;
            lines.push(RawLine {
                start: line_start,
                end: offset,
                visible_end,
                text_width: (full - trailing).max(0.0),
                height: if height > 0.0 { height } else { default_height },
            });
            line_start = offset;
            visible_end = offset;
            trailing = 0.0;
            full = 0.0;
            height = 0.0;
            count = 0;
            continue;
        }
        if count > 0 && full + item.fit > line_avail {
            lines.push(RawLine {
                start: line_start,
                end: offset,
                visible_end,
                text_width: (full - trailing).max(0.0),
                height: if height > 0.0 { height } else { default_height },
            });
            line_start = offset;
            visible_end = offset;
            trailing = 0.0;
            full = 0.0;
            height = 0.0;
            count = 0;
        }
        full += item.full;
        if item.visible_len > 0 {
            visible_end = offset + item.visible_len;
            trailing = item.full - item.fit;
        } else {
            trailing += item.full;
        }
        height = height.max(item.height);
        count += 1;
        offset += item.len;
    }
    lines.push(RawLine {
        start: line_start,
        end: offset,
        visible_end,
        text_width: (full - trailing).max(0.0),
        height: if height > 0.0 { height } else { default_height },
    });
    lines
}

struct ParaGeometry {
    lines: Vec<(RawLine, f32)>,
    top: f32,
    bottom: f32,
    avail: f32,
}

fn paragraph_geometry(
    paragraph: &Paragraph,
    container_x: f32,
    container_width: f32,
    config: &LayoutConfig,
    m: &dyn TextMeasurer,
) -> ParaGeometry {
    let margin_left = paragraph.style.margin_left.unwrap_or(0.0);
    let margin_right = paragraph.style.margin_right.unwrap_or(0.0);
    let list_indent = paragraph.list.map_or(0.0, |l| l.level.max(1) as f32 * config.list_indent);
    let left_x = container_x + margin_left + list_indent;
    let avail = (container_width - margin_left - margin_right - list_indent).max(1.0);
    // Красная строка отключена: сохранённый в странице text-indent не сдвигает первую строку абзаца.
    let indent = 0.0_f32;
    let align = paragraph.style.align;
    let first_indent = if matches!(align, Some(Align::Center) | Some(Align::Right)) { 0.0 } else { indent };
    let items = build_items(paragraph, avail, m);
    let default_height = m.line_height(&CharStyle::default());
    let raw = break_lines(&items, avail, first_indent, default_height);
    let lines = raw
        .into_iter()
        .enumerate()
        .map(|(index, line)| {
            let slack = (avail - line.text_width).max(0.0);
            let x = match align {
                Some(Align::Center) => left_x + slack / 2.0,
                Some(Align::Right) => left_x + slack,
                _ => left_x + if index == 0 { first_indent } else { 0.0 },
            };
            (line, x)
        })
        .collect();
    ParaGeometry {
        lines,
        top: paragraph.style.margin_top.unwrap_or(0.0),
        bottom: paragraph.style.margin_bottom.unwrap_or(0.0),
        avail,
    }
}

// ---- Cache of paragraph line geometry (not absolute pagination) ------------------------------

const DEFAULT_PARAGRAPH_CACHE_BYTES: usize = 64 * 1024 * 1024;

struct CachedParagraph {
    source: Paragraph,
    geometry: ParaGeometry,
}

/// Count all owned heap capacities of the snapshot, including nested strings and inline storage.
fn paragraph_heap_bytes(p: &Paragraph) -> usize {
    let mut bytes = p.inlines.capacity().saturating_mul(std::mem::size_of::<Inline>())
        .saturating_add(p.style.background.as_ref().map_or(0, String::capacity));
    for inline in &p.inlines {
        let extra = match inline {
            Inline::Text { text, style } => {
                [style.color.as_ref(), style.font_family.as_ref(), style.link.as_ref()]
                    .into_iter().flatten().fold(text.capacity(), |sum, s| sum.saturating_add(s.capacity()))
            }
            Inline::Image { src, .. } => src.capacity(),
            Inline::LineBreak => 0,
        };
        bytes = bytes.saturating_add(extra);
    }
    bytes
}

fn geometry_heap_bytes(g: &ParaGeometry) -> usize {
    g.lines.capacity().saturating_mul(std::mem::size_of::<(RawLine, f32)>())
}

impl CachedParagraph {
    fn heap_bytes(&self) -> usize {
        paragraph_heap_bytes(&self.source).saturating_add(geometry_heap_bytes(&self.geometry))
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ParagraphCacheStats {
    pub hits: usize,
    pub misses: usize,
    /// Retained allocated capacities, including entry storage, paragraph snapshots, and wrapped lines.
    pub allocated_bytes: usize,
}

struct ParagraphCacheStorage {
    entries: Vec<Option<CachedParagraph>>,
    budget: usize,
    stats: ParagraphCacheStats,
}

impl ParagraphCacheStorage {
    fn new(budget: usize) -> Self {
        Self { entries: Vec::new(), budget, stats: ParagraphCacheStats::default() }
    }

    fn clear(&mut self) {
        self.entries = Vec::new();
        self.stats = ParagraphCacheStats::default();
    }

    fn entry_matches(entry: &Option<CachedParagraph>, block: &Block) -> bool {
        match (entry, block) {
            (Some(entry), Block::Paragraph(p)) => same_paragraph_bits(&entry.source, p),
            (None, Block::Paragraph(_)) => false,
            (None, _) => true,
            _ => false,
        }
    }

    fn prepare(&mut self, blocks: &[Block]) {
        self.stats.hits = 0;
        self.stats.misses = 0;
        let len = blocks.len();
        let slot_size = std::mem::size_of::<Option<CachedParagraph>>();
        if len.saturating_mul(slot_size) > self.budget {
            self.clear();
            return;
        }
        let old_len = self.entries.len();
        // On splits/merges/inserts/deletes, move the exact common suffix to its new indices.
        // Equal-length edits reconcile every slot independently (including multi-paragraph formatting).
        if old_len != len {
            let prefix = self.entries.iter().zip(blocks).take_while(|(entry, block)| Self::entry_matches(entry, block)).count();
            let suffix = self.entries.iter().rev().zip(blocks.iter().rev())
                .take(old_len.min(len).saturating_sub(prefix))
                .take_while(|(entry, block)| Self::entry_matches(entry, block)).count();
            if len > old_len {
                // Room for larger index storage can be recovered by abandoning the old cache.
                let heap = self.stats.allocated_bytes.saturating_sub(self.entries.capacity().saturating_mul(slot_size));
                if heap.saturating_add(len.saturating_mul(slot_size)) > self.budget {
                    self.clear();
                    self.entries.reserve_exact(len);
                    self.entries.resize_with(len, || None);
                } else {
                    self.entries.reserve_exact(len.saturating_sub(old_len));
                    self.entries.resize_with(len, || None);
                    for i in (0..suffix).rev() {
                        self.entries.swap(old_len - suffix + i, len - suffix + i);
                    }
                }
            } else {
                for i in 0..suffix {
                    self.entries.swap(old_len - suffix + i, len - suffix + i);
                }
                self.entries.truncate(len);
                // Do not retain a large previous index after major deletions.
                if len < self.entries.capacity() / 2 { self.entries.shrink_to_fit(); }
            }
        }
        let mut bytes = self.entries.capacity().saturating_mul(slot_size);
        if bytes > self.budget {
            self.clear();
            return;
        }
        for (entry, block) in self.entries.iter_mut().zip(blocks) {
            if !Self::entry_matches(entry, block) { *entry = None; }
            if let Some(item) = entry {
                let size = item.heap_bytes();
                if bytes.saturating_add(size) <= self.budget {
                    bytes += size;
                } else {
                    *entry = None;
                }
            }
        }
        self.stats.allocated_bytes = bytes;
    }

    fn geometry<'a>(&'a mut self, index: usize, paragraph: &Paragraph, config: &LayoutConfig, m: &dyn TextMeasurer) -> Geometry<'a> {
        let content_width = config.page_width - 2.0 * config.margin;
        if let Some(slot) = self.entries.get_mut(index) {
            // prepare() compares every retained entry; keep an exact check here as well.
            if slot.as_ref().is_some_and(|entry| same_paragraph_bits(&entry.source, paragraph)) {
                self.stats.hits += 1;
                return Geometry::Borrowed(&slot.as_ref().unwrap().geometry);
            }
            self.stats.misses += 1;
            if let Some(old) = slot.take() {
                self.stats.allocated_bytes = self.stats.allocated_bytes.saturating_sub(old.heap_bytes());
            }
            let geometry = paragraph_geometry(paragraph, config.margin, content_width, config, m);
            let estimated = paragraph_heap_bytes(paragraph).saturating_add(geometry_heap_bytes(&geometry));
            if self.stats.allocated_bytes.saturating_add(estimated) <= self.budget {
                let entry = CachedParagraph { source: paragraph.clone(), geometry };
                let actual = entry.heap_bytes();
                if self.stats.allocated_bytes.saturating_add(actual) <= self.budget {
                    self.stats.allocated_bytes += actual;
                    *slot = Some(entry);
                    return Geometry::Borrowed(&slot.as_ref().unwrap().geometry);
                }
                return Geometry::Owned(entry.geometry);
            }
            Geometry::Owned(geometry)
        } else {
            self.stats.misses += 1;
            Geometry::Owned(paragraph_geometry(paragraph, config.margin, content_width, config, m))
        }
    }
}

enum Geometry<'a> {
    Borrowed(&'a ParaGeometry),
    Owned(ParaGeometry),
}

impl std::ops::Deref for Geometry<'_> {
    type Target = ParaGeometry;
    fn deref(&self) -> &ParaGeometry {
        match self { Self::Borrowed(value) => value, Self::Owned(value) => value }
    }
}

/// Incremental paragraph wrapping. The cache owns one stable text measurer; create a new cache
/// when the measuring environment changes. Paper/config changes automatically invalidate entries.
/// Tables and pagination itself are always rebuilt using the reference algorithm.
pub struct ParagraphLayoutCache<M: TextMeasurer> {
    measurer: M,
    storage: ParagraphCacheStorage,
    config: Option<LayoutConfig>,
}

impl<M: TextMeasurer> ParagraphLayoutCache<M> {
    pub fn new(measurer: M) -> Self {
        Self::with_budget(measurer, DEFAULT_PARAGRAPH_CACHE_BYTES)
    }

    pub fn with_budget(measurer: M, budget: usize) -> Self {
        Self { measurer, storage: ParagraphCacheStorage::new(budget), config: None }
    }

    pub fn clear(&mut self) {
        self.storage.clear();
        self.config = None;
    }

    pub fn stats(&self) -> ParagraphCacheStats { self.storage.stats }

    pub fn compute(&mut self, doc: &Document, config: LayoutConfig) -> DocumentLayout {
        if self.config != Some(config) {
            self.clear();
            self.config = Some(config);
        }
        self.storage.prepare(&doc.blocks);
        DocumentLayout::compute_impl(doc, config, &self.measurer, Some(&mut self.storage))
    }
}

// ---- Таблицы ------------------------------------------------------------------------------------

struct CellTemplate {
    source_cell: usize,
    x: f32,
    width: f32,
    blocks: Vec<CellBlockLayout>,
}

struct RowTemplate {
    source_row: usize,
    height: f32,
    cells: Vec<CellTemplate>,
}

fn table_row_templates(
    table: &Table,
    origin_x: f32,
    inner_width: f32,
    config: &LayoutConfig,
    m: &dyn TextMeasurer,
) -> Vec<RowTemplate> {
    let columns = table
        .rows
        .iter()
        .map(|row| row.iter().map(|c| c.colspan().max(1) as usize).sum::<usize>())
        .max()
        .unwrap_or(1)
        .max(1);
    let column_width = inner_width / columns as f32;
    let padding = attr(&table.attrs, "cellpadding")
        .and_then(|v| v.trim().parse::<f32>().ok())
        .unwrap_or(4.0)
        .max(2.0);
    let default_height = m.line_height(&CharStyle::default());
    let mut rows = Vec::new();
    for (source_row, row) in table.rows.iter().enumerate() {
        let mut column = 0usize;
        let mut cells = Vec::new();
        let mut row_height = default_height + 2.0 * padding;
        for (source_cell, cell) in row.iter().enumerate() {
            let span = cell.colspan().max(1) as usize;
            let x = origin_x + column as f32 * column_width;
            let width = span as f32 * column_width;
            column += span;
            let mut blocks = Vec::new();
            let mut y = padding;
            let mut previous_bottom = 0.0f32;
            for (block_index, block) in cell.blocks.iter().enumerate() {
                let Block::Paragraph(paragraph) = block else {
                    continue;
                };
                let geometry = paragraph_geometry(paragraph, x + padding, width - 2.0 * padding, config, m);
                let count = geometry.lines.len();
                let mut lines = Vec::new();
                for (i, (raw, line_x)) in geometry.lines.into_iter().enumerate() {
                    let gap = if i == 0 {
                        if y > padding { previous_bottom.max(geometry.top) } else { geometry.top }
                    } else {
                        0.0
                    };
                    lines.push(LineLayout {
                        start: raw.start,
                        end: raw.end,
                        visible_end: raw.visible_end,
                        x: line_x,
                        y: y + gap,
                        width: raw.text_width,
                        height: raw.height,
                        avail: geometry.avail,
                        marker: None,
                        last_in_paragraph: i + 1 == count,
                    });
                    y += gap + raw.height;
                }
                previous_bottom = geometry.bottom;
                blocks.push(CellBlockLayout { block: block_index, lines });
            }
            let height = y + padding;
            row_height = row_height.max(height);
            cells.push(CellTemplate { source_cell, x, width, blocks });
        }
        rows.push(RowTemplate { source_row, height: row_height, cells });
    }
    rows
}

fn place_row(template: &RowTemplate, top: f32) -> RowLayout {
    RowLayout {
        source_row: template.source_row,
        y: top,
        height: template.height,
        cells: template
            .cells
            .iter()
            .map(|cell| CellLayout {
                source_cell: cell.source_cell,
                x: cell.x,
                y: top,
                width: cell.width,
                height: template.height,
                blocks: cell
                    .blocks
                    .iter()
                    .map(|b| CellBlockLayout {
                        block: b.block,
                        lines: b.lines.iter().map(|l| LineLayout { y: l.y + top, ..l.clone() }).collect(),
                    })
                    .collect(),
            })
            .collect(),
    }
}

// ---- Постраничная раскладка ---------------------------------------------------------------------

fn flush_lines(pages: &mut Vec<PageLayout>, block: usize, lines: &mut Vec<LineLayout>) {
    if lines.is_empty() {
        return;
    }
    if let Some(page) = pages.last_mut() {
        page.items.push(PlacedItem::Lines { block, lines: std::mem::take(lines) });
    }
}

fn flush_rows(pages: &mut Vec<PageLayout>, block: usize, rows: &mut Vec<RowLayout>, config: &LayoutConfig) {
    if rows.is_empty() {
        return;
    }
    let y = rows[0].y;
    let height: f32 = rows.iter().map(|r| r.height).sum();
    if let Some(page) = pages.last_mut() {
        page.items.push(PlacedItem::Table {
            block,
            x: config.margin,
            y,
            width: config.page_width - 2.0 * config.margin,
            height,
            rows: std::mem::take(rows),
        });
    }
}

fn start_page(pages: &mut Vec<PageLayout>, y: &mut f32, previous_bottom: &mut f32) {
    pages.push(PageLayout::default());
    *y = 0.0;
    *previous_bottom = 0.0;
}

impl DocumentLayout {
    pub fn compute(doc: &Document, config: LayoutConfig, m: &dyn TextMeasurer) -> DocumentLayout {
        Self::compute_impl(doc, config, m, None)
    }

    fn compute_impl(doc: &Document, config: LayoutConfig, m: &dyn TextMeasurer,
        mut cache: Option<&mut ParagraphCacheStorage>) -> DocumentLayout {
        let content_height = config.page_height - 2.0 * config.margin;
        let content_width = config.page_width - 2.0 * config.margin;
        let mut pages = vec![PageLayout::default()];
        let mut y = 0.0f32;
        let mut previous_bottom = 0.0f32;

        for (index, block) in doc.blocks.iter().enumerate() {
            let page_has_content = pages.last().map_or(false, |p| !p.items.is_empty());
            match block {
                Block::PageBreak => {
                    if page_has_content {
                        start_page(&mut pages, &mut y, &mut previous_bottom);
                    }
                }
                Block::Paragraph(paragraph) => {
                    if paragraph.style.page_break_before && page_has_content {
                        start_page(&mut pages, &mut y, &mut previous_bottom);
                    }
                    let geometry = match cache.as_deref_mut() {
                        Some(cache) => cache.geometry(index, paragraph, &config, m),
                        None => Geometry::Owned(paragraph_geometry(paragraph, config.margin, content_width, &config, m)),
                    };
                    let marker = list_marker(&doc.blocks, index);
                    let count = geometry.lines.len();
                    let mut placed: Vec<LineLayout> = Vec::new();
                    for (i, (raw, line_x)) in geometry.lines.iter().enumerate() {
                        let first_gap = if y > 0.0 { previous_bottom.max(geometry.top) } else { geometry.top };
                        let mut gap = if i == 0 { first_gap } else { 0.0 };
                        if y > 0.0 && y + gap + raw.height > content_height {
                            flush_lines(&mut pages, index, &mut placed);
                            start_page(&mut pages, &mut y, &mut previous_bottom);
                            gap = if i == 0 { geometry.top } else { 0.0 };
                        }
                        placed.push(LineLayout {
                            start: raw.start,
                            end: raw.end,
                            visible_end: raw.visible_end,
                            x: *line_x,
                            y: config.margin + y + gap,
                            width: raw.text_width,
                            height: raw.height,
                            avail: geometry.avail,
                            marker: if i == 0 { marker.clone() } else { None },
                            last_in_paragraph: i + 1 == count,
                        });
                        y += gap + raw.height;
                    }
                    flush_lines(&mut pages, index, &mut placed);
                    previous_bottom = geometry.bottom;
                }
                Block::Table(table) => {
                    let templates = table_row_templates(table, config.margin, content_width, &config, m);
                    let mut rows: Vec<RowLayout> = Vec::new();
                    let mut gap = if y > 0.0 { previous_bottom.max(TABLE_MARGIN) } else { TABLE_MARGIN };
                    for template in &templates {
                        if y > 0.0 && y + gap + template.height > content_height {
                            flush_rows(&mut pages, index, &mut rows, &config);
                            start_page(&mut pages, &mut y, &mut previous_bottom);
                            gap = 0.0;
                        }
                        rows.push(place_row(template, config.margin + y + gap));
                        y += gap + template.height;
                        gap = 0.0;
                    }
                    flush_rows(&mut pages, index, &mut rows, &config);
                    previous_bottom = TABLE_MARGIN;
                }
            }
        }
        DocumentLayout { pages, config }
    }

    pub fn page_count(&self) -> usize {
        self.pages.len().max(1)
    }

    /// Строки абзацев верхнего уровня в порядке документа: (лист, блок, строка).
    fn paragraph_lines(&self) -> Vec<(usize, usize, &LineLayout)> {
        let mut out = Vec::new();
        for (page_index, page) in self.pages.iter().enumerate() {
            for item in &page.items {
                if let PlacedItem::Lines { block, lines } = item {
                    for line in lines {
                        out.push((page_index, *block, line));
                    }
                }
            }
        }
        out
    }

    fn line_for_position<'a>(
        lines: &[(usize, usize, &'a LineLayout)],
        caret: VisualCaret<Position>,
    ) -> Option<(usize, &'a LineLayout)> {
        let lines = lines.iter().filter(|(_, block, _)| *block == caret.position.block)
            .map(|(page, _, line)| (*page, *line));
        find_caret_line(lines, caret.position.offset, caret.affinity)
    }

    /// Прямоугольник курсора без привязки к предыдущей строке на мягком переносе.
    pub fn caret(&self, doc: &Document, m: &dyn TextMeasurer, position: Position) -> Option<CaretRect> {
        self.visual_caret(doc, m, VisualCaret::downstream(position))
    }

    pub fn visual_caret(&self, doc: &Document, m: &dyn TextMeasurer, caret: VisualCaret<Position>) -> Option<CaretRect> {
        let Block::Paragraph(paragraph) = doc.blocks.get(caret.position.block)? else { return None };
        let (page, line) = Self::line_for_position(&self.paragraph_lines(), caret)?;
        Some(caret_rect(paragraph, line, m, page, caret.position.offset))
    }

    /// Логическая позиция под точкой (x, y). Для отрисовки нужно также учитывать привязку строки.
    pub fn position_at(&self, doc: &Document, m: &dyn TextMeasurer, page: usize, x: f32, y: f32) -> Option<Position> {
        self.visual_position_at(doc, m, page, x, y).map(|caret| caret.position)
    }

    pub fn visual_position_at(&self, doc: &Document, m: &dyn TextMeasurer, page: usize, x: f32, y: f32) -> Option<VisualCaret<Position>> {
        let (_, block, line) = self.paragraph_lines().into_iter()
            .filter(|(p, _, _)| *p == page)
            .min_by(|a, b| distance_to_line(a.2, y).total_cmp(&distance_to_line(b.2, y)))?;
        let Block::Paragraph(paragraph) = doc.blocks.get(block)? else { return None };
        let offset = line_offset_at(paragraph, line, m, x);
        Some(caret_on_line(Position { block, offset }, line, offset))
    }

    /// Начало и конец визуальной строки без привязки к предыдущей строке на мягком переносе.
    pub fn line_bounds(&self, position: Position) -> Option<(Position, Position)> {
        self.visual_line_bounds(VisualCaret::downstream(position)).map(|(start, end)| (start.position, end.position))
    }

    pub fn visual_line_bounds(&self, caret: VisualCaret<Position>) -> Option<(VisualCaret<Position>, VisualCaret<Position>)> {
        let (_, line) = Self::line_for_position(&self.paragraph_lines(), caret)?;
        let block = caret.position.block;
        let end = line_caret_end(line);
        Some((
            VisualCaret::downstream(Position { block, offset: line.start }),
            caret_on_line(Position { block, offset: end }, line, end),
        ))
    }

    pub fn has_soft_wrap_at(&self, position: Position) -> bool {
        self.paragraph_lines().into_iter().any(|(_, block, line)| {
            block == position.block && is_shared_wrap(line, position.offset)
        })
    }

    /// Курсор на строку выше (-1) или ниже (1) с сохранением горизонтали.
    pub fn vertical_move(
        &self, doc: &Document, m: &dyn TextMeasurer, position: Position, direction: i32, goal_x: Option<f32>,
    ) -> Option<(Position, f32)> {
        self.visual_vertical_move(doc, m, VisualCaret::downstream(position), direction, goal_x)
            .map(|(caret, goal)| (caret.position, goal))
    }

    pub fn visual_vertical_move(
        &self, doc: &Document, m: &dyn TextMeasurer, caret: VisualCaret<Position>, direction: i32, goal_x: Option<f32>,
    ) -> Option<(VisualCaret<Position>, f32)> {
        let lines = self.paragraph_lines();
        let (page, line) = Self::line_for_position(&lines, caret)?;
        let current = lines.iter().position(|(p, _, l)| *p == page && std::ptr::eq(*l, line))?;
        let target = if direction < 0 { current.checked_sub(1)? } else { current + 1 };
        let (_, block, target_line) = *lines.get(target)?;
        let Block::Paragraph(paragraph) = doc.blocks.get(caret.position.block)? else { return None };
        let Block::Paragraph(target_paragraph) = doc.blocks.get(block)? else { return None };
        let goal = goal_x.unwrap_or_else(|| caret_rect(paragraph, line, m, page, caret.position.offset).x);
        let offset = line_offset_at(target_paragraph, target_line, m, goal);
        Some((caret_on_line(Position { block, offset }, target_line, offset), goal))
    }
}

fn line_caret_end(line: &LineLayout) -> usize {
    if line.last_in_paragraph { line.end } else { line.visible_end }
}

fn is_shared_wrap(line: &LineLayout, offset: usize) -> bool {
    !line.last_in_paragraph && line.start < line.end && offset == line.end && line.visible_end == line.end
}

fn caret_on_line<P>(position: P, line: &LineLayout, offset: usize) -> VisualCaret<P> {
    let affinity = if is_shared_wrap(line, offset) { CaretAffinity::Upstream } else { CaretAffinity::Downstream };
    VisualCaret { position, affinity }
}

fn find_caret_line<'a>(
    mut lines: impl Iterator<Item = (usize, &'a LineLayout)>,
    offset: usize,
    affinity: CaretAffinity,
) -> Option<(usize, &'a LineLayout)> {
    let first = lines.next()?;
    let mut last = first;
    for (page, line) in std::iter::once(first).chain(lines) {
        if offset < line.start {
            return Some(last);
        }
        last = (page, line);
        if offset < line.end || (affinity == CaretAffinity::Upstream && is_shared_wrap(line, offset)) {
            return Some(last);
        }
    }
    Some(last)
}

fn caret_rect(paragraph: &Paragraph, line: &LineLayout, m: &dyn TextMeasurer, page: usize, offset: usize) -> CaretRect {
    let offset = offset.clamp(line.start, line.end);
    let x = line.x + line_atom_offsets(paragraph, line, m)[offset - line.start];
    CaretRect { page, x, y: line.y, height: line.height }
}

fn distance_to_line(line: &LineLayout, y: f32) -> f32 {
    // At a shared y boundary, the next line owns the exact boundary point.
    if y < line.y { line.y - y }
    else if y >= line.y + line.height { (y - (line.y + line.height)).max(f32::EPSILON) }
    else { 0.0 }
}

/// Positions of the boundaries between atoms, from the left edge of the line.
pub fn line_atom_offsets(paragraph: &Paragraph, line: &LineLayout, m: &dyn TextMeasurer) -> Vec<f32> {
    segment_atom_offsets(line_segments(paragraph, line.start, line.end), line, m)
}

fn segment_atom_offsets(segments: impl IntoIterator<Item = LineSegment>, line: &LineLayout, m: &dyn TextMeasurer) -> Vec<f32> {
    let count = line.end - line.start;
    let mut offsets = Vec::with_capacity(count + 1);
    offsets.push(0.0);
    let mut x = 0.0;
    for segment in segments {
        match segment {
            LineSegment::Text { text, style } => {
                let origin = x;
                for advance in m.text_advances(&text, &style) {
                    x += advance;
                    offsets.push(x);
                }
                // The next styled run starts at the same shaped width as in the canvas.
                x = origin + m.text_width(&text, &style);
                if let Some(last) = offsets.last_mut() {
                    *last = x;
                }
            }
            LineSegment::Image { width, height, .. } => {
                x += image_dims(width, height, line.avail).0;
                offsets.push(x);
            }
        }
    }
    // A hard line break is a document atom, but it has no painted segment or width.
    offsets.resize(count + 1, x);
    offsets
}

fn line_offset_at(paragraph: &Paragraph, line: &LineLayout, m: &dyn TextMeasurer, x: f32) -> usize {
    let end = line_caret_end(line);
    let segments = line_segments(paragraph, line.start, end);
    let mut text = String::new();
    for segment in &segments {
        match segment {
            LineSegment::Text { text: run, .. } => text.push_str(run),
            LineSegment::Image { .. } => text.push('\u{fffc}'),
        }
    }
    let offsets = segment_atom_offsets(segments, line, m);
    let mut index = 0;
    for cluster in text.graphemes(true) {
        let next = index + cluster.chars().count();
        if x - line.x < (offsets[index] + offsets[next]) / 2.0 {
            return line.start + index;
        }
        index = next;
    }
    end
}

/// Сколько абзацев верхнего уровня и атомов в документе (для статуса и тестов).
pub fn document_atom_count(doc: &Document) -> usize {
    doc.blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph(p) => paragraph_len(p),
            _ => 0,
        })
        .sum()
}

/// Текст атомов `[start, end)` абзаца; картинки и переносы строк символов не дают.
pub fn line_text(paragraph: &Paragraph, start: usize, end: usize) -> String {
    let mut out = String::new();
    let mut pos = 0usize;
    for inline in &paragraph.inlines {
        match inline {
            Inline::Text { text, .. } => {
                for c in text.chars() {
                    if pos >= start && pos < end {
                        out.push(c);
                    }
                    pos += 1;
                }
            }
            _ => pos += 1,
        }
    }
    out
}

/// Текст строки, разрезанный на куски одинакового стиля (для отрисовки жирного, курсива и цвета).
pub fn line_runs(paragraph: &Paragraph, start: usize, end: usize) -> Vec<(String, CharStyle)> {
    let mut runs: Vec<(String, CharStyle)> = Vec::new();
    let mut pos = 0usize;
    for inline in &paragraph.inlines {
        match inline {
            Inline::Text { text, style } => {
                for c in text.chars() {
                    if pos >= start && pos < end {
                        match runs.last_mut() {
                            Some((run, last)) if last == style => run.push(c),
                            _ => runs.push((c.to_string(), style.clone())),
                        }
                    }
                    pos += 1;
                }
            }
            _ => pos += 1,
        }
    }
    runs
}


/// Фрагмент строки документа: текстовый запуск или встроенное изображение.
/// Порядок элементов сохраняется для корректной отрисовки Canvas.
#[derive(Debug, Clone, PartialEq)]
pub enum LineSegment {
    Text { text: String, style: CharStyle },
    Image { src: String, width: Option<f32>, height: Option<f32> },
}

/// Возвращает содержимое визуальной строки, не теряя встроенные изображения.
pub fn line_segments(paragraph: &Paragraph, start: usize, end: usize) -> Vec<LineSegment> {
    let mut segments: Vec<LineSegment> = Vec::new();
    let mut position = 0usize;

    for inline in &paragraph.inlines {
        match inline {
            Inline::Text { text, style } => {
                for character in text.chars() {
                    if position >= start && position < end {
                        match segments.last_mut() {
                            Some(LineSegment::Text { text, style: previous }) if previous == style => text.push(character),
                            _ => segments.push(LineSegment::Text { text: character.to_string(), style: style.clone() }),
                        }
                    }
                    position += 1;
                }
            }
            Inline::Image { src, width, height } => {
                if position >= start && position < end {
                    segments.push(LineSegment::Image { src: src.clone(), width: *width, height: *height });
                }
                position += 1;
            }
            Inline::LineBreak => position += 1,
        }
        if position >= end { break; }
    }
    segments
}


impl DocumentLayout {
    /// Ячейка таблицы под точкой (x, y), без привязки к визуальной строке.
    pub fn cell_at(&self, doc: &Document, m: &dyn TextMeasurer, page: usize, x: f32, y: f32) -> Option<CellPos> {
        self.visual_cell_at(doc, m, page, x, y).map(|caret| caret.position)
    }

    pub fn visual_cell_at(&self, doc: &Document, m: &dyn TextMeasurer, page: usize, x: f32, y: f32) -> Option<VisualCaret<CellPos>> {
        for item in &self.pages.get(page)?.items {
            let PlacedItem::Table { block, rows, .. } = item else { continue };
            for row in rows {
                for cell in &row.cells {
                    if x < cell.x || x > cell.x + cell.width || y < cell.y || y > cell.y + cell.height {
                        continue;
                    }
                    let mut position = CellPos { block: *block, row: row.source_row, col: cell.source_cell, offset: 0 };
                    let Some(paragraph) = cell_paragraph_of(doc, position.block, position.row, position.col) else {
                        return Some(VisualCaret::downstream(position));
                    };
                    let line = cell.blocks.first()?.lines.iter()
                        .min_by(|a, b| distance_to_line(a, y).total_cmp(&distance_to_line(b, y)))?;
                    position.offset = line_offset_at(paragraph, line, m, x);
                    return Some(caret_on_line(position, line, position.offset));
                }
            }
        }
        None
    }

    fn cell_lines(&self, position: CellPos) -> Option<(usize, &[LineLayout])> {
        for (page, layout) in self.pages.iter().enumerate() {
            for item in &layout.items {
                let PlacedItem::Table { block, rows, .. } = item else { continue };
                if *block != position.block { continue; }
                if let Some(row) = rows.iter().find(|row| row.source_row == position.row) {
                    let cell = row.cells.iter().find(|cell| cell.source_cell == position.col)?;
                    return Some((page, &cell.blocks.first()?.lines));
                }
            }
        }
        None
    }

    pub fn cell_caret(&self, doc: &Document, m: &dyn TextMeasurer, cell_pos: CellPos) -> Option<CaretRect> {
        self.visual_cell_caret(doc, m, VisualCaret::downstream(cell_pos))
    }

    pub fn visual_cell_caret(&self, doc: &Document, m: &dyn TextMeasurer, caret: VisualCaret<CellPos>) -> Option<CaretRect> {
        let position = caret.position;
        let paragraph = cell_paragraph_of(doc, position.block, position.row, position.col)?;
        let (page, lines) = self.cell_lines(position)?;
        let (_, line) = find_caret_line(lines.iter().map(|line| (page, line)), position.offset, caret.affinity)?;
        Some(caret_rect(paragraph, line, m, page, position.offset))
    }

    pub fn visual_cell_line_bounds(&self, caret: VisualCaret<CellPos>) -> Option<(VisualCaret<CellPos>, VisualCaret<CellPos>)> {
        let position = caret.position;
        let (page, lines) = self.cell_lines(position)?;
        let (_, line) = find_caret_line(lines.iter().map(|line| (page, line)), position.offset, caret.affinity)?;
        let end = line_caret_end(line);
        Some((
            VisualCaret::downstream(CellPos { offset: line.start, ..position }),
            caret_on_line(CellPos { offset: end, ..position }, line, end),
        ))
    }

    pub fn cell_has_soft_wrap_at(&self, position: CellPos) -> bool {
        self.cell_lines(position).is_some_and(|(_, lines)| lines.iter().any(|line| is_shared_wrap(line, position.offset)))
    }

    /// Сначала переходим по строкам текста ячейки; на краю приложение может перейти к другой ячейке.
    pub fn visual_cell_vertical_move(
        &self, doc: &Document, m: &dyn TextMeasurer, caret: VisualCaret<CellPos>, direction: i32, goal_x: Option<f32>,
    ) -> Option<(VisualCaret<CellPos>, f32)> {
        let position = caret.position;
        let paragraph = cell_paragraph_of(doc, position.block, position.row, position.col)?;
        let (page, lines) = self.cell_lines(position)?;
        let (_, line) = find_caret_line(lines.iter().map(|line| (page, line)), position.offset, caret.affinity)?;
        let current = lines.iter().position(|candidate| std::ptr::eq(candidate, line))?;
        let target = if direction < 0 { current.checked_sub(1)? } else { current + 1 };
        let target = lines.get(target)?;
        let goal = goal_x.unwrap_or_else(|| caret_rect(paragraph, line, m, page, position.offset).x);
        let offset = line_offset_at(paragraph, target, m, goal);
        Some((caret_on_line(CellPos { offset, ..position }, target, offset), goal))
    }
}

fn cell_paragraph_of(doc: &Document, block: usize, row: usize, col: usize) -> Option<&Paragraph> {
    match doc.blocks.get(block)? {
        Block::Table(table) => match table.rows.get(row)?.get(col)?.blocks.first()? {
            Block::Paragraph(p) => Some(p),
            _ => None,
        },
        _ => None,
    }
}
