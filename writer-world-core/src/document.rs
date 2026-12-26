//! Модель документа страницы и разбор/запись HTML.
//!
//! Страницы в проекте хранятся как HTML от `QTextDocument.toHtml()`. Здесь он разбирается
//! в типизированную модель и записывается обратно в совместимом виде, чтобы одну и ту же
//! страницу можно было открыть и в Python-версии. HTML прежних версий редактора
//! (div/b/i/u/span, `data-ww-manual-page-break`) тоже читается.

use crate::html::{self, attr, escape_attr, escape_text, Token};

pub const DEFAULT_FONT_FAMILY: &str = "Arial";
pub const DEFAULT_FONT_SIZE_PT: f32 = 12.0;
/// Отступ после абзаца, совместимый с прежним Python-редактором.
pub const DEFAULT_MARGIN_BOTTOM_PX: f32 = 5.0;
/// Новые абзацы без красной строки. Явный отступ из старого HTML сохраняется при чтении и записи.
pub const DEFAULT_TEXT_INDENT_PX: f32 = 0.0;

const PAGE_BREAK_HTML: &str = "<div data-ww-manual-page-break=\"1\"></div>\n";

// ---- Модель -------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CharStyle {
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    /// Цвет в виде `#rrggbb` (или имя цвета, если оно было в исходнике).
    pub color: Option<String>,
    pub font_family: Option<String>,
    pub font_size_pt: Option<f32>,
    /// Адрес ссылки, например `writerworld-page://3` или `writerworld-object://7`.
    pub link: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

