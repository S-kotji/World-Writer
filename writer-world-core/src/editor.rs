//! Логика редактора без интерфейса: курсор, выделение, ввод, форматирование и отмена.
//!
//! Позиция курсора в абзаце или ячейке — смещение в «атомах»:
//! каждый символ Unicode, картинка и перенос строки занимают по одному.

use crate::document::*;
use std::sync::Arc;

const MAX_HISTORY: usize = 200;
const LINK_COLOR: &str = "#3975b7";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Position {
    pub block: usize,
    pub offset: usize,
}

/// У одной границы мягкого переноса две экранные стороны, но один индекс в тексте.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CaretAffinity {
    #[default]
    Downstream,
    Upstream,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisualCaret<P> {
    pub position: P,
    pub affinity: CaretAffinity,
}

impl<P> VisualCaret<P> {
    pub fn downstream(position: P) -> Self {
        Self { position, affinity: CaretAffinity::Downstream }
    }
}

// ---- Операции над абзацем ---------------------------------------------------------------

fn inline_len(inline: &Inline) -> usize {
    match inline {
        Inline::Text { text, .. } => text.chars().count(),
        _ => 1,
    }
}

pub fn paragraph_len(paragraph: &Paragraph) -> usize {
    paragraph.inlines.iter().map(inline_len).sum()
}

/// Гарантирует границу между фрагментами ровно в `offset` (при необходимости режет текст).
fn split_at(inlines: &mut Vec<Inline>, offset: usize) {
    let mut pos = 0usize;
    for index in 0..inlines.len() {
        let len = inline_len(&inlines[index]);
        if offset > pos && offset < pos + len {
            let pieces = match &inlines[index] {
                Inline::Text { text, style } => {
                    let byte = text.char_indices().nth(offset - pos).map(|(b, _)| b).unwrap_or(text.len());
                    let (left, right) = text.split_at(byte);
                    Some((
                        Inline::Text { text: left.to_string(), style: style.clone() },
                        Inline::Text { text: right.to_string(), style: style.clone() },
                    ))
                }
                _ => None,
            };
            if let Some((left, right)) = pieces {
                inlines[index] = left;
                inlines.insert(index + 1, right);
            }
            return;
        }
        pos += len;
        if pos >= offset {
            return;
        }
    }
}

fn boundary_index(inlines: &[Inline], offset: usize) -> usize {
    let mut pos = 0usize;
    for (index, inline) in inlines.iter().enumerate() {
        if pos >= offset {
            return index;
        }
        pos += inline_len(inline);
    }
    inlines.len()
}

fn delete_in_paragraph(paragraph: &mut Paragraph, start: usize, end: usize) {
    if start >= end {
        return;
    }
    split_at(&mut paragraph.inlines, start);
    split_at(&mut paragraph.inlines, end);
    let first = boundary_index(&paragraph.inlines, start);
    let last = boundary_index(&paragraph.inlines, end);
    paragraph.inlines.drain(first..last);
    normalize_inlines(&mut paragraph.inlines);
}

fn insert_inline_at(paragraph: &mut Paragraph, offset: usize, inline: Inline) {
    split_at(&mut paragraph.inlines, offset);
    let index = boundary_index(&paragraph.inlines, offset);
    paragraph.inlines.insert(index, inline);
    normalize_inlines(&mut paragraph.inlines);
}

fn take_tail(paragraph: &mut Paragraph, offset: usize) -> Vec<Inline> {
    split_at(&mut paragraph.inlines, offset);
    let index = boundary_index(&paragraph.inlines, offset);
    paragraph.inlines.split_off(index)
}

fn apply_style_range(paragraph: &mut Paragraph, start: usize, end: usize, change: &dyn Fn(&mut CharStyle)) {
    if start >= end {
        return;
    }
    split_at(&mut paragraph.inlines, start);
    split_at(&mut paragraph.inlines, end);
    let first = boundary_index(&paragraph.inlines, start);
    let last = boundary_index(&paragraph.inlines, end);
    for inline in &mut paragraph.inlines[first..last] {
        if let Inline::Text { style, .. } = inline {
            change(style);
        }
    }
    normalize_inlines(&mut paragraph.inlines);
}

/// Стиль символа слева от `offset` (в начале абзаца — первого фрагмента).
fn style_at(paragraph: &Paragraph, offset: usize) -> CharStyle {
    let mut pos = 0usize;
    for inline in &paragraph.inlines {
        let len = inline_len(inline);
        if offset > pos && offset <= pos + len {
            return match inline {
                Inline::Text { style, .. } => style.clone(),
                _ => CharStyle::default(),
            };
        }
        pos += len;
    }
    if offset == 0 {
        for inline in &paragraph.inlines {
            if let Inline::Text { style, .. } = inline {
                return style.clone();
            }
        }
    }
    CharStyle::default()
}

fn paragraph_chars(paragraph: &Paragraph) -> Vec<char> {
    let mut chars = Vec::new();
    for inline in &paragraph.inlines {
        match inline {
            Inline::Text { text, .. } => chars.extend(text.chars()),
            Inline::Image { .. } => chars.push('\u{fffc}'),
            Inline::LineBreak => chars.push('\n'),
        }
    }
    chars
}

// ---- Редактор -----------------------------------------------------------------------------

// Compare snapshot values exactly, including floating-point bit patterns. Ordinary
// PartialEq considers +0.0 and -0.0 equal and NaN unequal, which is not sufficient
// for lossless history sharing. Exhaustive field patterns also make adding a new
// model field a compile-time reminder to update this comparison.
fn same_history_float(a: Option<f32>, b: Option<f32>) -> bool {
    a.map(f32::to_bits) == b.map(f32::to_bits)
}

fn same_history_char_style(a: &CharStyle, b: &CharStyle) -> bool {
    let CharStyle { bold, italic, underline, color, font_family, font_size_pt, link } = a;
    *bold == b.bold && *italic == b.italic && *underline == b.underline
        && color == &b.color && font_family == &b.font_family && link == &b.link
        && same_history_float(*font_size_pt, b.font_size_pt)
}

fn same_history_paragraph_style(a: &ParagraphStyle, b: &ParagraphStyle) -> bool {
    let ParagraphStyle { align, margin_top, margin_bottom, margin_left, margin_right,
        text_indent, background, page_break_before } = a;
    *align == b.align && background == &b.background && *page_break_before == b.page_break_before
        && same_history_float(*margin_top, b.margin_top)
        && same_history_float(*margin_bottom, b.margin_bottom)
        && same_history_float(*margin_left, b.margin_left)
        && same_history_float(*margin_right, b.margin_right)
        && same_history_float(*text_indent, b.text_indent)
}

fn same_history_inline(a: &Inline, b: &Inline) -> bool {
    match (a, b) {
        (Inline::Text { text: a, style: sa }, Inline::Text { text: b, style: sb }) =>
            a == b && same_history_char_style(sa, sb),
        (Inline::Image { src: a, width: wa, height: ha }, Inline::Image { src: b, width: wb, height: hb }) =>
            a == b && same_history_float(*wa, *wb) && same_history_float(*ha, *hb),
        (Inline::LineBreak, Inline::LineBreak) => true,
        _ => false,
    }
}

pub(crate) fn same_paragraph_bits(a: &Paragraph, b: &Paragraph) -> bool {
    let Paragraph { style, heading, list, inlines } = a;
    *heading == b.heading && *list == b.list
        && same_history_paragraph_style(style, &b.style)
        && inlines.len() == b.inlines.len()
        && inlines.iter().zip(&b.inlines).all(|(a, b)| same_history_inline(a, b))
}

fn same_history_block(a: &Block, b: &Block) -> bool {
    match (a, b) {
        (Block::Paragraph(a), Block::Paragraph(b)) => same_paragraph_bits(a, b),
        (Block::Table(a), Block::Table(b)) => {
            let Table { attrs, rows } = a;
            attrs == &b.attrs && rows.len() == b.rows.len()
                && rows.iter().zip(&b.rows).all(|(a, b)| a.len() == b.len()
                    && a.iter().zip(b).all(|(a, b)| {
                        let Cell { attrs, header, blocks } = a;
                        attrs == &b.attrs && *header == b.header && blocks.len() == b.blocks.len()
                            && blocks.iter().zip(&b.blocks).all(|(a, b)| same_history_block(a, b))
                    }))
        }
        (Block::PageBreak, Block::PageBreak) => true,
        _ => false,
    }
}

struct Snapshot {
    blocks: Vec<Arc<Block>>,
    default_font_family: String,
    default_font_size_pt: f32,
    cursor: Position,
    anchor: Option<Position>,
    cell: Option<CellPos>,
    affinity: CaretAffinity,
}