impl Align {
    fn css_name(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
            Align::Justify => "justify",
        }
    }

    fn parse(value: &str) -> Option<Align> {
        match value.trim().to_ascii_lowercase().as_str() {
            "left" | "start" => Some(Align::Left),
            "center" => Some(Align::Center),
            "right" | "end" => Some(Align::Right),
            "justify" => Some(Align::Justify),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListKind {
    Disc,
    Circle,
    Square,
    Decimal,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
}

impl ListKind {
    pub fn is_ordered(self) -> bool {
        matches!(
            self,
            ListKind::Decimal
                | ListKind::LowerAlpha
                | ListKind::UpperAlpha
                | ListKind::LowerRoman
                | ListKind::UpperRoman
        )
    }

    fn from_css_name(name: &str) -> Option<ListKind> {
        match name {
            "disc" => Some(ListKind::Disc),
            "circle" => Some(ListKind::Circle),
            "square" => Some(ListKind::Square),
            "decimal" => Some(ListKind::Decimal),
            "lower-alpha" | "lower-latin" => Some(ListKind::LowerAlpha),
            "upper-alpha" | "upper-latin" => Some(ListKind::UpperAlpha),
            "lower-roman" => Some(ListKind::LowerRoman),
            "upper-roman" => Some(ListKind::UpperRoman),
            _ => None,
        }
    }

    /// Значение атрибута `type`, как его пишет Qt (для маркера по умолчанию его нет).
    fn type_attr(self) -> Option<&'static str> {
        match self {
            ListKind::Disc | ListKind::Decimal => None,
            ListKind::Circle => Some("circle"),
            ListKind::Square => Some("square"),
            ListKind::LowerAlpha => Some("a"),
            ListKind::UpperAlpha => Some("A"),
            ListKind::LowerRoman => Some("i"),
            ListKind::UpperRoman => Some("I"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListInfo {
    pub kind: ListKind,
    /// Уровень вложенности, начиная с 1.
    pub level: u8,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParagraphStyle {
    pub align: Option<Align>,
    /// Отступы и красная строка в px; `None` — значение не задано в исходнике.
    pub margin_top: Option<f32>,
    pub margin_bottom: Option<f32>,
    pub margin_left: Option<f32>,
    pub margin_right: Option<f32>,
    pub text_indent: Option<f32>,
    pub background: Option<String>,
    /// Абзац начинает новую страницу (так Qt хранит ручной разрыв страницы).
    pub page_break_before: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Inline {
    Text { text: String, style: CharStyle },
    Image { src: String, width: Option<f32>, height: Option<f32> },
    LineBreak,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Paragraph {
    pub style: ParagraphStyle,
    /// Уровень заголовка 1..=6 (в HTML прежних версий).
    pub heading: Option<u8>,
    pub list: Option<ListInfo>,
    pub inlines: Vec<Inline>,
}

impl Paragraph {
    /// Новый абзац со стилем по умолчанию, как у редактора.
    pub fn with_defaults() -> Paragraph {
        Paragraph {
            style: ParagraphStyle {
                margin_top: Some(0.0),
                margin_bottom: Some(DEFAULT_MARGIN_BOTTOM_PX),
                margin_left: Some(0.0),
                margin_right: Some(0.0),
                text_indent: Some(DEFAULT_TEXT_INDENT_PX),
                ..ParagraphStyle::default()
            },
            ..Paragraph::default()
        }
    }

    pub fn plain_text(&self) -> String {
        let mut text = String::new();
        for inline in &self.inlines {
            match inline {
                Inline::Text { text: t, .. } => text.push_str(t),
                Inline::LineBreak => text.push('\n'),
                Inline::Image { .. } => {}
            }
        }
        text
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cell {
    /// Атрибуты тега `td`/`th` как в исходнике (стиль границ, colspan, rowspan и т. д.).
    pub attrs: Vec<(String, String)>,
    pub header: bool,
    pub blocks: Vec<Block>,
}

impl Cell {
    pub fn colspan(&self) -> u32 {
        attr(&self.attrs, "colspan").and_then(|v| v.trim().parse().ok()).unwrap_or(1)
    }

    pub fn rowspan(&self) -> u32 {
        attr(&self.attrs, "rowspan").and_then(|v| v.trim().parse().ok()).unwrap_or(1)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Table {
    /// Атрибуты тега `table` как в исходнике (border, cellspacing, style…).
    pub attrs: Vec<(String, String)>,
    pub rows: Vec<Vec<Cell>>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
    /// Ручной разрыв страницы (маркер `data-ww-manual-page-break`).
    PageBreak,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub blocks: Vec<Block>,
    pub default_font_family: String,
    pub default_font_size_pt: f32,
}

impl Default for Document {
    fn default() -> Self {
        Document {
            blocks: Vec::new(),
            default_font_family: DEFAULT_FONT_FAMILY.to_string(),
            default_font_size_pt: DEFAULT_FONT_SIZE_PT,
        }
    }
}

impl Document {
    /// Пустой документ с одним пустым абзацем (редактору всегда нужен хотя бы один блок).
    pub fn empty() -> Document {
        Document {
            blocks: vec![Block::Paragraph(Paragraph::with_defaults())],
            ..Document::default()
        }
    }

    pub fn from_html(source: &str) -> Document {
        let mut parser = Parser::new(source.contains("qrichtext"));
        for token in html::tokenize(source) {
            match token {
                Token::Text(text) => parser.text(&text),
                Token::Start { name, attrs, self_closing } => {
                    parser.start(&name, attrs);
                    if self_closing {
                        parser.end(&name);
                    }
                }
                Token::End(name) => parser.end(&name),
            }
        }
        parser.finish()
    }

    /// Текст всех блоков, абзацы разделены переводом строки (картинки пропускаются).
    pub fn plain_text(&self) -> String {
        let mut lines = Vec::new();
        collect_plain_lines(&self.blocks, &mut lines);
        lines.join("\n")
    }

    pub fn char_count(&self) -> usize {
        self.plain_text().chars().count()
    }

    pub fn word_count(&self) -> usize {
        self.plain_text().split_whitespace().count()
    }

    /// Короткий текст для карточек: пробелы схлопнуты, длинный текст обрезан с «…».
    pub fn preview_text(&self, limit: usize) -> String {
        let joined = self.plain_text().split_whitespace().collect::<Vec<_>>().join(" ");
        if joined.chars().count() <= limit {
            return joined;
        }
        let truncated: String = joined.chars().take(limit.saturating_sub(1)).collect();
        format!("{}…", truncated.trim_end())
    }

    /// Число явных разрывов страниц (маркеры и абзацы с `page-break-before`).
    pub fn manual_page_break_count(&self) -> usize {
        self.blocks
            .iter()
            .filter(|block| match block {
                Block::PageBreak => true,
                Block::Paragraph(p) => p.style.page_break_before,
                Block::Table(_) => false,
            })
            .count()
    }

    pub fn to_html(&self) -> String {
        let mut out = String::new();
        out.push_str("<!DOCTYPE HTML PUBLIC \"-//W3C//DTD HTML 4.0//EN\" \"http://www.w3.org/TR/REC-html40/strict.dtd\">\n");
        out.push_str("<html><head><meta name=\"qrichtext\" content=\"1\" /><meta charset=\"utf-8\" /><style type=\"text/css\">\n");
        out.push_str("p, li { white-space: pre-wrap; }\nhr { height: 1px; border-width: 0; }\n");
        out.push_str("</style></head>");
        out.push_str(&format!(
            "<body style=\" font-family:'{}'; font-size:{}pt; font-weight:400; font-style:normal;\">\n",
            self.default_font_family.replace('\'', ""),
            fmt_num(self.default_font_size_pt)
        ));
        write_blocks(&mut out, &self.blocks);
        out.push_str("</body></html>\n");
        out
    }
}

fn collect_plain_lines(blocks: &[Block], lines: &mut Vec<String>) {
    for block in blocks {
        match block {
            Block::Paragraph(p) => lines.push(p.plain_text()),
            Block::PageBreak => lines.push(String::new()),
            Block::Table(table) => {
                for row in &table.rows {
                    let cells: Vec<String> = row
                        .iter()
                        .map(|cell| {
                            let mut cell_lines = Vec::new();
                            collect_plain_lines(&cell.blocks, &mut cell_lines);
                            cell_lines.join("\n")
                        })
                        .collect();
                    lines.push(cells.join("\t"));
                }
            }
        }
    }
}

// ---- Числа и CSS-значения ---------------------------------------------------------------

fn fmt_num(value: f32) -> String {
    format!("{value}")
}

fn parse_length(value: &str) -> Option<f32> {
    let v = value.trim().to_ascii_lowercase();
    if let Some(px) = v.strip_suffix("px") {
        return px.trim().parse::<f32>().ok();
    }
    if let Some(pt) = v.strip_suffix("pt") {
        return pt.trim().parse::<f32>().ok().map(|n| n * 4.0 / 3.0);
    }
    v.parse::<f32>().ok()
}

fn parse_font_size_pt(value: &str) -> Option<f32> {
    let v = value.trim().to_ascii_lowercase();
    if let Some(pt) = v.strip_suffix("pt") {
        return pt.trim().parse::<f32>().ok();
    }
    if let Some(px) = v.strip_suffix("px") {
        return px.trim().parse::<f32>().ok().map(|n| n * 0.75);
    }
    None
}

fn first_family(value: &str) -> Option<String> {
    let first = value
        .split(',')
        .next()?
        .trim()
        .trim_matches(|c: char| c == '\'' || c == '"')
        .trim();
    if first.is_empty() {
        None
    } else {
        Some(first.to_string())
    }
}

fn normalize_color(value: &str) -> Option<String> {
    let v = value.trim();
    if v.is_empty() {
        return None;
    }
    if let Some(hex) = v.strip_prefix('#') {
        let valid = hex.chars().all(|c| c.is_ascii_hexdigit());
        if !valid || (hex.len() != 6 && hex.len() != 3) {
            return None;
        }
        let full: String = if hex.len() == 3 {
            hex.chars().flat_map(|c| [c, c]).collect()
        } else {
            hex.to_string()
        };
        return Some(format!("#{}", full.to_lowercase()));
    }
    let lower = v.to_lowercase();
    if let Some(args) = lower.strip_prefix("rgb(").and_then(|rest| rest.strip_suffix(')')) {
        let nums: Vec<u8> = args.split(',').filter_map(|p| p.trim().parse::<u8>().ok()).collect();
        if nums.len() == 3 {
            return Some(format!("#{:02x}{:02x}{:02x}", nums[0], nums[1], nums[2]));
        }
        return None;
    }
    Some(lower)
}

fn bold_from_weight(value: &str) -> Option<bool> {
    let v = value.trim().to_ascii_lowercase();
    match v.as_str() {
        "bold" | "bolder" => Some(true),
        "normal" | "lighter" => Some(false),
        other => other.parse::<u32>().ok().map(|weight| weight >= 600),
    }
}

fn apply_char_css(style: &mut CharStyle, css: &str) {
    for (key, value) in html::parse_css(css) {
        match key.as_str() {
            "font-weight" => {
                if let Some(bold) = bold_from_weight(&value) {
                    style.bold = bold;
                }
            }
            "font-style" => {
                let v = value.to_ascii_lowercase();
                if v == "italic" || v == "oblique" {
                    style.italic = true;
                } else if v == "normal" {
                    style.italic = false;
                }
            }
            "text-decoration" | "text-decoration-line" => {
                let v = value.to_ascii_lowercase();
                if v.contains("underline") {
                    style.underline = true;
                } else if v.contains("none") {
                    style.underline = false;
                }
            }
            "color" => style.color = normalize_color(&value),
            "font-family" => {
                if let Some(family) = first_family(&value) {
                    style.font_family = Some(family);
                }
            }
            "font-size" => {
                if let Some(size) = parse_font_size_pt(&value) {
                    style.font_size_pt = Some(size);
                }
            }
            _ => {}
        }
    }
}

fn paragraph_style(attrs: &[(String, String)]) -> ParagraphStyle {
    let mut style = ParagraphStyle::default();
    if let Some(value) = attr(attrs, "align") {
        style.align = Align::parse(value);
    }
    if let Some(css) = attr(attrs, "style") {
        for (key, value) in html::parse_css(css) {
            match key.as_str() {
                "text-align" => {
                    if let Some(align) = Align::parse(&value) {
                        style.align = Some(align);
                    }
                }
                "margin-top" => style.margin_top = parse_length(&value),
                "margin-bottom" => style.margin_bottom = parse_length(&value),
                "margin-left" => style.margin_left = parse_length(&value),
                "margin-right" => style.margin_right = parse_length(&value),
                "text-indent" => style.text_indent = parse_length(&value),
                "background-color" | "background" => style.background = normalize_color(&value),
                "page-break-before" => {
                    style.page_break_before = value.trim().eq_ignore_ascii_case("always");
                }
                _ => {}
            }
        }
    }
    style
}

fn list_kind_for(tag: &str, attrs: &[(String, String)]) -> ListKind {
    let mut kind = if tag == "ol" { ListKind::Decimal } else { ListKind::Disc };
    if let Some(type_attr) = attr(attrs, "type") {
        kind = match type_attr {
            "a" => ListKind::LowerAlpha,
            "A" => ListKind::UpperAlpha,
            "i" => ListKind::LowerRoman,
            "I" => ListKind::UpperRoman,
            "1" => ListKind::Decimal,
            "disc" => ListKind::Disc,
            "circle" => ListKind::Circle,
            "square" => ListKind::Square,
            _ => kind,
        };
    }
    if let Some(css) = attr(attrs, "style") {
        for (key, value) in html::parse_css(css) {
            if key == "list-style-type" {
                if let Some(parsed) = ListKind::from_css_name(&value.to_ascii_lowercase()) {
                    kind = parsed;
                }
            }
        }
    }
    kind
}

fn collapse_whitespace(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut previous_space = false;
    for c in text.chars() {
        if c.is_whitespace() && c != '\u{a0}' {
            if !previous_space {
                out.push(' ');
            }
            previous_space = true;
        } else {
            out.push(c);
            previous_space = false;
        }
    }
    out
}

pub(crate) fn normalize_inlines(inlines: &mut Vec<Inline>) {
    let mut out: Vec<Inline> = Vec::with_capacity(inlines.len());
    for inline in inlines.drain(..) {
        match inline {
            Inline::Text { text, style } => {
                if text.is_empty() {
                    continue;
                }
                if let Some(Inline::Text { text: previous, style: previous_style }) = out.last_mut() {
                    if *previous_style == style {
                        previous.push_str(&text);
                        continue;
                    }
                }
                out.push(Inline::Text { text, style });
            }
            other => out.push(other),
        }
    }
    *inlines = out;
}

// ---- Разбор -------------------------------------------------------------------------------

struct TableBuilder {
    attrs: Vec<(String, String)>,
    rows: Vec<Vec<Cell>>,
    row: Option<Vec<Cell>>,
    cell: Option<(Vec<(String, String)>, bool)>,
}

struct Parser {
    is_qt: bool,
    containers: Vec<Vec<Block>>,
    tables: Vec<TableBuilder>,
    current: Option<Paragraph>,
    style_stack: Vec<(String, CharStyle)>,
    list_stack: Vec<ListKind>,
    in_head: bool,
    default_font_family: String,
    default_font_size_pt: f32,
}

impl Parser {
    fn new(is_qt: bool) -> Parser {
        Parser {
            is_qt,
            containers: vec![Vec::new()],
            tables: Vec::new(),
            current: None,
            style_stack: Vec::new(),
            list_stack: Vec::new(),
            in_head: false,
            default_font_family: DEFAULT_FONT_FAMILY.to_string(),
            default_font_size_pt: DEFAULT_FONT_SIZE_PT,
        }
    }

    fn push_block(&mut self, block: Block) {
        if let Some(container) = self.containers.last_mut() {
            container.push(block);
        }
    }

    fn current_style(&self) -> CharStyle {
        self.style_stack.last().map(|(_, style)| style.clone()).unwrap_or_default()
    }

    fn ensure_paragraph(&mut self) {
        if self.current.is_none() {
            self.current = Some(Paragraph::default());
        }
    }

    fn flush_paragraph(&mut self) {
        let Some(mut paragraph) = self.current.take() else {
            return;
        };
        // Одиночный <br> в абзаце — это маркер пустого абзаца, а не перенос строки.
        if paragraph.inlines.len() == 1 && matches!(paragraph.inlines[0], Inline::LineBreak) {
            paragraph.inlines.clear();
        }
        if !self.is_qt {
            if let Some(Inline::Text { text, .. }) = paragraph.inlines.first_mut() {
                *text = text.trim_start().to_string();
            }
            if let Some(Inline::Text { text, .. }) = paragraph.inlines.last_mut() {
                *text = text.trim_end().to_string();
            }
        }
        normalize_inlines(&mut paragraph.inlines);
        let is_marker = paragraph.inlines.len() == 1
            && matches!(&paragraph.inlines[0], Inline::Text { text, .. } if text == "\u{2063}");
        if is_marker {
            self.push_block(Block::PageBreak);
        } else {
            self.push_block(Block::Paragraph(paragraph));
        }
    }

    fn begin_paragraph(&mut self, name: &str, attrs: &[(String, String)]) {
        self.flush_paragraph();
        let heading = match name {
            "h1" => Some(1),
            "h2" => Some(2),
            "h3" => Some(3),
            "h4" => Some(4),
            "h5" => Some(5),
            "h6" => Some(6),
            _ => None,
        };
        let list = if name == "li" {
            let level = self.list_stack.len() as u8;
            self.list_stack.last().map(|kind| ListInfo { kind: *kind, level })
        } else {
            None
        };
        // A paragraph can be both a numbered/bulleted item and a chapter heading.
        // Old Qt and WorldWriter list items without our attribute stay plain list items.
        let heading = heading.or_else(|| {
            list?;
            attr(attrs, "data-ww-heading")?.parse::<u8>().ok().filter(|level| (1..=6).contains(level))
        });
        let mut style = paragraph_style(attrs);
        if name == "blockquote" && style.margin_left.is_none() {
            style.margin_left = Some(24.0);
        }
        self.current = Some(Paragraph { style, heading, list, inlines: Vec::new() });
    }

    fn text(&mut self, raw: &str) {
        if self.in_head {
            return;
        }
        let data = if self.is_qt { raw.to_string() } else { collapse_whitespace(raw) };
        if data.is_empty() {
            return;
        }
        if self.current.is_none() {
            if data.trim().is_empty() {
                return;
            }
            self.current = Some(Paragraph::default());
        }
        let style = self.current_style();
        if let Some(paragraph) = self.current.as_mut() {
            paragraph.inlines.push(Inline::Text { text: data, style });
        }
    }

    fn push_inline_style(&mut self, name: &str, attrs: &[(String, String)]) {
        let mut style = self.current_style();
        match name {
            "b" | "strong" => style.bold = true,
            "i" | "em" | "cite" => style.italic = true,
            "u" | "ins" => style.underline = true,
            "a" => {
                if let Some(href) = attr(attrs, "href") {
                    style.link = Some(href.to_string());
                }
            }
            "font" => {
                if let Some(color) = attr(attrs, "color") {
                    style.color = normalize_color(color);
                }
                if let Some(face) = attr(attrs, "face") {
                    if let Some(family) = first_family(face) {
                        style.font_family = Some(family);
                    }
                }
            }
            _ => {}
        }
        if let Some(css) = attr(attrs, "style") {
            apply_char_css(&mut style, css);
        }
        self.style_stack.push((name.to_string(), style));
    }

    fn pop_inline(&mut self, name: &str) {
        if let Some(position) = self.style_stack.iter().rposition(|(n, _)| n == name) {
            self.style_stack.truncate(position);
        }
    }

    fn start(&mut self, name: &str, attrs: Vec<(String, String)>) {
        match name {
            "html" | "meta" | "link" | "style" | "script" | "thead" | "tbody" | "tfoot" => {}
            "head" | "title" => self.in_head = true,
            "body" => {
                if let Some(css) = attr(&attrs, "style") {
                    for (key, value) in html::parse_css(css) {
                        match key.as_str() {
                            "font-family" => {
                                if let Some(family) = first_family(&value) {
                                    self.default_font_family = family;
                                }
                            }
                            "font-size" => {
                                if let Some(size) = parse_font_size_pt(&value) {
                                    self.default_font_size_pt = size;
                                }
                            }
                            _ => {}
                        }
                    }
                }
            }
            "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "li" | "blockquote" => {
                self.begin_paragraph(name, &attrs);
            }
            "div" => {
                self.flush_paragraph();
                let manual = attr(&attrs, "data-ww-manual-page-break") == Some("1")
                    || attr(&attrs, "data-ww-page-break-after-manual") == Some("1");
                if manual {
                    self.push_block(Block::PageBreak);
                }
            }
            "ul" | "ol" => {
                self.flush_paragraph();
                self.list_stack.push(list_kind_for(name, &attrs));
            }
            "br" => {
                self.ensure_paragraph();
                if let Some(paragraph) = self.current.as_mut() {
                    paragraph.inlines.push(Inline::LineBreak);
                }
            }
            "img" => {
                self.ensure_paragraph();
                let src = attr(&attrs, "src").unwrap_or("").to_string();
                let width = attr(&attrs, "width").and_then(parse_length);
                let height = attr(&attrs, "height").and_then(parse_length);
                if let Some(paragraph) = self.current.as_mut() {
                    paragraph.inlines.push(Inline::Image { src, width, height });
                }
            }
            "hr" => self.flush_paragraph(),
            "table" => {
                self.flush_paragraph();
                self.tables.push(TableBuilder { attrs, rows: Vec::new(), row: None, cell: None });
            }
            "tr" => {
                self.close_cell();
                self.close_row();
                if let Some(table) = self.tables.last_mut() {
                    table.row = Some(Vec::new());
                }
            }
            "td" | "th" => {
                self.close_cell();
                if let Some(table) = self.tables.last_mut() {
                    if table.row.is_none() {
                        table.row = Some(Vec::new());
                    }
                    table.cell = Some((attrs, name == "th"));
                    self.containers.push(Vec::new());
                }
            }
            _ => self.push_inline_style(name, &attrs),
        }
    }

    fn end(&mut self, name: &str) {
        match name {
            "p" | "li" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "div" => {
                self.flush_paragraph();
            }
            "ul" | "ol" => {
                self.flush_paragraph();
                self.list_stack.pop();
            }
            "td" | "th" => self.close_cell(),
            "tr" => {
                self.close_cell();
                self.close_row();
            }
            "table" => self.close_table(),
            "head" | "title" => self.in_head = false,
            "html" | "body" | "thead" | "tbody" | "tfoot" | "style" | "script" | "br" | "img"
            | "hr" | "meta" | "link" => {}
            _ => self.pop_inline(name),
        }
    }

    fn close_cell(&mut self) {
        let open = self.tables.last().map_or(false, |table| table.cell.is_some());
        if !open {
            return;
        }
        self.flush_paragraph();
        let blocks = self.containers.pop().unwrap_or_default();
        if let Some(table) = self.tables.last_mut() {
            if let Some((attrs, header)) = table.cell.take() {
                table.row.get_or_insert_with(Vec::new).push(Cell { attrs, header, blocks });
            }
        }
    }

    fn close_row(&mut self) {
        if let Some(table) = self.tables.last_mut() {
            if let Some(row) = table.row.take() {
                if !row.is_empty() {
                    table.rows.push(row);
                }
            }
        }
    }

    fn close_table(&mut self) {
        if self.tables.is_empty() {
            return;
        }
        self.close_cell();
        self.close_row();
        self.flush_paragraph();
        if let Some(builder) = self.tables.pop() {
            self.push_block(Block::Table(Table { attrs: builder.attrs, rows: builder.rows }));
        }
    }

    fn finish(mut self) -> Document {
        self.flush_paragraph();
        while !self.tables.is_empty() {
            self.close_table();
        }
        self.flush_paragraph();
        let mut blocks = if self.containers.is_empty() { Vec::new() } else { self.containers.remove(0) };
        if blocks.is_empty() {
            blocks.push(Block::Paragraph(Paragraph::with_defaults()));
        }
        Document {
            blocks,
            default_font_family: self.default_font_family,
            default_font_size_pt: self.default_font_size_pt,
        }
    }
}

// ---- Запись ---------------------------------------------------------------------------------

fn write_attrs(out: &mut String, attrs: &[(String, String)]) {
    for (key, value) in attrs {
        out.push_str(&format!(" {}=\"{}\"", key, escape_attr(value)));
    }
}

fn paragraph_css(style: &ParagraphStyle, empty: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(v) = style.margin_top {
        parts.push(format!("margin-top:{}px;", fmt_num(v)));
    }
    if let Some(v) = style.margin_bottom {
        parts.push(format!("margin-bottom:{}px;", fmt_num(v)));
    }
    if let Some(v) = style.margin_left {
        parts.push(format!("margin-left:{}px;", fmt_num(v)));
    }
    if let Some(v) = style.margin_right {
        parts.push(format!("margin-right:{}px;", fmt_num(v)));
    }
    if let Some(v) = style.text_indent {
        parts.push(format!("text-indent:{}px;", fmt_num(v)));
    }
    if let Some(background) = &style.background {
        parts.push(format!("background-color:{background};"));
    }
    if style.page_break_before {
        parts.push("page-break-before:always;".to_string());
    }
    if empty {
        parts.push("-qt-paragraph-type:empty;".to_string());
    }
    parts.join(" ")
}

fn char_css(style: &CharStyle) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(family) = &style.font_family {
        parts.push(format!("font-family:'{}';", family.replace('\'', "")));
    }
    if let Some(size) = style.font_size_pt {
        parts.push(format!("font-size:{}pt;", fmt_num(size)));
    }
    if style.bold {
        // 700: именно так пишет Qt 6, и именно по нему Python-редактор определяет «жирный».
        parts.push("font-weight:700;".to_string());
    }
    if style.italic {
        parts.push("font-style:italic;".to_string());
    }
    if style.underline {
        parts.push("text-decoration: underline;".to_string());
    }
    if let Some(color) = &style.color {
        parts.push(format!("color:{color};"));
    }
    parts.join(" ")
}

fn write_text_run(out: &mut String, text: &str, style: &CharStyle) {
    let css = char_css(style);
    let body = if css.is_empty() {
        escape_text(text)
    } else {
        format!("<span style=\"{}\">{}</span>", escape_attr(&css), escape_text(text))
    };
    match &style.link {
        Some(link) => out.push_str(&format!("<a href=\"{}\">{}</a>", escape_attr(link), body)),
        None => out.push_str(&body),
    }
}

fn write_inlines(out: &mut String, inlines: &[Inline]) {
    if inlines.is_empty() {
        out.push_str("<br />");
        return;
    }
    for inline in inlines {
        match inline {
            Inline::Text { text, style } => write_text_run(out, text, style),
            Inline::Image { src, width, height } => {
                out.push_str(&format!("<img src=\"{}\"", escape_attr(src)));
                if let Some(w) = width {
                    out.push_str(&format!(" width=\"{}\"", fmt_num(*w)));
                }
                if let Some(h) = height {
                    out.push_str(&format!(" height=\"{}\"", fmt_num(*h)));
                }
                out.push_str(" />");
            }
            Inline::LineBreak => out.push_str("<br />"),
        }
    }
}

fn write_paragraph(out: &mut String, paragraph: &Paragraph) {
    let tag = match paragraph.heading {
        Some(level) if (1..=6).contains(&level) => format!("h{level}"),
        _ => "p".to_string(),
    };
    out.push('<');
    out.push_str(&tag);
    if let Some(align) = paragraph.style.align {
        out.push_str(&format!(" align=\"{}\"", align.css_name()));
    }
    let css = paragraph_css(&paragraph.style, paragraph.inlines.is_empty());
    if !css.is_empty() {
        out.push_str(&format!(" style=\"{}\"", escape_attr(&css)));
    }
    out.push('>');
    write_inlines(out, &paragraph.inlines);
    out.push_str(&format!("</{tag}>\n"));
}

fn open_list(out: &mut String, stack: &mut Vec<ListKind>, kind: ListKind) {
    let tag = if kind.is_ordered() { "ol" } else { "ul" };
    stack.push(kind);
    out.push('<');
    out.push_str(tag);
    if let Some(type_attr) = kind.type_attr() {
        out.push_str(&format!(" type=\"{type_attr}\""));
    }
    out.push_str(&format!(
        " style=\"margin-top: 0px; margin-bottom: 0px; margin-left: 0px; margin-right: 0px; -qt-list-indent: {};\">\n",
        stack.len()
    ));
}

fn close_list(out: &mut String, stack: &mut Vec<ListKind>) {
    if let Some(kind) = stack.pop() {
        out.push_str(if kind.is_ordered() { "</ol>\n" } else { "</ul>\n" });
    }
}

fn close_lists_to(out: &mut String, stack: &mut Vec<ListKind>, depth: usize) {
    while stack.len() > depth {
        close_list(out, stack);
    }
}

fn write_list_item(out: &mut String, paragraph: &Paragraph, info: ListInfo, stack: &mut Vec<ListKind>) {
    let level = info.level.max(1) as usize;
    close_lists_to(out, stack, level);
    if stack.len() == level && stack[level - 1] != info.kind {
        close_list(out, stack);
    }
    while stack.len() < level {
        open_list(out, stack, info.kind);
    }
    out.push_str("<li");
    if let Some(level @ 1..=6) = paragraph.heading {
        out.push_str(&format!(" data-ww-heading=\"{level}\""));
    }
    if let Some(align) = paragraph.style.align {
        out.push_str(&format!(" align=\"{}\"", align.css_name()));
    }
    let css = paragraph_css(&paragraph.style, paragraph.inlines.is_empty());
    if !css.is_empty() {
        out.push_str(&format!(" style=\"{}\"", escape_attr(&css)));
    }
    out.push('>');
    write_inlines(out, &paragraph.inlines);
    out.push_str("</li>\n");
}

fn write_table(out: &mut String, table: &Table) {
    out.push_str("<table");
    write_attrs(out, &table.attrs);
    out.push_str(">\n");
    for row in &table.rows {
        out.push_str("<tr>");
        for cell in row {
            let tag = if cell.header { "th" } else { "td" };
            out.push('<');
            out.push_str(tag);
            write_attrs(out, &cell.attrs);
            out.push('>');
            write_blocks(out, &cell.blocks);
            out.push_str(&format!("</{tag}>"));
        }
        out.push_str("</tr>\n");
    }
    out.push_str("</table>\n");
}

fn write_blocks(out: &mut String, blocks: &[Block]) {
    let mut lists: Vec<ListKind> = Vec::new();
    for block in blocks {
        match block {
            Block::Paragraph(paragraph) => match paragraph.list {
                Some(info) => write_list_item(out, paragraph, info, &mut lists),
                None => {
                    close_lists_to(out, &mut lists, 0);
                    write_paragraph(out, paragraph);
                }
            },
            Block::PageBreak => {
                close_lists_to(out, &mut lists, 0);
                out.push_str(PAGE_BREAK_HTML);
            }
            Block::Table(table) => {
                close_lists_to(out, &mut lists, 0);
                write_table(out, table);
            }
        }
    }
    close_lists_to(out, &mut lists, 0);
}