impl Snapshot {
    /// Share only identical immutable blocks between nearby history states. The
    /// active Document remains fully owned and uses the existing editing API.
    /// Prefix/suffix alignment also covers insertion/removal of whole blocks;
    /// equal same-index blocks in the changed middle can still be reused.
    fn capture(doc: &Document, cursor: Position, anchor: Option<Position>, cell: Option<CellPos>,
        affinity: CaretAffinity, nearby: Option<&Self>) -> Self {
        let old = nearby.map_or(&[][..], |s| s.blocks.as_slice());
        let new = &doc.blocks;
        let common = old.len().min(new.len());
        let prefix = (0..common).take_while(|&i| same_history_block(&new[i], &old[i])).count();
        let suffix = (0..common - prefix).take_while(|&i|
            same_history_block(&new[new.len() - 1 - i], &old[old.len() - 1 - i])).count();
        let mut blocks = Vec::with_capacity(new.len());
        for (i, block) in new.iter().enumerate() {
            let shared = if i < prefix {
                Some(&old[i])
            } else if i >= new.len() - suffix {
                Some(&old[old.len() - (new.len() - i)])
            } else {
                old.get(i).filter(|previous| same_history_block(block, previous))
            };
            blocks.push(shared.map_or_else(|| Arc::new(block.clone()), Arc::clone));
        }
        Self {
            blocks,
            default_font_family: doc.default_font_family.clone(),
            default_font_size_pt: doc.default_font_size_pt,
            cursor,
            anchor,
            cell,
            affinity,
        }
    }

    fn into_document(self) -> Document {
        Document {
            blocks: self.blocks.into_iter().map(|block|
                Arc::try_unwrap(block).unwrap_or_else(|shared| (*shared).clone())).collect(),
            default_font_family: self.default_font_family,
            default_font_size_pt: self.default_font_size_pt,
        }
    }

    /// The current snapshot was captured from the active document immediately
    /// before restoring. If an Arc is shared at the same index, that active block
    /// is already an exact copy of the destination; keep its owned allocation.
    /// On structural length changes use the ordinary owned reconstruction.
    fn restore_into(self, doc: &mut Document, current: &Self) {
        if self.blocks.len() != doc.blocks.len() || current.blocks.len() != doc.blocks.len() {
            *doc = self.into_document();
            return;
        }
        for ((active, target), known) in doc.blocks.iter_mut().zip(self.blocks).zip(&current.blocks) {
            if !Arc::ptr_eq(&target, known) {
                *active = Arc::try_unwrap(target).unwrap_or_else(|shared| (*shared).clone());
            }
        }
        doc.default_font_family = self.default_font_family;
        doc.default_font_size_pt = self.default_font_size_pt;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EditKind {
    Typing,
    Deleting,
    Other,
}

/// Место курсора внутри ячейки таблицы: блок таблицы, строка, столбец и позиция в тексте ячейки.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CellPos {
    pub block: usize,
    pub row: usize,
    pub col: usize,
    pub offset: usize,
}

// Tokens are unique across Editor instances as well as edits, so opening another page invalidates cached geometry.
static NEXT_DOCUMENT_REVISION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_document_revision() -> u64 {
    NEXT_DOCUMENT_REVISION.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub struct Editor {
    /// Если не `None`, ввод и стрелки относятся к ячейке, а не к абзацу документа.
    cell: Option<CellPos>,
    doc: Document,
    document_instance: u64,
    document_revision: u64,
    cursor: Position,
    anchor: Option<Position>,
    affinity: CaretAffinity,
    typing_style: Option<CharStyle>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last_kind: Option<EditKind>,
}

impl Editor {
    pub fn new(mut doc: Document) -> Editor {
        if !doc.blocks.iter().any(|b| matches!(b, Block::Paragraph(_))) {
            doc.blocks.push(Block::Paragraph(Paragraph::with_defaults()));
        }
        let first = doc.blocks.iter().position(|b| matches!(b, Block::Paragraph(_))).unwrap_or(0);
        let document_instance = next_document_revision();
        Editor {
            doc,
            document_instance,
            document_revision: document_instance,
            cursor: Position { block: first, offset: 0 },
            anchor: None,
            affinity: CaretAffinity::default(),
            typing_style: None,
            undo: Vec::new(),
            redo: Vec::new(),
            last_kind: None,
            cell: None,
        }
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    /// Cheap, process-local cache key for document content. May change on conservative no-op edits,
    /// but never for caret/selection-only changes or pending character style without selected text.
    pub fn document_revision(&self) -> u64 {
        self.document_revision
    }

    /// Stable process-local identity of this loaded editor, unchanged by edits/undo/redo.
    pub fn document_instance(&self) -> u64 {
        self.document_instance
    }

    pub fn into_document(self) -> Document {
        self.doc
    }

    pub fn cursor(&self) -> Position {
        self.cursor
    }

    pub fn visual_cursor(&self) -> VisualCaret<Position> {
        VisualCaret { position: self.cursor, affinity: self.affinity }
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Начало и конец выделения по порядку в тексте; `None`, если выделения нет.
    pub fn selection_range(&self) -> Option<(Position, Position)> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            return None;
        }
        Some(if anchor < self.cursor { (anchor, self.cursor) } else { (self.cursor, anchor) })
    }

    pub fn selected_text(&self) -> String {
        let Some((start, end)) = self.selection_range() else {
            return String::new();
        };
        let mut out = String::new();
        for block in start.block..=end.block {
            let Some(paragraph) = self.paragraph(block) else {
                continue;
            };
            let chars = paragraph_chars(paragraph);
            let from = (if block == start.block { start.offset } else { 0 }).min(chars.len());
            let to = (if block == end.block { end.offset } else { chars.len() }).min(chars.len()).max(from);
            out.extend(chars[from..to].iter().filter(|c| **c != '\u{fffc}'));
            if block != end.block {
                out.push('\n');
            }
        }
        out
    }

    // ---- внутренние помощники ----

    fn paragraph(&self, block: usize) -> Option<&Paragraph> {
        match self.doc.blocks.get(block) {
            Some(Block::Paragraph(p)) => Some(p),
            _ => None,
        }
    }

    fn paragraph_mut(&mut self, block: usize) -> Option<&mut Paragraph> {
        match self.doc.blocks.get_mut(block) {
            Some(Block::Paragraph(p)) => Some(p),
            _ => None,
        }
    }

    fn prev_paragraph(&self, block: usize) -> Option<usize> {
        (0..block).rev().find(|&i| self.paragraph(i).is_some())
    }

    fn next_paragraph(&self, block: usize) -> Option<usize> {
        (block + 1..self.doc.blocks.len()).find(|&i| self.paragraph(i).is_some())
    }

    fn clamp(&self, pos: Position) -> Position {
        let last = self.doc.blocks.len().saturating_sub(1);
        let mut block = pos.block.min(last);
        if self.paragraph(block).is_none() {
            block = self.next_paragraph(block).or_else(|| self.prev_paragraph(block)).unwrap_or(0);
        }
        let len = self.paragraph(block).map_or(0, paragraph_len);
        Position { block, offset: pos.offset.min(len) }
    }

    fn style_at_cursor(&self) -> CharStyle {
        if let Some(p) = self.cell_paragraph() {
            let offset = self.cell.map_or(0, |c| c.offset);
            let mut style = style_at(p, offset);
            style.link = None;
            return style;
        }
        let mut style = self
            .paragraph(self.cursor.block)
            .map(|p| style_at(p, self.cursor.offset))
            .unwrap_or_default();
        // Рядом со ссылкой не тянем её подчёркивание и цвет — иначе получается «дорожка».
        if style.link.is_some() {
            style.underline = false;
            style.color = None;
        }
        style.link = None; // текст рядом со ссылкой не должен становиться ссылкой
        style
    }

    fn snapshot(&self, nearby: Option<&Snapshot>) -> Snapshot {
        Snapshot::capture(&self.doc, self.cursor, self.anchor, self.cell, self.affinity, nearby)
    }

    fn begin_edit(&mut self, kind: EditKind) {
        self.document_revision = next_document_revision();
        let coalesce = kind != EditKind::Other && self.last_kind == Some(kind);
        if !coalesce {
            let snapshot = self.snapshot(self.undo.last());
            self.undo.push(snapshot);
            if self.undo.len() > MAX_HISTORY {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last_kind = Some(kind);
        self.affinity = CaretAffinity::default();
    }

    fn restore(&mut self, snapshot: Snapshot, current: &Snapshot) {
        self.document_revision = next_document_revision();
        self.cursor = snapshot.cursor;
        self.anchor = snapshot.anchor;
        self.cell = snapshot.cell;
        self.affinity = snapshot.affinity;
        snapshot.restore_into(&mut self.doc, current);
        self.typing_style = None;
        self.last_kind = None;
    }

    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else {
            return false;
        };
        let current = self.snapshot(Some(&snapshot));
        self.restore(snapshot, &current);
        self.redo.push(current);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else {
            return false;
        };
        let current = self.snapshot(Some(&snapshot));
        self.restore(snapshot, &current);
        self.undo.push(current);
        true
    }

    // ---- перемещение курсора ----

    fn move_to(&mut self, pos: Position, extend: bool) {
        // Клик или переход в абзац документа выходит из ячейки.
        self.cell = None;
        let pos = self.clamp(pos);
        if extend {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
        self.cursor = pos;
        self.affinity = CaretAffinity::default();
        self.typing_style = None;
        self.last_kind = None;
    }

    /// Ставит курсор (например, по щелчку мыши); `extend` расширяет выделение.
    pub fn set_cursor(&mut self, pos: Position, extend: bool) {
        self.move_to(pos, extend);
    }

    pub fn set_visual_cursor(&mut self, caret: VisualCaret<Position>, extend: bool) {
        self.move_to(caret.position, extend);
        self.affinity = caret.affinity;
    }

    pub fn move_left(&mut self, extend: bool) {
        if self.cell.is_some() {
            self.cell_move(-1);
            return;
        }
        if !extend {
            if let Some((start, _)) = self.selection_range() {
                self.move_to(start, false);
                return;
            }
        }
        let c = self.cursor;
        let target = if c.offset > 0 {
            Position { block: c.block, offset: c.offset - 1 }
        } else if let Some(prev) = self.prev_paragraph(c.block) {
            Position { block: prev, offset: self.paragraph(prev).map_or(0, paragraph_len) }
        } else {
            c
        };
        self.move_to(target, extend);
    }

    pub fn move_right(&mut self, extend: bool) {
        if self.cell.is_some() {
            self.cell_move(1);
            return;
        }
        if !extend {
            if let Some((_, end)) = self.selection_range() {
                self.move_to(end, false);
                return;
            }
        }
        let c = self.cursor;
        let len = self.paragraph(c.block).map_or(0, paragraph_len);
        let target = if c.offset < len {
            Position { block: c.block, offset: c.offset + 1 }
        } else if let Some(next) = self.next_paragraph(c.block) {
            Position { block: next, offset: 0 }
        } else {
            c
        };
        if target != c {
            self.set_visual_cursor(VisualCaret { position: target, affinity: CaretAffinity::Upstream }, extend);
        }
    }

    pub fn move_word_left(&mut self, extend: bool) {
        let c = self.cursor;
        if c.offset == 0 {
            self.move_left(extend);
            return;
        }
        let chars = self.paragraph(c.block).map(paragraph_chars).unwrap_or_default();
        let mut i = c.offset.min(chars.len());
        while i > 0 && chars[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !chars[i - 1].is_whitespace() {
            i -= 1;
        }
        self.move_to(Position { block: c.block, offset: i }, extend);
    }

    pub fn move_word_right(&mut self, extend: bool) {
        let c = self.cursor;
        let chars = self.paragraph(c.block).map(paragraph_chars).unwrap_or_default();
        if c.offset >= chars.len() {
            self.move_right(extend);
            return;
        }
        let mut i = c.offset;
        while i < chars.len() && !chars[i].is_whitespace() {
            i += 1;
        }
        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }
        self.move_to(Position { block: c.block, offset: i }, extend);
    }

    pub fn move_to_paragraph_start(&mut self, extend: bool) {
        if self.cell.is_some() {
            self.cell_move_to(0);
            return;
        }
        let block = self.cursor.block;
        self.move_to(Position { block, offset: 0 }, extend);
    }

    pub fn move_to_paragraph_end(&mut self, extend: bool) {
        if self.cell.is_some() {
            self.cell_move_to(usize::MAX);
            return;
        }
        let block = self.cursor.block;
        let len = self.paragraph(block).map_or(0, paragraph_len);
        self.move_to(Position { block, offset: len }, extend);
    }

    pub fn move_to_document_start(&mut self, extend: bool) {
        self.move_to(Position { block: 0, offset: 0 }, extend);
    }

    pub fn move_to_document_end(&mut self, extend: bool) {
        let block = self.doc.blocks.len().saturating_sub(1);
        self.move_to(Position { block, offset: usize::MAX }, extend);
    }

    pub fn select_all(&mut self) {
        let start = self.clamp(Position { block: 0, offset: 0 });
        let end = self.clamp(Position { block: self.doc.blocks.len().saturating_sub(1), offset: usize::MAX });
        self.anchor = Some(start);
        self.cursor = end;
        self.affinity = CaretAffinity::default();
        self.typing_style = None;
        self.last_kind = None;
    }

    // ---- ввод и удаление ----

    fn delete_range(&mut self, start: Position, end: Position) {
        if start.block == end.block {
            if let Some(p) = self.paragraph_mut(start.block) {
                delete_in_paragraph(p, start.offset, end.offset);
            }
        } else {
            let mut tail: Vec<Inline> = Vec::new();
            if let Some(p) = self.paragraph_mut(end.block) {
                delete_in_paragraph(p, 0, end.offset);
                tail = std::mem::take(&mut p.inlines);
            }
            if let Some(p) = self.paragraph_mut(start.block) {
                let len = paragraph_len(p);
                delete_in_paragraph(p, start.offset, len);
                p.inlines.extend(tail);
                normalize_inlines(&mut p.inlines);
            }
            let last = end.block.min(self.doc.blocks.len().saturating_sub(1));
            if start.block < last {
                self.doc.blocks.drain(start.block + 1..=last);
            }
        }
        self.cursor = start;
        self.anchor = None;
    }

    /// Удаляет выделенный текст; возвращает `false`, если выделения нет.
    pub fn delete_selection(&mut self) -> bool {
        let Some((start, end)) = self.selection_range() else {
            return false;
        };
        self.begin_edit(EditKind::Other);
        self.delete_range(start, end);
        true
    }

    fn insert_plain(&mut self, text: &str) {
        let style = self.typing_style.clone().unwrap_or_else(|| self.style_at_cursor());
        let count = text.chars().count();
        let c = self.cursor;
        if let Some(p) = self.paragraph_mut(c.block) {
            insert_inline_at(p, c.offset, Inline::Text { text: text.to_string(), style });
        }
        self.cursor.offset += count;
        self.affinity = CaretAffinity::Upstream;
    }

    fn split_inner(&mut self) {
        let c = self.cursor;
        let Some(p) = self.paragraph_mut(c.block) else {
            return;
        };
        let tail = take_tail(p, c.offset);
        let mut new_paragraph = Paragraph { style: p.style.clone(), heading: None, list: p.list, inlines: tail };
        new_paragraph.style.page_break_before = false;
        self.doc.blocks.insert(c.block + 1, Block::Paragraph(new_paragraph));
        self.cursor = Position { block: c.block + 1, offset: 0 };
        self.affinity = CaretAffinity::default();
    }

    /// Вставляет текст на место курсора (или выделения). `\n` создаёт новый абзац.
    pub fn insert_text(&mut self, text: &str) {
        if self.cell.is_some() {
            self.cell_insert_text(text);
            return;
        }
        if text.is_empty() {
            return;
        }
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        if normalized == " " && self.markdown_heading() {
            return;
        }
        let replaces = self.selection_range().is_some() || normalized.contains('\n');
        self.begin_edit(if replaces { EditKind::Other } else { EditKind::Typing });
        if let Some((start, end)) = self.selection_range() {
            self.delete_range(start, end);
        }
        for (index, part) in normalized.split('\n').enumerate() {
            if index > 0 {
                self.split_inner();
            }
            if !part.is_empty() {
                self.insert_plain(part);
            }
        }
        self.typing_style = None;
    }

    /// «# », «## », «### » в начале строки превращают её в заголовок.
    fn markdown_heading(&mut self) -> bool {
        if self.selection_range().is_some() {
            return false;
        }
        let c = self.cursor;
        let Some(p) = self.paragraph(c.block) else { return false };
        let mut line = String::new();
        let mut line_start = 0;
        let mut pos = 0;
        for inline in &p.inlines {
            if pos >= c.offset {
                break;
            }
            match inline {
                Inline::Text { text, .. } => line.extend(text.chars().take(c.offset - pos)),
                Inline::LineBreak => {
                    line.clear();
                    line_start = pos + 1;
                }
                _ => line.push('\u{fffc}'),
            }
            pos += inline_len(inline);
        }
        let level = match line.as_str() {
            "#" => 1,
            "##" => 2,
            "###" => 3,
            _ => return false,
        };
        self.begin_edit(EditKind::Other);
        self.delete_range(Position { block: c.block, offset: line_start }, c);
        self.set_heading(Some(level));
        let mut style = self.style_at_cursor();
        style.bold = true;
        style.font_size_pt = Some(heading_size(level));
        self.typing_style = Some(style);
        true
    }

    /// Enter: новый абзац; в пустом пункте списка — выход из списка.
    pub fn split_paragraph(&mut self) {
        if self.cell.is_some() {
            self.cell_insert_break();
            return;
        }
        self.begin_edit(EditKind::Other);
        if let Some((start, end)) = self.selection_range() {
            self.delete_range(start, end);
        }
        let block = self.cursor.block;
        let empty_list_item = self.paragraph(block).map_or(false, |p| p.list.is_some() && p.inlines.is_empty());
        if empty_list_item {
            if let Some(p) = self.paragraph_mut(block) {
                p.list = None;
                p.style.text_indent = Some(DEFAULT_TEXT_INDENT_PX);
            }
            return;
        }
        self.split_inner();
        self.typing_style = None;
    }

    /// Shift+Enter: перенос строки внутри абзаца.
    pub fn insert_line_break(&mut self) {
        if self.cell.is_some() {
            self.cell_insert_break();
            return;
        }
        self.begin_edit(EditKind::Other);
        if let Some((start, end)) = self.selection_range() {
            self.delete_range(start, end);
        }
        let c = self.cursor;
        if let Some(p) = self.paragraph_mut(c.block) {
            insert_inline_at(p, c.offset, Inline::LineBreak);
        }
        self.cursor.offset += 1;
    }

    fn merge_into_previous(&mut self, block: usize) {
        if block == 0 || self.paragraph(block).is_none() || self.paragraph(block - 1).is_none() {
            return;
        }
        let tail = match self.doc.blocks.remove(block) {
            Block::Paragraph(p) => p.inlines,
            other => {
                self.doc.blocks.insert(block, other);
                return;
            }
        };
        let mut previous_len = 0;
        if let Some(prev) = self.paragraph_mut(block - 1) {
            previous_len = paragraph_len(prev);
            prev.inlines.extend(tail);
            normalize_inlines(&mut prev.inlines);
        }
        self.cursor = Position { block: block - 1, offset: previous_len };
    }

    pub fn delete_backward(&mut self) {
        if self.cell.is_some() {
            self.cell_delete(true);
            return;
        }
        if self.delete_selection() {
            return;
        }
        let c = self.cursor;
        if c.offset > 0 {
            self.begin_edit(EditKind::Deleting);
            if let Some(p) = self.paragraph_mut(c.block) {
                delete_in_paragraph(p, c.offset - 1, c.offset);
            }
            self.cursor.offset -= 1;
            return;
        }
        let (is_list, breaks_page) = self
            .paragraph(c.block)
            .map_or((false, false), |p| (p.list.is_some(), p.style.page_break_before));
        if breaks_page {
            self.begin_edit(EditKind::Other);
            if let Some(p) = self.paragraph_mut(c.block) {
                p.style.page_break_before = false;
            }
            return;
        }
        if is_list {
            self.begin_edit(EditKind::Other);
            if let Some(p) = self.paragraph_mut(c.block) {
                p.list = None;
                p.style.text_indent = Some(DEFAULT_TEXT_INDENT_PX);
            }
            return;
        }
        if c.block == 0 {
            return;
        }
        match self.doc.blocks.get(c.block - 1) {
            Some(Block::Paragraph(_)) => {
                self.begin_edit(EditKind::Other);
                self.merge_into_previous(c.block);
            }
            Some(Block::PageBreak) => {
                self.begin_edit(EditKind::Other);
                self.doc.blocks.remove(c.block - 1);
                self.cursor.block -= 1;
            }
            _ => {}
        }
    }

    pub fn delete_forward(&mut self) {
        if self.cell.is_some() {
            self.cell_delete(false);
            return;
        }
        if self.delete_selection() {
            return;
        }
        let c = self.cursor;
        let len = self.paragraph(c.block).map_or(0, paragraph_len);
        if c.offset < len {
            self.begin_edit(EditKind::Deleting);
            if let Some(p) = self.paragraph_mut(c.block) {
                delete_in_paragraph(p, c.offset, c.offset + 1);
            }
            return;
        }
        match self.doc.blocks.get(c.block + 1) {
            Some(Block::Paragraph(_)) => {
                self.begin_edit(EditKind::Other);
                self.merge_into_previous(c.block + 1);
            }
            Some(Block::PageBreak) => {
                self.begin_edit(EditKind::Other);
                self.doc.blocks.remove(c.block + 1);
            }
            _ => {}
        }
    }

    // ---- форматирование символов ----

    fn apply_char_style(&mut self, change: &dyn Fn(&mut CharStyle)) {
        if let Some((start, end)) = self.selection_range() {
            self.begin_edit(EditKind::Other);
            for block in start.block..=end.block {
                let Some(p) = self.paragraph_mut(block) else {
                    continue;
                };
                let len = paragraph_len(p);
                let from = if block == start.block { start.offset } else { 0 };
                let to = if block == end.block { end.offset } else { len };
                apply_style_range(p, from, to, change);
            }
        } else {
            let mut style = self.typing_style.clone().unwrap_or_else(|| self.style_at_cursor());
            change(&mut style);
            self.typing_style = Some(style);
        }
    }

    /// Выполняется ли условие для всего выделенного текста (или для места курсора).
    fn all_selected(&self, test: &dyn Fn(&CharStyle) -> bool) -> bool {
        let Some((start, end)) = self.selection_range() else {
            let style = self.typing_style.clone().unwrap_or_else(|| self.style_at_cursor());
            return test(&style);
        };
        let mut seen = false;
        for block in start.block..=end.block {
            let Some(p) = self.paragraph(block) else {
                continue;
            };
            let from = if block == start.block { start.offset } else { 0 };
            let to = if block == end.block { end.offset } else { paragraph_len(p) };
            let mut pos = 0usize;
            for inline in &p.inlines {
                let len = inline_len(inline);
                if let Inline::Text { style, .. } = inline {
                    if pos < to && pos + len > from {
                        seen = true;
                        if !test(style) {
                            return false;
                        }
                    }
                }
                pos += len;
            }
        }
        seen
    }

    pub fn is_bold(&self) -> bool {
        self.all_selected(&|s: &CharStyle| s.bold)
    }

    pub fn is_italic(&self) -> bool {
        self.all_selected(&|s: &CharStyle| s.italic)
    }

    pub fn is_underline(&self) -> bool {
        self.all_selected(&|s: &CharStyle| s.underline)
    }

    pub fn toggle_bold(&mut self) {
        let on = !self.is_bold();
        self.apply_char_style(&move |s: &mut CharStyle| s.bold = on);
    }

    pub fn toggle_italic(&mut self) {
        let on = !self.is_italic();
        self.apply_char_style(&move |s: &mut CharStyle| s.italic = on);
    }

    pub fn toggle_underline(&mut self) {
        let on = !self.is_underline();
        self.apply_char_style(&move |s: &mut CharStyle| s.underline = on);
    }

    pub fn set_color(&mut self, color: Option<&str>) {
        let color = color.map(str::to_string);
        self.apply_char_style(&move |s: &mut CharStyle| s.color = color.clone());
    }

    pub fn set_font_family(&mut self, family: Option<&str>) {
        let family = family.map(str::to_string);
        self.apply_char_style(&move |s: &mut CharStyle| s.font_family = family.clone());
    }

    /// Размер в pt, ограничен диапазоном 6..=96.
    pub fn set_font_size(&mut self, size_pt: f32) {
        let size = size_pt.clamp(6.0, 96.0);
        self.apply_char_style(&move |s: &mut CharStyle| s.font_size_pt = Some(size));
    }

    /// Ссылка на выделенный текст; без выделения вставляет `title` (или адрес) как ссылку.
    pub fn insert_link(&mut self, url: &str, title: &str) {
        let make_link = |style: &mut CharStyle, url: &str| {
            style.link = Some(url.to_string());
            style.underline = true;
            style.color = Some(LINK_COLOR.to_string());
        };
        if self.selection_range().is_some() {
            let url = url.to_string();
            self.apply_char_style(&move |s: &mut CharStyle| {
                s.link = Some(url.clone());
                s.underline = true;
                s.color = Some(LINK_COLOR.to_string());
            });
            return;
        }
        let mut style = CharStyle::default();
        make_link(&mut style, url);
        let text = if title.is_empty() { url } else { title };
        self.begin_edit(EditKind::Other);
        let mut c = self.cursor;
        // Две ссылки подряд разделяем обычным пробелом.
        let glued = c.offset > 0 && self.paragraph(c.block).map_or(false, |p| style_at(p, c.offset).link.is_some());
        if let Some(p) = self.paragraph_mut(c.block) {
            if glued {
                insert_inline_at(p, c.offset, Inline::Text { text: " ".to_string(), style: CharStyle::default() });
                c.offset += 1;
                self.cursor.offset += 1;
            }
        }
        if let Some(p) = self.paragraph_mut(c.block) {
            insert_inline_at(p, c.offset, Inline::Text { text: text.to_string(), style });
        }
        self.cursor.offset += text.chars().count();
        self.typing_style = None;
    }

    /// Перекрашивает только что вставленную ссылку длиной `length` перед курсором.
    pub fn color_last_link(&mut self, length: usize, color: &str) {
        // Part of the preceding link insertion's undo step, not a separate edit.
        self.document_revision = next_document_revision();
        let c = self.cursor;
        if let Some(p) = self.paragraph_mut(c.block) {
            apply_style_range(p, c.offset.saturating_sub(length), c.offset, &|s: &mut CharStyle| s.color = Some(color.to_string()));
        }
    }

    /// Находится ли позиция внутри ссылки (края ссылки не считаются).
    pub fn inside_link(&self, at: Position) -> bool {
        let Some(p) = self.paragraph(at.block) else { return false };
        let len = paragraph_len(p);
        at.offset > 0 && at.offset < len
            && match (style_at(p, at.offset).link, style_at(p, at.offset + 1).link) {
                (Some(before), Some(after)) => before == after,
                _ => false,
            }
    }

    // ---- форматирование абзацев ----

    fn selected_paragraph_blocks(&self) -> Vec<usize> {
        let (start, end) = self.selection_range().unwrap_or((self.cursor, self.cursor));
        (start.block..=end.block).filter(|&b| self.paragraph(b).is_some()).collect()
    }

    fn edit_paragraphs(&mut self, change: &dyn Fn(&mut Paragraph)) {
        if self.cell.is_some() {
            return;
        }
        self.begin_edit(EditKind::Other);
        for block in self.isolate_lines() {
            if let Some(p) = self.paragraph_mut(block) {
                change(p);
            }
        }
    }

    pub fn set_alignment(&mut self, align: Align) {
        self.edit_paragraphs(&move |p: &mut Paragraph| p.style.align = Some(align));
    }

    /// Включает список этого вида; если он уже везде включён — выключает.
    pub fn toggle_list(&mut self, kind: ListKind) {
        let all_same = self
            .selected_paragraph_blocks()
            .iter()
            .all(|&b| self.paragraph(b).and_then(|p| p.list).map_or(false, |l| l.kind == kind));
        self.edit_paragraphs(&move |p: &mut Paragraph| {
            if all_same {
                p.list = None;
                p.style.text_indent = Some(DEFAULT_TEXT_INDENT_PX);
            } else {
                let level = p.list.map_or(1, |l| l.level);
                p.list = Some(ListInfo { kind, level });
                p.style.text_indent = Some(0.0);
            }
        });
    }

    /// Меняет вложенность пунктов списка на `delta` уровней (1..=8).
    pub fn change_list_level(&mut self, delta: i8) {
        self.edit_paragraphs(&move |p: &mut Paragraph| {
            if let Some(info) = p.list {
                let level = (info.level as i16 + delta as i16).clamp(1, 8) as u8;
                p.list = Some(ListInfo { kind: info.kind, level });
            }
        });
    }

    /// Цитата: отступы, фон и курсив, как в Python-версии.
    pub fn set_quote(&mut self, on: bool) {
        self.edit_paragraphs(&move |p: &mut Paragraph| {
            if on {
                p.style.margin_left = Some(24.0);
                p.style.margin_right = Some(18.0);
                p.style.background = Some("#f0f0f0".to_string());
            } else {
                p.style.margin_left = Some(0.0);
                p.style.margin_right = Some(0.0);
                p.style.background = None;
            }
            for inline in p.inlines.iter_mut() {
                if let Inline::Text { style, .. } = inline {
                    style.italic = on;
                }
            }
            normalize_inlines(&mut p.inlines);
        });
    }

    // ---- вставка объектов ----

    pub fn insert_image(&mut self, src: &str, width: Option<f32>, height: Option<f32>) {
        if self.cell.is_some() {
            self.begin_edit(EditKind::Other);
            let Some(c) = self.cell else {
                return;
            };
            if let Some(p) = self.cell_paragraph_mut() {
                insert_inline_at(p, c.offset, Inline::Image { src: src.to_string(), width, height });
            }
            if let Some(cell) = self.cell.as_mut() {
                cell.offset += 1;
            }
            return;
        }
        self.begin_edit(EditKind::Other);
        if let Some((start, end)) = self.selection_range() {
            self.delete_range(start, end);
        }
        let c = self.cursor;
        if let Some(p) = self.paragraph_mut(c.block) {
            insert_inline_at(p, c.offset, Inline::Image { src: src.to_string(), width, height });
        }
        self.cursor.offset += 1;
    }

    /// Ручной разрыв страницы: текст после курсора начинается с новой страницы.
    pub fn insert_page_break(&mut self) {
        self.begin_edit(EditKind::Other);
        if let Some((start, end)) = self.selection_range() {
            self.delete_range(start, end);
        }
        let c = self.cursor;
        if c.offset > 0 {
            self.split_inner();
        }
        let block = self.cursor.block;
        if let Some(p) = self.paragraph_mut(block) {
            p.style.page_break_before = true;
        }
    }

    /// Таблица после текущего абзаца; курсор переходит в абзац под ней.
    pub fn insert_table(&mut self, rows: usize, columns: usize) {
        let rows = rows.clamp(1, 30);
        let columns = columns.clamp(1, 20);
        self.begin_edit(EditKind::Other);
        if let Some((start, end)) = self.selection_range() {
            self.delete_range(start, end);
        }
        let make_cell = || {
            let mut paragraph = Paragraph::with_defaults();
            paragraph.inlines.push(Inline::Text { text: " ".to_string(), style: CharStyle::default() });
            Cell {
                attrs: vec![("style".to_string(), " vertical-align:top;".to_string())],
                header: false,
                blocks: vec![Block::Paragraph(paragraph)],
            }
        };
        let table = Table {
            attrs: vec![
                ("border".to_string(), "1".to_string()),
                ("cellspacing".to_string(), "2".to_string()),
                ("cellpadding".to_string(), "0".to_string()),
            ],
            rows: (0..rows).map(|_| (0..columns).map(|_| make_cell()).collect()).collect(),
        };
        let insert_at = self.cursor.block + 1;
        self.doc.blocks.insert(insert_at, Block::Table(table));
        if !matches!(self.doc.blocks.get(insert_at + 1), Some(Block::Paragraph(_))) {
            self.doc.blocks.insert(insert_at + 1, Block::Paragraph(Paragraph::with_defaults()));
        }
        self.cursor = Position { block: insert_at + 1, offset: 0 };
        self.anchor = None;
    }
}

impl Editor {
    /// Размер шрифта в месте курсора (для кнопок «A+» и «A−»).
    pub fn cursor_font_size(&self) -> f32 {
        self.style_at_cursor().font_size_pt.unwrap_or(DEFAULT_FONT_SIZE_PT)
    }
}


// ---- Ячейки таблиц -------------------------------------------------------------------

fn blank_cell() -> Cell {
    let mut paragraph = Paragraph::with_defaults();
    paragraph.inlines.push(Inline::Text { text: " ".to_string(), style: CharStyle::default() });
    Cell {
        attrs: vec![("style".to_string(), " vertical-align:top;".to_string())],
        header: false,
        blocks: vec![Block::Paragraph(paragraph)],
    }
}

impl Editor {
    pub fn in_cell(&self) -> bool {
        self.cell.is_some()
    }

    pub fn cell(&self) -> Option<CellPos> {
        self.cell
    }

    pub fn visual_cell(&self) -> Option<VisualCaret<CellPos>> {
        self.cell.map(|position| VisualCaret { position, affinity: self.affinity })
    }

    /// Абзац внутри ячейки, где стоит курсор.
    fn cell_paragraph(&self) -> Option<&Paragraph> {
        let c = self.cell?;
        match self.doc.blocks.get(c.block)? {
            Block::Table(table) => match table.rows.get(c.row)?.get(c.col)?.blocks.first()? {
                Block::Paragraph(p) => Some(p),
                _ => None,
            },
            _ => None,
        }
    }

    fn cell_paragraph_mut(&mut self) -> Option<&mut Paragraph> {
        let c = self.cell?;
        match self.doc.blocks.get_mut(c.block)? {
            Block::Table(table) => match table.rows.get_mut(c.row)?.get_mut(c.col)?.blocks.first_mut()? {
                Block::Paragraph(p) => Some(p),
                _ => None,
            },
            _ => None,
        }
    }

    /// Ставит курсор в ячейку (позиция в тексте ячейки уже известна).
    pub fn enter_cell(&mut self, cell: CellPos) {
        self.enter_visual_cell(VisualCaret::downstream(cell));
    }

    pub fn enter_visual_cell(&mut self, caret: VisualCaret<CellPos>) {
        self.cell = Some(caret.position);
        self.affinity = caret.affinity;
        let len = self.cell_paragraph().map_or(0, paragraph_len);
        if let Some(c) = self.cell.as_mut() {
            c.offset = c.offset.min(len);
        }
        if self.cell_paragraph().is_none() {
            self.cell = None;
        }
        self.anchor = None;
        self.typing_style = None;
        self.last_kind = None;
    }

    pub fn exit_cell(&mut self) {
        self.cell = None;
        self.affinity = CaretAffinity::default();
        self.typing_style = None;
    }

    fn cell_insert_text(&mut self, text: &str) {
        self.begin_edit(EditKind::Typing);
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        for (index, part) in normalized.split('\n').enumerate() {
            if index > 0 {
                self.cell_insert_break();
            }
            if !part.is_empty() {
                self.cell_insert_plain(part);
            }
        }
        self.typing_style = None;
    }

    fn cell_insert_plain(&mut self, text: &str) {
        let Some(c) = self.cell else {
            return;
        };
        let style = self.typing_style.clone().unwrap_or_else(|| self.style_at_cursor());
        let count = text.chars().count();
        if let Some(p) = self.cell_paragraph_mut() {
            insert_inline_at(p, c.offset, Inline::Text { text: text.to_string(), style });
        }
        if let Some(cell) = self.cell.as_mut() {
            cell.offset += count;
            self.affinity = CaretAffinity::Upstream;
        }
    }

    fn cell_insert_break(&mut self) {
        self.begin_edit(EditKind::Other);
        let Some(c) = self.cell else {
            return;
        };
        if let Some(p) = self.cell_paragraph_mut() {
            insert_inline_at(p, c.offset, Inline::LineBreak);
        }
        if let Some(cell) = self.cell.as_mut() {
            cell.offset += 1;
        }
        self.affinity = CaretAffinity::default();
    }

    fn cell_delete(&mut self, backward: bool) {
        let Some(c) = self.cell else {
            return;
        };
        let len = self.cell_paragraph().map_or(0, paragraph_len);
        if backward {
            if c.offset == 0 {
                return;
            }
            self.begin_edit(EditKind::Deleting);
            if let Some(p) = self.cell_paragraph_mut() {
                delete_in_paragraph(p, c.offset - 1, c.offset);
            }
            if let Some(cell) = self.cell.as_mut() {
                cell.offset -= 1;
            }
        } else {
            if c.offset >= len {
                return;
            }
            self.begin_edit(EditKind::Deleting);
            if let Some(p) = self.cell_paragraph_mut() {
                delete_in_paragraph(p, c.offset, c.offset + 1);
            }
        }
        self.typing_style = None;
    }

    fn cell_move(&mut self, delta: i32) {
        let Some(c) = self.cell else {
            return;
        };
        let target = (c.offset as i64 + delta as i64).max(0) as usize;
        self.cell_move_to(target);
        if delta > 0 && self.cell.is_some_and(|next| next.offset != c.offset) {
            self.affinity = CaretAffinity::Upstream;
        }
    }

    fn cell_move_to(&mut self, target: usize) {
        let len = self.cell_paragraph().map_or(0, paragraph_len);
        if let Some(c) = self.cell.as_mut() {
            c.offset = target.min(len);
        }
        self.affinity = CaretAffinity::default();
        self.typing_style = None;
        self.last_kind = None;
    }

    /// Tab и Shift+Tab: переход к следующей или предыдущей ячейке (по строкам).
    pub fn cell_tab(&mut self, backward: bool) {
        let Some(c) = self.cell else {
            return;
        };
        let next = match self.doc.blocks.get(c.block) {
            Some(Block::Table(table)) => {
                let (row, col) = (c.row, c.col);
                if !backward {
                    if col + 1 < table.rows.get(row).map_or(0, |r| r.len()) {
                        Some((row, col + 1))
                    } else if row + 1 < table.rows.len() {
                        Some((row + 1, 0))
                    } else {
                        None
                    }
                } else if col > 0 {
                    Some((row, col - 1))
                } else if row > 0 {
                    let previous_len = table.rows[row - 1].len();
                    Some((row - 1, previous_len.saturating_sub(1)))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((row, col)) = next {
            self.enter_cell(CellPos { block: c.block, row, col, offset: 0 });
        }
    }

    /// Стрелки вверх и вниз внутри таблицы: та же колонка в соседней строке.
    pub fn cell_row_move(&mut self, delta: i32) {
        let Some(c) = self.cell else {
            return;
        };
        let target_row = c.row as i64 + delta as i64;
        let rows = match self.doc.blocks.get(c.block) {
            Some(Block::Table(table)) => table.rows.len() as i64,
            _ => return,
        };
        if target_row < 0 || target_row >= rows {
            return;
        }
        let target_col = match self.doc.blocks.get(c.block) {
            Some(Block::Table(table)) => {
                let len = table.rows[target_row as usize].len();
                if len == 0 { return; }
                c.col.min(len - 1)
            }
            _ => return,
        };
        self.enter_cell(CellPos { block: c.block, row: target_row as usize, col: target_col, offset: 0 });
    }

    /// Добавляет строку под текущей (в ячейке курсора).
    pub fn table_add_row(&mut self) -> bool {
        let Some(c) = self.cell else {
            return false;
        };
        let Some(Block::Table(table)) = self.doc.blocks.get_mut(c.block) else {
            return false;
        };
        let columns = table.rows.get(c.row).map_or(1, |r| r.len()).max(1);
        self.begin_edit(EditKind::Other);
        if let Some(Block::Table(table)) = self.doc.blocks.get_mut(c.block) {
            table.rows.insert(c.row + 1, (0..columns).map(|_| blank_cell()).collect());
        }
        true
    }

    /// Добавляет столбец справа от текущего.
    pub fn table_add_column(&mut self) -> bool {
        let Some(c) = self.cell else {
            return false;
        };
        self.begin_edit(EditKind::Other);
        let Some(Block::Table(table)) = self.doc.blocks.get_mut(c.block) else {
            return false;
        };
        for row in table.rows.iter_mut() {
            let at = (c.col + 1).min(row.len());
            row.insert(at, blank_cell());
        }
        true
    }

    /// Удаляет строку курсора (если в таблице больше одной строки).
    pub fn table_remove_row(&mut self) -> bool {
        let Some(c) = self.cell else {
            return false;
        };
        let Some(Block::Table(table)) = self.doc.blocks.get(c.block) else {
            return false;
        };
        if table.rows.len() <= 1 {
            return false;
        }
        self.begin_edit(EditKind::Other);
        if let Some(Block::Table(table)) = self.doc.blocks.get_mut(c.block) {
            table.rows.remove(c.row);
            let row = c.row.min(table.rows.len() - 1);
            let col = c.col.min(table.rows[row].len().saturating_sub(1));
            self.cell = Some(CellPos { block: c.block, row, col, offset: 0 });
        }
        true
    }

    /// Удаляет столбец курсора (если в строках больше одного столбца).
    pub fn table_remove_column(&mut self) -> bool {
        let Some(c) = self.cell else {
            return false;
        };
        let Some(Block::Table(table)) = self.doc.blocks.get(c.block) else {
            return false;
        };
        if table.rows.iter().all(|r| r.len() <= 1) {
            return false;
        }
        self.begin_edit(EditKind::Other);
        if let Some(Block::Table(table)) = self.doc.blocks.get_mut(c.block) {
            for row in table.rows.iter_mut() {
                if row.len() > 1 && c.col < row.len() {
                    row.remove(c.col);
                }
            }
            let row = c.row.min(table.rows.len() - 1);
            let col = c.col.min(table.rows[row].len().saturating_sub(1));
            self.cell = Some(CellPos { block: c.block, row, col, offset: 0 });
        }
        true
    }
}


// ---- Значения для выпадающих списков панели форматирования ------------------------

impl Editor {
    /// Название шрифта у курсора (по умолчанию — Arial).
    pub fn cursor_font_family(&self) -> String {
        self.style_at_cursor()
            .font_family
            .unwrap_or_else(|| DEFAULT_FONT_FAMILY.to_string())
    }

    /// Выравнивание абзаца с курсором.
    pub fn cursor_align(&self) -> Align {
        self.paragraph(self.cursor.block)
            .and_then(|p| p.style.align)
            .unwrap_or(Align::Left)
    }

    /// Вид списка абзаца с курсором.
    pub fn cursor_list(&self) -> Option<ListKind> {
        self.paragraph(self.cursor.block).and_then(|p| p.list).map(|l| l.kind)
    }

    /// Текущий цвет выделенного текста или следующего символа при вводе.
    pub fn cursor_color(&self) -> Option<String> {
        if let Some(typing) = self.typing_style.as_ref().filter(|_| self.selection_range().is_none()) {
            return typing.color.clone();
        }
        self.style_at_cursor().color
    }

    /// Уровень заголовка абзаца с курсором (1–6).
    pub fn cursor_heading(&self) -> Option<u8> {
        self.paragraph(self.cursor.block).and_then(|p| p.heading)
    }

    /// Вид списка для выделенных абзацев; `None` — убрать список.
    pub fn set_list(&mut self, kind: Option<ListKind>) {
        self.edit_paragraphs(&move |p: &mut Paragraph| match kind {
            Some(kind) => {
                let level = p.list.map_or(1, |l| l.level);
                p.list = Some(ListInfo { kind, level });
                p.style.text_indent = Some(0.0);
            }
            None => {
                p.list = None;
                p.style.text_indent = Some(DEFAULT_TEXT_INDENT_PX);
            }
        });
    }

    /// Заголовок 1–3 для строк под курсором или выделением; `None` — обычный текст.
    /// Строки, разделённые переносом (`<br>`), отделяются в свои абзацы,
    /// чтобы заголовком не становился весь текст.
    pub fn set_heading(&mut self, level: Option<u8>) {
        self.edit_paragraphs(&move |p: &mut Paragraph| restyle_heading(p, level));
    }

    /// Выделяет затронутые строки (разделённые `<br>`) в отдельные абзацы и возвращает их номера.
    fn isolate_lines(&mut self) -> Vec<usize> {
        let mut targets: Vec<usize> = Vec::new();
        let (start, end) = self.selection_range().unwrap_or((self.cursor, self.cursor));
        let last = if end.block > start.block && end.offset == 0 { end.block - 1 } else { end.block };
        // С конца, чтобы вставка абзацев не сдвигала ещё не обработанные.
        for block in (start.block..=last).rev() {
            let Some(p) = self.paragraph_mut(block) else { continue };
            let len = paragraph_len(p);
            let from = if block == start.block { start.offset.min(len) } else { 0 };
            let to = if block == end.block { end.offset.min(len) } else { len };
            let mut breaks = Vec::new();
            let mut pos = 0;
            for inline in &p.inlines {
                if matches!(inline, Inline::LineBreak) {
                    breaks.push(pos);
                }
                pos += inline_len(inline);
            }
            let before = breaks.iter().rev().find(|&&b| b < from).copied();
            // Выделение, закончившееся в начале следующей строки, её не захватывает.
            let probe = if to > from { to - 1 } else { to };
            let after = breaks.iter().find(|&&b| b >= probe).copied();

            let tail = after.map(|b| {
                let mut rest = take_tail(p, b);
                rest.remove(0);
                Paragraph { style: p.style.clone(), heading: p.heading, list: p.list, inlines: rest }
            });
            let middle = before.map(|b| {
                let mut rest = take_tail(p, b);
                rest.remove(0);
                Paragraph { style: p.style.clone(), heading: p.heading, list: p.list, inlines: rest }
            });
            let added = usize::from(middle.is_some()) + usize::from(tail.is_some());
            let target = block + usize::from(middle.is_some());
            if let Some(mut tail) = tail {
                tail.style.page_break_before = false;
                self.doc.blocks.insert(block + 1, Block::Paragraph(tail));
            }
            if let Some(mut middle) = middle {
                middle.style.page_break_before = false;
                self.doc.blocks.insert(block + 1, Block::Paragraph(middle));
            }
            let shift = |at: &mut Position| {
                if at.block > block {
                    at.block += added;
                } else if at.block == block {
                    if let Some(a) = after.filter(|&a| at.offset > a) {
                        at.block = target + 1;
                        at.offset -= a + 1;
                    } else if let Some(b) = before.filter(|&b| at.offset > b) {
                        at.block = target;
                        at.offset -= b + 1;
                    }
                }
            };
            shift(&mut self.cursor);
            if let Some(anchor) = self.anchor.as_mut() {
                shift(anchor);
            }
            for t in targets.iter_mut() {
                *t += added;
            }
            targets.push(target);
        }
        targets
    }
}

/// Кегль заголовка по уровню.
fn heading_size(level: u8) -> f32 {
    match level {
        1 => 18.0,
        2 => 14.0,
        3 => 13.0,
        _ => 12.0,
    }
}

fn restyle_heading(p: &mut Paragraph, level: Option<u8>) {
    // Остатки заголовка (например после Enter посередине) тоже должны сбрасываться.
    let looks_like_heading = p.heading.is_some()
        || (!p.inlines.is_empty() && p.inlines.iter().all(|inline| matches!(inline,
            Inline::Text { style, .. } if style.bold && matches!(style.font_size_pt, Some(s) if [24.0, 18.0, 14.0, 13.0, 12.0].contains(&s)))));
    p.heading = level;
    if level.is_none() && !looks_like_heading {
        return;
    }
    let size = level.map(heading_size);
    for inline in p.inlines.iter_mut() {
        if let Inline::Text { style, .. } = inline {
            style.bold = level.is_some();
            style.font_size_pt = size;
        }
    }
    normalize_inlines(&mut p.inlines);
}

impl Editor {
    /// Картинка сразу перед курсором: адрес и размер; `None`, если перед курсором не картинка.
    pub fn image_before_cursor(&self) -> Option<(String, Option<f32>, Option<f32>)> {
        let p = self.paragraph(self.cursor.block)?;
        if self.cursor.offset == 0 {
            return None;
        }
        let target = self.cursor.offset - 1;
        let mut pos = 0usize;
        for inline in &p.inlines {
            let len = inline_len(inline);
            if target >= pos && target < pos + len {
                return match inline {
                    Inline::Image { src, width, height } => Some((src.clone(), *width, *height)),
                    _ => None,
                };
            }
            pos += len;
        }
        None
    }
}

#[cfg(test)]
mod history_sharing_tests {
    use super::*;

    /// Independent reference: the previous history retained a complete owned
    /// clone alongside cursor/anchor, with no equality-based sharing.
    #[derive(Clone)]
    struct FullClone {
        doc: Document,
        cursor: Position,
        anchor: Option<Position>,
        cell: Option<CellPos>,
        affinity: CaretAffinity,
    }

    impl FullClone {
        fn capture(editor: &Editor) -> Self {
            Self { doc: editor.doc.clone(), cursor: editor.cursor, anchor: editor.anchor,
                cell: editor.cell, affinity: editor.affinity }
        }

        fn check(&self, editor: &Editor) {
            assert_eq!(editor.doc, self.doc);
            assert_eq!(editor.doc.to_html(), self.doc.to_html());
            assert_eq!(editor.cursor, self.cursor);
            assert_eq!(editor.anchor, self.anchor);
            assert_eq!(editor.cell, self.cell);
            assert_eq!(editor.affinity, self.affinity);
        }
    }

    fn group(editor: &mut Editor, reference: &mut Vec<FullClone>, action: impl FnOnce(&mut Editor)) {
        let old_depth = editor.undo.len();
        reference.push(FullClone::capture(editor));
        if reference.len() > MAX_HISTORY { reference.remove(0); }
        action(editor);
        assert_eq!(editor.undo.len(), (old_depth + 1).min(MAX_HISTORY));
    }

    fn round_trip(editor: &mut Editor, reference: &[FullClone], end: &FullClone) {
        for expected in reference.iter().rev() {
            assert!(editor.undo());
            expected.check(editor);
        }
        assert!(!editor.undo());
        for expected in reference.iter().skip(1).chain(std::iter::once(end)) {
            assert!(editor.redo());
            expected.check(editor);
        }
        assert!(!editor.redo());
    }

    #[test]
    fn exact_full_clone_reference_200_groups_coalescing_and_redo_divergence() {
        let doc = Document::from_html("<h1>Глава</h1><p>Одинаковый</p><p>Одинаковый</p><p>Конец</p>");
        let mut editor = Editor::new(doc.clone());
        let mut reference = Vec::new();
        // One continuous typing group, not 100 separate undo entries.
        editor.set_cursor(Position { block: 1, offset: 0 }, false);
        group(&mut editor, &mut reference, |e| {
            for _ in 0..100 { e.insert_text("Ё"); }
        });
        assert_eq!(editor.undo.len(), 1);
        for i in 0..220 {
            let block = i % editor.doc.blocks.len();
            editor.set_cursor(Position { block, offset: i % 3 }, false);
            if i % 4 == 0 { editor.set_cursor(Position { block, offset: i % 3 + 1 }, true); }
            group(&mut editor, &mut reference, |e| e.insert_text("Я"));
        }
        assert_eq!(reference.len(), MAX_HISTORY);
        assert_eq!(editor.undo.len(), MAX_HISTORY);
        let final_state = FullClone::capture(&editor);
        round_trip(&mut editor, &reference, &final_state);
        assert!(editor.undo());
        assert!(editor.undo());
        let branch = FullClone::capture(&editor);
        editor.insert_text("Новая ветка");
        assert!(!editor.can_redo());
        assert!(editor.undo());
        branch.check(&editor);
        assert!(editor.redo());
        assert!(editor.doc.plain_text().contains("Новая ветка"));
    }

    #[test]
    fn mixed_structural_and_rich_content_matches_full_clone_reference() {
        let mut editor = Editor::new(Document::from_html(
            "<h1>Глава</h1><p>Повтор</p><p>Повтор</p><p>Начало <a href='writerworld-page://2'>ссылка</a></p><p>Финал</p>"));
        let mut reference = Vec::new();
        editor.set_cursor(Position { block: 1, offset: 2 }, false);
        group(&mut editor, &mut reference, |e| e.insert_text("разрыв\nНовая строка"));
        editor.set_cursor(Position { block: 2, offset: 0 }, false);
        group(&mut editor, &mut reference, |e| e.delete_backward());
        editor.set_cursor(Position { block: 1, offset: 0 }, false);
        editor.set_cursor(Position { block: 2, offset: 3 }, true);
        group(&mut editor, &mut reference, |e| e.toggle_bold());
        group(&mut editor, &mut reference, |e| e.set_color(Some("#aabbcc")));
        group(&mut editor, &mut reference, |e| e.set_alignment(Align::Center));
        group(&mut editor, &mut reference, |e| e.set_list(Some(ListKind::Decimal)));
        editor.move_to_document_end(false);
        group(&mut editor, &mut reference, |e| e.insert_image("assets/pic.png", Some(42.0), Some(80.0)));
        group(&mut editor, &mut reference, |e| e.insert_link("writerworld-world://4", "Объект"));
        group(&mut editor, &mut reference, |e| e.insert_page_break());
        group(&mut editor, &mut reference, |e| e.insert_table(2, 2));
        let table = editor.doc.blocks.iter().position(|b| matches!(b, Block::Table(_))).unwrap();
        editor.enter_cell(CellPos { block: table, row: 0, col: 0, offset: 0 });
        group(&mut editor, &mut reference, |e| e.insert_text("Ячейка"));
        group(&mut editor, &mut reference, |e| assert!(e.table_add_row()));
        group(&mut editor, &mut reference, |e| assert!(e.table_add_column()));
        group(&mut editor, &mut reference, |e| assert!(e.table_remove_column()));
        editor.exit_cell();
        editor.move_to_document_start(false);
        editor.move_to_document_end(true);
        group(&mut editor, &mut reference, |e| assert!(e.delete_selection()));
        let final_state = FullClone::capture(&editor);
        round_trip(&mut editor, &reference, &final_state);
    }

    #[test]
    fn shared_prefix_suffix_and_middle_preserve_repeated_blocks_and_all_float_bits() {
        let mut doc = Document::from_html("<p>А</p><p>Повтор</p><p>Повтор</p><p>Б</p><p>В</p>");
        let first = Snapshot::capture(&doc, Position::default(), None, None, CaretAffinity::Downstream, None);
        doc.blocks.insert(2, Block::PageBreak);
        let inserted = Snapshot::capture(&doc, Position::default(), None, None, CaretAffinity::Downstream, Some(&first));
        assert!(Arc::ptr_eq(&inserted.blocks[0], &first.blocks[0]));
        assert!(Arc::ptr_eq(&inserted.blocks[3], &first.blocks[2]));
        assert!(Arc::ptr_eq(&inserted.blocks[5], &first.blocks[4]));
        doc.blocks.remove(2);
        let removed = Snapshot::capture(&doc, Position::default(), None, None, CaretAffinity::Downstream, Some(&inserted));
        assert!(Arc::ptr_eq(&removed.blocks[4], &inserted.blocks[5]));
        // Changed blocks on both sides do not prevent same-index middle reuse.
        doc.blocks[0] = Block::PageBreak;
        doc.blocks[4] = Block::PageBreak;
        let middle = Snapshot::capture(&doc, Position::default(), None, None, CaretAffinity::Downstream, Some(&removed));
        assert!(Arc::ptr_eq(&middle.blocks[2], &removed.blocks[2]));
        assert_eq!(middle.into_document(), doc);

        let mut doc = Document::empty();
        let Block::Paragraph(p) = &mut doc.blocks[0] else { panic!() };
        p.style.margin_top = Some(0.0);
        p.inlines.push(Inline::Text { text: "Текст".into(), style: CharStyle { font_size_pt: Some(f32::from_bits(0x7fc0_0001)), ..Default::default() } });
        p.inlines.push(Inline::Image { src: "pic".into(), width: Some(0.0), height: Some(f32::from_bits(0x7fc0_0002)) });
        doc.default_font_size_pt = -0.0;
        let first = Snapshot::capture(&doc, Position::default(), None, None, CaretAffinity::Downstream, None);
        let same = Snapshot::capture(&doc, Position::default(), None, None, CaretAffinity::Downstream, Some(&first));
        assert!(Arc::ptr_eq(&same.blocks[0], &first.blocks[0]));
        let Block::Paragraph(p) = &mut doc.blocks[0] else { panic!() };
        p.style.margin_top = Some(-0.0);
        let Inline::Text { style, .. } = &mut p.inlines[0] else { panic!() };
        style.font_size_pt = Some(f32::from_bits(0x7fc0_0003));
        let Inline::Image { width, height, .. } = &mut p.inlines[1] else { panic!() };
        *width = Some(-0.0);
        *height = Some(f32::from_bits(0x7fc0_0004));
        let changed = Snapshot::capture(&doc, Position::default(), None, None, CaretAffinity::Downstream, Some(&same));
        assert!(!Arc::ptr_eq(&changed.blocks[0], &same.blocks[0]));
        let restored = changed.into_document();
        assert_eq!(restored.default_font_size_pt.to_bits(), (-0.0f32).to_bits());
        let Block::Paragraph(p) = &restored.blocks[0] else { panic!() };
        assert_eq!(p.style.margin_top.unwrap().to_bits(), (-0.0f32).to_bits());
        let Inline::Text { style, .. } = &p.inlines[0] else { panic!() };
        assert_eq!(style.font_size_pt.unwrap().to_bits(), 0x7fc0_0003);
        let Inline::Image { width, height, .. } = &p.inlines[1] else { panic!() };
        assert_eq!(width.unwrap().to_bits(), (-0.0f32).to_bits());
        assert_eq!(height.unwrap().to_bits(), 0x7fc0_0004);
        let original = first.into_document();
        let Block::Paragraph(p) = &original.blocks[0] else { panic!() };
        assert_eq!(p.style.margin_top.unwrap().to_bits(), 0.0f32.to_bits());
    }

    #[test]
    fn shared_history_restores_visual_wrap_affinity_and_table_cell() {
        let mut editor = Editor::new(Document::from_html("<p>Длинный текст</p><table><tr><td>Ячейка</td></tr></table>"));
        let upstream = VisualCaret { position: Position { block: 0, offset: 4 }, affinity: CaretAffinity::Upstream };
        editor.set_visual_cursor(upstream, false);
        let before = FullClone::capture(&editor);
        let revision = editor.document_revision();
        editor.insert_text("Ё");
        let typed = FullClone::capture(&editor);
        assert_ne!(editor.document_revision(), revision);
        assert!(editor.undo());
        before.check(&editor);
        assert_eq!(editor.visual_cursor(), upstream);
        assert!(editor.redo());
        typed.check(&editor);
        let table = editor.doc.blocks.iter().position(|b| matches!(b, Block::Table(_))).unwrap();
        let visual_cell = VisualCaret { position: CellPos { block: table, row: 0, col: 0, offset: 2 },
            affinity: CaretAffinity::Upstream };
        let revision = editor.document_revision();
        editor.enter_visual_cell(visual_cell);
        assert_eq!(editor.document_revision(), revision);
        let before = FullClone::capture(&editor);
        editor.insert_text("Ж");
        let after = FullClone::capture(&editor);
        assert!(editor.undo());
        before.check(&editor);
        assert_eq!(editor.visual_cell(), Some(visual_cell));
        assert!(editor.redo());
        after.check(&editor);
    }

}
