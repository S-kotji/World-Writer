#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

//! Оболочка Writer World на iced: листы A4, текст, таблицы и встроенные изображения.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::time::{Duration, Instant};
use serde_json::{json, Value};

mod settings;
mod project_creation;
mod board_workspace;
mod board_journey;
mod board_cards;
use board_cards::new_story_dimensions;
use writer_world_core::story_graph::{is_answer_card, MAX_AUTHORED_ANSWERS};
mod board_options;
use board_journey::{BoardAuthor,BoardInlineAction};
mod clipped_canvas;
use clipped_canvas::{clipped_canvas, clipped_frame};
use board_workspace::{BoardCableMenu, BoardPreview, board_port_at, cable_target};
mod map_workspace;
use map_workspace::{MapRemoval, MapStudio};

use settings::Settings;
use iced::event::{self, Event};
use iced::keyboard::{self, key::Named, Key, Modifiers};
use iced::mouse;
use iced::widget::pane_grid::{self};
use iced::widget::{button, column, container, horizontal_space, mouse_area, pick_list, row, scrollable, text, text_editor, text_input, tooltip, Column, Row, Stack};
use iced::widget::image::Handle as ImageHandle;
use iced::widget::svg;
use iced::widget::Image;
use iced::widget::canvas::{self, Canvas, Frame};
use iced::{Background, Border, Color, Element, Length, Point, Rectangle, Renderer, Size, Subscription, Task, Theme};
use writer_world_core::a4_layout::A4_WIDTH_PX;
use writer_world_core::document::{Align, Block, Document, ListKind};
use writer_world_core::editor::{CaretAffinity, CellPos, Editor, Position as EditorPosition, VisualCaret};
use writer_world_core::models::{BoardCard, BoardCardPatch, BoardConnection, Category, ConnectionPatch, ConnectionSpec, Page, PageKind, PagePatch, StoryVariable, StoryVariablePatch, WorldObject, WorldObjectPatch};
use writer_world_core::map_model::{drawing_color, drawing_points, drawing_width, MapData};
use writer_world_core::story_graph::{calculate_flow_layout, missing_choice_options, parse_dialogue_script, story_node_type, validate_story_flow, FlowLayoutOptions, Level, STORY_NODE_TYPES};
use writer_world_core::storage::ProjectDatabase;
use writer_world_core::layout::{image_dims, line_atom_offsets, line_segments, CaretRect, DocumentLayout, LayoutConfig, LineSegment, PlacedItem, TextMeasurer};

const SCREEN_PAD: f32 = 20.0;
/// Ниже этой ширины панель «Мир» показывает карточки строками, а не сетку.
const WORLD_CARD_BREAKPOINT: f32 = 420.0;
/// Ширина карточки объекта в галерее «Мира»; в широкой панели карточки идут вправо.
const WORLD_TILE_W: f32 = 143.0;
/// Высота строки меню над панелями (для расчёта доступной высоты).
const MENU_BAR_H: f32 = 34.0;
/// Ширина колонки дерева в широкой панели «Страницы».
const PAGES_COLUMN_W: f32 = 220.0;
/// Единые радиусы скруглений: элементы управления и всплывающие окна (меню, диалоги, списки).
const RADIUS_CTRL: f32 = 4.0;
const RADIUS_POPUP: f32 = 6.0;
/// Единые ширины элементов панели инструментов: списки и размер шрифта.
/// Сетка панели инструментов: ячейка 30 px, интервал 3 px. Ширина элемента в n ячеек
/// = n*30 + (n-1)*3, поэтому все строки выравниваются по одной сетке.
/// Кнопка выбора шрифта: текущее имя и стрелка; нажатие открывает сетку шрифтов.
fn font_button(current: String, open: bool) -> Element<'static, Message> {
    let btn = button(
        row![
            text(current).size(FONT_UI),
            horizontal_space(),
            // Та же стрелка из иконочного шрифта iced и того же размера, что у выпадающих списков.
            text("\u{e800}").size(FONT_SMALL).font(iced::Font::with_name("Iced-Icons")),
        ]
        .align_y(iced::alignment::Vertical::Center),
    )
    .width(Length::Fixed(toolbar_slots(4)))
    .height(Length::Fixed(TOOL_BTN))
    .padding([4, 8])
    .style(ui_btn_style(open))
    .on_press(Message::ToggleFontGrid);
    tip(btn, "Выбрать шрифт", tooltip::Position::Bottom).into()
}

fn toolbar_slots(n: usize) -> f32 {
    n as f32 * TOOL_BTN + (n as f32 - 1.0) * 3.0
}
/// Минимальная ширина области редактора; ниже неё боковые панели скрываются.
/// Форматы листа Word: название, ширина, высота и поле в px (96 dpi).
const PAGE_FORMATS: [(&str, f32, f32, f32); 7] = [
    ("A4 (210×297 мм)", 794.0, 1123.0, 96.0),
    ("A3 (297×420 мм)", 1123.0, 1587.0, 96.0),
    ("A5 (148×210 мм)", 559.0, 794.0, 72.0),
    ("B5 (182×257 мм)", 688.0, 971.0, 72.0),
    ("Letter (216×279 мм)", 816.0, 1056.0, 96.0),
    ("Legal (216×356 мм)", 816.0, 1344.0, 96.0),
    ("Executive (184×267 мм)", 696.0, 1008.0, 96.0),
];
const WORLD_MIN_W: f32 = 360.0;
const EDITOR_MIN_W: f32 = 560.0;
/// Ширина окна, ниже которой панель «Мир» скрывается автоматически.
const WORLD_AUTO_HIDE_W: f32 = 0.0;
/// Ширина окна, ниже которой панель «Страницы» скрывается автоматически.
const PAGES_AUTO_HIDE_W: f32 = 0.0;
const SCREEN_GAP: f32 = 24.0;
const PAGE_TOP_GAP: f32 = 48.0;
const INK: Color = Color::from_rgb(0x0E as f32 / 255.0, 0x10 as f32 / 255.0, 0x14 as f32 / 255.0);
const MUTED: Color = Color::from_rgb(0x5B as f32 / 255.0, 0x64 as f32 / 255.0, 0x70 as f32 / 255.0);
static ACCENT_RGB: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0x4D5134);

fn set_accent(value: u32) {
    ACCENT_RGB.store(value, std::sync::atomic::Ordering::Relaxed);
}

fn pal_accent() -> Color {
    hex(ACCENT_RGB.load(std::sync::atomic::Ordering::Relaxed))
}
const NODE_W: f32 = 220.0;
const NODE_H: f32 = 70.0;
/// Минимальная высота карточки доски: шапка, текст, миниатюра и нижняя строка.
const CARD_H: f32 = 140.0;
// Значки из Python-версии (assets/icons), вшиты в программу.
const ICON_BOLD: &[u8] = include_bytes!("../assets/icons/001-bold.svg");
const ICON_ITALIC: &[u8] = include_bytes!("../assets/icons/002-italic.svg");
const ICON_UNDERLINE: &[u8] = include_bytes!("../assets/icons/003-underline.svg");
const ICON_BULLETS: &[u8] = include_bytes!("../assets/icons/005-list-bullets.svg");
const ICON_NUMBERS: &[u8] = include_bytes!("../assets/icons/006-list-numbers.svg");
const ICON_QUOTE: &[u8] = include_bytes!("../assets/icons/007-quote.svg");
const ICON_IMAGE: &[u8] = include_bytes!("../assets/icons/009-image.svg");
const ICON_TABLE: &[u8] = include_bytes!("../assets/icons/010-table.svg");
const ICON_FONT_UP: &[u8] = include_bytes!("../assets/icons/013-font-up.svg");
const ICON_FONT_DOWN: &[u8] = include_bytes!("../assets/icons/014-font-down.svg");
const ICON_PROJECT_NEW: &[u8] = include_bytes!("../assets/icons/015-project-new.svg");
const ICON_PROJECT_OPEN: &[u8] = include_bytes!("../assets/icons/016-project-open.svg");
const ICON_SAVE: &[u8] = include_bytes!("../assets/icons/018-save.svg");
const ICON_UNDO: &[u8] = include_bytes!("../assets/icons/036-undo.svg");
const ICON_REDO: &[u8] = include_bytes!("../assets/icons/037-redo.svg");
const ICON_PAGE: &[u8] = include_bytes!("../assets/icons/024-page.svg");
const ICON_FOLDER: &[u8] = include_bytes!("../assets/icons/027-folder.svg");
const ICON_FOLDER_OPEN: &[u8] = include_bytes!("../assets/icons/029-folder-open.svg");
const ICON_LINK: &[u8] = include_bytes!("../assets/icons/008-link.svg");
const ICON_PLUS: &[u8] = include_bytes!("../assets/icons/202-plus.svg");
const ICON_CLOSE: &[u8] = include_bytes!("../assets/icons/200-close.svg");
const ICON_CHAPTER: &[u8] = include_bytes!("../assets/icons/201-chapter.svg");
const ICON_SEARCH: &[u8] = include_bytes!("../assets/icons/042-search.svg");
#[allow(dead_code)]
const ICON_VARIABLES: &[u8] = include_bytes!("../assets/icons/071-variables.svg");
const ICON_PLOT_CHECK: &[u8] = include_bytes!("../assets/icons/072-plot-check.svg");
const ICON_PLOT_LAYOUT: &[u8] = include_bytes!("../assets/icons/074-plot-auto-layout.svg");
const ICON_OBJECT_NEW: &[u8] = include_bytes!("../assets/icons/080-object-new.svg");
const ICON_ZOOM_IN: &[u8] = include_bytes!("../assets/icons/099-zoom-in.svg");
const ICON_ZOOM_OUT: &[u8] = include_bytes!("../assets/icons/100-zoom-out.svg");
const ICON_ZOOM_RESET: &[u8] = include_bytes!("../assets/icons/101-zoom-reset.svg");
const ICON_MARKER_BROWSER: &[u8] = include_bytes!("../assets/icons/092-marker-browser.svg");
const ICON_IMAGE_DELETE: &[u8] = include_bytes!("../assets/icons/144-image-delete.svg");
const ICON_VIEW_GRID: &[u8] = include_bytes!("../assets/icons/051-view-grid.svg");
const ICON_VIEW_LIST: &[u8] = include_bytes!("../assets/icons/052-view-list.svg");
const ICON_CARD_NEW: &[u8] = include_bytes!("../assets/icons/046-card-new.svg");
const ICON_SELECT: &[u8] = include_bytes!("../assets/icons/043-select-object.svg");
const ICON_LINK_CARDS: &[u8] = include_bytes!("../assets/icons/053-link-cards.svg");
const ICON_PLOT_NODE: &[u8] = include_bytes!("../assets/icons/058-plot-node.svg");
#[allow(dead_code)]
const ICON_DIALOGUE: &[u8] = include_bytes!("../assets/icons/060-dialog.svg");
const ICON_MAP_DRAW: &[u8] = include_bytes!("../assets/icons/145-map-draw.svg");
const ICON_MAP: &[u8] = include_bytes!("../assets/icons/090-map.svg");
const ICON_MARKER_NEW: &[u8] = include_bytes!("../assets/icons/091-marker-new.svg");
#[allow(dead_code)]
const ICON_MARKER_DELETE: &[u8] = include_bytes!("../assets/icons/095-marker-delete.svg");
#[allow(dead_code)]
const ICON_MARKER_LINK: &[u8] = include_bytes!("../assets/icons/096-marker-link.svg");
const ICON_CARD_DELETE: &[u8] = include_bytes!("../assets/icons/128-card-delete.svg");
const ICON_ALIGN_LEFT: &[u8] = include_bytes!("../assets/icons/138-align-left.svg");
const ICON_ALIGN_CENTER: &[u8] = include_bytes!("../assets/icons/139-align-center.svg");
const ICON_ALIGN_RIGHT: &[u8] = include_bytes!("../assets/icons/140-align-right.svg");
const SAMPLE: &str = "<p>Первая строка текста для проверки редактора.</p><p>Вторая строка.</p>";

/// `#rrggbb` в цвет iced; при ошибке — цвет текста по умолчанию.
fn parse_color(value: &str) -> Color {
    let hex = value.trim_start_matches('#');
    if hex.len() == 6 {
        if let Ok(n) = u32::from_str_radix(hex, 16) {
            return Color::from_rgb8((n >> 16) as u8, (n >> 8) as u8, n as u8);
        }
    }
    INK
}

/// Совпадает ли название с запросом (без учёта регистра); пустой запрос совпадает со всем.
fn matches_query(title: &str, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty() || title.to_lowercase().contains(&q)
}

fn map_marker_kind_label(kind: &str) -> &'static str {
    match kind {
        "character" => "Персонаж",
        "event" => "Событие",
        "item" => "Предмет",
        "organization" => "Организация",
        _ => "Место",
    }
}

fn map_marker_display_color(marker: &writer_world_core::map_model::MapMarker) -> Color {
    if !marker.color.is_empty() { return parse_color(&marker.color); }
    match marker.kind.as_str() {
        "character" => parse_color("#2FAFA3"),
        "event" => parse_color("#D98A4E"),
        "item" => parse_color("#9876BD"),
        "organization" => parse_color("#568FC5"),
        _ => pal_accent(),
    }
}

/// Короткое имя файла изображения для панели редактирования метки.
fn map_marker_image_label(marker: &writer_world_core::map_model::MapMarker) -> String {
    if marker.image_path.trim().is_empty() {
        return "Без изображения".to_string();
    }
    let path = PathBuf::from(&marker.image_path);
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .filter(|value| !value.is_empty())
        .unwrap_or("Изображение");
    format!("Изображение: {name}")
}

fn map_marker_kind_is_selected(marker: &writer_world_core::map_model::MapMarker, kind: &str) -> bool {
    marker.kind == kind
}

fn map_marker_matches_query(marker: &writer_world_core::map_model::MapMarker, query: &str) -> bool {
    let q = query.trim().to_lowercase();
    q.is_empty()
        || marker.title.to_lowercase().contains(&q)
        || map_marker_kind_label(&marker.kind).to_lowercase().contains(&q)
        || marker.kind.to_lowercase().contains(&q)
}

/// Проверяет и компактно нормализует дополнительные данные объекта Мира.
/// Храним только JSON-объект: массивы и скаляры не должны затирать структуру полей.
fn normalize_world_extra_json(raw: &str) -> Result<String, String> {
    let source = if raw.trim().is_empty() { "{}" } else { raw.trim() };
    let value: Value = serde_json::from_str(source)
        .map_err(|error| format!("Некорректный JSON: {error}"))?;
    if !value.is_object() {
        return Err("Дополнительные данные должны быть JSON-объектом вида {\"ключ\": \"значение\"}".to_string());
    }
    serde_json::to_string(&value).map_err(|error| format!("Не удалось подготовить JSON: {error}"))
}

/// Типизированные поля дополнительных вкладок Python-редактора «Мир».
/// Возвращаем стабильный набор ключей; неизвестные ключи JSON не затрагиваются.
fn world_typed_field_schema(category: &str) -> &'static [(&'static str, &'static str)] {
    let name = category.trim().to_lowercase();
    if name.contains("персонаж") || name.contains("character") {
        &[("appearance", "Внешность"), ("personality", "Характер"), ("motivation", "Мотивация"), ("biography", "Биография"), ("organizations", "Организации"), ("relationships", "Отношения"), ("participation", "Участие в событиях")]
    } else if name.contains("локац") || name.contains("location") {
        &[("geography", "География"), ("location_type", "Тип местности"), ("atmosphere", "Атмосфера"), ("architecture", "Архитектура"), ("population", "Население"), ("points_of_interest", "Достопримечательности"), ("resources", "Ресурсы"), ("connections", "Связи")]
    } else if name.contains("событ") || name.contains("event") {
        &[("date", "Дата / период"), ("place", "Место"), ("participants", "Участники"), ("causes", "Причины"), ("consequences", "Последствия"), ("related_events", "Связанные события")]
    } else if name.contains("предмет") || name.contains("item") {
        &[("item_type", "Тип предмета"), ("rarity", "Редкость"), ("properties", "Свойства"), ("origin", "Происхождение"), ("owner", "Владелец"), ("related_items", "Связанные предметы")]
    } else if name.contains("организац") || name.contains("фракц") || name.contains("organization") || name.contains("faction") {
        &[("organization_type", "Тип организации"), ("territory", "Территория"), ("leadership", "Руководство"), ("departments", "Отделы"), ("groups", "Группы"), ("goals", "Цели"), ("resources", "Ресурсы"), ("relationships", "Отношения")]
    } else if name.contains("крафт") || name.contains("рецепт") || name.contains("craft") {
        &[("result_name", "Результат"), ("ingredients", "Ингредиенты"), ("station", "Станция / место"), ("requirements", "Условия открытия"), ("craft_time", "Время изготовления")]
    } else {
        &[]
    }
}

fn world_extra_field_value(raw: &str, key: &str) -> String {
    serde_json::from_str::<Value>(raw).ok()
        .and_then(|value| value.get(key).cloned())
        .map(|value| match value { Value::String(text) => text, Value::Null => String::new(), other => other.to_string() })
        .unwrap_or_default()
}

fn update_world_extra_field(raw: &str, key: &str, value: &str) -> Result<String, String> {
    let source = if raw.trim().is_empty() { "{}" } else { raw.trim() };
    let mut object = serde_json::from_str::<Value>(source)
        .map_err(|error| format!("Некорректный JSON: {error}"))?;
    let map = object.as_object_mut().ok_or_else(|| "Дополнительные данные должны быть JSON-объектом".to_string())?;
    if value.trim().is_empty() {
        map.remove(key);
    } else {
        // Не превращаем ранее сохранённые массивы/объекты/числа/флаги в строки
        // только потому, что пользователь редактирует их через типизированное поле.
        let replacement = match map.get(key) {
            Some(Value::Array(_)) => parse_typed_json_value(value, "массив", |v| v.is_array())?,
            Some(Value::Object(_)) => parse_typed_json_value(value, "объект", |v| v.is_object())?,
            Some(Value::Number(_)) => parse_typed_json_value(value, "число", |v| v.is_number())?,
            Some(Value::Bool(_)) => parse_typed_json_value(value, "логическое значение", |v| v.is_boolean())?,
            _ => Value::String(value.to_string()),
        };
        map.insert(key.to_string(), replacement);
    }
    serde_json::to_string(&object).map_err(|error| format!("Не удалось обновить поле: {error}"))
}

/// Разбирает ввод для поля, у которого в проекте уже есть нетекстовый JSON-тип.
fn parse_typed_json_value(
    raw: &str,
    expected: &str,
    matches_type: impl FnOnce(&Value) -> bool,
) -> Result<Value, String> {
    let value: Value = serde_json::from_str(raw.trim())
        .map_err(|_| format!("Для этого поля требуется корректный JSON ({expected})"))?;
    if !matches_type(&value) {
        return Err(format!("Тип значения не совпадает: ожидается {expected}"));
    }
    Ok(value)
}



/// Значок для кнопки панели инструментов; `None` — кнопка только с подписью.
fn tool_icon(tool: Tool) -> Option<&'static [u8]> {
    match tool {
        Tool::Undo => Some(ICON_UNDO),
        Tool::Redo => Some(ICON_REDO),
        Tool::Bold => Some(ICON_BOLD),
        Tool::Italic => Some(ICON_ITALIC),
        Tool::Underline => Some(ICON_UNDERLINE),
        Tool::Bullet => Some(ICON_BULLETS),
        Tool::Numbered => Some(ICON_NUMBERS),
        Tool::AlignLeft => Some(ICON_ALIGN_LEFT),
        Tool::AlignCenter => Some(ICON_ALIGN_CENTER),
        Tool::AlignRight => Some(ICON_ALIGN_RIGHT),
        Tool::Quote => Some(ICON_QUOTE),
        Tool::Bigger => Some(ICON_FONT_UP),
        Tool::Smaller => Some(ICON_FONT_DOWN),
        Tool::Table => Some(ICON_TABLE),
        Tool::Image => Some(ICON_IMAGE),
        Tool::AddNode => Some(ICON_CARD_NEW),
        Tool::BoardSelect => Some(ICON_SELECT),
        Tool::Link => Some(ICON_LINK_CARDS),
        Tool::DeleteNode => Some(ICON_CARD_DELETE),
        Tool::ChoiceBranches => Some(ICON_PLOT_NODE),
        Tool::FlowValidate => Some(ICON_PLOT_CHECK),
        Tool::FlowLayout => Some(ICON_PLOT_LAYOUT),
        Tool::AddMarker => Some(ICON_MARKER_NEW),
        Tool::MapDraw => Some(ICON_MAP_DRAW),
        Tool::InsertLink => Some(ICON_LINK),
        Tool::BoardZoomIn | Tool::MapZoomIn => Some(ICON_ZOOM_IN),
        Tool::BoardZoomOut | Tool::MapZoomOut => Some(ICON_ZOOM_OUT),
        Tool::BoardZoomReset | Tool::MapZoomReset => Some(ICON_ZOOM_RESET),
        _ => None,
    }
}

/// Значок элемента дерева: папка (закрытая или открытая) или страница.
fn tree_icon(kind: RowKind, open: bool) -> Element<'static, Message> {
    let bytes = match kind {
        RowKind::Folder if open => ICON_FOLDER_OPEN,
        RowKind::Folder => ICON_FOLDER,
        RowKind::Space => ICON_SPACE,
        RowKind::Map => ICON_MAP_FILE,
        RowKind::Page => ICON_PAGE,
    };
    icon(bytes)
}

/// Единые размеры: кнопка панели инструментов 32×32, кнопка боковых панелей 30×30,
/// значок везде 18 px (как TOOL_BUTTON_SIZE / иконки в Python ToolPanel).
const TOOL_BTN: f32 = 28.0;
const PANEL_BTN: f32 = 28.0;
const ICON_PX: f32 = 18.0;
/// Единая типографика: весь интерфейс — 13, второстепенный текст и подсказки — 12.
const FONT_UI: f32 = 13.0;
const FONT_SMALL: f32 = 12.0;

/// Единый стиль кнопки — как на панели инструментов: рамка 1 px, скругление 4,
/// фон панели; при наведении светлее; включённая кнопка — акцентная заливка.
fn ui_btn_style(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme: &Theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        if active {
            button::Style {
                background: Some(Background::Color(pal_accent())),
                text_color: on_accent(),
                border: Border { color: pal_accent(), width: 1.0, radius: 4.0.into() },
                ..button::primary(theme, status)
            }
        } else {
            let disabled = matches!(status, button::Status::Disabled);
            button::Style {
                background: Some(Background::Color(if hovered { pal_panel_alt() } else { pal_panel() })),
                text_color: if disabled { pal_muted() } else { pal_text() },
                border: Border {
                    color: if hovered { pal_accent() } else { pal_border() },
                    width: 1.0,
                    radius: 4.0.into(),
                },
                ..button::secondary(theme, status)
            }
        }
    }
}

/// Текстовая кнопка единого вида: высота 30, шрифт 13, отступ по бокам 10.
fn text_btn(label: impl ToString, message: Message) -> button::Button<'static, Message> {
    button(text(label.to_string()).size(FONT_UI))
        .height(Length::Fixed(TOOL_BTN))
        .padding([4, 10])
        .style(ui_btn_style(false))
        .on_press(message)
}

/// Пункт меню и списка во всю ширину: тот же вид, что у остальных кнопок.
fn wide_btn(label: impl ToString, message: Message) -> button::Button<'static, Message> {
    text_btn(label, message).width(Length::Fill)
}

fn icon(bytes: &'static [u8]) -> Element<'static, Message> {
    icon_sized(bytes, 18.0)
}







fn icon_sized(bytes: &'static [u8], size: f32) -> Element<'static, Message> {
    svg(toolbar_icon_handle(bytes, false, is_dark()))
        .width(Length::Fixed(size))
        .height(Length::Fixed(size))
        .content_fit(iced::ContentFit::Contain)
        .into()
}

/// Тема: тёмная или светлая. Выставляется при запуске и при смене темы в меню.
static DARK_MODE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn set_dark_mode(dark: bool) {
    DARK_MODE.store(dark, std::sync::atomic::Ordering::Relaxed);
}

fn is_dark() -> bool {
    DARK_MODE.load(std::sync::atomic::Ordering::Relaxed)
}

fn hex(value: u32) -> Color {
    Color::from_rgb8((value >> 16) as u8, (value >> 8) as u8, value as u8)
}

// Цвета по theme.py: тёмная и светлая палитры.
/// Светлый ли акцент: тогда надписи на нём чёрные, иначе белые.
fn accent_is_light() -> bool {
    let c = pal_accent();
    0.299 * c.r + 0.587 * c.g + 0.114 * c.b > 0.55
}
fn on_accent() -> Color {
    if accent_is_light() { Color::BLACK } else { Color::WHITE }
}
fn pal_bg() -> Color {
    if is_dark() { hex(0x202328) } else { hex(0xCDD1D6) }
}
fn pal_panel() -> Color {
    if is_dark() { hex(0x292D33) } else { hex(0xE3E5E8) }
}
fn pal_panel_alt() -> Color {
    if is_dark() { hex(0x30353D) } else { hex(0xD3D6DB) }
}
fn pal_text() -> Color {
    if is_dark() { hex(0xE7E9ED) } else { hex(0x16191D) }
}
fn pal_muted() -> Color {
    if is_dark() { hex(0xA2A9B3) } else { hex(0x474E57) }
}
fn pal_border() -> Color {
    if is_dark() { hex(0x3D434C) } else { hex(0xA9AFB8) }
}

/// Строка, которая при узком окне прокручивается по горизонтали, а не налезает сама на себя.
#[allow(dead_code)]
fn hscroll(content: Element<'_, Message>) -> Element<'_, Message> {
    scrollable(content)
        .direction(scrollable::Direction::Horizontal(scrollable::Scrollbar::default()))
        .width(Length::Fill)
        .into()
}

/// Тонкая горизонтальная линия между областями окна (меню, вкладки, панель, строка статуса).
/// Единый вид всплывающих окон: контекстные и верхние меню, диалоги, сетка шрифтов, стартовая панель.
fn popup_box_style(_theme: &Theme) -> container::Style {
    container::Style {
        background: Some(Background::Color(pal_panel())),
        border: Border { color: pal_border(), width: 1.0, radius: RADIUS_POPUP.into() },
        ..Default::default()
    }
}

/// Вертикальный разделитель 1 px цвета рамок.
fn vline() -> Element<'static, Message> {
    container(text(""))
        .width(Length::Fixed(1.0))
        .height(Length::Fill)
        .style(|_theme| container::Style {
            background: Some(Background::Color(pal_border())),
            ..Default::default()
        })
        .into()
}

fn hline() -> Element<'static, Message> {
    container(text(""))
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(|_theme| container::Style {
            background: Some(Background::Color(pal_border())),
            ..Default::default()
        })
        .into()
}

/// Плоская кнопка меню: без рамки, при наведении или открытом меню — заливка панели.
fn flat_button_style(active: bool) -> impl Fn(&Theme, button::Status) -> button::Style {
    move |theme: &Theme, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: if active { Some(Background::Color(pal_accent())) } else if hovered { Some(Background::Color(pal_panel_alt())) } else { None },
            text_color: if active { on_accent() } else { pal_text() },
            border: Border {
                color: if active { pal_border() } else { Color::TRANSPARENT },
                width: 1.0,
                radius: 4.0.into(),
            },
            ..button::secondary(theme, status)
        }
    }
}

/// Вертикальный разделитель между панелями: тянется мышью.
fn split_handle(which: Split) -> Element<'static, Message> {
    mouse_area(
        container(
            container(text(""))
                .width(Length::Fixed(1.0))
                .height(Length::Fill)
                .style(|_theme| container::Style {
                    background: Some(Background::Color(pal_border())),
                    ..Default::default()
                }),
        )
        .width(Length::Fixed(6.0))
        .height(Length::Fill)
        .center_x(Length::Fixed(6.0))
        .style(|_theme| container::Style {
            background: Some(Background::Color(pal_bg())),
            ..Default::default()
        }),
    )
    .on_press(Message::SplitStart(which))
    .into()
}

/// Заголовок панели (крупный, светлый).
fn panel_title(label: &'static str) -> iced::widget::Text<'static> {
    text(label).size(15).color(pal_text())
}

/// Подзаголовок внутри панели (мельче, приглушённый).
fn panel_heading(label: &'static str) -> iced::widget::Text<'static> {
    text(label).size(FONT_SMALL).color(pal_muted())
}

/// Короткая подсказка для кнопки-значка (показывается при наведении).
fn tool_hint(tool: Tool) -> &'static str {
    match tool {
        Tool::Undo => "Отменить (Ctrl+Z)",
        Tool::Redo => "Повторить (Ctrl+Y)",
        Tool::Bold => "Жирный (Ctrl+B)",
        Tool::Italic => "Курсив (Ctrl+I)",
        Tool::Underline => "Подчёркивание (Ctrl+U)",
        Tool::Bullet => "Маркированный список",
        Tool::Numbered => "Нумерованный список",
        Tool::AlignLeft => "По левому краю",
        Tool::AlignCenter => "По центру",
        Tool::AlignRight => "По правому краю",
        Tool::Quote => "Оформить как цитату",
        Tool::Table => "Вставить таблицу",
        Tool::Image => "Вставить изображение",
        Tool::New => "Новый проект",
        Tool::Open => "Открыть проект",
        Tool::Save => "Сохранить",
        Tool::Graph => "Доска (граф сюжета)",
        Tool::AddNode => "Новая карточка на доске",
        Tool::BoardSelect => "Выбор и перемещение карточек",
        Tool::Link => "Создать связь между карточками",
        Tool::DeleteNode => "Удалить выбранную карточку",
        Tool::ChoiceBranches => "Создать или проверить ветвление выбора",
        Tool::MapView => "Карта мира",
        Tool::AddMarker => "Добавить метку на карту",
        Tool::DeleteMarker => "Удалить метку",
        Tool::MapDraw => "Красный маркер — включить/выключить рисование",
        Tool::MapSelect => "Выбор и перемещение меток",
        Tool::MapLink => "Связь между метками",
        Tool::InsertLink => "Вставить ссылку",
        Tool::BoardZoomIn | Tool::MapZoomIn => "Приблизить",
        Tool::BoardZoomOut | Tool::MapZoomOut => "Отдалить",
        Tool::BoardZoomReset | Tool::MapZoomReset => "Масштаб 100%",
        Tool::FlowValidate => "Проверить сюжетную схему",
        Tool::FlowLayout => "Авторасположить сюжетные узлы",
        Tool::Bigger => "Увеличить размер текста",
        Tool::Smaller => "Уменьшить размер текста",
        Tool::PageBreak => "Вставить разрыв страницы",
        Tool::NewPage => "Создать новую страницу",
        Tool::Editor => "Открыть редактор текста",
        Tool::About => "О программе Writer World",
        Tool::TableAddRow => "Добавить строку таблицы",
        Tool::TableAddCol => "Добавить столбец таблицы",
        Tool::TableDelRow => "Удалить строку таблицы",
        Tool::TableDelCol => "Удалить столбец таблицы",
        Tool::ToggleTheme => "Переключить светлую и тёмную тему",
        Tool::CloseProject => "Закрыть текущий проект",
        Tool::Quit => "Выйти из Writer World",
        Tool::SetLight => "Включить светлую тему",
        Tool::SetDark => "Включить тёмную тему",
        Tool::TogglePages => "Показать или скрыть панель «Страницы»",
        Tool::ToggleWorldPanel => "Показать или скрыть панель «Мир»",
        Tool::Diagnostics => "Открыть диагностику приложения",
        Tool::Shortcuts => "Показать сочетания клавиш",
        Tool::LinkInsertNow => "Подтвердить вставку ссылки",
        Tool::MapUndoDrawing => "Отменить последний штрих карты",
        Tool::MapClearDrawings => "Очистить все рисунки карты",
    }
}

/// Кнопка панели: значок, если он есть, иначе короткая подпись.
fn add_plus_button(hint: &'static str, message: Message) -> Element<'static, Message> {
    // Та же геометрия, что у кнопок-значков панели: квадрат 30×30, отступ 4, текст 13.
    let btn = button(
        container(toolbar_icon(ICON_PLUS, false))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill),
    )
    .width(Length::Fixed(TOOL_BTN))
    .height(Length::Fixed(TOOL_BTN))
    .padding(4)
    .style(ui_btn_style(false))
    .on_press(message);
    tip(btn, hint, tooltip::Position::Bottom).into()
}

/// Утолщает штрихи SVG: исходные линии 1.75 при 20 px выглядят слишком тонкими.
fn thicken_strokes(src: &str, k: f32) -> String {
    let key = "stroke-width=\"";
    let mut out = String::with_capacity(src.len() + 16);
    let mut rest = src;
    while let Some(pos) = rest.find(key) {
        let (head, tail) = rest.split_at(pos + key.len());
        out.push_str(head);
        match tail.find('"') {
            Some(end) => {
                match tail[..end].trim().parse::<f32>() {
                    Ok(v) => out.push_str(&format!("{:.2}", (v * k).min(3.2))),
                    Err(_) => out.push_str(&tail[..end]),
                }
                rest = &tail[end..];
            }
            None => rest = tail,
        }
    }
    out.push_str(rest);
    out
}

/// Иконка панели «Доска»/«Мир» с цветом текущей темы и отдельным цветом
/// выбранного состояния, как в Python ToolPanel._make_icon.
fn toolbar_icon_handle(bytes: &'static [u8], active: bool, dark: bool) -> svg::Handle {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<HashMap<(usize, bool, bool, bool), svg::Handle>>,
    > = std::sync::OnceLock::new();
    let light = accent_is_light();
    let key = (bytes.as_ptr() as usize, dark, active, light);
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    let mut handles = cache.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some(handle) = handles.get(&key) {
        return handle.clone();
    }

    let color = match (dark, active) {
        (_, true) if light => "#111111",
        (_, true) => "#F4F7FA",
        (true, false) => "#D4DEE9",
        (false, false) => "#485462",
    };
    let data = match std::str::from_utf8(bytes) {
        Ok(source) => thicken_strokes(
            &source
                .replace("currentColor", color)
                .replace("#E6E9EE", color)
                .replace("#D4DEE9", color),
            1.0,
        )
        .into_bytes(),
        Err(_) => bytes.to_vec(),
    };
    let handle = svg::Handle::from_memory(data);
    handles.insert(key, handle.clone());
    handle
}

fn toolbar_icon(bytes: &'static [u8], active: bool) -> Element<'static, Message> {
    svg(toolbar_icon_handle(bytes, active, is_dark()))
        .width(Length::Fixed(ICON_PX))
        .height(Length::Fixed(ICON_PX))
        .content_fit(iced::ContentFit::Contain)
        .into()
}

/// Компактная кнопка панели инструментов с одинаковой рамкой, геометрией и
/// явным состоянием выбранного режима. Размер иконки не зависит от ширины ряда.
fn outlined_icon_button(
    bytes: &'static [u8],
    hint: &'static str,
    message: Message,
    active: bool,
    _width: f32,
    _height: f32,
) -> Element<'static, Message> {
    let btn = button(toolbar_icon(bytes, active))
        .width(Length::Fixed(TOOL_BTN))
        .height(Length::Fixed(TOOL_BTN))
        .padding(4)
        .style(ui_btn_style(active))
        .on_press(message);
    tip(btn, hint, tooltip::Position::Bottom).into()
}

fn board_tool_button(tool: Tool, active: bool) -> Element<'static, Message> {
    let bytes = tool_icon(tool).unwrap_or(ICON_SELECT);
    outlined_icon_button(bytes, tool_hint(tool), Message::Tool(tool), active, TOOL_BTN, TOOL_BTN)
}

fn world_toolbar_button(
    bytes: &'static [u8],
    hint: &'static str,
    message: Message,
    active: bool,
) -> Element<'static, Message> {
    outlined_icon_button(bytes, hint, message, active, PANEL_BTN, PANEL_BTN)
}

fn tool_button(label: &'static str, tool: Tool) -> Element<'static, Message> {
    let has_icon = tool_icon(tool).is_some();
    let content: Element<'static, Message> = match tool_icon(tool) {
        Some(bytes) => toolbar_icon(bytes, false),
        None => text(label).size(FONT_UI).into(),
    };
    let pad: [u16; 2] = if has_icon { [4, 4] } else { [4, 10] };
    let hint = tool_hint(tool);
    let width = if has_icon { TOOL_BTN } else { toolbar_slots(2) };
    let btn = button(content)
        .width(Length::Fixed(width))
        .height(Length::Fixed(TOOL_BTN))
        .padding(pad)
        .style(ui_btn_style(false))
        .on_press(Message::Tool(tool));
    if hint.is_empty() {
        btn.into()
    } else {
        tip(btn, hint, tooltip::Position::Bottom).into()
    }
}

/// Вкладка режима: активная подсвечена акцентом, остальные — нейтральные.
fn tab_button(name: &'static str, is_active: bool, kind: TabKind) -> Element<'static, Message> {
    button(text(name).size(FONT_UI))
        .height(Length::Fixed(TOOL_BTN))
        .padding([4, 14])
        .style(ui_btn_style(is_active))
        .on_press(Message::Tab(kind))
        .into()
}

/// Кнопка-переключатель: подсвечивается, когда стиль у курсора включён.
#[allow(dead_code)]
fn tool_button_active(label: &'static str, tool: Tool, active: bool) -> Element<'static, Message> {
    let content: Element<'static, Message> = match tool_icon(tool) {
        Some(bytes) => icon(bytes),
        None => text(label).size(FONT_UI).into(),
    };
    let hint = tool_hint(tool);
    let btn = button(content)
        .height(Length::Fixed(TOOL_BTN))
        .padding(4)
        .style(ui_btn_style(active))
        .on_press(Message::Tool(tool));
    if hint.is_empty() { btn.into() } else { tip(btn, hint, tooltip::Position::Bottom).into() }
}

fn toggle_button(tool: Tool, active: bool) -> Element<'static, Message> {
    let content: Element<'static, Message> = match tool_icon(tool) {
        Some(bytes) => toolbar_icon(bytes, active),
        None => text("").into(),
    };
    let btn = button(content)
        .width(Length::Fixed(TOOL_BTN))
        .height(Length::Fixed(TOOL_BTN))
        .padding(4)
        .style(ui_btn_style(active))
        .on_press(Message::Tool(tool));
    let hint = tool_hint(tool);
    if hint.is_empty() {
        btn.into()
    } else {
        tip(btn, hint, tooltip::Position::Bottom).into()
    }
}

/// Поля ввода: тот же шрифт, рамка и скругление, что у кнопок; рамка акцентная при фокусе.
fn input_style(theme: &Theme, status: text_input::Status) -> text_input::Style {
    let focused = matches!(status, text_input::Status::Focused);
    text_input::Style {
        background: Background::Color(pal_bg()),
        border: Border {
            color: if focused { pal_accent() } else { pal_border() },
            width: 1.0,
            radius: 4.0.into(),
        },
        value: pal_text(),
        placeholder: pal_muted(),
        selection: pal_accent(),
        ..text_input::default(theme, status)
    }
}

/// Пункт раскрытого списка: без рамки; выбранный — тёмная полоса, при наведении — чуть темнее.
fn menu_item_style(selected: bool, status: button::Status) -> button::Style {
    let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
    let background = if selected || hovered {
        Color::from_rgb8(0x3A, 0x41, 0x4B)
    } else {
        Color::TRANSPARENT
    };
    button::Style {
        background: Some(Background::Color(background)),
        text_color: Color::from_rgb8(0xF2, 0xF4, 0xF7),
        border: Border { color: Color::TRANSPARENT, width: 0.0, radius: RADIUS_CTRL.into() },
        ..Default::default()
    }
}

/// Раскрытый список: серая подложка, выбранный пункт — тёмная полоса со светлым текстом.
fn combo_menu_style(_theme: &Theme) -> iced::overlay::menu::Style {
    iced::overlay::menu::Style {
        background: Background::Color(if is_dark() { hex(0x6A6D72) } else { hex(0xEDEEF0) }),
        border: Border { color: if is_dark() { hex(0x4A4D52) } else { pal_border() }, width: 1.0, radius: RADIUS_POPUP.into() },
        text_color: if is_dark() { hex(0xF2F4F7) } else { pal_text() },
        selected_text_color: on_accent(),
        selected_background: Background::Color(pal_accent()),
    }
}

/// Стиль выпадающих списков как в Python: тёмный фон панели, тонкая рамка.
fn combo_style(theme: &Theme, status: pick_list::Status) -> pick_list::Style {
    pick_list::Style {
        background: Background::Color(pal_panel()),
        text_color: pal_text(),
        border: Border {
            color: if matches!(status, pick_list::Status::Hovered | pick_list::Status::Opened) { pal_accent() } else { pal_border() },
            width: 1.0,
            radius: 4.0.into(),
        },
        ..pick_list::default(theme, status)
    }
}

/// Подсказка с фоном и обводкой, чтобы не сливалась с тем, что под ней.
fn tip<'a>(content: impl Into<Element<'a, Message>>, hint: impl ToString, position: tooltip::Position) -> tooltip::Tooltip<'a, Message> {
    let label = hint.to_string();
    let boxed = |value: String| container(text(value).size(FONT_SMALL)).padding(7).style(popup_box_style);
    // Второй слой Stack рисуется отдельным слоем рендера: текст из-под подсказки не просвечивает.
    let body = Stack::new().push(boxed(label.clone())).push(boxed(label));
    tooltip(content, body, position).gap(4)
}

/// Варианты выпадающих списков панели форматирования.
fn style_options() -> Vec<String> {
    ["Обычный текст", "Заголовок 1", "Заголовок 2", "Заголовок 3", "Заголовок 4"]
        .iter().map(|s| s.to_string()).collect()
}

fn style_name(heading: Option<u8>) -> String {
    match heading {
        Some(1) => "Заголовок 1",
        Some(2) => "Заголовок 2",
        Some(3) => "Заголовок 3",
        Some(4) => "Заголовок 4",
        _ => "Обычный текст",
    }
    .to_string()
}

/// Запасной список, если системные шрифты не удалось прочитать.
const FONT_CHOICES: &[&str] = &[
    "Arial", "Arial Narrow", "Calibri", "Cambria", "Candara", "Consolas", "Constantia",
    "Corbel", "Courier New", "Georgia", "Impact", "Lucida Console", "Palatino Linotype",
    "Segoe UI", "Segoe Print", "Tahoma", "Times New Roman", "Trebuchet MS", "Verdana",
    "Century Gothic", "Franklin Gothic Medium", "Garamond", "Book Antiqua", "Bookman Old Style",
    "Comic Sans MS", "Gill Sans MT",
];

/// Имена установленных семейств шрифтов: читаются из реестра Windows один раз.
fn installed_fonts() -> &'static [String] {
    static FONTS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    FONTS.get_or_init(|| {
        let names = registry_font_families();
        if names.is_empty() {
            FONT_CHOICES.iter().map(|name| name.to_string()).collect()
        } else {
            names
        }
    })
}

#[cfg(windows)]
fn registry_font_families() -> Vec<String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let output = std::process::Command::new("reg")
        .args(["query", r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts"])
        .creation_flags(CREATE_NO_WINDOW)
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    // Styles of one family are listed as separate entries; keep only the family name.
    const STYLE_WORDS: &[&str] = &["Bold", "Italic", "Light", "Black", "Thin", "Semibold", "Oblique", "Regular", "Medium"];
    let mut families = std::collections::BTreeSet::new();
    for line in String::from_utf8_lossy(&output.stdout).lines() {
        let Some(head) = line.split("REG_").next() else { continue };
        if !line.contains("REG_") {
            continue;
        }
        let mut name = head.trim().to_string();
        for suffix in [" (TrueType)", " (OpenType)", " (All res)"] {
            if let Some(stripped) = name.strip_suffix(suffix) {
                name = stripped.to_string();
            }
        }
        if name.is_empty() || name.starts_with('@') {
            continue;
        }
        let last = name.rsplit(' ').next().unwrap_or("");
        if STYLE_WORDS.contains(&last) {
            continue;
        }
        families.insert(name);
    }
    families.into_iter().collect()
}

#[cfg(not(windows))]
fn registry_font_families() -> Vec<String> {
    Vec::new()
}

fn size_options() -> Vec<String> {
    ["8", "9", "10", "11", "12", "14", "16", "18", "20", "24", "28", "32", "36", "48", "72"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn align_options() -> Vec<String> {
    ["Слева", "По центру", "Справа", "По ширине"].iter().map(|s| s.to_string()).collect()
}

fn align_name(align: Align) -> String {
    match align {
        Align::Left => "Слева",
        Align::Center => "По центру",
        Align::Right => "Справа",
        Align::Justify => "По ширине",
    }
    .to_string()
}

/// Базовые варианты списка: без списка и по одному виду маркеров и нумерации.
const LIST_CHOICES: &[(&str, Option<ListKind>)] = &[
    ("Нет", None),
    ("Маркеры", Some(ListKind::Disc)),
    ("Цифры", Some(ListKind::Decimal)),
    ("Буквы", Some(ListKind::LowerAlpha)),
    ("Римские", Some(ListKind::LowerRoman)),
];

fn list_options() -> Vec<String> {
    LIST_CHOICES.iter().map(|(name, _)| name.to_string()).collect()
}

fn list_name(kind: Option<ListKind>) -> String {
    LIST_CHOICES
        .iter()
        .find(|(_, value)| *value == kind)
        .map_or("Нет", |(name, _)| *name)
        .to_string()
}

/// Цвета текста: название и значение `#rrggbb` (или «Авто» — цвет по умолчанию).
#[allow(dead_code)]
const COLOR_CHOICES: [(&str, &str); 7] = [
    ("Авто", ""),
    ("Чёрный", "#000000"),
    ("Серый", "#6B7280"),
    ("Красный", "#E53935"),
    ("Синий", "#3975B7"),
    ("Зелёный", "#2E7D32"),
    ("Оранжевый", "#EF6C00"),
];

#[allow(dead_code)]
fn color_options() -> Vec<String> {
    COLOR_CHOICES.iter().map(|(name, _)| name.to_string()).collect()
}

/// Название цвета для списка: по значению из текста под курсором.
#[allow(dead_code)]
fn color_name(value: Option<String>) -> String {
    let Some(value) = value else {
        return "Авто".to_string();
    };
    COLOR_CHOICES
        .iter()
        .find(|(_, hex)| hex.eq_ignore_ascii_case(&value))
        .map(|(name, _)| name.to_string())
        .unwrap_or_else(|| "Авто".to_string())
}

/// Значение цвета по названию; `None` — цвет по умолчанию.
#[allow(dead_code)]
fn color_value(name: &str) -> Option<String> {
    COLOR_CHOICES
        .iter()
        .find(|(choice, _)| *choice == name)
        .and_then(|(_, hex)| if hex.is_empty() { None } else { Some(hex.to_string()) })
}

/// Вертикальный разделитель между группами кнопок.
fn separator() -> Element<'static, Message> {
    container(text(""))
        .width(Length::Fixed(1.0))
        .height(Length::Fixed(TOOL_BTN - 6.0))
        .style(|_theme| container::Style {
            background: Some(Background::Color(pal_border())),
            ..Default::default()
        })
        .into()
}

/// Шрифт iced по имени семейства из стиля текста (то же, чем меряет раскладка).
fn doc_font(style: &writer_world_core::document::CharStyle) -> iced::Font {
    static NAMES: std::sync::OnceLock<std::sync::Mutex<HashMap<String, &'static str>>> = std::sync::OnceLock::new();
    let name = style.font_family.as_deref().unwrap_or("Arial");
    let mut names = NAMES.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    let name = *names.entry(name.to_string()).or_insert_with(|| Box::leak(name.to_string().into_boxed_str()));
    iced::Font {
        weight: if style.bold { iced::font::Weight::Bold } else { iced::font::Weight::Normal },
        style: if style.italic { iced::font::Style::Italic } else { iced::font::Style::Normal },
        ..iced::Font::with_name(name)
    }
}

mod manuscript_measure;
use manuscript_measure::{doc_size, measurer, DOC_SHAPING};

/// Масштаб и левый край листа в области холста. Лист уменьшается, если не помещается
/// по ширине (не меньше 35%), и центрируется в доступной области.
/// Масштаб листа в процентах (50–200), общий для отрисовки и попадания мышью.
static PAGE_ZOOM: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);
/// Реальный масштаб, который пользователь видит как 100%.
const PAGE_ZOOM_BASE: f32 = 0.9;
/// Проценты, показываемые пользователю.
fn page_zoom_percent() -> i32 {
    PAGE_ZOOM.load(std::sync::atomic::Ordering::Relaxed) as i32
}
fn page_zoom() -> f32 {
    page_zoom_percent() as f32 / 100.0 * PAGE_ZOOM_BASE
}

fn page_geometry(canvas_width: f32, page_width: f32) -> (f32, f32) {
    let avail = (canvas_width - 2.0 * SCREEN_PAD).max(1.0);
    let s = (avail / page_width).clamp(0.35, 1.0) * page_zoom();
    let w = page_width * s;
    let left = ((canvas_width - w) * 0.5).max(SCREEN_PAD * 0.5);
    (s, left)
}

#[derive(Debug, Clone, Copy)]
enum Tool {
    Undo,
    Redo,
    Bold,
    Italic,
    Underline,
    Bullet,
    Numbered,
    AlignLeft,
    AlignCenter,
    AlignRight,
    Quote,
    Bigger,
    Smaller,
    PageBreak,
    Table,
    Image,
    New,
    Open,
    Save,
    Graph,
    AddNode,
    BoardSelect,
    Link,
    DeleteNode,
    MapView,
    AddMarker,
    MapSelect,
    DeleteMarker,
    MapLink,
    NewPage,
    Editor,
    About,
    TableAddRow,
    TableAddCol,
    TableDelRow,
    TableDelCol,
    ToggleTheme,
    CloseProject,
    Quit,
    SetLight,
    SetDark,
    TogglePages,
    ToggleWorldPanel,
    Diagnostics,
    Shortcuts,
    InsertLink,
    LinkInsertNow,
    FlowValidate,
    FlowLayout,
    ChoiceBranches,
    BoardZoomIn,
    BoardZoomOut,
    BoardZoomReset,
    MapZoomIn,
    MapZoomOut,
    MapZoomReset,
    MapDraw,
    MapUndoDrawing,
    MapClearDrawings,
}

/// Черновик редактирования карточки доски.
struct CardEdit {
    id: i64,
    title: String,
    content: text_editor::Content,
    choice_lines: Option<text_editor::Content>,
    /// Поля по спецификации типа: ключ, подпись, значение.
    fields: Vec<(String, String, String)>,
    /// Пользовательские поля: подпись и значение.
    custom: Vec<(String, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum FloatKind { Object, Table, Color, Link, Format }

#[derive(Debug, Clone)]
enum Message {
    ObjectWindowClose,
    TableWindowClose,
    TableSize(usize, usize),
    TableInsert(usize, usize),
    FloatGrab(FloatKind),
    FloatMove(Point),
    FloatDrop,
    Key(iced::window::Id, Key, Modifiers, Option<String>),
    Click { page: usize, x: f32, y: f32 },
    Tool(Tool),
    NewProjectPath(Option<PathBuf>),
    NewProjectPrepared(project_creation::Reply),
    GraphPress { id: i64, dx: f32, dy: f32 },
    GraphMove { x: f32, y: f32 },
    GraphRelease,
    GraphCableLeave,
    GraphCableSpawn(&'static str),
    GraphCableCancel,
    GraphPanStart { x: f32, y: f32 },
    GraphPanMove { x: f32, y: f32 },
    GraphPanEnd,
    GraphZoomAt { x: f32, y: f32, factor: f32 },
    GraphPortPress { id: i64, anchor: &'static str },
    BoardChoicePortPress { id:i64,label:String },
    BoardCardAction { id:i64,action:BoardInlineAction },
    BoardNoteEdit(i64),
    GraphTerminalPort(i64),
    BoardFit,
    BoardMore,
    BoardQuickAdd { from: Option<i64>, kind: &'static str },
    BoardQuickSelect(i64),
    BoardQuickRename(i64),
    BoardQuickEditAnswer(i64),
    BoardQuickTitle(String),
    BoardQuickTitleDone,
    BoardAddOption(i64),
    BoardEditOption(i64,String),
    BoardQuickAnswer(String),
    BoardQuickSave,
    BoardQuickCancel,
    BoardPlayOpen,
    BoardPlayStart(i64),
    BoardPlayChoice(i64),
    BoardPlayBack,
    BoardPlayRestart,
    BoardPlayExit,
    BoardChoiceLines(text_editor::Action),
    GraphBandStart { x: f32, y: f32 },
    ModifiersChanged(iced::window::Id, iced::keyboard::Modifiers),
    PointerMoved { window_id: iced::window::Id, x: f32, y: f32 },
    DragSelect { page: usize, x: f32, y: f32 },
    EdgePress { id: i64 },
    DeleteSelectedEdge,
    OpenCardEdit,
    CardEditTitle(String),
    CardEditAction(text_editor::Action),
    CardEditSave,
    CardEditCancel,
    BoardSetCardType { id: i64, key: String },
    BoardSetEdgeType { id: i64, kind: String },
    BoardSetEdgeAnchors { id: i64, source: String, target: String },
    BoardEdgeLabelOpen(i64),
    EdgeLabelInput(String),
    EdgeLabelSave,
    EdgeLabelCancel,
    BoardAddCard(String),
    Noop,
    CardFieldInput { index: usize, value: String },
    CustomFieldAdd,
    CustomFieldLabel { index: usize, value: String },
    CustomFieldValue { index: usize, value: String },
    CustomFieldRemove(usize),
    FlowReportClose,
    GraphDrop { x: f32, y: f32 },
    MapPress { id: String, dx: f32, dy: f32 },
    MapContextSelect(String),
    MapContextSelectConnection(String),
    MapContextStartLink(String),
    MapContextSelectAndImage(String),
    MapContextSelectAndClearImage(String),
    MapContextSetKind { id: String, kind: String },
    MapContextDeleteMarker(String),
    MapContextDeleteConnection(String),
    MapContextUnlinkWorldObject(String),
    MapConnectionTitleInput(String),
    MapConnectionSource(String),
    MapConnectionTarget(String),
    MapConnectionWorldObject(String),
    MapConnectionRename,
    MapConnectionColorInput(String),
    MapConnectionColorApply,
    MapConnectionColorPreset(String),
    MapConnectionColorReset,
    MapConnectionDelete,
    MapOpenWorldObject(i64),
    MapAddMarkerAt { x: f64, y: f64 },
    MapContextAt { menu: CtxMenu, screen: Point },
    MapClusterPress { ids: Vec<String> },
    MapDeleteGroup(Vec<String>),
    MapMove { x: f32, y: f32 },
    MapRelease,
    MapPan { dx: f32, dy: f32 },
    MapZoomAt { x: f32, y: f32, factor: f32 },
    MapFitAll,
    MapFoldInspector,
    MapToggleDetails,
    MapRemovalConfirm,
    MapReload,
    MapTrySave,
    MapDiscardStroke,
    AutosaveTick(Instant),
    MapDrawStart { x: f64, y: f64 },
    MapDrawMove { x: f64, y: f64 },
    MapDrawFinish,
    MapBeginRename(String),
    MapRenameInput { id: String, value: String },
    MapFinishRename { id: String, blur: bool },
    MapMarkerColorInput(String),
    MapMarkerColorApply,
    MapMarkerColorPreset(String),
    MapMarkerColorReset,
    MapSetKind(String),
    MapChooseBackground,
    MapClearBackground,
    MapChooseMarkerImage,
    MapClearMarkerImage,
    SelectPage(i64),
    TreeSelect(i64),
    TreeAction(TreeAction),
    RenameInput(String),
    RenameCancel,
    ToggleWorld,
    CategorySelect(i64),
    ObjectSelect(i64),
    WorldAction(WorldAction),
    ObjectNameInput(String),
    ObjectShortInput(String),
    ObjectDescInput(String),
    ObjectExtraEdit(text_editor::Action),
    ObjectTypedFieldInput { key: String, value: String },
    ToggleMenu(Menu),
    AccentPicked(u32),
    MenuItem(Tool),
    Tab(TabKind),
    SearchInput(String),
    ObjectSearchInput(String),
    OpenRecent(usize),
    StylePicked(String),
    FontPicked(String),
    ToggleFontGrid,
    CloseFontGrid,
    FontGridPicked(String),
    SizePicked(String),
    AlignPicked(String),
    ListPicked(String),
    ColorWindow(bool),
    ColorWheel(f32, f32),
    ColorValue(f32),
    ColorSet(Option<String>),
    ChapterOpen(i64, usize),
    AccentWindow,
    PagesPlus,
    EditorDelete,
    HoverItem(Option<(String, String)>),
    HoverPage(i64),
    ImagePicked(u64, Box<Message>, Option<std::path::PathBuf>),
    FontPreview(String),
    FontPreviewEnd,
    PageFormat(usize),
    /// Шаг масштаба в процентах; 0 — вернуть 100%.
    PageZoom(i32),
    FormatWindow(bool),
    LeavePage(i64),
    HoverPages(bool),
    PointerDown,
    DropLink { page: usize, x: f32, y: f32 },
    LinkHover(Option<String>),
    LinkInput(String),
    CtxOpen(CtxMenu),
    BoardContextAt { menu: CtxMenu, screen: Point },
    EditorCopy,
    EditorCut,
    EditorPaste,
    EditorPasteText(u64, Option<String>),
    RecoverDeletedPage,
    EditorSelectAll,
    MenuHover(Menu),
    MenuClose,
    CtxAction(CtxAction, i64),
    CtxClose,
    EditorMenu,
    ToggleWorldSearch,
    SetWorldView(bool),
    WorldCategoryNameInput(String),
    WorldObjectNameInput(String),
    WorldCreateCategory,
    WorldCreateObject,
    WorldCategoryRenameSave,
    WorldCreateCancel,
    PaneResized(pane_grid::ResizeEvent),
    SetToolPosition(String),
    PaneDragged(pane_grid::DragEvent),
    PopOutPane(PaneKind),
    ReturnDetachedGroup(iced::window::Id),
    SelectDetachedTab(iced::window::Id, PaneKind),
    CreateDetachedTabGroup,
    MainWindowOpened(iced::window::Id),
    DetachedWindowOpened(Vec<PaneKind>, iced::window::Id),
    WindowCloseRequested(iced::window::Id),
    WindowClosed(iced::window::Id),
    SplitStart(Split),
    SplitMove(f32),
    SplitEnd(iced::window::Id),
    WindowResized(iced::window::Id, f32, f32),
    WindowMoved(iced::window::Id, f32, f32),
    LinkPagePicked(String),
    VarsToggle,
    DialogueImportToggle,
    DialogueImportTitleInput(String),
    DialogueImportPurposeInput(String),
    DialogueImportEdit(text_editor::Action),
    DialogueImportCreate,
    DialogueImportCancel,
    TogglePageSearch,
    SelectTab(i64),
    CloseTab(i64),
    VarNameInput(String),
    VarTypePicked(String),
    VarInitialInput(String),
    VarDescriptionInput(String),
    VarAdd,
    VarEdit(i64),
    VarSave,
    VarCancelEdit,
    VarDelete(i64),
    MarkerBrowserToggle,
    ToggleMapLabels,
    MapMarkerSearchInput(String),
    MapMarkerSearchClear,
    MarkerPick(String),
}

/// Место, куда был запрошен импорт, а не текущее выделение на момент закрытия диалога.
#[derive(Debug, PartialEq, Eq)]
enum ImagePickTarget {
    Page {
        editor: EditorPickContext,
        replacing: Option<String>,
    },
    Map {
        file: Option<i64>,
        suffix: Option<String>,
        creating: bool,
        marker: Option<String>,
        source: String,
    },
    Object { id: i64, image_path: String },
}

#[derive(Debug, PartialEq, Eq)]
struct ImagePickContext {
    project_epoch: u64,
    tab: TabKind,
    target: ImagePickTarget,
}

#[derive(Debug, PartialEq, Eq)]
struct EditorPickContext {
    project_epoch: u64,
    path: PathBuf,
    page_id: i64,
    instance: u64,
    revision: u64,
    cursor: VisualCaret<EditorPosition>,
    cell: Option<VisualCaret<CellPos>>,
    selection: Option<(EditorPosition, EditorPosition)>,
}

/// Открытый проект и страница, которую редактор сейчас показывает.
struct OpenProject {
    db: ProjectDatabase,
    page_id: i64,
}

/// Перетаскивание узла: id узла и смещение курсора внутри него.
struct GraphDrag {
    id: i64,
    dx: f32,
    dy: f32,
}

/// Перетаскивание метки карты.
struct MapDrag {
    id: String,
    dx: f32,
    dy: f32,
    original: (f64, f64),
    target: Option<MapWorkspaceTarget>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MapWorkspaceTarget {
    project: PathBuf,
    file: Option<i64>,
    suffix: String,
    creating: bool,
}

enum MapMutationResult { Saved, Rejected, Failed }

fn take_matching_records<T>(records: &mut Vec<T>, mut matches: impl FnMut(&T) -> bool) -> Vec<(usize, T)> {
    let old = std::mem::take(records);
    let mut retained = Vec::with_capacity(old.len());
    let mut removed = Vec::new();
    for (index, record) in old.into_iter().enumerate() {
        if matches(&record) { removed.push((index, record)); }
        else { retained.push(record); }
    }
    *records = retained;
    removed
}

fn restore_indexed_records<T>(records: &mut Vec<T>, removed: Vec<(usize, T)>) {
    if removed.is_empty() { return; }
    // Merge in linear time even when a failed group deletion removed many
    // records. Both iterators retain original order; no deep clone is needed.
    let total = records.len() + removed.len();
    let mut retained = std::mem::take(records).into_iter();
    let mut removed = removed.into_iter().peekable();
    let mut restored = Vec::with_capacity(total);
    for index in 0..total {
        if removed.peek().is_some_and(|(i, _)| *i == index) {
            restored.push(removed.next().unwrap().1);
        } else {
            restored.push(retained.next().unwrap());
        }
    }
    *records = restored;
}

// data_version detects other connections; total_changes detects writes made on this
// connection, including trigger side effects. Versions are connection-local.
#[derive(Clone, Debug, PartialEq, Eq)]
struct PageRowsVersion {
    path: PathBuf,
    data_version: i64,
    total_changes: u64,
}

impl PageRowsVersion {
    fn read(db: &ProjectDatabase) -> Option<Self> {
        Some(Self {
            path: db.path().to_path_buf(),
            data_version: db.connection().query_row("PRAGMA data_version", [], |row| row.get(0)).ok()?,
            total_changes: db.connection().total_changes(),
        })
    }

    fn follows_single_write(&self, before: &Self) -> bool {
        self.path == before.path && self.data_version == before.data_version
            && self.total_changes.checked_sub(before.total_changes) == Some(1)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum RowKind { Page, Folder, Space, Map }

// Тип файла хранится в содержимом строки, поэтому схема базы не меняется.
const SPACE_MARK: &str = "ww:space:";
const MAP_MARK: &str = "ww:map:";
const ICON_LABELS_ON: &[u8] = include_bytes!("../assets/icons/205-labels-on.svg");
const ICON_LABELS_OFF: &[u8] = include_bytes!("../assets/icons/206-labels-off.svg");
const ICON_SPACE: &[u8] = include_bytes!("../assets/icons/203-space.svg");
const ICON_MAP_FILE: &[u8] = include_bytes!("../assets/icons/204-map-file.svg");

/// Строка дерева страниц: страница или папка.
#[derive(Debug, PartialEq)]
struct PageRow {
    id: i64,
    headings: Vec<(u8, String)>,
    parent_id: Option<i64>,
    title: String,
    is_folder: bool,
    kind: RowKind,
}

/// Действия над выбранным элементом дерева (кнопки под деревом).
#[derive(Debug, Clone, Copy)]
enum TreeAction {
    NewPage,
    NewFolder,
    NewSpace,
    NewMap,
    Rename,
    Duplicate,
    ToggleType,
    Delete,
}

/// Действия раздела «Мир» (кнопки под списком).
#[derive(Debug, Clone, Copy)]
enum WorldAction {
    NewCategory,
    NewObject,
    RenameObject,
    DeleteObject,
    SaveObject,
    PickImage,
}

/// Разделители между панелями.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Split {
    Pages,
    World,
}

/// Панели окна: их можно перетаскивать за заголовок и менять размер границами.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum PaneKind {
    Pages,
    Editor,
    World,
}

// Сериализуем именно дерево Node: это сохраняет и порядок панелей, и оси/доли
// каждого разделителя. Внутренние идентификаторы Pane Iced между запусками не нужны.
/// Латинская буква по физической клавише: сочетания Ctrl+… не зависят от раскладки.
fn latin_from_physical(physical: &keyboard::key::Physical) -> Option<&'static str> {
    use keyboard::key::{Code, Physical};
    let Physical::Code(code) = physical else { return None };
    Some(match code {
        Code::KeyA => "a", Code::KeyB => "b", Code::KeyC => "c", Code::KeyD => "d", Code::KeyE => "e",
        Code::KeyF => "f", Code::KeyG => "g", Code::KeyH => "h", Code::KeyI => "i", Code::KeyJ => "j",
        Code::KeyK => "k", Code::KeyL => "l", Code::KeyM => "m", Code::KeyN => "n", Code::KeyO => "o",
        Code::KeyP => "p", Code::KeyQ => "q", Code::KeyR => "r", Code::KeyS => "s", Code::KeyT => "t",
        Code::KeyU => "u", Code::KeyV => "v", Code::KeyW => "w", Code::KeyX => "x", Code::KeyY => "y",
        Code::KeyZ => "z",
        _ => return None,
    })
}

fn pane_kind_key(kind: PaneKind) -> &'static str {
    match kind {
        PaneKind::Pages => "pages",
        PaneKind::Editor => "editor",
        PaneKind::World => "world",
    }
}

fn pane_kind_from_key(key: &str) -> Option<PaneKind> {
    match key {
        "pages" => Some(PaneKind::Pages),
        "editor" => Some(PaneKind::Editor),
        "world" => Some(PaneKind::World),
        _ => None,
    }
}

/// Минимальный размер одной панели (пиксели): ширина и высота.
#[derive(Debug, Clone, Copy)]
struct PaneMin {
    w: f32,
    h: f32,
}

/// Минимальные размеры панелей, считаются из содержимого панели.
#[derive(Debug, Clone, Copy)]
struct PaneMins {
    pages: PaneMin,
    editor: PaneMin,
    world: PaneMin,
}

impl PaneMins {
    fn of(&self, kind: PaneKind) -> PaneMin {
        match kind {
            PaneKind::Pages => self.pages,
            PaneKind::Editor => self.editor,
            PaneKind::World => self.world,
        }
    }
}

/// Минимальные (ширина, высота) поддерева: при вертикальном разделителе ширины складываются,
/// при горизонтальном складываются высоты.
fn pane_node_min(node: &pane_grid::Node, state: &pane_grid::State<PaneKind>, mins: PaneMins) -> (f32, f32) {
    match node {
        pane_grid::Node::Pane(pane) => match state.get(*pane) {
            Some(kind) => {
                let m = mins.of(*kind);
                (m.w, m.h)
            }
            None => (150.0, 100.0),
        },
        pane_grid::Node::Split { axis, a, b, .. } => {
            let (wa, ha) = pane_node_min(a, state, mins);
            let (wb, hb) = pane_node_min(b, state, mins);
            match axis {
                pane_grid::Axis::Vertical => (wa + wb + 1.0, ha.max(hb)),
                pane_grid::Axis::Horizontal => (wa.max(wb), ha + hb + 1.0),
            }
        }
    }
}

fn collect_pane_ratio_fixes(
    node: &pane_grid::Node,
    state: &pane_grid::State<PaneKind>,
    width: f32,
    height: f32,
    mins: PaneMins,
    out: &mut Vec<(pane_grid::Split, f32)>,
) {
    if let pane_grid::Node::Split { id, axis, ratio, a, b } = node {
        let mut r = if ratio.is_finite() { *ratio } else { 0.5 };
        let (min_a, min_b, total) = {
            let (wa, ha) = pane_node_min(a, state, mins);
            let (wb, hb) = pane_node_min(b, state, mins);
            match axis {
                pane_grid::Axis::Vertical => (wa, wb, width),
                pane_grid::Axis::Horizontal => (ha, hb, height),
            }
        };
        let (fa, fb) = (min_a / total, min_b / total);
        r = if fa + fb < 1.0 { r.clamp(fa, 1.0 - fb) } else { fa / (fa + fb) };
        let ((wa, ha), (wb, hb)) = match axis {
            pane_grid::Axis::Vertical => ((width * r, height), (width * (1.0 - r), height)),
            pane_grid::Axis::Horizontal => ((width, height * r), (width, height * (1.0 - r))),
        };
        if (r - *ratio).abs() > 0.0005 {
            out.push((*id, r));
        }
        collect_pane_ratio_fixes(a, state, wa, ha, mins, out);
        collect_pane_ratio_fixes(b, state, wb, hb, mins, out);
    }
}

/// Не даёт сузить или сплющить панель меньше, чем нужно её содержимому (сверху вниз по дереву).
/// Ставит разделитель так, чтобы «Мир» (боковая колонка) имел заданную ширину в пикселях.
fn set_world_width(state: &mut pane_grid::State<PaneKind>, total: f32, wanted: f32) {
    fn find(node: &pane_grid::Node, state: &pane_grid::State<PaneKind>, width: f32) -> Option<(pane_grid::Split, f32)> {
        let pane_grid::Node::Split { id, axis, ratio, a, b } = node else { return None };
        let vertical = matches!(axis, pane_grid::Axis::Vertical);
        let is_world = |n: &pane_grid::Node| matches!(n, pane_grid::Node::Pane(p) if state.get(*p) == Some(&PaneKind::World));
        if vertical && is_world(b) {
            return Some((*id, -width));
        }
        if vertical && is_world(a) {
            return Some((*id, width));
        }
        let (wa, wb) = if vertical { (width * ratio, width * (1.0 - ratio)) } else { (width, width) };
        find(a, state, wa).or_else(|| find(b, state, wb))
    }
    if let Some((split, signed)) = find(state.layout(), state, total.max(1.0)) {
        let share = (wanted / signed.abs().max(1.0)).clamp(0.05, 0.95);
        state.resize(split, if signed < 0.0 { 1.0 - share } else { share });
    }
}

fn sanitize_panes(state: &mut pane_grid::State<PaneKind>, width: f32, height: f32, mins: PaneMins) {
    let mut fixes = Vec::new();
    collect_pane_ratio_fixes(state.layout(), state, width.max(1.0), height.max(1.0), mins, &mut fixes);
    for (split, ratio) in fixes {
        state.resize(split, ratio);
    }
}

fn pane_layout_to_json(state: &pane_grid::State<PaneKind>) -> Option<Value> {
    fn node_json(node: &pane_grid::Node, state: &pane_grid::State<PaneKind>) -> Option<Value> {
        match node {
            pane_grid::Node::Pane(pane) => {
                let kind = state.get(*pane)?;
                Some(json!({ "pane": pane_kind_key(*kind) }))
            }
            pane_grid::Node::Split { axis, ratio, a, b, .. } => {
                if !ratio.is_finite() { return None; }
                let axis = match axis {
                    pane_grid::Axis::Vertical => "vertical",
                    pane_grid::Axis::Horizontal => "horizontal",
                };
                Some(json!({
                    "split": axis,
                    "ratio": ratio.clamp(0.05, 0.95),
                    "a": node_json(a, state)?,
                    "b": node_json(b, state)?
                }))
            }
        }
    }
    node_json(state.layout(), state)
}

fn pane_layout_from_json_subset(value: &Value) -> Option<pane_grid::Configuration<PaneKind>> {
    fn parse(value: &Value, seen: &mut HashSet<PaneKind>) -> Option<pane_grid::Configuration<PaneKind>> {
        if let Some(key) = value.get("pane").and_then(Value::as_str) {
            let kind = pane_kind_from_key(key)?;
            if !seen.insert(kind) { return None; }
            return Some(pane_grid::Configuration::Pane(kind));
        }
        let axis = match value.get("split").and_then(Value::as_str)? {
            "vertical" => pane_grid::Axis::Vertical,
            "horizontal" => pane_grid::Axis::Horizontal,
            _ => return None,
        };
        let ratio = value.get("ratio").and_then(Value::as_f64)? as f32;
        if !ratio.is_finite() || !(0.05..=0.95).contains(&ratio) { return None; }
        let a = parse(value.get("a")?, seen)?;
        let b = parse(value.get("b")?, seen)?;
        Some(pane_grid::Configuration::Split { axis, ratio, a: Box::new(a), b: Box::new(b) })
    }
    let mut seen = HashSet::new();
    parse(value, &mut seen)
}

fn pane_layout_from_json(value: &Value) -> Option<pane_grid::Configuration<PaneKind>> {
    let mut seen = HashSet::new();
    let config = pane_layout_from_json_subset(value)?;
    fn collect(config: &pane_grid::Configuration<PaneKind>, seen: &mut HashSet<PaneKind>) -> bool {
        match config {
            pane_grid::Configuration::Pane(kind) => seen.insert(*kind),
            pane_grid::Configuration::Split { a, b, .. } => collect(a, seen) && collect(b, seen),
        }
    }
    (collect(&config, &mut seen) && seen.len() == 3).then_some(config)
}

fn pane_layout_without(value: &Value, removed: &HashSet<PaneKind>) -> Option<Value> {
    if let Some(key) = value.get("pane").and_then(Value::as_str) {
        let kind = pane_kind_from_key(key)?;
        return (!removed.contains(&kind)).then(|| value.clone());
    }
    let a = pane_layout_without(value.get("a")?, removed);
    let b = pane_layout_without(value.get("b")?, removed);
    match (a, b) {
        (Some(a), Some(b)) => Some(json!({
            "split": value.get("split")?.as_str()?,
            "ratio": value.get("ratio")?.as_f64()?,
            "a": a,
            "b": b
        })),
        (Some(only), None) | (None, Some(only)) => Some(only),
        (None, None) => None,
    }
}

fn detached_size_key(kind: PaneKind) -> Option<&'static str> {
    match kind {
        PaneKind::Pages => Some("pages"),
        PaneKind::World => Some("world"),
        PaneKind::Editor => None,
    }
}

fn detached_window_key(panes: &[PaneKind]) -> Option<&'static str> {
    if panes.len() > 1 { Some("pages_world_group") } else { panes.first().and_then(|kind| detached_size_key(*kind)) }
}

fn detached_size_for_key(settings: &Settings, key: &str) -> (f32, f32) {
    let default = (460.0, 720.0);
    let pair_value = settings.detached_sizes.get(key).or_else(|| {
        (key == "pages_world_group").then(|| settings.detached_sizes.get("pages")).flatten()
    });
    let Some(pair) = pair_value.and_then(Value::as_array) else { return default; };
    if pair.len() != 2 { return default; }
    let width = pair[0].as_f64().map(|v| v as f32).filter(|v| v.is_finite()).unwrap_or(default.0).clamp(320.0, 1400.0);
    let height = pair[1].as_f64().map(|v| v as f32).filter(|v| v.is_finite()).unwrap_or(default.1).clamp(360.0, 1200.0);
    (width, height)
}

fn detached_position_for_key(settings: &Settings, key: &str) -> (f32, f32) {
    let default = if key == "world" { (620.0, 80.0) } else if key == "pages_world_group" { (300.0, 120.0) } else { (80.0, 80.0) };
    let pair_value = settings.detached_positions.get(key).or_else(|| {
        (key == "pages_world_group").then(|| settings.detached_positions.get("pages")).flatten()
    });
    let Some(pair) = pair_value.and_then(Value::as_array) else { return default; };
    if pair.len() != 2 { return default; }
    let x = pair[0].as_f64().map(|v| v as f32).filter(|v| v.is_finite()).unwrap_or(default.0).clamp(-10000.0, 10000.0);
    let y = pair[1].as_f64().map(|v| v as f32).filter(|v| v.is_finite()).unwrap_or(default.1).clamp(-10000.0, 10000.0);
    (x, y)
}

fn detached_window_size(settings: &Settings, kind: PaneKind) -> (f32, f32) {
    let default = (460.0, 720.0);
    let Some(key) = detached_size_key(kind) else { return default; };
    let Some(pair) = settings.detached_sizes.get(key).and_then(Value::as_array) else { return default; };
    if pair.len() != 2 { return default; }
    let width = pair[0].as_f64().map(|v| v as f32).filter(|v| v.is_finite()).unwrap_or(default.0).clamp(320.0, 1400.0);
    let height = pair[1].as_f64().map(|v| v as f32).filter(|v| v.is_finite()).unwrap_or(default.1).clamp(360.0, 1200.0);
    (width, height)
}

/// Последняя позиция отдельного окна в логических координатах рабочего стола.
fn detached_window_position(settings: &Settings, kind: PaneKind) -> (f32, f32) {
    let default = match kind {
        PaneKind::Pages => (80.0, 80.0),
        PaneKind::World => (620.0, 80.0),
        PaneKind::Editor => (80.0, 80.0),
    };
    let Some(key) = detached_size_key(kind) else { return default; };
    let Some(pair) = settings.detached_positions.get(key).and_then(Value::as_array) else { return default; };
    if pair.len() != 2 { return default; }
    let x = pair[0].as_f64().map(|v| v as f32).filter(|v| v.is_finite()).unwrap_or(default.0).clamp(-10000.0, 10000.0);
    let y = pair[1].as_f64().map(|v| v as f32).filter(|v| v.is_finite()).unwrap_or(default.1).clamp(-10000.0, 10000.0);
    (x, y)
}

/// Активная вкладка группы, сохранённая в пользовательских настройках.
fn detached_group_active(settings: &Settings) -> PaneKind {
    match settings.detached_group_active.as_str() {
        "world" => PaneKind::World,
        _ => PaneKind::Pages,
    }
}

/// Где открыто контекстное меню (правый клик).
#[derive(Debug, Clone, PartialEq)]
enum CtxMenu {
    Page(i64),
    Object(i64),
    Category(i64),
    BoardCard(i64),
    BoardEdge(i64),
    BoardEmpty,
    Editor,
    MapMarker(String),
    MapConnection(String),
    MapCluster(Vec<String>),
    MapEmpty { x: f64, y: f64 },
    PagesEmpty,
    WorldEmpty,
}

/// Поля карточек по типу — как в Python (`_visible_field_entries`): ключ в extra_json и подпись.
fn story_field_specs(card_type: &str) -> &'static [(&'static str, &'static str)] {
    match card_type {
        "scene" => &[("scene_summary", "Сцена"), ("scene_goal", "Цель")],
        "dialogue" => &[("dialogue_purpose", "Задача диалога"), ("short_description", "Контекст")],
        "line" => &[("speaker", "Говорящий"), ("dialogue_text", "Реплика"), ("stage_direction", "Ремарка"), ("menu_text", "Текст для выбора")],
        "choice" => &[("choice_prompt", "Вопрос"), ("choice_options", "Варианты")],
        "condition" => &[("condition_expression", "Условие"), ("condition_note", "Пояснение")],
        "instruction" => &[("instruction_expression", "Действие"), ("instruction_note", "Пояснение")],
        "jump" => &[("jump_target", "Целевой узел"), ("jump_note", "Пояснение")],
        "hub" => &[("hub_description", "Описание")],
        "ending" => &[("ending_result", "Итог")],
        _ => &[],
    }
}

/// Значения полей карточки из extra_json; пустые не возвращаются.
fn card_field_values(extra_json: &str) -> serde_json::Map<String, serde_json::Value> {
    match serde_json::from_str::<serde_json::Value>(extra_json) {
        Ok(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    }
}

/// Заполненные поля карточки для показа: сначала по спецификации типа, затем пользовательские.
fn visible_card_fields(card: &BoardCard) -> Vec<(String, String)> {
    let values = card_field_values(&card.extra_json);
    let mut out = Vec::new();
    for (key, label) in story_field_specs(&card.card_type) {
        if let Some(text) = values.get(*key).and_then(|v| v.as_str()) {
            if !text.trim().is_empty() {
                out.push((label.to_string(), text.trim().to_string()));
            }
        }
    }
    if let Some(serde_json::Value::Array(custom)) = values.get("custom_fields") {
        for field in custom {
            let label = field.get("label").and_then(|v| v.as_str()).unwrap_or("").trim();
            let value = field.get("value").and_then(|v| v.as_str()).unwrap_or("").trim();
            if !label.is_empty() && !value.is_empty() {
                out.push((label.to_string(), value.to_string()));
            }
        }
    }
    out
}

/// Черновик подписи связи доски.
struct EdgeEdit {
    id: i64,
    label: String,
}

/// Действия контекстных меню.
#[derive(Debug, Clone, Copy)]
enum CtxAction {
    Open,
    NewInside,
    NewFolderInside,
    Rename,
    Duplicate,
    ToggleType,
    Delete,
    ObjOpen,
    ObjRename,
    ObjDuplicate,
    ObjDelete,
    ObjAddToBoard,
    CategoryCreateObject,
    CategoryRename,
    CategoryDelete,
    BoardLinkSelectedWorld,
    BoardOpenWorld,
    BoardUnlinkWorld,
    BoardDelete,
    EditorUndo,
    EditorRedo,
    EditorPageBreak,
    TableAddRow,
    TableAddCol,
    TableDelRow,
    TableDelCol,
    ImageDelete,
    ImageReplace,
}

/// Пункты строки меню.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Menu {
    File,
    View,
    Window,
    Help,
}

/// Вкладки центральной области: редактор страницы, доска сюжета, карта мира.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TabKind {
    Editor,
    Board,
    Map,
}

#[derive(Debug, Clone)]
struct DetachedWindow {
    panes: Vec<PaneKind>,
    active: PaneKind,
}

struct App {
    editor: Editor,
    /// Открытое выпадающее меню (Файл, Вид, Справка).
    menu_open: Option<Menu>,
    settings: Settings,
    /// Видимость боковых панелей (пункты меню «Окна»).
    show_pages: bool,
    /// Открытое контекстное меню.
    ctx: Option<CtxMenu>,
    /// Масштаб доски и карты (1.0 = 100%).
    board_zoom: f32,
    graph_offset: (f32, f32),
    graph_pan_last: Option<(f32, f32)>,
    map_zoom: f32,
    /// Смещение камеры карты в экранных координатах; не меняет координаты объектов.
    map_offset: (f32, f32),
    show_world: bool,
    /// Адрес для кнопки «Ссылка» в панели форматирования.
    link_input: String,
    /// Панель вставки ссылки открыта (кнопка «Ссылка»).
    link_open: bool,
    /// Открытые страницы (вкладки), по порядку.
    open_tabs: Vec<i64>,
    active_space: Option<i64>,
    active_map_file: Option<i64>,
    /// Поле поиска страниц показано (кнопка с лупой рядом с «+»).
    page_search_open: bool,
    /// Полоса переменных сюжета под панелью доски.
    vars_open: bool,
    /// Импорт диалога по вставленному сценарию (эквивалент Python DialogueBatchDialog).
    dialogue_import_open: bool,
    dialogue_import_title: String,
    dialogue_import_purpose: String,
    dialogue_import_script: text_editor::Content,
    /// Браузер меток под панелью карты.
    browser_open: bool,
    map_marker_search: String,
    map_labels_visible: bool,
    variables: Vec<StoryVariable>,
    var_name: String,
    var_type: String,
    var_initial: String,
    var_description: String,
    var_edit_id: Option<i64>,
    /// Поиск объектов открыт (кнопка «Поиск» в мире).
    world_search_open: bool,
    /// Поля создания категории/объекта по сценарию Python WorldPanel.
    world_category_prompt: bool,
    world_category_name: String,
    world_category_edit_id: Option<i64>,
    world_object_prompt: bool,
    world_create_object_name: String,
    /// Вид объектов: список (true) или карточки (false).
    world_list_view: bool,
    /// Раскладка окна: страницы | редактор | мир.
    panes: pane_grid::State<PaneKind>,
    /// Главный window и отдельно открытые панели. Содержимое остаётся общим состоянием App.
    main_window_id: Option<iced::window::Id>,
    main_window_opening: Option<iced::window::Id>,
    shutdown: ShutdownState,
    detached_windows: HashMap<iced::window::Id, DetachedWindow>,
    detached_kinds: HashSet<PaneKind>,
    saved_panel_layout: Option<Value>,
    pending_detach: Option<Vec<PaneKind>>,
    pending_detach_queue: VecDeque<Vec<PaneKind>>,
    detached_position_dirty_since: Option<Instant>,
    /// Ширины боковых панелей и перетаскивание разделителей (минимумы как в Python: мир не уже 460 px).
    pages_w: f32,
    world_w: f32,
    window_w: f32,
    window_h: f32,
    drag_split: Option<Split>,
    /// Поиск по страницам и по объектам мира.
    search: String,
    object_search: String,
    map_view: bool,
    map: MapData,
    map_drag: Option<MapDrag>,
    map_selected: Option<String>,
    map_connection_selected: Option<String>,
    map_connection_title: String,
    map_connection_source: String,
    map_connection_target: String,
    map_connection_world_object: String,
    map_connection_color_input: String,
    map_world_object_names: HashMap<i64, String>,
    map_marker_color_input: String,
    map_link_mode: bool,
    map_link_from: Option<String>,
    map_studio: MapStudio,
    map_drawing_mode: bool,
    map_drawing_points: Vec<(f64, f64)>,
    pending_map_stroke: Option<MapWorkspaceTarget>,
    map_rename_text: String,
    map_image_handles: HashMap<String, ImageHandle>,
    map_image_sizes: HashMap<String, (u32, u32)>,
    graph_view: bool,
    board_preview: Option<BoardPreview>,
    board_author: BoardAuthor,
    board_viewport: std::cell::Cell<Option<Size>>,
    board_cable_menu: Option<BoardCableMenu>,
    choice_cable_label: Option<String>,
    board_port_anchor: Option<&'static str>,
    graph_cards: Vec<BoardCard>,
    graph_edges: Vec<BoardConnection>,
    graph_image_handles: HashMap<i64, (ImageHandle, (u32, u32))>,
    drag: Option<GraphDrag>,
    port_from: Option<i64>,
    port_pointer: Option<(f32, f32)>,
    font_grid_open: bool,
    object_window: bool,
    object_window_pos: (f32, f32),
    table_window: bool,
    color_window: bool,
    color_accent: bool,
    hover_page: Option<i64>,
    dialog_task: Option<Task<Message>>,
    project_creation: Option<project_creation::Phase>,
    picked_image: Option<std::path::PathBuf>,
    image_project_epoch: u64,
    next_image_pick: u64,
    pending_image_pick: Option<(u64, ImagePickContext)>,
    pending_paste_pick: Option<(u64, EditorPickContext)>,
    font_preview: Option<(Document, DocumentLayout)>,
    format_window: bool,
    format_window_pos: (f32, f32),
    over_pages: bool,
    /// Перетаскиваемая страница или папка и точка начала.
    drag_page: Option<(i64, (f32, f32))>,
    link_window_pos: (f32, f32),
    /// Страница или объект под указателем: адрес и название.
    hover_item: Option<(String, String)>,
    /// Начатое перетаскивание: адрес, название, точка начала.
    drag_link: Option<(String, String, (f32, f32))>,
    /// Карточка ссылки: адрес, название, сведения, место.
    link_hover: Option<(String, String, String, (f32, f32))>,
    color_window_pos: (f32, f32),
    color_hsv: (f32, f32, f32),
    table_window_pos: (f32, f32),
    table_size: (usize, usize),
    /// Перетаскиваемое окно и смещение курсора от его угла.
    float_drag: Option<(FloatKind, Option<(f32, f32)>)>,
    font_pos: (f32, f32),
    selected_edge: Option<i64>,
    card_edit: Option<CardEdit>,
    edge_edit: Option<EdgeEdit>,
    flow_report: Option<Vec<(Level, String)>>,
    modifiers: iced::keyboard::Modifiers,
    board_multi: HashSet<i64>,
    board_band: Option<(Point, Point)>,
    map_multi: HashSet<String>,
    cursor_pos: (f32, f32),
    /// Точка, где меню открыто: фиксируется при открытии, чтобы меню не следовало за курсором.
    ctx_pos: (f32, f32),
    selected: Option<i64>,
    link_mode: bool,
    link_from: Option<i64>,
    /// Все страницы и папки проекта, для дерева.
    pages: Vec<PageRow>,
    page_rows_version: Option<PageRowsVersion>,
    /// Раскрытые папки дерева.
    expanded: HashSet<i64>,
    tree_selected: Option<i64>,
    rename_target: Option<i64>,
    rename_text: String,
    /// Раздел «Мир» вместо дерева страниц.
    world_mode: bool,
    categories: Vec<Category>,
    selected_category: Option<i64>,
    objects: Vec<WorldObject>,
    selected_object: Option<i64>,
    object_name: String,
    object_short: String,
    object_desc: String,
    /// Дополнительные поля объекта в JSON; неизвестные ключи сохраняются без потерь.
    object_extra_json: text_editor::Content,
    object_typed_values: HashMap<String, String>,
    /// Картинки объектов мира (по id объекта), загруженные из проекта.
    object_images: HashMap<i64, ImageHandle>,
    project: Option<OpenProject>,
    status: String,
    /// Моменты последнего изменения для отложенного автосохранения.
    editor_dirty_since: Option<Instant>,
    editor_saved_html: Option<(PathBuf, i64, String)>,
    page_recovery_needed: bool,
    object_dirty_since: Option<Instant>,
    card_dirty_since: Option<Instant>,
    layout: DocumentLayout,
    layout_revision: u64,
    layout_instance: u64,
    layout_is_placeholder: bool,
    paragraph_layout_cache: writer_world_core::layout::ParagraphLayoutCache<manuscript_measure::ManuscriptMeasurer>,
    /// Горизонталь, которую сохраняем при движении вверх и вниз.
    goal_x: Option<f32>,
    image_handles: HashMap<String, ImageHandle>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ShutdownState {
    Running,
    Approved,
    ExitDispatched,
}

fn main_window_settings() -> iced::window::Settings {
    iced::window::Settings {
        icon: app_window_icon(),
        size: iced::Size::new(1360.0, 900.0),
        min_size: Some(iced::Size::new(1360.0, 800.0)),
        // Iced would otherwise destroy the window before sending Closed.
        exit_on_close_request: false,
        ..Default::default()
    }
}

fn app_window_icon() -> Option<iced::window::Icon> {
    iced::window::icon::from_file_data(include_bytes!("../assets/WorldWriter-Lotus.png"), None).ok()
}

impl App {
    fn new() -> (Self, Task<Message>) {
        let editor = Editor::new(Document::from_html(SAMPLE));
        let paragraph_layout_cache = writer_world_core::layout::ParagraphLayoutCache::new(measurer());
        // The welcome screen does not show the sample manuscript.
        let layout = DocumentLayout::compute(editor.document(), LayoutConfig::default(), &writer_world_core::layout::FixedMeasurer::default());
        let layout_revision = editor.document_revision();
        let layout_instance = editor.document_instance();
        let image_handles = collect_image_handles(editor.document(), None);
        let initial_settings = Settings::load();
        set_dark_mode(initial_settings.dark);
        set_accent(initial_settings.accent);
        let show_pages = initial_settings.pages_visible;
        let show_world = initial_settings.world_visible;
        let pages_w = initial_settings.pages_width.clamp(240.0, 300.0);
        // Стартовая ширина «Мира»: плитки помещаются в две колонки.
        let world_w: f32 = 480.0;
        let status = "Откройте или создайте проект".to_string();
        // Базовая раскладка PaneGrid соответствует сохранённым ширинам боковых панелей.
        // Она остаётся отдельным состоянием от fallback-компоновки для скрытых панелей.
        let available = (1600.0_f32 - 12.0).max(1.0);
        let pages_ratio = (pages_w / available).clamp(0.16, 0.22);
        let remaining = (1.0 - pages_ratio).max(0.01);
        let editor_ratio = ((1600.0 - pages_w - world_w - 12.0) / (available - pages_w).max(1.0))
            .clamp(0.68, 0.76);
        let default_pane_layout = pane_grid::Configuration::Split {
            axis: pane_grid::Axis::Vertical,
            ratio: pages_ratio,
            a: Box::new(pane_grid::Configuration::Pane(PaneKind::Pages)),
            b: Box::new(pane_grid::Configuration::Split {
                axis: pane_grid::Axis::Vertical,
                ratio: editor_ratio.min(remaining),
                a: Box::new(pane_grid::Configuration::Pane(PaneKind::Editor)),
                b: Box::new(pane_grid::Configuration::Pane(PaneKind::World)),
            }),
        };
        let pane_configuration = initial_settings.panel_layout.as_ref()
            .and_then(pane_layout_from_json)
            .unwrap_or(default_pane_layout);
        let panes = pane_grid::State::with_configuration(pane_configuration);
        let (main_window_id, open_main_window) = iced::window::open(main_window_settings());
        let world_gallery = initial_settings.world_gallery;
        (App { board_preview: None, board_cable_menu: None, choice_cable_label: None, board_author: BoardAuthor::default(), board_viewport: std::cell::Cell::new(None), board_port_anchor: None, editor, graph_view: false, graph_cards: Vec::new(), graph_edges: Vec::new(), graph_image_handles: HashMap::new(), drag: None, port_from: None, port_pointer: None, font_grid_open: false, object_window: false, object_window_pos: (360.0, 90.0), table_window: false, color_window: false, color_accent: false, dialog_task: None, project_creation: None, picked_image: None, image_project_epoch: 0, next_image_pick: 0, pending_image_pick: None, pending_paste_pick: None, font_preview: None, format_window: false, format_window_pos: (480.0, 140.0), hover_page: None, over_pages: false, drag_page: None, link_window_pos: (380.0, 160.0), hover_item: None, drag_link: None, link_hover: None, color_window_pos: (460.0, 120.0), color_hsv: (0.0, 0.8, 0.9), table_window_pos: (420.0, 140.0), table_size: (3, 3), float_drag: None, font_pos: (0.0, 0.0), selected_edge: None, card_edit: None, edge_edit: None, flow_report: None, modifiers: iced::keyboard::Modifiers::default(), board_multi: HashSet::new(), board_band: None, map_multi: HashSet::new(), cursor_pos: (0.0, 0.0), ctx_pos: (0.0, 0.0), selected: None, link_mode: false, link_from: None, layout, layout_revision, layout_instance, layout_is_placeholder: true, paragraph_layout_cache, goal_x: None, image_handles, map_view: false, map: MapData::default(), map_drag: None, map_selected: None, map_connection_selected: None, map_connection_title: String::new(), map_connection_source: String::new(), map_connection_target: String::new(), map_connection_world_object: String::new(), map_connection_color_input: String::new(), map_world_object_names: HashMap::new(), map_marker_color_input: String::new(), map_offset: (0.0, 0.0), map_link_mode: false, map_link_from: None, map_studio: MapStudio::default(), map_drawing_mode: false, map_drawing_points: Vec::new(), pending_map_stroke: None, map_rename_text: String::new(), map_image_handles: HashMap::new(), map_image_sizes: HashMap::new(), pages: Vec::new(), page_rows_version: None, expanded: HashSet::new(), tree_selected: None, rename_target: None, rename_text: String::new(), menu_open: None, settings: initial_settings, show_pages, show_world, ctx: None, board_zoom: 1.0, graph_offset: (0.0, 0.0), graph_pan_last: None, map_zoom: 1.0, link_input: String::new(), link_open: false, open_tabs: Vec::new(), active_space: None, active_map_file: None, page_search_open: false, world_search_open: false, world_category_prompt: false, world_category_name: String::new(), world_category_edit_id: None, world_object_prompt: false, world_create_object_name: String::new(), world_list_view: world_gallery, pages_w, world_w, window_w: 1360.0, window_h: 900.0, drag_split: None, panes, main_window_id: None, main_window_opening: Some(main_window_id), shutdown: ShutdownState::Running, detached_windows: HashMap::new(), detached_kinds: HashSet::new(), saved_panel_layout: None, pending_detach: None, pending_detach_queue: VecDeque::new(), detached_position_dirty_since: None, vars_open: false, dialogue_import_open: false, dialogue_import_title: String::from("Новый диалог"), dialogue_import_purpose: String::new(), dialogue_import_script: text_editor::Content::new(), browser_open: false, map_marker_search: String::new(), map_labels_visible: true, variables: Vec::new(), var_name: String::new(), var_type: String::from("boolean"), var_initial: String::new(), var_description: String::new(), var_edit_id: None, search: String::new(), object_search: String::new(), world_mode: false, categories: Vec::new(), selected_category: None, objects: Vec::new(), selected_object: None, object_name: String::new(), object_short: String::new(), object_desc: String::new(), object_extra_json: text_editor::Content::with_text("{}"), object_typed_values: HashMap::new(), object_images: HashMap::new(), project: None, status, editor_dirty_since: None, editor_saved_html: None, page_recovery_needed: false, object_dirty_since: None, card_dirty_since: None }, open_main_window.map(Message::MainWindowOpened))
    }

    /// Сохраняет только итоговое состояние панелей, а не каждый кадр перетаскивания.
    fn persist_panel_layout(&mut self) {
        self.settings.pages_visible = self.show_pages;
        self.settings.world_visible = self.show_world;
        self.settings.pages_width = self.pages_w.clamp(240.0, 300.0);
        self.settings.world_width = self.world_w.clamp(WORLD_MIN_W, 480.0);
        if self.detached_kinds.is_empty() {
            self.settings.panel_layout = pane_layout_to_json(&self.panes);
        }
        self.settings.save();
    }

    fn rebuild_panes_for_detached(&mut self) {
        if self.detached_kinds.is_empty() {
            if let Some(layout) = self.saved_panel_layout.take().or_else(|| self.settings.panel_layout.clone()) {
                if let Some(configuration) = pane_layout_from_json(&layout) {
                    self.panes = pane_grid::State::with_configuration(configuration);
                }
            }
            self.settings.panel_layout = pane_layout_to_json(&self.panes);
            self.settings.save();
            return;
        }
        if let Some(full_layout) = self.saved_panel_layout.as_ref().or(self.settings.panel_layout.as_ref()) {
            if let Some(visible_layout) = pane_layout_without(full_layout, &self.detached_kinds) {
                if let Some(configuration) = pane_layout_from_json_subset(&visible_layout) {
                    self.panes = pane_grid::State::with_configuration(configuration);
                }
            }
        }
    }

    /// Восстанавливает плавающие панели только после открытия проекта: стартовый экран
    /// остаётся чистым, как в Python-версии.
    fn queue_detached_restore_for_project(&mut self) {
        if self.project.is_none() || self.main_window_id.is_none() || !self.detached_windows.is_empty() {
            return;
        }
        let groups: Vec<Vec<PaneKind>> = if self.settings.detached_group_open {
            self.settings.detached_panels.clear();
            vec![vec![PaneKind::Pages, PaneKind::World]]
        } else {
            self.settings.detached_panels.iter().filter_map(|key| match key.as_str() {
                "pages" => Some(vec![PaneKind::Pages]),
                "world" => Some(vec![PaneKind::World]),
                _ => None,
            }).collect()
        };
        if groups.is_empty() { return; }
        if self.saved_panel_layout.is_none() {
            self.saved_panel_layout = self.settings.panel_layout.clone().or_else(|| pane_layout_to_json(&self.panes));
        }
        self.detached_kinds.clear();
        for group in &groups { self.detached_kinds.extend(group.iter().copied()); }
        self.rebuild_panes_for_detached();
        self.pending_detach_queue.extend(groups);
        if self.pending_detach.is_none() { self.pending_detach = self.pending_detach_queue.pop_front(); }
    }

    fn pages_visible(&self) -> bool {
        self.show_pages && self.window_w >= PAGES_AUTO_HIDE_W
    }

    fn world_visible(&self) -> bool {
        self.show_world && self.window_w >= WORLD_AUTO_HIDE_W
    }

    /// Фактические ширины боковых панелей (0, если панель скрыта): редактор сохраняет
    /// не меньше EDITOR_MIN_W, а «Мир» ужимается раньше, чем редактор.
    fn side_widths(&self) -> (f32, f32) {
        let pages = if self.pages_visible() { self.pages_w.clamp(240.0, 300.0) } else { 0.0 };
        let world = if self.world_visible() {
            self.world_w.clamp(WORLD_MIN_W, 480.0)
        } else {
            0.0
        };
        (pages, world)
    }

    /// Фактическая ширина панели в PaneGrid (None, если сетка не используется).
    fn pane_width(&self, kind: PaneKind) -> Option<f32> {
        fn walk(node: &pane_grid::Node, state: &pane_grid::State<PaneKind>, width: f32, kind: PaneKind) -> Option<f32> {
            match node {
                pane_grid::Node::Pane(pane) => (state.get(*pane) == Some(&kind)).then_some(width),
                pane_grid::Node::Split { axis, ratio, a, b, .. } => {
                    let (wa, wb) = if *axis == pane_grid::Axis::Vertical {
                        (width * *ratio, width * (1.0 - *ratio))
                    } else {
                        (width, width)
                    };
                    walk(a, state, wa, kind).or_else(|| walk(b, state, wb, kind))
                }
            }
        }
        if !(self.pages_visible() && self.world_visible()) {
            return None;
        }
        walk(self.panes.layout(), &self.panes, self.window_w, kind)
    }

    /// Оценка ширины текста интерфейсного шрифта.
    fn ui_text_w(label: &str, size: f32) -> f32 {
        label.chars().count() as f32 * size * 0.58
    }

    /// Минимальные размеры панелей из их содержимого: каждая надпись, кнопка и строка
    /// инструментов задаёт предел, ниже которого панель не сужается и не сплющивается.
    fn content_mins(&self) -> PaneMins {
        // Страницы: самая длинная строка дерева (отступ, иконка, текст, поля) и заголовок с кнопками.
        let mut pages = 8.0 * 2.0 + Self::ui_text_w("Страницы", FONT_UI + 1.0) + 2.0 * PANEL_BTN + 3.0 * 4.0;
        for (depth, row) in self.sidebar_rows() {
            let label_w = Self::ui_text_w(&row.title, FONT_UI) + if self.tree_selected == Some(row.id) { 14.0 } else { 0.0 };
            pages = pages.max(16.0 + 12.0 + 14.0 * depth as f32 + 17.0 + 6.0 + label_w + 12.0);
        }
        // Редактор: панель инструментов одной строкой (кнопки, списки, разделители, интервалы).
        let toolbar = 3.0 * toolbar_slots(4) + 2.0 * toolbar_slots(2) + toolbar_slots(3)
            + 8.0 * TOOL_BTN + 62.0 + 5.0 + 19.0 * 3.0 + 16.0;
        // Мир: колонка категорий (самое длинное имя) плюс минимальная колонка объектов.
        let widest_category = self.categories.iter().map(|c| Self::ui_text_w(&c.name, FONT_UI) + 46.0).fold(186.0_f32, f32::max);
        let world = (widest_category + 160.0 + 8.0).max(Self::ui_text_w("+ Категория", FONT_UI) + 20.0 + 60.0 + 16.0);
        // Карточки объектов рассчитаны под ширину «Мира» (картинки с фиксированным размером):
        // уже этой ширины панель не сужается, иначе картинки уменьшаются.
        let gallery = self.world_list_view;
        // Высоты: заголовок панели, строка кнопок и хотя бы одна карточка/строка содержимого.
        let image_h: f32 = 112.0 * 1.36;
        let world_h: f32 = if gallery { 36.0 + 24.0 + 36.0 + 8.0 + image_h + 49.0 + 16.0 } else { 36.0 + 24.0 + 36.0 + 8.0 + 90.0 + 16.0 };
        let pages_h: f32 = 36.0 + 16.0 + 40.0 + 2.0 * 28.0;
        let editor_h: f32 = 36.0 + 44.0 + 44.0 + 30.0 + 160.0;
        PaneMins {
            pages: PaneMin { w: pages.ceil(), h: pages_h.ceil() },
            editor: PaneMin { w: toolbar.ceil(), h: editor_h.ceil() },
            world: PaneMin { w: world.ceil(), h: world_h.ceil() },
        }
    }

    fn fix_pane_sizes(&mut self, width: f32) {
        let mut mins = self.content_mins();
        // На узком окне редактор уступает, чтобы боковые панели поместились.
        mins.editor.w = mins.editor.w.min((width - mins.pages.w - mins.world.w - 4.0).max(480.0));
        // Высота области панелей: окно без строки меню.
        let height = (self.window_h - MENU_BAR_H).max(1.0);
        sanitize_panes(&mut self.panes, width, height, mins);
    }

    /// Ширина области редактора (ширина холста листа).
    fn editor_width(&self) -> f32 {
        let (pages, world) = self.side_widths();
        let gutter = |w: f32| if w > 0.0 { 6.0 } else { 0.0 };
        (self.window_w - pages - gutter(pages) - world - gutter(world)).max(EDITOR_MIN_W)
    }

    fn page_format(&self) -> usize {
        self.project.as_ref()
            .and_then(|p| p.db.get_project_setting("page_format").ok().flatten())
            .and_then(|v| v.as_u64())
            .map_or(0, |v| (v as usize).min(PAGE_FORMATS.len() - 1))
    }

    fn layout_config(&self) -> LayoutConfig {
        let (_, page_width, page_height, margin) = PAGE_FORMATS[self.page_format()];
        LayoutConfig { page_width, page_height, margin, ..LayoutConfig::default() }
    }

    fn relayout(&mut self) {
        let revision = self.editor.document_revision();
        let instance = self.editor.document_instance();
        let config = self.layout_config();
        if self.layout_instance != instance || self.layout_revision != revision || self.layout.config != config
            || (self.layout_is_placeholder && self.project.is_some())
        {
            if self.layout_instance != instance {
                self.paragraph_layout_cache.clear();
                self.layout_instance = instance;
            }
            self.layout = self.paragraph_layout_cache.compute(self.editor.document(), config);
            self.layout_revision = revision;
            self.layout_is_placeholder = false;
        }
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        // Once the successful flush is approved, no queued input or second close
        // event may mutate the saved state or schedule a second exit.
        if self.shutdown == ShutdownState::ExitDispatched {
            return Task::none();
        }
        let task = if self.shutdown == ShutdownState::Running {
            self.update_message(message)
        } else {
            Task::none()
        };
        if self.shutdown == ShutdownState::Approved {
            self.shutdown = ShutdownState::ExitDispatched;
            self.dialog_task = None;
            return iced::exit();
        }
        match self.dialog_task.take() {
            Some(dialog) => Task::batch([task, dialog]),
            None => task,
        }
    }

    fn editor_pick_context(&self) -> Option<EditorPickContext> {
        let project = self.project.as_ref()?;
        let ordinary_page: bool = project.db.connection().query_row(
            "SELECT EXISTS(SELECT 1 FROM pages WHERE id = ?1 AND node_type = 'page' AND substr(content, 1, 3) <> 'ww:')",
            [project.page_id], |row| row.get(0),
        ).ok()?;
        if self.active_tab() != TabKind::Editor || !ordinary_page { return None; }
        Some(EditorPickContext {
            project_epoch: self.image_project_epoch, path: project.db.path().to_path_buf(),
            page_id: project.page_id, instance: self.editor.document_instance(),
            revision: self.editor.document_revision(), cursor: self.editor.visual_cursor(),
            cell: self.editor.visual_cell(), selection: self.editor.selection_range(),
        })
    }

    fn begin_paste_request(&mut self) -> Option<u64> {
        let origin = self.editor_pick_context()?;
        self.next_image_pick = self.next_image_pick.wrapping_add(1);
        let id = self.next_image_pick;
        self.pending_paste_pick = Some((id, origin));
        Some(id)
    }

    fn clipboard_read_task(&mut self) -> Task<Message> {
        let Some(id) = self.begin_paste_request() else {
            self.status = "Вставка отменена: текстовая страница недоступна".into();
            return Task::none();
        };
        iced::clipboard::read().map(move |text| Message::EditorPasteText(id, text))
    }

    fn finish_paste(&mut self, id: u64, content: Option<String>) {
        if self.pending_paste_pick.as_ref().map(|p| p.0) != Some(id) {
            if self.pending_paste_pick.is_none() && content.as_ref().is_some_and(|text| !text.is_empty()) {
                self.status = "Вставка отменена: прежний запрос больше не относится к открытому документу".into();
            }
            return;
        }
        let Some((_, origin)) = self.pending_paste_pick.take() else { return; };
        let Some(content) = content.filter(|text| !text.is_empty()) else { return; };
        if self.editor_pick_context() != Some(origin) {
            self.status = "Вставка отменена: документ или положение курсора изменилось".into();
            return;
        }
        self.editor.insert_text(&content);
    }

    fn image_pick_context(&self, retry: &Message) -> Option<ImagePickContext> {
        let project = self.project.as_ref()?;
        let target = match retry {
            Message::Tool(Tool::Image) | Message::CtxAction(CtxAction::ImageReplace, _) => {
                let replacing = if matches!(retry, Message::CtxAction(CtxAction::ImageReplace, _)) {
                    Some(self.editor.image_before_cursor()?.0)
                } else { None };
                ImagePickTarget::Page { editor: self.editor_pick_context()?, replacing }
            }
            Message::MapChooseBackground | Message::MapChooseMarkerImage => {
                if self.map_studio.read_error.is_some() || self.pending_map_stroke.is_some() || self.map_drag.is_some() { return None; }
                let suffix = project.db.map_suffix();
                if let Some(id) = self.active_map_file {
                    let page = project.db.get_page(id).ok()??;
                    if page.node_type != "page" || page.content != format!("{MAP_MARK}{suffix}") { return None; }
                } else if !suffix.is_empty() { return None; }
                let marker = if matches!(retry, Message::MapChooseMarkerImage) {
                    let id = self.map_selected.as_ref()?;
                    self.map.marker(id)?;
                    Some(id.clone())
                } else { None };
                let source = if let Some(id) = &marker {
                    self.map.marker(id)?.image_path.clone()
                } else { self.map.background_asset.clone() };
                // The exact persistent image target must still exist. Blank lazy maps have
                // no stored workspace yet; retired legacy data must not be revived.
                if !self.map_studio.needs_file {
                    let key = format!("{}{}", writer_world_core::map_model::SETTING_KEY, suffix);
                    let raw = project.db.get_project_setting(&key).ok()?;
                    if !map_workspace::readable(raw.as_ref()) { return None; }
                    let stored = MapData::from_value(raw);
                    let persisted = if let Some(id) = &marker {
                        stored.marker(id)?.image_path.clone()
                    } else { stored.background_asset };
                    if persisted != source { return None; }
                }
                ImagePickTarget::Map { file: self.active_map_file, suffix: Some(suffix),
                    creating: self.map_studio.needs_file, marker, source }
            }
            Message::WorldAction(WorldAction::PickImage) => {
                let id = self.selected_object?;
                let object = project.db.get_world_object(id).ok()??;
                ImagePickTarget::Object { id, image_path: object.image_path }
            }
            _ => return None,
        };
        Some(ImagePickContext { project_epoch: self.image_project_epoch, tab: self.active_tab(), target })
    }

    fn begin_image_pick(&mut self, retry: &Message) -> Option<u64> {
        let origin = self.image_pick_context(retry)?;
        self.next_image_pick = self.next_image_pick.wrapping_add(1);
        let id = self.next_image_pick;
        self.pending_image_pick = Some((id, origin));
        Some(id)
    }

    fn reset_project_image_pick(&mut self) {
        self.image_project_epoch = self.image_project_epoch.wrapping_add(1);
        self.pending_image_pick = None;
        self.pending_paste_pick = None;
    }

    fn finish_image_pick(&mut self, id: u64, retry: Message, path: Option<PathBuf>) -> Task<Message> {
        if !matches!(self.pending_image_pick.as_ref(), Some((pending, _)) if *pending == id) {
            if self.pending_image_pick.is_none() && path.is_some() {
                self.status = "Изображение не добавлено: прежний запрос больше не относится к открытому проекту".into();
            }
            return Task::none();
        }
        let Some((_, origin)) = self.pending_image_pick.take() else { return Task::none(); };
        let Some(path) = path else { return Task::none(); };
        if self.image_pick_context(&retry) != Some(origin) {
            self.status = "Изображение не добавлено: цель выбора изменилась.".into();
            return Task::none();
        }
        self.picked_image = Some(path);
        let task = self.update_message(retry);
        self.picked_image = None;
        task
    }

    /// Выбор картинки в отдельном потоке: синхронный проводник вешал окно.
    /// Первый вызов открывает диалог, после выбора `retry` повторяется и получает путь.
    fn ask_image(&mut self, retry: Message) -> Option<PathBuf> {
        if let Some(path) = self.picked_image.take() {
            return Some(path);
        }
        let Some(request) = self.begin_image_pick(&retry) else {
            self.status = "Изображение не добавлено: цель выбора недоступна".into();
            return None;
        };
        let dialog = rfd::AsyncFileDialog::new()
            .add_filter("Изображения", &["png", "jpg", "jpeg", "bmp", "gif", "webp"])
            .pick_file();
        self.dialog_task = Some(Task::perform(dialog, move |file| {
            Message::ImagePicked(request, Box::new(retry.clone()), file.map(|f| f.path().to_path_buf()))
        }));
        None
    }

    fn update_message(&mut self, message: Message) -> Task<Message> {
        let message = match message {
            Message::ImagePicked(id, retry, path) => return self.finish_image_pick(id, *retry, path),
            other => other,
        };
        if self.board_preview.is_some() && self.active_tab() == TabKind::Board && board_workspace::is_edit(&message) {
            self.status = "В режиме прохождения доска доступна только для чтения".into();
            return Task::none();
        }
        if self.graph_view && board_journey::leaves_inline_edit(&message) && !self.persist_board_quick() {
            return Task::none();
        }
        if self.map_studio.renaming.is_some() && map_workspace::leaves_name_edit(&message)
            && !self.finish_marker_rename(true)
        {
            return Task::none();
        }
        let editor_before = (self.editor.document_instance(), self.editor.document_revision());
        let page_context_before = self.project.as_ref().map(|p| (p.db.path().to_path_buf(), p.page_id));
        let track_object = matches!(&message, Message::ObjectNameInput(_) | Message::ObjectShortInput(_) | Message::ObjectDescInput(_) | Message::ObjectExtraEdit(_) | Message::ObjectTypedFieldInput { .. });
        let object_context_before = track_object.then(|| (self.project.as_ref().map(|p| p.db.path().to_path_buf()), self.selected_object));
        let object_values_before = track_object.then(|| (self.object_name.clone(), self.object_short.clone(), self.object_desc.clone()));
        let track_card = matches!(&message, Message::CardEditTitle(_) | Message::CardEditAction(_) | Message::BoardChoiceLines(_) |
            Message::CardFieldInput { .. } | Message::CustomFieldAdd | Message::CustomFieldLabel { .. } |
            Message::CustomFieldValue { .. } | Message::CustomFieldRemove(_));
        let card_before = track_card.then(|| self.card_edit_fingerprint()).flatten();
        // Всплывающие меню закрываются при выборе пункта, который сам их не закрывает.
        if matches!(&message, Message::TreeAction(_) | Message::WorldAction(_)) {
            self.ctx = None;
        }
        if matches!(&message, Message::PopOutPane(_) | Message::CreateDetachedTabGroup | Message::SetToolPosition(_)) {
            self.menu_open = None;
        }
        let mut clip_task: Task<Message> = Task::none();
        match message {
            Message::Click { page, x, y } => {
                self.rename_target = None;
                let cell = self.layout.visual_cell_at(self.editor.document(), &measurer(), page, x, y);
                if let Some(cell) = cell {
                    self.editor.enter_visual_cell(cell);
                } else if let Some(caret) = self.layout.visual_position_at(self.editor.document(), &measurer(), page, x, y) {
                    self.editor.set_visual_cursor(caret, false);
                }
                self.goal_x = None;
            }
            Message::Key(window_id, key, modifiers, text) => {
                // «Добавить и связать» is a separate overlay, not a CtxMenu.
                // Keep keyboard shortcuts from acting on the selected source beneath it.
                if self.main_window_id == Some(window_id) && self.active_tab() == TabKind::Board
                    && self.board_cable_menu.is_some()
                {
                    if key == Key::Named(Named::Escape) {
                        self.cancel_board_link();
                        self.status = "Создание связи отменено".into();
                    }
                    return Task::none();
                }
                if self.rename_target.is_some() {
                    if key == Key::Named(Named::Escape) { self.rename_target = None; }
                } else if self.main_window_id == Some(window_id) {
                    let map_search = self.map_view && (modifiers.command() || modifiers.control()) && !modifiers.alt()
                        && matches!(&key, Key::Character(c) if c.eq_ignore_ascii_case("f"));
                    if self.graph_view && self.quick_edit_open() && key == Key::Named(Named::Tab)
                        && !modifiers.command() && !modifiers.control() && !modifiers.alt()
                    {
                        return board_journey::quick_tab(modifiers.shift());
                    }
                    let opening_search = self.project.is_some() && !self.page_search_open
                        && (modifiers.command() || modifiers.control()) && !modifiers.alt()
                        && matches!(&key, Key::Character(c) if c.eq_ignore_ascii_case("f"));
                    match self.clipboard_shortcut(&key, &modifiers) {
                        Some(task) => clip_task = task,
                        None => self.on_key(key, modifiers, text),
                    }
                    if map_search && self.browser_open { clip_task = text_input::focus(text_input::Id::new("map-search")); }
                    if opening_search && self.page_search_open && !self.map_view {
                        self.show_pages = true;
                        clip_task = text_input::focus(text_input::Id::new("page-search"));
                    }
                }
            }
            Message::Tool(tool) => self.apply_tool(tool),
            Message::NewProjectPath(path) => self.new_project_path_picked(path),
            Message::NewProjectPrepared(result) => self.new_project_prepared(result),
            Message::GraphPress { id, dx, dy } => self.graph_press(id, dx, dy),
            Message::GraphMove { x, y } => self.drag_move(x, y),
            Message::GraphCableLeave => { self.port_pointer = None; }
            Message::GraphCableSpawn(kind) => {
                if let Some(menu)=self.board_cable_menu {
                    clip_task=if let Some(label)=self.choice_cable_label.clone() { self.create_named_choice_with_drop(menu,kind,&label) }
                      else { self.create_story_step_with_drop(Some(menu.from),kind,Some(menu)) };
                }
            }
            Message::GraphCableCancel => {
                self.cancel_board_link();
                self.status="Создание связи отменено".into();
            }
            Message::GraphRelease => {
                self.choice_cable_label=None;
                if self.port_from.is_some() { self.status = "Перетаскивание отменено".into(); }
                self.port_from = None;
                self.board_port_anchor = None;
                self.port_pointer = None;
                self.board_band = None;
                self.drag_release();
            }
            Message::GraphPanStart { x, y } => self.graph_pan_last = Some((x, y)),
            Message::GraphPanMove { x, y } => {
                if let Some((last_x, last_y)) = self.graph_pan_last {
                    self.graph_offset.0 += x - last_x;
                    self.graph_offset.1 += y - last_y;
                    self.graph_pan_last = Some((x, y));
                }
            }
            Message::GraphPanEnd => self.graph_pan_last = None,
            Message::GraphZoomAt { x, y, factor } => {
                let point = Point::new(x, y);
                let (zoom, offset) = graph_zoom_at(self.board_zoom, self.graph_offset, point, factor);
                self.board_zoom = zoom;
                self.graph_offset = offset;
            }
            Message::BoardFit => self.fit_board(),
            Message::BoardMore => self.board_author.more = !self.board_author.more,
            Message::BoardQuickAdd { from, kind } => clip_task = self.create_story_step(from, kind),
            Message::BoardQuickSelect(id) => {
                if self.persist_board_quick() { self.select_story_card(id, true); }
            }
            Message::BoardQuickRename(id) => clip_task = self.edit_story_title(id),
            Message::BoardQuickEditAnswer(id) => clip_task = self.edit_story_answer(id),
            Message::BoardQuickTitle(value) => self.change_quick_title(value),
            Message::BoardQuickTitleDone => clip_task = self.finish_story_title(),
            Message::BoardAddOption(id) => { self.ctx=None; clip_task=self.start_board_option(id,None); }
            Message::BoardEditOption(id,label) => { self.ctx=None; clip_task=self.start_board_option(id,Some(label)); }
            Message::BoardQuickAnswer(value) => self.change_quick_answer(value),
            Message::BoardQuickSave => { let _ = self.persist_board_quick(); }
            Message::BoardQuickCancel => self.cancel_board_quick(),
            Message::BoardPlayOpen => self.open_board_preview(),
            Message::BoardPlayStart(id) => self.start_board_preview(id),
            Message::BoardPlayChoice(id) => self.board_preview_step(id),
            Message::BoardPlayBack => self.board_preview_back(),
            Message::BoardPlayRestart => self.board_preview_restart(),
            Message::BoardPlayExit => { self.board_preview = None; self.status = "Редактирование доски".into(); }
            Message::BoardChoiceLines(action) => {
                if let Some(lines) = self.card_edit.as_mut().and_then(|edit| edit.choice_lines.as_mut()) { lines.perform(action); }
            }
            Message::GraphTerminalPort(id) => {
                self.select_story_card(id,false);
                self.status = "Вход финала · сюда можно подвести связь".into();
            }
            Message::BoardNoteEdit(id) => {
                if self.graph_cards.iter().any(|c|c.id==id && c.card_type=="note") {
                    clip_task=self.run_board_inline_action(id,BoardInlineAction::OpenSceneText);
                }
            }
            Message::BoardCardAction { id,action } => {
                if self.persist_board_quick() { clip_task=self.run_board_inline_action(id,action); }
            }
            Message::BoardChoicePortPress { id,label } => {
                if !self.persist_board_quick() { return Task::none(); }
                self.select_story_card(id,false);
                self.port_from=Some(id);
                self.board_port_anchor=Some(board_cards::CHOICE_ROW_ANCHOR);
                self.port_pointer=None;
                self.choice_cable_label=Some(label.clone());
                self.status=format!("Ответ «{label}»: подведите связь к следующей карточке");
            }
            Message::GraphPortPress { id, anchor } => {
                self.choice_cable_label=None;
                self.board_port_anchor = Some(anchor);
                self.selected_edge = None;
                self.board_multi.clear();
                self.board_multi.insert(id);
                self.selected = Some(id);
                self.port_from = Some(id);
                self.port_pointer = None;
                self.status = "Перетащите на другую карточку, чтобы связать".to_string();
            }
            Message::GraphDrop { x, y } => self.graph_drop(x, y),
            Message::GraphBandStart { x, y } => {
                self.board_band = Some((Point::new(x, y), Point::new(x, y)));
                if !self.modifiers.control() {
                    self.board_multi.clear();
                    self.selected = None;
                }
                self.selected_edge = None;
            }
            Message::ModifiersChanged(window_id, modifiers) => {
                if self.main_window_id == Some(window_id) { self.modifiers = modifiers; }
            }
            Message::PointerMoved { window_id, x, y } => {
                if self.main_window_id != Some(window_id) { return Task::none(); }
                self.cursor_pos = (x, y);
                let _ = self.update(Message::SplitMove(x));
            }
            Message::DragSelect { page, x, y } => {
                if !self.editor.in_cell() {
                    if let Some(caret) = self.layout.visual_position_at(self.editor.document(), &measurer(), page, x, y) {
                        self.editor.set_visual_cursor(caret, true);
                    }
                }
            }
            Message::EdgePress { id } => {
                self.select_board_edge(id);
                self.status = "Связь выбрана: «Удалить связь» или Delete".to_string();
            }
            Message::DeleteSelectedEdge => self.delete_selected_edge(),
            Message::OpenCardEdit => self.open_card_edit(),
            Message::CardEditTitle(value) => {
                if let Some(edit) = self.card_edit.as_mut() {
                    edit.title = value;
                }
            }
            Message::CardEditAction(action) => {
                if let Some(edit) = self.card_edit.as_mut() {
                    edit.content.perform(action);
                }
            }
            Message::CardEditSave => self.save_card_edit(),
            Message::CardEditCancel => { let _ = self.persist_card_edit(true); },
            Message::BoardSetCardType { id, key } => self.set_card_type(id, &key),
            Message::BoardSetEdgeType { id, kind } => self.set_edge_type(id, &kind),
            Message::BoardSetEdgeAnchors { id, source, target } => self.set_edge_anchors(id, &source, &target),
            Message::BoardEdgeLabelOpen(id) => {
                self.ctx = None;
                let label = self.graph_edges.iter().find(|e| e.id == id).map(|e| e.label.clone()).unwrap_or_default();
                self.edge_edit = Some(EdgeEdit { id, label });
            }
            Message::EdgeLabelInput(value) => {
                if let Some(edit) = self.edge_edit.as_mut() {
                    edit.label = value;
                }
            }
            Message::EdgeLabelSave => self.save_edge_label(),
            Message::EdgeLabelCancel => self.edge_edit = None,
            Message::BoardAddCard(key) => self.add_card_of_type(&key),
            Message::Noop => {}
            Message::AutosaveTick(now) => {
                if self.project.is_some() {
                    self.fix_pane_sizes(self.window_w);
                }
                self.run_autosave(now)
            }
            Message::FlowReportClose => self.flow_report = None,
            Message::CardFieldInput { index, value } => {
                if let Some(field) = self.card_edit.as_mut().and_then(|edit| edit.fields.get_mut(index)) {
                    field.2 = value;
                }
            }
            Message::CustomFieldAdd => {
                if let Some(edit) = self.card_edit.as_mut() {
                    edit.custom.push((String::new(), String::new()));
                }
            }
            Message::CustomFieldLabel { index, value } => {
                if let Some(field) = self.card_edit.as_mut().and_then(|edit| edit.custom.get_mut(index)) {
                    field.0 = value;
                }
            }
            Message::CustomFieldValue { index, value } => {
                if let Some(field) = self.card_edit.as_mut().and_then(|edit| edit.custom.get_mut(index)) {
                    field.1 = value;
                }
            }
            Message::CustomFieldRemove(index) => {
                if let Some(edit) = self.card_edit.as_mut() {
                    if index < edit.custom.len() {
                        edit.custom.remove(index);
                    }
                }
            }
            Message::MapPress { id, dx, dy } => self.map_press(id, dx, dy),
            Message::MapContextSelect(id) => { self.ctx = None; self.map_context_select(id); }
            Message::MapContextSelectConnection(id) => { self.ctx = None; self.map_context_select_connection(id); }
            Message::MapContextStartLink(id) => {
                self.ctx = None;
                self.map_context_select(id.clone());
                self.start_map_route(Some(id));
            }
            Message::MapContextSelectAndImage(id) => {
                self.ctx = None;
                self.map_context_select(id);
                self.choose_selected_marker_image();
            }
            Message::MapContextSelectAndClearImage(id) => {
                self.ctx = None;
                self.map_context_select(id);
                self.clear_selected_marker_image();
            }
            Message::MapContextSetKind { id, kind } => {
                self.ctx = None;
                self.map_context_select(id);
                self.set_selected_marker_kind(&kind);
            }
            Message::MapContextDeleteMarker(id) => {
                self.ctx = None;
                self.propose_map_removal(MapRemoval::Markers(vec![id]));
            }
            Message::MapContextDeleteConnection(id) => {
                self.ctx = None;
                self.propose_map_removal(MapRemoval::Route(id));
            }
            Message::MapContextUnlinkWorldObject(id) => {
                self.ctx = None;
                self.map_context_select_connection(id);
                self.set_map_connection_world_object("Без привязки");
            }
            Message::MapConnectionTitleInput(value) => self.map_connection_title = value,
            Message::MapConnectionSource(value) => self.set_map_connection_endpoint(true, &value),
            Message::MapConnectionTarget(value) => self.set_map_connection_endpoint(false, &value),
            Message::MapConnectionWorldObject(value) => self.set_map_connection_world_object(&value),
            Message::MapConnectionRename => self.rename_selected_map_connection(),
            Message::MapConnectionColorInput(value) => self.map_connection_color_input = value,
            Message::MapConnectionColorApply => self.apply_selected_map_connection_color(),
            Message::MapConnectionColorPreset(color) => { self.map_connection_color_input = color; self.apply_selected_map_connection_color(); },
            Message::MapConnectionColorReset => self.reset_selected_map_connection_color(),
            Message::MapConnectionDelete => { if let Some(id) = self.map_connection_selected.clone() { self.propose_map_removal(MapRemoval::Route(id)); } },
            Message::MapOpenWorldObject(id) => { self.ctx = None; self.open_world_object_from_map(id); },
            Message::MapContextAt { menu, screen } => {
                self.ctx_pos = (screen.x, screen.y);
                self.rename_target = None;
                match &menu {
                    CtxMenu::MapMarker(id) => self.map_context_select_with_group(id.clone(), true),
                    CtxMenu::MapConnection(id) => self.map_context_select_connection(id.clone()),
                    _ => {}
                }
                self.ctx = Some(menu);
            }
            Message::MapAddMarkerAt { x, y } => {
                self.ctx = None;
                if let Some(id) = self.add_marker_at(x, y) {
                    clip_task = self.begin_marker_rename(id);
                }
            },
            Message::MapClusterPress { ids } => self.map_cluster_press(ids),
            Message::MapDeleteGroup(ids) => {
                self.ctx = None;
                self.propose_map_removal(MapRemoval::Markers(ids));
            }
            Message::MapMove { x, y } => self.map_move(x, y),
            Message::MapRelease => self.map_release(),
            Message::MapPan { dx, dy } => { self.map_offset = map_pan_offset(self.map_offset, (dx, dy)); },
            Message::MapZoomAt { x, y, factor } => {
                let (zoom, offset) = map_zoom_at(self.map_zoom, self.map_offset, (x, y), factor);
                self.map_zoom = zoom; self.map_offset = offset;
            },
            Message::MapFoldInspector => { self.map_studio.folded = !self.map_studio.folded; if self.map_studio.folded { self.browser_open = false; } },
            Message::MapToggleDetails => self.map_studio.details = !self.map_studio.details,
            Message::MapReload => self.load_map(),
            Message::MapTrySave => {
                if self.finish_pending_map_work() { self.finish_marker_rename(false); }
            },
            Message::MapDiscardStroke => self.propose_map_removal(MapRemoval::PendingStroke),
            Message::MapRemovalConfirm => self.apply_map_removal(),
            Message::MapFitAll => { self.ctx = None; self.fit_map_content(); },
            Message::MapDrawStart { x, y } => {
                if self.map_view && self.map_drawing_mode && self.map_mutation_allowed() && x.is_finite() && y.is_finite() {
                    self.map_drawing_points.clear(); self.map_drawing_points.push((x,y));
                }
            },
            Message::MapDrawMove { x, y } => {
                if self.map_view && self.map_drawing_mode && self.pending_map_stroke.is_none() && x.is_finite() && y.is_finite() {
                    if let Some((px, py)) = self.map_drawing_points.last().copied() {
                    let dx = x - px; let dy = y - py;
                    if dx * dx + dy * dy >= 1.0 { self.map_drawing_points.push((x, y)); }
                    }
                }
            },
            Message::MapDrawFinish => {
                if self.map_view && self.map_drawing_mode && self.pending_map_stroke.is_none() { self.finish_map_drawing(); }
            },
            Message::MapBeginRename(id) => {
                self.ctx = None;
                if self.map_selected.as_deref() != Some(&id) { self.map_context_select(id.clone()); }
                clip_task = self.begin_marker_rename(id);
            },
            Message::MapRenameInput { id, value } => self.update_marker_name(&id, value),
            Message::MapFinishRename { id, blur } => {
                if self.map_studio.renaming.as_deref() == Some(&id) { self.finish_marker_rename(blur); }
            },
            Message::MapMarkerColorInput(value) => self.map_marker_color_input = value,
            Message::MapMarkerColorApply => self.apply_selected_marker_color(),
            Message::MapMarkerColorPreset(color) => { self.map_marker_color_input = color; self.apply_selected_marker_color(); },
            Message::MapMarkerColorReset => self.reset_selected_marker_color(),
            Message::MapSetKind(kind) => self.set_selected_marker_kind(&kind),
            Message::MapChooseBackground => self.choose_map_background(),
            Message::MapClearBackground => self.propose_map_removal(MapRemoval::Background),
            Message::MapChooseMarkerImage => self.choose_selected_marker_image(),
            Message::MapClearMarkerImage => self.clear_selected_marker_image(),
            Message::SelectPage(id) => self.select_page(id),
            Message::TreeSelect(id) => {
                self.rename_target = None;
                self.tree_select(id);
            }
            Message::TreeAction(action) => self.tree_action(action),
            Message::RenameInput(value) => self.rename_text = value,
            Message::RenameCancel => self.rename_target = None,
            Message::ToggleWorld => self.toggle_world(),
            Message::CategorySelect(id) => self.select_category(id),
            Message::ObjectSelect(id) => {
                self.select_object(id);
                self.object_window = self.selected_object == Some(id);
            }
            Message::ObjectWindowClose => {
                if self.object_dirty_since.is_none() || self.save_world_object_now(true) {
                    self.object_window = false;
                }
            }
            Message::TableWindowClose => self.table_window = false,
            Message::TableSize(rows, cols) => self.table_size = (rows.clamp(1, 30), cols.clamp(1, 20)),
            Message::TableInsert(rows, cols) => {
                self.editor.insert_table(rows, cols);
                self.table_window = false;
            }
            Message::FloatGrab(kind) => self.float_drag = Some((kind, None)),
            Message::FloatDrop => self.float_drag = None,
            Message::FloatMove(point) => {
                if let Some((kind, grab)) = self.float_drag {
                    let max = ((self.window_w - 80.0).max(0.0), (self.window_h - 40.0).max(0.0));
                    let pos = match kind {
                        FloatKind::Object => &mut self.object_window_pos,
                        FloatKind::Table => &mut self.table_window_pos,
                        FloatKind::Color => &mut self.color_window_pos,
                        FloatKind::Link => &mut self.link_window_pos,
                        FloatKind::Format => &mut self.format_window_pos,
                    };
                    let (dx, dy) = grab.unwrap_or((point.x - pos.0, point.y - pos.1));
                    *pos = ((point.x - dx).clamp(0.0, max.0), (point.y - dy).clamp(0.0, max.1));
                    self.float_drag = Some((kind, Some((dx, dy))));
                }
            }
            Message::WorldAction(action) => self.world_action(action),
            Message::ObjectNameInput(value) => self.object_name = value,
            Message::ObjectShortInput(value) => self.object_short = value,
            Message::ObjectDescInput(value) => self.object_desc = value,
            Message::ObjectExtraEdit(action) => {
                self.object_extra_json.perform(action);
                let raw = self.object_extra_json.text();
                if let Ok(value) = serde_json::from_str::<Value>(&raw) {
                    if value.is_object() {
                        let category = self.categories.iter().find(|c| Some(c.id) == self.selected_category).map(|c| c.name.as_str()).unwrap_or("");
                        for (key, _) in world_typed_field_schema(category) { self.object_typed_values.insert((*key).to_string(), world_extra_field_value(&raw, key)); }
                    }
                }
                self.object_dirty_since = Some(Instant::now());
            },
            Message::ObjectTypedFieldInput { key, value } => {
                match update_world_extra_field(&self.object_extra_json.text(), &key, &value) {
                    Ok(updated) => { self.object_typed_values.insert(key, value); self.object_extra_json = text_editor::Content::with_text(&updated); self.object_dirty_since = Some(Instant::now()); },
                    Err(error) => self.status = error,
                }
            },
            Message::ToggleMenu(menu) => {
                self.menu_open = if self.menu_open == Some(menu) { None } else { Some(menu) };
            }
            Message::MenuItem(tool) => {
                self.menu_open = None;
                self.apply_tool(tool);
            }
            Message::Tab(kind) => self.show_tab(kind),
            Message::SearchInput(value) => self.search = value,
            Message::StylePicked(name) => {
                let level = match name.as_str() {
                    "Заголовок 1" => Some(1),
                    "Заголовок 2" => Some(2),
                    "Заголовок 3" => Some(3),
                    "Заголовок 4" => Some(4),
                    _ => None,
                };
                self.editor.set_heading(level);
            }
            Message::FontPicked(name) => self.editor.set_font_family(Some(name.as_str())),
            Message::ToggleFontGrid => {
                self.font_grid_open = !self.font_grid_open;
                // Меню открывается прямо под кнопкой шрифта, где был клик.
                self.font_pos = (self.cursor_pos.0 - 12.0, self.cursor_pos.1 + 14.0);
            }
            Message::CloseFontGrid => self.font_grid_open = false,
            Message::FontGridPicked(name) => {
                self.font_preview = None;
                self.font_grid_open = false;
                self.editor.set_font_family(Some(name.as_str()));
            }
            Message::SizePicked(value) => {
                if let Ok(size) = value.parse::<f32>() {
                    self.editor.set_font_size(size);
                }
            }
            Message::AlignPicked(name) => {
                let align = match name.as_str() {
                    "По центру" => Align::Center,
                    "Справа" => Align::Right,
                    "По ширине" => Align::Justify,
                    _ => Align::Left,
                };
                self.editor.set_alignment(align);
            }
            Message::ListPicked(name) => {
                let kind = LIST_CHOICES
                    .iter()
                    .find(|(label, _)| *label == name.as_str())
                    .and_then(|(_, value)| *value);
                self.editor.set_list(kind);
            }
            Message::LinkInput(value) => self.link_input = value,
            m @ (Message::CtxOpen(_) | Message::BoardContextAt { .. }) => {
                let (menu, position) = match m {
                    Message::CtxOpen(menu) => (menu, self.cursor_pos),
                    Message::BoardContextAt { menu, screen } => (menu, (screen.x, screen.y)),
                    _ => unreachable!(),
                };
                self.ctx_pos = position;
                self.rename_target = None;
                match &menu {
                    CtxMenu::Page(id) => self.tree_selected = Some(*id),
                    CtxMenu::Object(id) => self.select_object(*id),
                    CtxMenu::Category(id) => self.select_category(*id),
                    CtxMenu::BoardCard(id) => {
                        self.selected_edge = None;
                        // A context click within an explicit group keeps that group.
                        // A click outside moves the selection to the visible target.
                        if !self.board_multi.contains(id) {
                            self.board_multi.clear();
                            self.board_multi.insert(*id);
                        }
                        self.selected = Some(*id);
                    }
                    CtxMenu::BoardEdge(id) => self.select_board_edge(*id),
                    CtxMenu::BoardEmpty => {}
                    CtxMenu::Editor | CtxMenu::MapEmpty { .. } | CtxMenu::MapCluster(_) | CtxMenu::WorldEmpty => {}
                    CtxMenu::PagesEmpty => self.tree_selected = None,
                    CtxMenu::MapMarker(id) => { self.map_context_select(id.clone()); }
                    CtxMenu::MapConnection(id) => { self.map_context_select_connection(id.clone()); }
                }
                self.ctx = Some(menu);
            }
            Message::CtxAction(action, id) => {
                self.ctx_action(action, id);
                if matches!(action, CtxAction::Rename) && self.rename_target == Some(id) {
                    clip_task = text_input::focus(text_input::Id::new("rename-page"));
                }
            }
            Message::CtxClose => self.ctx = None,
            Message::MenuHover(menu) => {
                if self.menu_open.is_some() {
                    self.menu_open = Some(menu);
                }
            }
            Message::MenuClose => self.menu_open = None,
            Message::EditorSelectAll => {
                self.ctx = None;
                self.editor.select_all();
            }
            Message::EditorCopy => {
                self.ctx = None;
                let selected = self.editor.selected_text();
                if !selected.is_empty() {
                    clip_task = iced::clipboard::write(selected);
                }
            }
            Message::EditorCut => {
                self.ctx = None;
                let selected = self.editor.selected_text();
                if !selected.is_empty() {
                    clip_task = iced::clipboard::write(selected);
                    self.editor.delete_selection();
                }
            }
            Message::EditorPaste => {
                self.ctx = None;
                clip_task = self.clipboard_read_task();
            }
            Message::EditorPasteText(id, content) => self.finish_paste(id, content),
            Message::RecoverDeletedPage => self.recover_deleted_page(),
            Message::EditorMenu => {
                self.ctx_pos = self.cursor_pos;
                self.ctx = Some(CtxMenu::Editor);
            }
            Message::ToggleWorldSearch => {
                self.world_search_open = !self.world_search_open;
                if !self.world_search_open {
                    // As in Python WorldPanel, hiding search resets the filter.
                    self.object_search.clear();
                }
            }
            Message::WorldCategoryNameInput(value) => self.world_category_name = value,
            Message::WorldObjectNameInput(value) => self.world_create_object_name = value,
            Message::WorldCreateCategory => self.create_world_category_from_prompt(),
            Message::WorldCreateObject => self.create_world_object_from_prompt(),
            Message::WorldCategoryRenameSave => self.rename_world_category_from_prompt(),
            Message::WorldCreateCancel => {
                self.world_category_prompt = false;
                self.world_object_prompt = false;
                self.world_category_name.clear();
                self.world_category_edit_id = None;
                self.world_create_object_name.clear();
            }
            Message::AccentPicked(value) => {
                self.settings.accent = value;
                set_accent(value);
                self.settings.save();
            }
            Message::SetWorldView(list) => {
                self.world_list_view = list;
                self.settings.world_gallery = list;
                self.settings.save();
            }
            Message::SetToolPosition(position) => {
                if matches!(position.as_str(), "top" | "bottom") {
                    self.settings.tools_position = position;
                    self.settings.save();
                    self.status = if self.settings.tools_position == "bottom" {
                        "Панель инструментов перемещена вниз".to_string()
                    } else {
                        "Панель инструментов перемещена вверх".to_string()
                    };
                }
            }
            Message::MainWindowOpened(id) => {
                if self.main_window_opening != Some(id) { return Task::none(); }
                self.main_window_opening = None;
                self.main_window_id = Some(id);
                set_world_width(&mut self.panes, self.window_w, self.world_w);
                self.fix_pane_sizes(self.window_w);
                // Если проект был загружен до получения события открытия окна,
                // восстановление всё равно запускается здесь.
                self.queue_detached_restore_for_project();
            }
            Message::DetachedWindowOpened(panes, id) => {
                let active = if panes.len() > 1 {
                    detached_group_active(&self.settings)
                } else {
                    panes.first().copied().unwrap_or(PaneKind::Pages)
                };
                for kind in &panes {
                    self.detached_kinds.insert(*kind);
                }
                self.detached_windows.insert(id, DetachedWindow { panes: panes.clone(), active });
                if self.pending_detach.is_none() {
                    self.pending_detach = self.pending_detach_queue.pop_front();
                }
                self.status = if panes.len() > 1 {
                    "Панели объединены в группу вкладок".to_string()
                } else {
                    match active {
                        PaneKind::Pages => "Панель «Страницы» открыта отдельно".to_string(),
                        PaneKind::World => "Панель «Мир» открыта отдельно".to_string(),
                        PaneKind::Editor => "Редактор нельзя вынести отдельно".to_string(),
                    }
                };
            }
            Message::SelectDetachedTab(window_id, kind) => {
                if let Some(window) = self.detached_windows.get_mut(&window_id) {
                    if window.panes.contains(&kind) {
                        window.active = kind;
                        if window.panes.len() > 1 {
                            self.settings.detached_group_active = pane_kind_key(kind).to_string();
                            self.settings.save();
                        }
                    }
                }
            }
            Message::WindowCloseRequested(id) => {
                if self.is_main_window(id) {
                    // This is the cancellable OS request, not the notification that
                    // the window has already gone away.
                    if !self.request_shutdown() { self.status = format!("Окно не закрыто: {}", self.status); }
                    return Task::none();
                }
            }
            Message::WindowClosed(id) => {
                if self.is_main_window(id) {
                    // Defensive path for an unexpected destruction. It is too late
                    // to keep that OS window, but not too late to preserve the App.
                    if self.request_shutdown() {
                        return Task::none();
                    }
                    self.main_window_id = None;
                    let (new_id, open) = iced::window::open(main_window_settings());
                    self.main_window_opening = Some(new_id);
                    self.status = format!("Окно закрыто, но изменения не сохранены. Открываем редактор снова. {}", self.status);
                    return open.map(Message::MainWindowOpened);
                }
                if let Some(window) = self.detached_windows.remove(&id) {
                    if window.panes.len() > 1 {
                        self.settings.detached_group_open = false;
                    }
                    if self.detached_position_dirty_since.take().is_some() || window.panes.len() > 1 {
                        self.settings.save();
                    }
                    for kind in window.panes {
                        self.detached_kinds.remove(&kind);
                        let key = pane_kind_key(kind);
                        self.settings.detached_panels.retain(|saved| saved.as_str() != key);
                    }
                    self.settings.save();
                    self.rebuild_panes_for_detached();
                    self.status = "Плавающие панели возвращены в основное окно".to_string();
                }
            }
            Message::PopOutPane(kind) => {
                if kind != PaneKind::Editor && !self.detached_kinds.contains(&kind) {
                    if self.saved_panel_layout.is_none() {
                        self.saved_panel_layout = pane_layout_to_json(&self.panes);
                        self.settings.panel_layout = self.saved_panel_layout.clone();
                        self.settings.save();
                    }
                    self.detached_kinds.insert(kind);
                    let key = pane_kind_key(kind).to_string();
                    if !self.settings.detached_panels.contains(&key) { self.settings.detached_panels.push(key); }
                    self.settings.detached_group_open = false;
                    self.settings.save();
                    self.rebuild_panes_for_detached();
                    self.pending_detach = Some(vec![kind]);
                }
                self.menu_open = None;
            }
            Message::CreateDetachedTabGroup => {
                let panes = vec![PaneKind::Pages, PaneKind::World];
                if panes.iter().all(|kind| !self.detached_kinds.contains(kind)) {
                    if self.saved_panel_layout.is_none() {
                        self.saved_panel_layout = pane_layout_to_json(&self.panes);
                        self.settings.panel_layout = self.saved_panel_layout.clone();
                        self.settings.save();
                    }
                    for kind in &panes {
                        self.detached_kinds.insert(*kind);
                    }
                    self.settings.detached_group_open = true;
                    self.settings.detached_panels.clear();
                    self.settings.detached_group_active = "pages".to_string();
                    self.settings.save();
                    self.rebuild_panes_for_detached();
                    self.pending_detach = Some(panes);
                } else {
                    self.status = "Сначала верните обе панели в основное окно".to_string();
                }
                self.menu_open = None;
            }
            Message::ReturnDetachedGroup(id) => {
                if let Some(window) = self.detached_windows.remove(&id) {
                    let was_group = window.panes.len() > 1;
                    if was_group {
                        self.settings.detached_group_open = false;
                    }
                    for kind in &window.panes {
                        self.detached_kinds.remove(kind);
                        let key = pane_kind_key(*kind);
                        self.settings.detached_panels.retain(|saved| saved.as_str() != key);
                    }
                    self.detached_position_dirty_since = None;
                    self.settings.save();
                    self.rebuild_panes_for_detached();
                    return iced::window::close(id);
                }
            }
            Message::PaneResized(event) => {
                self.panes.resize(event.split, event.ratio);
                self.fix_pane_sizes(self.window_w);
                if let Some(width) = self.pane_width(PaneKind::World) {
                    self.world_w = width.clamp(WORLD_MIN_W, 480.0);
                }
                if self.detached_kinds.is_empty() {
                    self.settings.panel_layout = pane_layout_to_json(&self.panes);
                    self.settings.save();
                }
            }
            Message::SplitStart(which) => self.drag_split = Some(which),
            Message::SplitEnd(window_id) => {
                self.drag_link = None;
                self.drop_page();
                if self.main_window_id == Some(window_id) {
                    self.drag_split = None;
                    self.persist_panel_layout();
                }
            },
            Message::WindowMoved(window_id, x, y) => {
                if let Some(key) = self.detached_windows.get(&window_id).and_then(|window| detached_window_key(&window.panes)) {
                        if x.is_finite() && y.is_finite() {
                            if !self.settings.detached_positions.is_object() {
                                self.settings.detached_positions = json!({});
                            }
                            self.settings.detached_positions[key] = json!([x.clamp(-10000.0, 10000.0), y.clamp(-10000.0, 10000.0)]);
                            self.detached_position_dirty_since = Some(Instant::now());
                        }
                }
            }
            Message::WindowResized(window_id, width, height) => {
                if self.main_window_id == Some(window_id) {
                    // Боковые панели сохраняют заданную ширину; свободное место получает редактор.
                    self.pages_w = self.pages_w.clamp(220.0, 300.0);
                    self.world_w = self.world_w.clamp(WORLD_MIN_W, 480.0);
                    self.window_w = width;
                    self.window_h = height;
                    set_world_width(&mut self.panes, width, self.world_w);
                    self.fix_pane_sizes(width);
                } else if let Some(key) = self.detached_windows.get(&window_id).and_then(|window| detached_window_key(&window.panes)) {
                        if !self.settings.detached_sizes.is_object() {
                            self.settings.detached_sizes = json!({});
                        }
                        self.settings.detached_sizes[key] = json!([width.clamp(320.0, 1400.0), height.clamp(360.0, 1200.0)]);
                        self.detached_position_dirty_since = Some(Instant::now());
                }
            },
            Message::SplitMove(x) => match self.drag_split {
                Some(Split::Pages) => self.pages_w = x.clamp(240.0, 300.0),
                Some(Split::World) => {
                    let max = (self.window_w - self.pages_w - EDITOR_MIN_W - 12.0).max(WORLD_MIN_W).min(480.0);
                    self.world_w = (self.window_w - x - 6.0).clamp(WORLD_MIN_W, max);
                }
                None => {}
            },
            Message::PaneDragged(event) => {
                if let pane_grid::DragEvent::Dropped { pane, target } = event {
                    self.panes.drop(pane, target);
                    self.persist_panel_layout();
                    self.status = "Положение панелей сохранено".to_string();
                }
            }
            Message::TogglePageSearch => {
                self.toggle_page_search();
                if self.page_search_open {
                    clip_task = text_input::focus(text_input::Id::new("page-search"));
                }
            }
            Message::SelectTab(id) => self.select_page(id),
            Message::CloseTab(id) => {
                if self.map_view && self.active_map_file == Some(id) && !self.finish_pending_map_work() { return Task::none(); }
                let was_active = self.active_file() == Some(id);
                self.open_tabs.retain(|t| *t != id);
                if was_active {
                    let kind = self.mode_kind();
                    if let Some(next) = self.open_tabs.iter().rev().copied().find(|t| self.row_kind(*t) == Some(kind)) {
                        self.select_page(next);
                    }
                }
            }
            Message::VarsToggle => {
                self.vars_open = !self.vars_open;
                if self.vars_open {
                    self.load_vars();
                }
            }
            Message::DialogueImportToggle => {
                if !self.dialogue_import_open {
                    if self.project.is_none() {
                        self.status = "Сначала откройте или создайте проект".to_string();
                    } else {
                        self.dialogue_import_title = "Новый диалог".to_string();
                        self.dialogue_import_purpose.clear();
                        self.dialogue_import_script = text_editor::Content::new();
                        self.dialogue_import_open = true;
                    }
                } else {
                    self.dialogue_import_open = false;
                }
            }
            Message::DialogueImportTitleInput(value) => self.dialogue_import_title = value,
            Message::DialogueImportPurposeInput(value) => self.dialogue_import_purpose = value,
            Message::DialogueImportEdit(action) => self.dialogue_import_script.perform(action),
            Message::DialogueImportCreate => self.create_dialogue_from_script(),
            Message::DialogueImportCancel => {
                self.dialogue_import_open = false;
                self.dialogue_import_title.clear();
                self.dialogue_import_purpose.clear();
                self.dialogue_import_script = text_editor::Content::new();
            }
            Message::MarkerBrowserToggle => {
                self.browser_open = !self.browser_open;
                self.map_studio.folded = false;
                if !self.browser_open { self.map_marker_search.clear(); }
                else { clip_task = text_input::focus(text_input::Id::new("map-search")); }
            }
            Message::MapMarkerSearchInput(value) => self.map_marker_search = value,
            Message::MapMarkerSearchClear => self.map_marker_search.clear(),
            Message::ToggleMapLabels => self.map_labels_visible = !self.map_labels_visible,
            Message::MarkerPick(id) => {
                if self.map_link_mode {
                    self.select_map_route_end(id);
                } else {
                    self.map_context_select(id);
                    self.recenter_selected_map_marker();
                }
            }
            Message::VarNameInput(value) => self.var_name = value,
            Message::VarTypePicked(value) => self.var_type = value,
            Message::VarInitialInput(value) => self.var_initial = value,
            Message::VarDescriptionInput(value) => self.var_description = value,
            Message::VarAdd => self.add_var(),
            Message::VarEdit(id) => self.begin_var_edit(id),
            Message::VarSave => self.save_var_edit(),
            Message::VarCancelEdit => self.cancel_var_edit(),
            Message::VarDelete(id) => {
                if self.var_edit_id == Some(id) {
                    self.cancel_var_edit();
                }
                if let Some(project) = &self.project {
                    if let Err(e) = project.db.delete_story_variable(id) {
                        self.status = format!("Не удалось удалить переменную: {e}");
                    }
                }
                self.load_vars();
            }
            Message::LinkPagePicked(title) => {
                let found = self.pages.iter().find(|r| r.title == title && r.kind == RowKind::Page).map(|r| r.id);
                if let Some(id) = found {
                    self.editor.insert_link(&format!("writerworld-page://{id}"), &title);
                    self.link_open = false;
                }
            }
            Message::ColorWindow(open) => {
                self.color_window = open;
                self.color_accent = false;
            }
            Message::AccentWindow => {
                self.menu_open = None;
                self.color_window = true;
                self.color_accent = true;
            }
            Message::ColorWheel(h, s) => {
                self.color_hsv.0 = h;
                self.color_hsv.1 = s;
            }
            Message::ColorValue(v) => self.color_hsv.2 = v,
            Message::ColorSet(color) => {
                if self.color_accent {
                    let value = color.and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok()).unwrap_or(0x4D5134);
                    self.settings.accent = value;
                    set_accent(value);
                    self.settings.save();
                } else {
                    self.editor.set_color(color.as_deref());
                }
            }
            Message::PagesPlus => {
                self.ctx_pos = self.cursor_pos;
                self.ctx = Some(CtxMenu::PagesEmpty);
            }
            Message::EditorDelete => {
                self.ctx = None;
                self.editor.delete_selection();
            }
            Message::HoverItem(item) => self.hover_item = item,
            Message::ImagePicked(..) => unreachable!("image picker responses are handled before updates"),
            Message::FontPreview(name) => {
                self.font_preview = self.editor.selection_range().map(|(start, end)| {
                    let mut copy = Editor::new(self.editor.document().clone());
                    copy.set_cursor(start, false);
                    copy.set_cursor(end, true);
                    copy.set_font_family(Some(name.as_str()));
                    let doc = copy.document().clone();
                    let layout = DocumentLayout::compute(&doc, self.layout_config(), &measurer());
                    (doc, layout)
                });
            }
            Message::PageZoom(step) => {
                let current = page_zoom_percent();
                let next = if step == 0 { 100 } else { (current + step).clamp(50, 200) };
                PAGE_ZOOM.store(next as u32, std::sync::atomic::Ordering::Relaxed);
            }
            Message::FontPreviewEnd => self.font_preview = None,
            Message::FormatWindow(open) => self.format_window = open,
            Message::PageFormat(index) => {
                if let Some(project) = &self.project {
                    if let Err(error) = project.db.set_project_setting("page_format", &json!(index)) {
                        self.status = error.to_string();
                    }
                }
                self.format_window = false;
                self.relayout();
            }
            Message::HoverPage(id) => self.hover_page = Some(id),
            Message::LeavePage(id) => {
                if self.hover_page == Some(id) {
                    self.hover_page = None;
                }
            }
            Message::HoverPages(over) => self.over_pages = over,
            Message::PointerDown => {
                self.drag_page = self.hover_page.map(|id| (id, self.cursor_pos));
                self.link_hover = None;
                self.drag_link = self.hover_item.clone().map(|(url, title)| (url, title, self.cursor_pos));
            }
            Message::DropLink { page, x, y } => {
                if let Some((url, title, from)) = self.drag_link.take() {
                    if (self.cursor_pos.0 - from.0).abs() + (self.cursor_pos.1 - from.1).abs() > 8.0 {
                        if let Some(caret) = self.layout.visual_position_at(self.editor.document(), &measurer(), page, x, y) {
                            if self.editor.inside_link(caret.position) {
                                self.status = "Нельзя вставить ссылку внутрь другой ссылки".into();
                                return Task::none();
                            }
                            self.editor.set_visual_cursor(caret, false);
                            let color = self.link_color(&url);
                            self.editor.insert_link(&url, &title);
                            if let Some(color) = color {
                                self.editor.color_last_link(title.chars().count(), color);
                            }
                        }
                    }
                }
            }
            Message::LinkHover(url) => {
                self.link_hover = url.map(|url| {
                    let (title, info) = self.link_info(&url);
                    (url, title, info, self.cursor_pos)
                });
            }
            Message::ChapterOpen(id, index) => {
                if self.project.as_ref().map(|p| p.page_id) != Some(id) {
                    self.tree_select(id);
                }
                if self.project.as_ref().map(|p| p.page_id) == Some(id) {
                    self.graph_view = false;
                    self.map_view = false;
                    let block = heading_blocks(self.editor.document()).get(index).map(|h| h.0);
                    if let Some(block) = block {
                        let pos = writer_world_core::editor::Position { block, offset: 0 };
                        self.editor.set_cursor(pos, false);
                        self.relayout();
                        if let Some(c) = self.layout.caret(self.editor.document(), &measurer(), pos) {
                            let y = PAGE_TOP_GAP + c.page as f32 * (self.layout.config.page_height * page_zoom() + SCREEN_GAP) + c.y * page_zoom() - 40.0;
                            clip_task = scrollable::scroll_to(scrollable::Id::new("editor"), scrollable::AbsoluteOffset { x: 0.0, y: y.max(0.0) });
                        }
                    }
                }
            }
            Message::OpenRecent(index) => {
                if let Some(path) = self.settings.recent.get(index).cloned() {
                    self.open_path(PathBuf::from(path));
                }
            }
            Message::ObjectSearchInput(value) => self.object_search = value,
        }
        if editor_before.0 == self.editor.document_instance()
            && editor_before.1 != self.editor.document_revision()
        {
            let page_context_after = self.project.as_ref().map(|p| (p.db.path().to_path_buf(), p.page_id));
            if page_context_before.is_some() && page_context_before == page_context_after {
                self.editor_dirty_since = Some(Instant::now());
            }
        }
        if let (Some(context_before), Some(values_before)) = (object_context_before, object_values_before) {
            let context_after = (self.project.as_ref().map(|p| p.db.path().to_path_buf()), self.selected_object);
            let values_after = (self.object_name.clone(), self.object_short.clone(), self.object_desc.clone());
            if context_before == context_after && context_after.0.is_some() && context_after.1.is_some()
                && values_before != values_after
            {
                self.object_dirty_since = Some(Instant::now());
            }
        }
        if track_card {
            let card_after = self.card_edit_fingerprint();
            if card_before != card_after && card_after.is_some() {
                self.card_dirty_since = Some(Instant::now());
            } else if card_after.is_none() {
                self.card_dirty_since = None;
            }
        }
        self.relayout();
        if let Some(panes) = self.pending_detach.take() {
            let key = detached_window_key(&panes).unwrap_or("pages");
            let (width, height) = detached_size_for_key(&self.settings, key);
            let (x, y) = detached_position_for_key(&self.settings, key);
            let (id, open) = iced::window::open(iced::window::Settings {
                icon: app_window_icon(),
                size: iced::Size::new(width, height),
                position: iced::window::Position::Specific(iced::Point::new(x, y)),
                min_size: Some(iced::Size::new(320.0, 360.0)),
                ..Default::default()
            });
            let _ = id;
            let panes_for_message = panes.clone();
            return open.map(move |window_id| Message::DetachedWindowOpened(panes_for_message.clone(), window_id));
        }
        clip_task
    }

    /// Картинки документа; относительные пути ищутся в папке открытого проекта.
    fn collect_handles(&self) -> HashMap<String, ImageHandle> {
        let base = self
            .project
            .as_ref()
            .and_then(|project| project.db.path().parent().map(|dir| dir.to_path_buf()));
        collect_image_handles(self.editor.document(), base)
    }

    fn apply_tool(&mut self, tool: Tool) {
        match tool {
            Tool::Undo => {
                self.editor.undo();
            }
            Tool::Redo => {
                self.editor.redo();
            }
            Tool::Bold => self.editor.toggle_bold(),
            Tool::Italic => self.editor.toggle_italic(),
            Tool::Underline => self.editor.toggle_underline(),
            Tool::Bullet => self.editor.toggle_list(ListKind::Disc),
            Tool::Numbered => self.editor.toggle_list(ListKind::Decimal),
            Tool::AlignLeft => self.editor.set_alignment(Align::Left),
            Tool::AlignCenter => self.editor.set_alignment(Align::Center),
            Tool::AlignRight => self.editor.set_alignment(Align::Right),
            Tool::Quote => self.editor.set_quote(true),
            Tool::Bigger => {
                let size = self.editor.cursor_font_size() + 2.0;
                self.editor.set_font_size(size);
            }
            Tool::Smaller => {
                let size = self.editor.cursor_font_size() - 2.0;
                self.editor.set_font_size(size);
            }
            Tool::PageBreak => self.editor.insert_page_break(),
            Tool::Table => self.table_window = true,
            Tool::New => self.new_project(),
            Tool::Open => self.open_project(),
            Tool::Save => { let _ = self.save_all_now(); },
            Tool::Graph => {
                self.board_preview = None;
                self.board_author.more = false;
                self.cancel_board_link();
                self.graph_view = !self.graph_view;
                if self.graph_view {
                    self.map_view = false;
                    self.load_graph();
                }
            }
            Tool::AddNode => self.add_node(),
            Tool::BoardSelect => {
                self.cancel_board_link();
                self.status = "Режим выбора и перемещения карточек".to_string();
            }
            Tool::Link => {
                let active = !self.link_mode;
                self.cancel_board_link();
                self.link_mode = active;
                self.status = if active { "Укажите исходную карточку" } else { "Создание связи отменено" }.into();
            }
            Tool::DeleteNode => self.delete_selected(),
            Tool::MapView => {
                self.board_preview = None;
                self.board_author.more = false;
                self.cancel_board_link();
                self.map_view = !self.map_view;
                if self.map_view {
                    self.graph_view = false;
                    self.load_map();
                }
            }
            Tool::AddMarker => {
                self.cancel_map_tool();
                self.map_studio.placing = true;
                self.status = "Укажите точку для нового места. Esc — отменить.".into();
            }
            Tool::MapSelect => { self.cancel_map_tool(); self.status = "Обзор карты".into(); }
            Tool::NewPage => self.new_page(),
            Tool::Editor => self.show_tab(TabKind::Editor),
            Tool::TableAddRow => {
                if !self.editor.table_add_row() {
                    self.status = "Поставьте курсор в ячейку таблицы, чтобы добавить строку".to_string();
                }
            }
            Tool::TableAddCol => {
                if !self.editor.table_add_column() {
                    self.status = "Поставьте курсор в ячейку таблицы, чтобы добавить столбец".to_string();
                }
            }
            Tool::TableDelRow => {
                if !self.editor.table_remove_row() {
                    self.status = "Нельзя удалить строку: поставьте курсор в таблицу из 2+ строк".to_string();
                }
            }
            Tool::TableDelCol => {
                if !self.editor.table_remove_column() {
                    self.status = "Нельзя удалить столбец: поставьте курсор в таблицу из 2+ столбцов".to_string();
                }
            }
            Tool::CloseProject => {
                if !self.save_all_now() { return; }
                self.card_edit = None;
                self.board_preview = None;
                self.cancel_map_tool();
                self.project = None;
                self.editor_saved_html = None;
                self.page_recovery_needed = false;
                self.page_rows_version = None;
                self.reset_project_image_pick();
                self.rename_target = None;
                self.pages.clear();
                self.editor = Editor::new(Document::empty());
                self.image_handles.clear();
                self.tree_selected = None;
                self.graph_view = false;
                self.map_view = false;
                self.map = MapData::default();
                self.status = "Проект закрыт".to_string();
            }
            Tool::Quit => { self.request_shutdown(); },
            Tool::SetLight => {
                self.settings.dark = false;
                set_dark_mode(false);
                self.settings.save();
            }
            Tool::SetDark => {
                self.settings.dark = true;
                set_dark_mode(true);
                self.settings.save();
            }
            Tool::TogglePages => {
                self.show_pages = !self.show_pages;
                self.persist_panel_layout();
            }
            Tool::ToggleWorldPanel => {
                self.show_world = !self.show_world;
                self.persist_panel_layout();
            }
            Tool::Diagnostics => {
                let pages = self.layout.page_count();
                let breaks = self.editor.document().manual_page_break_count();
                self.status = format!("Листов A4 в документе: {pages}. Ручных разрывов страниц: {breaks}");
            }
            Tool::Shortcuts => {
                self.status = "Ctrl+O — открыть проект; Ctrl+N — новая страница; Ctrl+Shift+N — новый проект; Ctrl+F — поиск страниц; Ctrl+S — сохранить; Ctrl+Z / Ctrl+Y — отменить / повторить.".to_string();
            }
            Tool::InsertLink => self.link_open = !self.link_open,
            Tool::LinkInsertNow => {
                let url = self.link_input.trim().to_string();
                if url.is_empty() {
                    self.status = "Введите адрес ссылки в поле рядом с кнопкой «Ссылка»".to_string();
                } else {
                    self.editor.insert_link(&url, &url);
                }
            }
            Tool::BoardZoomIn => self.board_zoom = (self.board_zoom * 1.25).min(3.0),
            Tool::BoardZoomOut => self.board_zoom = (self.board_zoom / 1.25).max(0.3),
            Tool::BoardZoomReset => self.board_zoom = 1.0,
            Tool::MapZoomIn | Tool::MapZoomOut | Tool::MapZoomReset => {
                let viewport = self.map_viewport_size();
                let factor = match tool { Tool::MapZoomIn => 1.25, Tool::MapZoomOut => 0.8, _ => 1.0 / self.map_zoom };
                (self.map_zoom,self.map_offset) = map_zoom_at(self.map_zoom, self.map_offset, (viewport.width / 2., viewport.height / 2.), factor);
            }
            Tool::MapDraw => {
                self.ctx = None;
                let enable = !self.map_drawing_mode;
                self.cancel_map_tool();
                self.map_drawing_mode = enable;
            }
            Tool::MapUndoDrawing => {
                if self.map_mutation_allowed() {
                    if let Some(drawing) = self.map.drawings.pop() {
                        if self.save_map() {
                            self.map_drawing_points.clear();
                            self.status = "Последний штрих отменён".into();
                        } else { self.map.drawings.push(drawing); }
                    } else { self.status = "На карте нет штрихов для отмены".into(); }
                }
            },
            Tool::MapClearDrawings => self.propose_map_removal(MapRemoval::Drawings),
            Tool::FlowValidate => self.open_flow_report(),
            Tool::FlowLayout => self.flow_layout(),
            Tool::ChoiceBranches => self.choice_branches(),
            Tool::ToggleTheme => {
                self.settings.dark = !self.settings.dark;
                set_dark_mode(self.settings.dark);
                self.settings.save();
            }
            Tool::About => {
                self.status = "Writer World: версия на Rust, перенос в разработке".to_string();
            }
            Tool::DeleteMarker => { if let Some(id) = self.map_selected.clone() { self.propose_map_removal(MapRemoval::Markers(vec![id])); } }
            Tool::MapLink => {
                if self.map_link_mode {
                    self.cancel_map_tool();
                    self.status = "Создание маршрута отменено".into();
                } else {
                    self.start_map_route(None);
                }
            }
            Tool::Image => {
                if let Some(path) = self.ask_image(Message::Tool(Tool::Image))
                {
                    if let Ok((source_width, source_height)) = image::image_dimensions(&path) {
                        let max_width = (A4_WIDTH_PX - 2 * writer_world_core::a4_layout::A4_PAGE_MARGIN_PX) as f32;
                        let width = (source_width as f32).min(max_width).max(1.0);
                        let height = source_height as f32 * width / source_width.max(1) as f32;
                        // С открытым проектом файл копируется в папку проекта, в документ идёт относительный путь.
                        let src = match &self.project {
                            Some(project) => match project.db.add_asset(&path) {
                                Ok(stored) => Some(stored),
                                Err(e) => {
                                    self.status = format!("Не удалось скопировать картинку: {e}");
                                    None
                                }
                            },
                            None => url::Url::from_file_path(&path).ok().map(|u| u.to_string()),
                        };
                        if let Some(src) = src {
                            self.editor.insert_image(&src, Some(width), Some(height));
                            self.image_handles = self.collect_handles();
                        }
                    }
                }
            }
        }
        self.goal_x = None;
    }

    /// Ctrl+C / Ctrl+X / Ctrl+V в редакторе: буфер обмена системы. None — клавиша не наша.
    fn clipboard_shortcut(&mut self, key: &Key, modifiers: &Modifiers) -> Option<Task<Message>> {
        let ctrl = modifiers.command() || modifiers.control();
        if !ctrl || self.project.is_none() || modifiers.alt() || self.active_tab() != TabKind::Editor || self.editor.in_cell() {
            return None;
        }
        let Key::Character(c) = key else { return None };
        match c.to_lowercase().as_str() {
            "c" => {
                let selected = self.editor.selected_text();
                Some(if selected.is_empty() { Task::none() } else { iced::clipboard::write(selected) })
            }
            "x" => {
                let selected = self.editor.selected_text();
                if selected.is_empty() {
                    return Some(Task::none());
                }
                self.editor.delete_selection();
                self.goal_x = None;
                Some(iced::clipboard::write(selected))
            }
            "v" => Some(self.clipboard_read_task()),
            _ => None,
        }
    }

    fn on_key(&mut self, key: Key, modifiers: Modifiers, text: Option<String>) {
        let shift = modifiers.shift();
        let ctrl = modifiers.command() || modifiers.control();

        if self.flow_report.is_some() {
            if key == Key::Named(Named::Escape) { self.flow_report = None; }
            return;
        }

        // The popup is above the canvas. A destructive shortcut must not
        // fall through to a previously selected node, connection or marker.
        if matches!(&self.ctx, Some(CtxMenu::BoardCard(_) | CtxMenu::BoardEdge(_) | CtxMenu::BoardEmpty
            | CtxMenu::MapMarker(_) | CtxMenu::MapConnection(_) | CtxMenu::MapCluster(_) | CtxMenu::MapEmpty { .. }))
        {
            match &key {
                Key::Named(Named::Escape) => { self.ctx = None; return; }
                Key::Named(Named::Delete | Named::Backspace) => return,
                _ => {}
            }
        }

        if self.graph_view && self.quick_edit_open() {
            if key == Key::Named(Named::Escape) { self.cancel_board_quick(); }
            else if ctrl && matches!(&key, Key::Character(c) if c.eq_ignore_ascii_case("s")) { let _ = self.save_all_now(); }
            return;
        }

        if self.active_tab() == TabKind::Board && self.board_preview.is_some() {
            if key == Key::Named(Named::Escape) { self.board_preview = None; }
            return;
        }
        if self.active_tab() == TabKind::Board && key == Key::Named(Named::Escape) && (self.link_mode || self.port_from.is_some()) {
            self.cancel_board_link();
            self.status = "Создание связи отменено".into();
            return;
        }
        if matches!(key, Key::Named(Named::Escape)) && (self.ctx.is_some() || self.menu_open.is_some()) {
            self.ctx = None;
            self.menu_open = None;
            return;
        }

        if self.map_view && self.map_studio.renaming.is_some() {
            if key == Key::Named(Named::Escape) {
                self.cancel_marker_rename();
                return;
            }
            if key == Key::Named(Named::Tab) {
                self.finish_marker_rename(true);
                return;
            }
            // Editing a name must never pass Delete/Ctrl+A to the map selection.
            if !(ctrl && matches!(&key, Key::Character(c) if ["s", "o", "n", "f", "q"].iter().any(|k| c.eq_ignore_ascii_case(k)))) {
                return;
            }
            if !self.finish_marker_rename(false) { return; }
        }

        if self.map_view && matches!(key, Key::Named(Named::Escape)) {
            let status = if self.map_studio.confirm.is_some() { Some("Удаление отменено") }
                else if self.map_link_mode { Some("Создание маршрута отменено") }
                else if self.map_studio.placing { Some("Добавление места отменено") }
                else if self.map_drawing_mode { Some("Рисование выключено") }
                else { None };
            self.cancel_map_tool();
            if let Some(status) = status { self.status = status.into(); }
            return;
        }
        // Delete на доске и карте удаляет выделенное; в редакторе его обрабатывает текст.
        if matches!(key, Key::Named(Named::Delete)) {
            match self.active_tab() {
                TabKind::Board if !self.board_multi.is_empty() || self.selected_edge.is_some() => {
                    self.delete_board_selection();
                    return;
                }
                TabKind::Map if self.map_connection_selected.is_some() => {
                    self.propose_map_removal(MapRemoval::Route(self.map_connection_selected.clone().unwrap()));
                    return;
                }
                TabKind::Map if !self.map_multi.is_empty() || self.map_selected.is_some() => {
                    let mut ids = self.map_multi.clone();
                    ids.extend(self.map_selected.iter().cloned());
                    self.propose_map_removal(MapRemoval::Markers(ids.into_iter().collect()));
                    return;
                }
                _ => {}
            }
        }

        // Общие сочетания приложения: работают на любой вкладке.
        if ctrl && !modifiers.alt() {
            if let Key::Character(c) = &key {
                let lower = c.to_lowercase();
                let handled = match lower.as_str() {
                    "s" => { let _ = self.save_all_now(); true }
                    "n" if self.project.is_some() && !shift => { self.tree_create(false); true }
                    "n" => { self.new_project(); true }
                    "o" => { self.open_project(); true }
                    "f" if self.project.is_some() && self.map_view => { self.browser_open = true; self.map_studio.folded = false; true }
                    "f" if self.project.is_some() => { self.toggle_page_search(); true }
                    "q" => { self.apply_tool(Tool::Quit); true }
                    _ => false,
                };
                if handled {
                    self.goal_x = None;
                    return;
                }
            }
        }

        // Non-editor surfaces never send text, Backspace or undo to a hidden manuscript.
        if self.project.is_none() { return; }
        if self.active_tab() != TabKind::Editor {
            if ctrl && matches!(&key, Key::Character(c) if c.eq_ignore_ascii_case("a")) {
                if self.active_tab() == TabKind::Board {
                    self.board_multi = self.graph_cards.iter().map(|c| c.id).collect();
                    self.selected_edge = None;
                    self.sync_primary();
                } else {
                    self.map_multi = self.map.markers.iter().map(|m| m.id.clone()).collect();
                }
            }
            return;
        }

        if ctrl {
            match &key {
                Key::Named(Named::ArrowLeft) => self.editor.move_word_left(shift),
                Key::Named(Named::ArrowRight) => self.editor.move_word_right(shift),
                Key::Named(Named::Home) => self.editor.move_to_document_start(shift),
                Key::Named(Named::End) => self.editor.move_to_document_end(shift),
                // Ctrl+Backspace / Ctrl+Delete: удалить слово слева / справа (или выделенное).
                Key::Named(Named::Backspace) => {
                    if self.editor.selection_range().is_none() {
                        self.editor.move_word_left(true);
                    }
                    self.editor.delete_selection();
                }
                Key::Named(Named::Delete) => {
                    if self.editor.selection_range().is_none() {
                        self.editor.move_word_right(true);
                    }
                    self.editor.delete_selection();
                }
                Key::Character(c) => match c.to_lowercase().as_str() {
                    "b" => self.editor.toggle_bold(),
                    "i" => self.editor.toggle_italic(),
                    "u" => self.editor.toggle_underline(),
                    "a" => self.editor.select_all(),
                    "z" if shift => {
                        self.editor.redo();
                    }
                    "z" => {
                        self.editor.undo();
                    }
                    "y" => {
                        self.editor.redo();
                    }
                    _ => {}
                },
                _ => {}
            }
            self.goal_x = None;
            return;
        }

        let doc = self.editor.document();
        match key {
            Key::Named(Named::ArrowLeft) | Key::Named(Named::ArrowRight) => {
                let right = matches!(key, Key::Named(Named::ArrowRight));
                self.move_manuscript_horizontal(right, shift);
                self.goal_x = None;
            }
            Key::Named(Named::ArrowUp) | Key::Named(Named::ArrowDown) => {
                let direction = if matches!(key, Key::Named(Named::ArrowUp)) { -1 } else { 1 };
                if let Some(cell) = self.editor.visual_cell() {
                    if let Some((caret, goal)) = self.layout.visual_cell_vertical_move(doc, &measurer(), cell, direction, self.goal_x) {
                        self.editor.enter_visual_cell(caret);
                        self.goal_x = Some(goal);
                    } else {
                        self.editor.cell_row_move(direction);
                        self.goal_x = None;
                    }
                } else if let Some((caret, goal)) =
                    self.layout.visual_vertical_move(doc, &measurer(), self.editor.visual_cursor(), direction, self.goal_x)
                {
                    self.editor.set_visual_cursor(caret, shift);
                    self.goal_x = Some(goal);
                }
            }
            Key::Named(Named::Home) | Key::Named(Named::End) => {
                let end = matches!(key, Key::Named(Named::End));
                if let Some(cell) = self.editor.visual_cell() {
                    if let Some((start, stop)) = self.layout.visual_cell_line_bounds(cell) {
                        self.editor.enter_visual_cell(if end { stop } else { start });
                    }
                } else if let Some((start, stop)) = self.layout.visual_line_bounds(self.editor.visual_cursor()) {
                    self.editor.set_visual_cursor(if end { stop } else { start }, shift);
                }
                self.goal_x = None;
            }
            Key::Named(Named::Backspace) => {
                self.editor.delete_backward();
                self.goal_x = None;
            }
            Key::Named(Named::Delete) => {
                self.editor.delete_forward();
                self.goal_x = None;
            }
            Key::Named(Named::Enter) => {
                if shift {
                    self.editor.insert_line_break();
                } else {
                    self.editor.split_paragraph();
                }
                self.goal_x = None;
            }
            Key::Named(Named::Tab) => {
                self.editor.cell_tab(shift);
                self.goal_x = None;
            }
            Key::Named(Named::Space) => {
                self.editor.insert_text(" ");
                self.goal_x = None;
            }
            _ => {
                // Печатные символы приходят в поле text; управляющие коды пропускаем.
                if let Some(t) = text {
                    if !t.is_empty() && t.chars().all(|c| !c.is_control()) {
                        self.editor.insert_text(&t);
                        self.goal_x = None;
                    }
                }
            }
        }
    }

    fn move_manuscript_horizontal(&mut self, right: bool, extend: bool) {
        // Arrow navigation may cross a wrap without editing or selecting any character.
        let (from, to) = if right {
            (CaretAffinity::Upstream, CaretAffinity::Downstream)
        } else {
            (CaretAffinity::Downstream, CaretAffinity::Upstream)
        };
        if !extend {
            if let Some(mut caret) = self.editor.visual_cell() {
                if caret.affinity == from && self.layout.cell_has_soft_wrap_at(caret.position) {
                    caret.affinity = to;
                    self.editor.enter_visual_cell(caret);
                    return;
                }
            } else if self.editor.selection_range().is_none() {
                let mut caret = self.editor.visual_cursor();
                if caret.affinity == from && self.layout.has_soft_wrap_at(caret.position) {
                    caret.affinity = to;
                    self.editor.set_visual_cursor(caret, false);
                    return;
                }
            }
        }
        if right { self.editor.move_right(extend); } else { self.editor.move_left(extend); }
    }

    fn open_project(&mut self) {
        if self.project_creation.is_some() { return; }
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Проект Writer World", &["nw", "storyproj"])
            .pick_file()
        else {
            return;
        };
        self.open_path(path);
    }

    fn open_path(&mut self, path: PathBuf) {
        if self.project_creation.is_some() { return; }
        if !self.save_all_now() { return; }
        // SQLite's create-if-missing mode must not recreate a removed recent project.
        if !path.is_file() {
            self.status = format!("Файл проекта не найден: {}", path.display());
            return;
        }
        let db = match ProjectDatabase::open(&path) {
            Ok(db) => db,
            Err(e) => {
                self.status = format!("Не удалось открыть проект: {e}");
                return;
            }
        };
        let rows_before = PageRowsVersion::read(&db);
        let pages = match db.list_pages() {
            Ok(pages) => pages,
            Err(e) => {
                self.status = format!("Ошибка чтения проекта: {e}");
                return;
            }
        };
        let Some(page) = pages.iter().find(|p| p.node_type == "page" && !p.content.starts_with("ww:")) else {
            self.status = "В проекте нет страниц".to_string();
            return;
        };
        self.editor = Editor::new(Document::from_html(&page.content));
        self.editor_dirty_since = None;
        self.status = format!("Открыто: {}", page.title);
        self.board_preview = None;
        let page_id = page.id;
        self.project = Some(OpenProject { db, page_id });
        self.remember_saved_editor_html(self.editor.document().to_html());
        self.activate_project_page(page_id);
        self.image_handles = self.collect_handles();
        self.card_edit = None;
        self.selected_object = None;
        self.object_dirty_since = None;
        self.clear_object_fields();
        let active_headings = page_headings(self.editor.document());
        let rows = pages.into_iter().map(|page| {
            let headings = (page.id == page_id).then(|| active_headings.clone());
            page_row(page, headings)
        }).collect();
        self.install_page_rows(rows, rows_before);
        self.remember_recent(&path);
        self.refresh_world();
        self.queue_detached_restore_for_project();
    }

    // A project opens on the manuscript, never on a previous project's filter or stale tab.
    fn activate_project_page(&mut self, id: i64) {
        self.cancel_map_tool();
        self.reset_project_image_pick();
        self.open_tabs = vec![id];
        self.active_space = None;
        self.active_map_file = None;
        self.map_view = false;
        self.graph_view = false;
        self.ctx = None;
        self.menu_open = None;
        self.format_window = false;
        self.world_search_open = false;
        self.object_search.clear();
        self.page_search_open = false;
        self.search.clear();
        self.expanded.clear();
        self.tree_selected = Some(id);
        self.rename_target = None;
        self.rename_text.clear();
    }

    fn new_project(&mut self) {
        if self.project_creation.is_some() { return; }
        self.project_creation = Some(project_creation::Phase::Choosing);
        self.status = "Выберите имя и папку нового проекта".into();
        self.dialog_task = Some(project_creation::pick_destination(self.main_window_id).map(Message::NewProjectPath));
    }

    fn new_project_path_picked(&mut self, path: Option<PathBuf>) {
        if self.project_creation != Some(project_creation::Phase::Choosing) { return; }
        self.project_creation = None;
        let Some(path) = path else {
            self.status = "Создание проекта отменено".into();
            return;
        };
        if !self.save_all_now() { return; }
        self.project_creation = Some(project_creation::Phase::Creating);
        self.status = "Создаём проект…".into();
        self.dialog_task = Some(Task::perform(project_creation::create_on_worker(path), Message::NewProjectPrepared));
    }

    fn new_project_prepared(&mut self, result: project_creation::Reply) {
        if self.project_creation != Some(project_creation::Phase::Creating) { return; }
        self.project_creation = None;
        let Some(result) = result.take() else {
            self.status = "Не удалось получить созданный проект. Попробуйте открыть файл вручную.".into();
            return;
        };
        let project_creation::Created { db, page_id } = match result {
            Ok(project) => project,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let path = db.path().to_path_buf();
        // Editing can continue while the destination is prepared. Flush the last
        // changes before replacing the current project, not just before starting.
        if !self.save_all_now() {
            self.status = format!("Новый файл создан: {}. Текущий проект не закрыт: {}", path.display(), self.status);
            return;
        }
        self.editor = Editor::new(Document::empty());
        self.editor_dirty_since = None;
        self.image_handles = self.collect_handles();
        self.status = format!("Создан проект: {}", path.display());
        self.board_preview = None;
        self.project = Some(OpenProject { db, page_id });
        self.remember_saved_editor_html(self.editor.document().to_html());
        self.activate_project_page(page_id);
        self.card_edit = None;
        self.selected_object = None;
        self.relayout();
        self.object_dirty_since = None;
        self.clear_object_fields();
        self.refresh_pages();
        self.remember_recent(&path);
        self.refresh_world();
        self.queue_detached_restore_for_project();
    }

    fn remember_saved_editor_html(&mut self, html: String) {
        self.page_recovery_needed = false;
        self.editor_saved_html = self.project.as_ref().map(|p| (p.db.path().to_path_buf(), p.page_id, html));
    }

    fn mark_missing_editor_page(&mut self) {
        self.page_rows_version = None;
        self.page_recovery_needed = true;
        self.editor_dirty_since = Some(Instant::now());
        self.status = "Страница удалена. Текст остался в редакторе. Файл → Восстановить страницу.".into();
    }

    fn page_save_failed(&mut self, error: writer_world_core::error::Error, automatic: bool) {
        self.page_rows_version = None;
        if automatic { self.editor_dirty_since = Some(Instant::now()); }
        let exists = self.project.as_ref().and_then(|p| p.db.page_exists(p.page_id).ok());
        if exists == Some(false) {
            self.mark_missing_editor_page();
        } else {
            if exists == Some(true) { self.page_recovery_needed = false; }
            self.status = if automatic { format!("Ошибка автосохранения страницы: {error}") }
                else { format!("Ошибка сохранения: {error}") };
        }
    }

    fn recover_deleted_page(&mut self) {
        if !self.page_recovery_needed { return; }
        let Some(project) = &self.project else { return };
        let old_id = project.page_id;
        let html = self.editor.document().to_html();
        match project.db.recover_deleted_page(old_id, "Восстановленная страница", &html) {
            Ok(id) => {
                if let Some(project) = &mut self.project { project.page_id = id; }
                self.editor_dirty_since = None;
                self.page_recovery_needed = false;
                self.reset_project_image_pick();
                self.remember_saved_editor_html(html);
                self.refresh_pages();
                self.open_tabs.retain(|tab| *tab != old_id);
                self.open_tabs.push(id);
                self.tree_selected = Some(id);
                self.rename_target = None;
                self.rename_text.clear();
                self.show_tab(TabKind::Editor);
                self.status = "Текст восстановлен и сохранён в новой странице".into();
            }
            Err(error) => {
                // In particular, if the original row reappeared, do not redirect
                // the editor to another page. The user can retry ordinary Save.
                self.page_rows_version = None;
                self.editor_dirty_since = Some(Instant::now());
                if let Ok(exists) = project.db.page_exists(old_id) {
                    self.page_recovery_needed = !exists;
                }
                self.status = format!("Не удалось восстановить страницу: {error}. Текст остался в редакторе.");
            }
        }
    }

    /// Сохраняет текущую страницу в проект как HTML (тот же формат, что у Python-версии).
    fn save_project(&mut self) -> bool {
        let Some(project) = &self.project else {
            self.status = "Сначала откройте или создайте проект".to_string();
            return false;
        };
        let patch = PagePatch {
            content: Some(self.editor.document().to_html()),
            ..Default::default()
        };
        let before = PageRowsVersion::read(&project.db);
        match project.db.update_page(project.page_id, &patch) {
            Ok(()) => {
                self.editor_dirty_since = None;
                if let Some(html) = patch.content { self.remember_saved_editor_html(html); }
                self.refresh_saved_page(before);
                self.status = "Сохранено".to_string();
                true
            }
            Err(e) => {
                self.page_save_failed(e, false);
                false
            }
        }
    }

    /// Сохраняет все активные редакторы перед ручной командой, сменой проекта или закрытием.
    fn save_all_now(&mut self) -> bool {
        if !self.finish_pending_map_work() { return false; }
        if !self.finish_marker_rename(true) { return false; }
        let mut errors = Vec::new();
        if self.quick_edit_open() && !self.persist_board_quick() { return false; }
        if self.project.is_some() && !self.save_project() { errors.push(self.status.clone()); }
        if self.object_dirty_since.is_some() && !self.save_world_object_now(false) { errors.push(self.status.clone()); }
        if self.card_edit.is_some() && !self.persist_card_edit(false) { errors.push(self.status.clone()); }
        // Изменения карты уже фиксируются её обработчиками при каждой операции;
        // не записываем пустую модель, если пользователь ещё не открывал карту.
        if errors.is_empty() {
            if self.project.is_some() { self.status = "Все изменения сохранены".to_string(); }
            true
        } else {
            self.status = errors.join("; ");
            false
        }
    }

    fn is_main_window(&self, id: iced::window::Id) -> bool {
        self.main_window_id == Some(id) || self.main_window_opening == Some(id)
    }

    /// The single cooperative shutdown gate, shared by native X and menu/keyboard
    /// Quit. All windows and the editor remain alive on a failed flush.
    fn request_shutdown(&mut self) -> bool {
        if self.shutdown != ShutdownState::Running { return true; }
        if !self.save_all_now() { return false; }
        if self.detached_position_dirty_since.take().is_some() {
            self.settings.save();
        }
        self.shutdown = ShutdownState::Approved;
        true
    }

    /// Выполняет отложенное сохранение документа, объекта Мира и открытой карточки.
    fn run_autosave(&mut self, now: Instant) {
        if self.detached_position_dirty_since.is_some_and(|t| now.duration_since(t) >= Duration::from_millis(350)) {
            self.settings.save();
            self.detached_position_dirty_since = None;
        }
        if self.editor_dirty_since.is_some_and(|t| now.duration_since(t) >= Duration::from_millis(700)) {
            self.save_project_automatic();
        }
        if self.object_dirty_since.is_some_and(|t| now.duration_since(t) >= Duration::from_millis(650)) {
            self.save_world_object_now(true);
        }
        if self.card_dirty_since.is_some_and(|t| now.duration_since(t) >= Duration::from_millis(350)) {
            self.persist_card_edit(false);
        }
    }

    fn save_project_automatic(&mut self) {
        let Some(project) = &self.project else { self.editor_dirty_since = None; return; };
        let html = self.editor.document().to_html();
        if self.editor_saved_html.as_ref().is_some_and(|(path, id, saved)| {
            path == project.db.path() && *id == project.page_id && saved == &html
        }) {
            match project.db.page_exists(project.page_id) {
                Ok(true) => {
                    self.editor_dirty_since = None;
                    self.page_recovery_needed = false;
                    self.refresh_pages_if_changed();
                }
                Ok(false) => self.mark_missing_editor_page(),
                Err(error) => self.page_save_failed(error, true),
            }
            return;
        }
        let patch = PagePatch { content: Some(html), ..Default::default() };
        let before = PageRowsVersion::read(&project.db);
        match project.db.update_page(project.page_id, &patch) {
            Ok(()) => {
                self.editor_dirty_since = None;
                if let Some(html) = patch.content { self.remember_saved_editor_html(html); }
                self.refresh_saved_page(before);
                self.status = "Изменения страницы сохранены автоматически".to_string();
            }
            Err(e) => self.page_save_failed(e, true),
        }
    }

    fn save_world_object_now(&mut self, automatic: bool) -> bool {
        let Some(id) = self.selected_object else { self.object_dirty_since = None; return true; };
        let Some(project) = &self.project else { self.object_dirty_since = None; return false; };
        let extra_json = match normalize_world_extra_json(&self.object_extra_json.text()) {
            Ok(value) => value,
            Err(error) => {
                self.object_dirty_since = Some(Instant::now());
                self.status = format!("Дополнительные данные не сохранены: {error}");
                return false;
            }
        };
        let patch = WorldObjectPatch {
            name: Some(if self.object_name.trim().is_empty() { "Без названия".to_string() } else { self.object_name.trim().to_string() }),
            short_description: Some(self.object_short.clone()),
            description: Some(self.object_desc.clone()),
            extra_json: Some(extra_json.clone()),
            ..Default::default()
        };
        match project.db.update_world_object(id, &patch) {
            Ok(()) => {
                self.object_dirty_since = None;
                if let Some(object) = self.objects.iter_mut().find(|object| object.id == id) {
                    object.name = patch.name.clone().unwrap_or_default();
                    object.short_description = patch.short_description.clone().unwrap_or_default();
                    object.description = patch.description.clone().unwrap_or_default();
                    object.extra_json = extra_json;
                }
                self.refresh_linked_board_objects(id);
                self.map_world_object_names.insert(id, patch.name.clone().unwrap_or_default());
                if automatic { self.status = "Изменения объекта Мира сохранены автоматически".to_string(); }
                true
            }
            Err(e) => {
                self.object_dirty_since = Some(Instant::now());
                self.status = format!("Ошибка автосохранения объекта: {e}");
                false
            },
        }
    }

    fn card_edit_fingerprint(&self) -> Option<String> {
        self.card_edit.as_ref().map(|edit| format!("{}\u{1f}{}\u{1f}{:?}\u{1f}{:?}", edit.title, edit.content.text(), (&edit.fields, edit.choice_lines.as_ref().map(|v| v.text())), edit.custom))
    }

    /// Создаёт контейнер «Диалог» и последовательность узлов «Реплика» из вставленного сценария.
    /// Формат полностью совпадает с Python: «Имя: текст», ремарки в [квадратных скобках],
    /// обычные строки без говорящего не теряются.
    fn create_dialogue_from_script(&mut self) {
        let title = self.dialogue_import_title.trim().to_string();
        if title.is_empty() {
            self.status = "Введите название диалога".to_string();
            return;
        }
        let script = self.dialogue_import_script.text();
        let utterances = parse_dialogue_script(&script);
        if utterances.is_empty() {
            self.status = "Добавьте хотя бы одну реплику или строку сценария".to_string();
            return;
        }
        let Some(project) = &self.project else {
            self.status = "Сначала откройте или создайте проект".to_string();
            return;
        };
        let Ok(Some(board)) = project.db.get_default_board() else {
            self.status = "В проекте нет доски".to_string();
            return;
        };

        // Новая цепочка ставится справа от выбранной карточки. Если ничего не выбрано,
        // создаётся справа от существующего содержимого доски, чтобы импорт не накрыл его.
        let (start_x, start_y) = if let Some(card) = self.graph_cards.iter().find(|card| Some(card.id) == self.selected) {
            (card.x + card.width + 170.0, card.y)
        } else {
            let right_edge = self.graph_cards.iter()
                .map(|card| card.x + card.width)
                .fold(80.0_f64, f64::max);
            (right_edge + 170.0, 80.0)
        };

        let result = project.db.create_dialogue_sequence(
            board.id,
            &title,
            self.dialogue_import_purpose.trim(),
            &utterances,
            start_x,
            start_y,
        );
        match result {
            Ok((dialogue_id, line_ids)) => {
                self.dialogue_import_open = false;
                self.dialogue_import_script = text_editor::Content::new();
                self.dialogue_import_title = "Новый диалог".to_string();
                self.dialogue_import_purpose.clear();
                self.load_graph();
                self.selected = line_ids.last().copied().or(Some(dialogue_id));
                self.status = format!(
                    "Создан диалог «{title}»: {} реплик связаны в последовательность",
                    line_ids.len(),
                );
            }
            Err(error) => self.status = format!("Не удалось создать цепочку диалога: {error}"),
        }
    }

    /// Читает доску проекта: узлы, связи и результат проверки схемы.
    /// Для выбранного узла «Выбор» создаёт сцену на каждый вариант без ветки и связывает её с подписью варианта.
    fn choice_branches(&mut self) {
        if self.card_edit.is_some() && !self.persist_card_edit(true) { return; }

        let Some(id) = self.selected else {
            self.status = "Выберите узел «Выбор» на доске".to_string();
            return;
        };
        let Some(card) = self.graph_cards.iter().find(|c| c.id == id).cloned() else {
            return;
        };
        if !is_answer_card(&card) {
            self.status = "Нужен узел типа «Выбор»".to_string();
            return;
        }
        let extra_text = if card.extra_json.is_empty() { "{}" } else { card.extra_json.as_str() };
        let extra: serde_json::Value = serde_json::from_str(extra_text).unwrap_or(serde_json::Value::Null);
        let options = extra.get("choice_options").cloned().unwrap_or(serde_json::Value::Null);
        let outgoing: Vec<BoardConnection> = self.story_outgoing(id).cloned().collect();
        let missing = missing_choice_options(&options, &outgoing);
        if missing.is_empty() {
            self.status = if writer_world_core::story_graph::normalize_choice_options(&options).is_empty() {
                "Сначала укажите ответы в свойствах выбора или добавьте ветку под доской"
            } else { "У каждого указанного ответа уже есть ветка" }.into();
            return;
        }
        let Some(project) = &self.project else {
            return;
        };
        let Ok(Some(board)) = project.db.get_default_board() else {
            return;
        };
        let x = card.x + card_size(&card).width as f64 + 70.;
        let mut y = card.y;
        let mut slots = Vec::new();
        for _ in &missing {
            // Reserve a vertical column beyond existing cards at this y (no overlap, even on repeated generation).
            let slot = self.board_free_position((x,y));
            slots.push(slot);
            y += 266.;
        }
        let result = (|| -> Result<(), String> {
            let tx = project.db.connection().unchecked_transaction().map_err(|e|e.to_string())?;
            for (option,(x,y)) in missing.iter().zip(slots) {
                let scene = project.db.create_board_card(board.id,option,"scene",x,y).map_err(|e|e.to_string())?;
                let spec = ConnectionSpec {connection_type:"choice".into(),label:option.clone(),..Default::default()};
                project.db.create_board_connection(board.id,id,scene,&spec).map_err(|e|e.to_string())?;
            }
            tx.commit().map_err(|e|e.to_string())
        })();
        match result {
            Ok(()) => { self.load_graph(); self.fit_board(); self.status = format!("Создано веток: {}",missing.len()); }
            Err(e) => self.status = format!("Ветки не созданы: {e}"),
        }
    }

    /// Расставляет сюжетные узлы слева направо по связям и сохраняет позиции (карточки атласа не трогаются).
    fn flow_layout(&mut self) {
        let Some(project) = &self.project else {
            self.status = "Сначала откройте или создайте проект".to_string();
            return;
        };
        let Ok(Some(board)) = project.db.get_default_board() else {
            self.status = "В проекте нет доски".to_string();
            return;
        };
        let (Ok(cards), Ok(edges)) = (project.db.list_board_cards(board.id), project.db.list_board_connections(board.id))
        else {
            self.status = "Ошибка чтения доски".to_string();
            return;
        };
        let options = FlowLayoutOptions { start_x: 80.0, start_y: 80.0, ..Default::default() };
        let positions = calculate_flow_layout(&cards, &edges, options);
        let mut moved = 0usize;
        for (id, (x, y)) in &positions {
            let patch = BoardCardPatch { x: Some(*x), y: Some(*y), ..Default::default() };
            if project.db.update_board_card(*id, &patch).is_ok() {
                moved += 1;
            }
        }
        self.load_graph();
        self.status = format!("Авторасположено сюжетных узлов: {moved}");
    }

    /// Читает переменные сюжета выбранной доски.
    fn load_vars(&mut self) {
        let Some(project) = &self.project else {
            self.variables.clear();
            return;
        };
        let Ok(Some(board)) = project.db.get_default_board() else {
            return;
        };
        if let Ok(list) = project.db.list_story_variables(board.id) {
            self.variables = list;
        }
    }

    /// Добавляет переменную: имя обязательно, начальное значение по типу, если не задано.
    fn add_var(&mut self) {
        let name = self.var_name.trim().to_string();
        if name.is_empty() {
            self.status = "Введите имя переменной".to_string();
            return;
        }
        let value_type = self.var_type.clone();
        let initial = if self.var_initial.trim().is_empty() {
            match value_type.as_str() {
                "boolean" => "false",
                "number" => "0",
                _ => "",
            }
            .to_string()
        } else {
            self.var_initial.trim().to_string()
        };
        if value_type == "boolean" && !["true", "false", "да", "нет", "1", "0"].contains(&initial.to_lowercase().as_str()) {
            self.status = "Для логической переменной используйте true или false".to_string();
            return;
        }
        if value_type == "number" && initial.replace(',', ".").parse::<f64>().is_err() {
            self.status = "Для числовой переменной введите число".to_string();
            return;
        }
        let Some(project) = &self.project else {
            self.status = "Сначала откройте или создайте проект".to_string();
            return;
        };
        let Ok(Some(board)) = project.db.get_default_board() else {
            return;
        };
        let description = self.var_description.trim().to_string();
        let result = project.db.create_story_variable(board.id, &name, &value_type, &initial, &description);
        match result {
            Ok(_) => {
                self.var_name.clear();
                self.var_initial.clear();
                self.var_description.clear();
                self.load_vars();
                self.status = format!("Переменная добавлена: {name}");
            }
            Err(e) => self.status = format!("Не удалось добавить переменную: {e}"),
        }
    }

    /// Заполняет форму выбранной переменной, как StoryVariablesDialog._edit в Python.
    fn begin_var_edit(&mut self, id: i64) {
        let Some(variable) = self.variables.iter().find(|item| item.id == id) else {
            self.status = "Переменная больше не существует".to_string();
            return;
        };
        self.var_edit_id = Some(id);
        self.var_name = variable.name.clone();
        self.var_type = variable.value_type.clone();
        self.var_initial = variable.initial_value.clone();
        self.var_description = variable.description.clone();
    }

    /// Сохраняет все четыре поля переменной через частичное обновление SQLite.
    fn save_var_edit(&mut self) {
        let Some(id) = self.var_edit_id else { return; };
        let name = self.var_name.trim().to_string();
        let value_type = self.var_type.clone();
        let value = self.var_initial.trim().to_string();
        if name.is_empty() {
            self.status = "Введите имя переменной".to_string();
            return;
        }
        if value_type == "boolean" && !["true", "false", "да", "нет", "1", "0"].contains(&value.to_lowercase().as_str()) {
            self.status = "Для логической переменной используйте true или false".to_string();
            return;
        }
        if value_type == "number" && value.replace(',', ".").parse::<f64>().is_err() {
            self.status = "Для числовой переменной введите число".to_string();
            return;
        }
        let patch = StoryVariablePatch {
            name: Some(name.clone()),
            value_type: Some(value_type),
            initial_value: Some(value),
            description: Some(self.var_description.trim().to_string()),
        };
        let result = self.project.as_ref().map(|project| project.db.update_story_variable(id, &patch));
        match result {
            Some(Ok(())) => {
                self.var_edit_id = None;
                self.var_name.clear();
                self.var_initial.clear();
                self.var_description.clear();
                self.load_vars();
                self.status = format!("Переменная обновлена: {name}");
            }
            Some(Err(error)) => self.status = format!("Не удалось сохранить переменную: {error}"),
            None => self.status = "Сначала откройте или создайте проект".to_string(),
        }
    }

    fn cancel_var_edit(&mut self) {
        self.var_edit_id = None;
        self.var_name.clear();
        self.var_initial.clear();
        self.var_description.clear();
        self.var_type = "boolean".to_string();
    }

    /// Форма пакетного импорта диалога, повторяющая Python DialogueBatchDialog.
    fn dialogue_import_panel(&self) -> Element<'_, Message> {
        if !self.dialogue_import_open {
            return Column::new().into();
        }
        let parsed_count = parse_dialogue_script(&self.dialogue_import_script.text()).len();
        let script_editor = text_editor(&self.dialogue_import_script)
            .placeholder("Арина: Где ты был?\nИлья: В старом порту.\n[Арина отворачивается]\nАрина: Тогда нам нужно поговорить.")
            .height(Length::Fixed(160.0))
            .on_action(Message::DialogueImportEdit);
        container(
            column![
                row![
                    panel_heading("Создать диалог по сценарию"),
                    horizontal_space(),
                    text(format!("Реплик: {parsed_count}")).size(FONT_SMALL).color(pal_muted()),
                ],
                text_input("Название диалога", &self.dialogue_import_title).padding([6.5, 8.0]).style(input_style)
                    .on_input(Message::DialogueImportTitleInput)
                    .width(Length::Fill),
                text_input("Цель / контекст (необязательно)", &self.dialogue_import_purpose).padding([6.5, 8.0]).style(input_style)
                    .on_input(Message::DialogueImportPurposeInput)
                    .width(Length::Fill),
                script_editor,
                text("Формат: Имя персонажа: реплика. Ремарка в [скобках] относится к следующей реплике. Строки без двоеточия также сохраняются.")
                    .size(FONT_SMALL).color(pal_muted()),
                row![
                    horizontal_space(),
                    text_btn("Отмена", Message::DialogueImportCancel),
                    text_btn("Создать цепочку", Message::DialogueImportCreate),
                ].spacing(6),
            ]
            .spacing(7)
            .padding(8),
        )
        .width(Length::Fill)
        .style(|_theme| container::Style {
            background: Some(Background::Color(pal_panel_alt())),
            border: Border { color: pal_border(), width: 1.0, radius: 4.0.into() },
            ..Default::default()
        })
        .into()
    }

    /// Полоса переменных: список, добавление и редактирование (Python StoryVariablesDialog).
    fn variables_panel(&self) -> Element<'_, Message> {
        if !self.vars_open {
            return Column::new().into();
        }
        let mut list = Column::new().spacing(2);
        for variable in &self.variables {
            let type_label = match variable.value_type.as_str() {
                "boolean" => "логическая", "number" => "число", "text" => "текст", _ => variable.value_type.as_str(),
            };
            let mut item = row![
                text(format!("{}   ·   {} = {}", variable.name, type_label, variable.initial_value)).size(FONT_UI),
                horizontal_space(),
                text_btn("Изменить", Message::VarEdit(variable.id)),
                text_btn("Удалить", Message::VarDelete(variable.id)),
            ].spacing(6);
            if !variable.description.trim().is_empty() {
                item = item.push(text(variable.description.clone()).size(FONT_SMALL).color(pal_muted()));
            }
            list = list.push(item);
        }
        let types: Vec<String> = vec!["boolean".to_string(), "number".to_string(), "text".to_string()];
        let editing = self.var_edit_id.is_some();
        let secondary_action: Element<'_, Message> = if editing {
            text_btn("Отмена", Message::VarCancelEdit).into()
        } else {
            text("Условия читают переменные; действия описывают их изменение.").size(FONT_SMALL).color(pal_muted()).into()
        };
        let form = column![
            row![
                text_input("Имя", &self.var_name).padding([6.5, 8.0]).style(input_style).on_input(Message::VarNameInput).width(Length::Fixed(160.0)),
                pick_list(types, Some(self.var_type.clone()), Message::VarTypePicked).width(Length::Fixed(110.0)).style(combo_style).menu_style(combo_menu_style).padding([6.5, 10.0]),
                text_input("Начальное значение", &self.var_initial).padding([6.5, 8.0]).style(input_style).on_input(Message::VarInitialInput).width(Length::Fixed(160.0)),
            ].spacing(4),
            text_input("Описание переменной", &self.var_description).padding([6.5, 8.0]).style(input_style).on_input(Message::VarDescriptionInput).width(Length::Fill),
            row![
                text_btn(if editing { "Сохранить" } else { "Добавить" }, if editing { Message::VarSave } else { Message::VarAdd }),
                secondary_action,
            ].spacing(6),
        ].spacing(5);
        container(
            column![panel_heading("Переменные сюжета"), scrollable(list).height(Length::Shrink), form].spacing(6).padding(6),
        )
        .width(Length::Fill)
        .style(|_theme| container::Style { background: Some(Background::Color(pal_panel())), ..Default::default() })
        .into()
    }


    /// Заменяет картинку перед курсором новым файлом с тем же размером.
    fn replace_image(&mut self) {
        let Some((_, width, height)) = self.editor.image_before_cursor() else {
            self.status = "Поставьте курсор сразу после картинки".to_string();
            return;
        };
        let Some(path) = self.ask_image(Message::CtxAction(CtxAction::ImageReplace, 0))
        else {
            return;
        };
        let src = match &self.project {
            Some(project) => match project.db.add_asset(&path) {
                Ok(stored) => stored,
                Err(e) => {
                    self.status = format!("Не удалось скопировать картинку: {e}");
                    return;
                }
            },
            None => match url::Url::from_file_path(&path) {
                Ok(url) => url.to_string(),
                Err(_) => return,
            },
        };
        self.editor.delete_backward();
        self.editor.insert_image(&src, width, height);
        self.image_handles = self.collect_handles();
    }

    /// Список меток карты: поиск по названию и типу, цветовой индикатор и переход к метке.
    fn marker_browser_panel(&self) -> Element<'_, Message> {
        if !self.browser_open {
            return Column::new().into();
        }
        let mut markers: Vec<_> = self.map.markers.iter()
            .filter(|marker| map_marker_matches_query(marker, &self.map_marker_search))
            .collect();
        markers.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
        let visible_count = markers.len();
        let total_count = self.map.markers.len();
        let mut list = Column::new().spacing(3);
        for marker in markers {
            let selected = self.map_selected.as_deref() == Some(marker.id.as_str());
            let color = map_marker_display_color(marker);
            let kind = map_marker_kind_label(&marker.kind);
            let title = text(marker.title.clone()).size(FONT_UI);
            let details = text(if marker.image_path.is_empty() { kind.to_string() } else { format!("{} · Изображение", kind) })
                .size(FONT_SMALL);
            // Inherit text_color from the button for the active row, including hover.
            let (details, arrow) = if selected {
                (details, text("●").size(FONT_SMALL))
            } else {
                (details.color(pal_muted()), text("›").size(FONT_SMALL).color(pal_muted()))
            };
            let row_content = row![
                text("●").size(17).color(color),
                Column::new().spacing(1).push(title).push(details),
                horizontal_space(),
                arrow,
            ].spacing(8).align_y(iced::alignment::Vertical::Center);
            list = list.push(
                button(row_content)
                    .width(Length::Fill)
                    .padding([6, 8])
                    .style(ui_btn_style(selected))
                    .on_press(Message::MarkerPick(marker.id.clone())),
            );
        }
        if total_count == 0 {
            list = list.push(panel_heading("Пока нет меток. Выберите значок «Добавить место» и укажите точку на карте."));
        } else if visible_count == 0 {
            list = list.push(panel_heading("По названию или типу ничего не найдено."));
        }
        let search = text_input("Название или тип…", &self.map_marker_search).id(text_input::Id::new("map-search"))
            .padding([6.5, 8.0]).style(input_style)
            .on_input(Message::MapMarkerSearchInput);
        let mut search_row = Row::new().spacing(4).push(search.width(Length::Fill));
        if !self.map_marker_search.is_empty() {
            search_row = search_row.push(text_btn("Очистить", Message::MapMarkerSearchClear));
        }
        container(column![
            text(format!("Поиск мест · {visible_count} из {total_count}")).size(FONT_SMALL).color(pal_muted()),
            search_row,
            scrollable(list).height(Length::Fixed(220.0)),
        ].spacing(6).padding(6))
            .width(Length::Fill)
            .style(|_theme| container::Style {
                background: Some(Background::Color(pal_panel())),
                ..Default::default()
            })
            .into()
    }

    fn load_graph(&mut self) {
        self.ensure_file(RowKind::Space);
        let Some(project) = &self.project else {
            self.status = "Сначала откройте или создайте проект".to_string();
            return;
        };
        let board = match project.db.get_default_board() {
            Ok(Some(board)) => board,
            _ => {
                self.status = "В проекте нет доски".to_string();
                return;
            }
        };
        let cards = project.db.list_board_cards(board.id);
        let edges = project.db.list_board_connections(board.id);
        let variables = project.db.list_story_variables(board.id);
        match (cards, edges, variables) {
            (Ok(cards), Ok(edges), Ok(variables)) => {
                self.status = format!("Доска · карточек: {} · связей: {}", cards.len(), edges.len());
                self.variables = variables;
                self.graph_image_handles = self.collect_graph_image_handles(&cards);
                self.graph_cards = cards;
                self.graph_edges = edges;
            }
            _ => self.status = "Ошибка чтения доски".to_string(),
        }
    }

    /// Кэширует изображения связанных объектов «Мира» один раз при загрузке графа.
    fn collect_graph_image_handles(&self, cards: &[BoardCard]) -> HashMap<i64, (ImageHandle, (u32, u32))> {
        let Some(project) = &self.project else { return HashMap::new(); };
        let mut handles = HashMap::new();
        for card in cards.iter().filter(|card| card.linked_object_type == "world") {
            let Some(object_id) = card.linked_object_id else { continue; };
            let Ok(Some(object)) = project.db.get_world_object(object_id) else { continue; };
            if object.image_path.trim().is_empty() { continue; }
            let path = project.db.resolve_asset_path(&object.image_path);
            if path.is_file() {
                if let Ok(dimensions) = image::image_dimensions(&path) {
                    handles.insert(card.id, (ImageHandle::from_path(path), dimensions));
                }
            }
        }
        handles
    }

    fn set_card_type(&mut self, id: i64, key: &str) {
        let Some(project) = &self.project else { return };
        let color = story_node_type(key).map(|info| info.color.to_string()).unwrap_or_default();
        let patch = BoardCardPatch {
            card_type: Some(key.to_string()),
            color: Some(color),
            ..Default::default()
        };
        match project.db.update_board_card(id, &patch) {
            Ok(()) => {
                self.status = format!("Тип карточки: {}", story_node_type(key).map_or(key, |info| info.title));
                self.load_graph();
            }
            Err(e) => self.status = format!("Не удалось сменить тип: {e}"),
        }
    }

    fn set_edge_type(&mut self, id: i64, kind: &str) {
        let Some(project) = &self.project else { return };
        let patch = ConnectionPatch { connection_type: Some(kind.to_string()), ..Default::default() };
        match project.db.update_board_connection(id, &patch) {
            Ok(()) => self.load_graph(),
            Err(e) => self.status = format!("Не удалось сменить тип связи: {e}"),
        }
    }

    fn set_edge_anchors(&mut self, id: i64, source: &str, target: &str) {
        let source = normalize_graph_anchor(source);
        let target = normalize_graph_anchor(target);
        let patch = ConnectionPatch {
            source_anchor: Some(source.to_string()),
            target_anchor: Some(target.to_string()),
            ..Default::default()
        };
        let Some(project) = &self.project else { return };
        match project.db.update_board_connection(id, &patch) {
            Ok(()) => self.load_graph(),
            Err(e) => self.status = format!("Не удалось изменить точки соединения: {e}"),
        }
    }

    fn save_edge_label(&mut self) {
        let Some(edit) = self.edge_edit.take() else { return };
        let Some(project) = &self.project else { return };
        let patch = ConnectionPatch { label: Some(edit.label.trim().to_string()), ..Default::default() };
        match project.db.update_board_connection(edit.id, &patch) {
            Ok(()) => self.load_graph(),
            Err(e) => {
                self.status = format!("Не удалось сохранить подпись: {e}");
                self.edge_edit = Some(edit);
            }
        }
    }

    /// Новая карточка выбранного типа; цвет берётся из типа.
    fn add_card_of_type(&mut self, key: &str) {
        let Some(project) = &self.project else {
            self.status = "Сначала откройте или создайте проект".to_string();
            return;
        };
        let Ok(Some(board)) = project.db.get_default_board() else {
            self.status = "В проекте нет доски".to_string();
            return;
        };
        let info = story_node_type(key);
        let title = info.map_or("Новая карточка", |info| info.title);
        let (x, y) = self.board_free_position(self.board_view_origin());
        match project.db.create_board_card(board.id, title, key, x, y) {
            Ok(id) => {
                let dimensions = new_story_dimensions(key);
                let patch = BoardCardPatch {
                    width: dimensions.map(|size|size.0),
                    height: dimensions.map(|size|size.1),
                    color: info.map(|info| info.color.to_string()),
                    ..Default::default()
                };
                let _ = project.db.update_board_card(id, &patch);
                self.load_graph();
                self.selected = Some(id);
                self.board_multi.clear();
                self.board_multi.insert(id);
                self.selected_edge = None;
                self.focus_board_card(id);
                self.status = format!("Добавлена карточка «{title}»");
            }
            Err(e) => self.status = format!("Не удалось добавить карточку: {e}"),
        }
    }

    fn add_node(&mut self) { self.add_card_of_type("scene"); }

    fn drag_move(&mut self, x: f32, y: f32) {
        if self.port_from.is_some() || (self.link_mode && self.link_from.is_some()) {
            self.port_pointer = Some((x, y));
            return;
        }
        if let Some(band) = self.board_band.as_mut() {
            band.1 = Point::new(x, y);
            return;
        }
        let Some(drag) = &self.drag else {
            return;
        };
        let (id, nx, ny) = (drag.id, x - drag.dx, y - drag.dy);
        let Some(primary) = self.graph_cards.iter().find(|c| c.id == id) else {
            return;
        };
        // Вся выделенная группа сдвигается на то же смещение, что и захваченная карточка.
        let (dx, dy) = (nx - primary.x as f32, ny - primary.y as f32);
        for card in self.graph_cards.iter_mut() {
            if card.id == id || self.board_multi.contains(&card.id) {
                card.x += dx as f64;
                card.y += dy as f64;
            }
        }
    }

    /// Проверка сюжетной схемы: результаты открываются отдельной панелью, а не строкой статуса.
    fn open_flow_report(&mut self) {
        if self.graph_cards.is_empty() {
            self.status = "На доске пока нет карточек для проверки".to_string();
            return;
        }
        let findings = validate_story_flow(&self.graph_cards, &self.graph_edges, &self.variables);
        let report: Vec<(Level, String)> = findings.into_iter().map(|f| (f.level, f.message)).collect();
        self.flow_report = Some(report);
    }

    fn select_board_edge(&mut self, id: i64) {
        self.selected = None;
        self.board_multi.clear();
        self.selected_edge = Some(id);
    }

    /// Удаляет только выбранную связь доски, никогда не затрагивая карточки.
    fn delete_selected_edge(&mut self) {
        let Some(id) = self.selected_edge.take() else { return };
        let Some(project) = &self.project else { return };
        if matches!(self.ctx, Some(CtxMenu::BoardEdge(_))) { self.ctx = None; }
        match project.db.delete_board_connection(id) {
            Ok(()) => {
                self.load_graph();
                self.status = "Связь удалена".to_string();
            }
            Err(e) => self.status = format!("Не удалось удалить связь: {e}"),
        }
    }

    /// Открывает редактор выбранной карточки с её текущим названием и текстом.
    fn open_card_edit(&mut self) {
        if self.card_edit.is_some() { self.persist_card_edit(false); }
        let Some(id) = self.selected else {
            self.status = "Сначала выберите карточку".to_string();
            return;
        };
        let Some(card) = self.graph_cards.iter().find(|c| c.id == id) else { return };
        let values = card_field_values(&card.extra_json);
        let fields = story_field_specs(&card.card_type)
            .iter()
            .filter(|(key, _)| *key != "choice_options")
            .map(|(key, label)| {
                let value = values.get(*key).and_then(|v| v.as_str()).unwrap_or("").to_string();
                (key.to_string(), label.to_string(), value)
            })
            .collect();
        let custom = match values.get("custom_fields") {
            Some(serde_json::Value::Array(items)) => items
                .iter()
                .map(|item| {
                    (
                        item.get("label").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                        item.get("value").and_then(|v| v.as_str()).unwrap_or("").to_string(),
                    )
                })
                .collect(),
            _ => Vec::new(),
        };
        self.card_edit = Some(CardEdit {
            id,
            title: card.title.clone(),
            content: text_editor::Content::with_text(&card.content),
            choice_lines: (card.card_type == "choice").then(|| text_editor::Content::with_text(
                &writer_world_core::story_graph::normalize_choice_options(values.get("choice_options").unwrap_or(&Value::Null)).join("\n"))),
            fields,
            custom,
        });
        self.card_dirty_since = None;
    }

    fn save_card_edit(&mut self) {
        let _ = self.persist_card_edit(true);
    }

    /// Сохраняет текущую карточку; при автосохранении оставляет редактор открытым.
    fn persist_card_edit(&mut self, close_after: bool) -> bool {
        let Some(edit) = self.card_edit.as_ref() else { return true; };
        let id = edit.id;
        let title = edit.title.trim().to_string();
        let content = edit.content.text().trim_end().to_string();
        let fields = edit.fields.clone();
        let custom_fields = edit.custom.clone();
        let Some(project) = &self.project else { return false; };
        let current = self.graph_cards.iter().find(|c| c.id == id).map(|c| c.extra_json.clone()).unwrap_or_default();
        let mut values = card_field_values(&current);
        if let Some(lines) = &edit.choice_lines {
            use writer_world_core::story_graph::normalize_choice_options;
            let before = normalize_choice_options(values.get("choice_options").unwrap_or(&Value::Null));
            let after = normalize_choice_options(&Value::String(lines.text()));
            if before != after {
                let Some(card)=self.graph_cards.iter().find(|c|c.id==id) else { self.status="Карточка больше не существует".into(); return false; };
                let old=board_cards::answer_entries(card,&self.graph_cards,&self.graph_edges).len();
                let mut next=card.clone(); let mut proposed=values.clone();
                proposed.insert("choice_options".into(),json!(&after));
                next.extra_json=Value::Object(proposed).to_string();
                let count=board_cards::answer_entries(&next,&self.graph_cards,&self.graph_edges).len();
                if count > MAX_AUTHORED_ANSWERS && count > old {
                    self.status="У карточки не может быть больше десяти новых вариантов".into();
                    return false;
                }
                values.insert("choice_options".into(), json!(after));
            }
        }
        for (key, _label, value) in &fields {
            if value.trim().is_empty() { values.remove(key); }
            else { values.insert(key.clone(), serde_json::Value::String(value.trim().to_string())); }
        }
        let custom: Vec<serde_json::Value> = custom_fields.iter()
            .filter(|(label, value)| !label.trim().is_empty() && !value.trim().is_empty())
            .map(|(label, value)| serde_json::json!({ "label": label.trim(), "value": value.trim() }))
            .collect();
        if custom.is_empty() { values.remove("custom_fields"); }
        else { values.insert("custom_fields".to_string(), serde_json::Value::Array(custom)); }
        let patch = BoardCardPatch {
            title: Some(title),
            content: Some(content),
            extra_json: Some(serde_json::Value::Object(values).to_string()),
            ..Default::default()
        };
        match project.db.update_board_card(id, &patch) {
            Ok(()) => {
                self.card_dirty_since = None;
                self.status = if close_after { "Карточка сохранена" } else { "Изменения карточки сохранены автоматически" }.to_string();
                if close_after { self.card_edit = None; }
                self.load_graph();
                true
            }
            Err(e) => {
                self.card_dirty_since = Some(Instant::now());
                self.status = format!("Не удалось сохранить карточку: {e}");
                false
            },
        }
    }

    /// Отпускание: если тянулась связь — соединяет источник с карточкой под указателем.
    fn graph_drop(&mut self, x: f32, y: f32) {
        if let Some((start, _)) = self.board_band.take() {
            self.finish_board_band(start, Point::new(x, y));
            return;
        }
        let Some(source) = self.port_from.take() else {
            self.drag_release();
            return;
        };
        let moved=self.port_pointer.take().is_some();
        let hit = card_cable_target(&self.graph_cards,&self.graph_edges,Point::new(x,y),self.board_zoom,source,self.choice_cable_label.as_deref());
        let source_anchor = self.board_port_anchor.take();
        match hit {
            Some(target) => {
                let named=self.choice_cable_label.take();
                if let Some(reason)=target.error { self.status=reason; }
                else if let Some(label)=named {
                    self.drop_named_choice(source,&label,target.id,source_anchor,Some(target.anchor));
                } else { self.connect_board_cards(source,target.id,source_anchor,Some(target.anchor)); }
            },
            None => {
                self.board_cable_menu=source_anchor.filter(|_|moved).and_then(|anchor|
                    board_workspace::cable_spawn_menu(&self.graph_cards,&self.graph_edges,source,anchor,Point::new(x,y),self.board_zoom));
                if self.board_cable_menu.is_none() { self.choice_cable_label=None; }
                self.status=if self.board_cable_menu.is_some() { "Выберите, какую карточку создать" }
                    else { "Связь отменена: здесь нельзя поставить новую карточку" }.into();
            }
        }
    }

    fn drag_release(&mut self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        let Some(project) = &self.project else {
            return;
        };
        let mut ids: Vec<i64> = self.board_multi.iter().copied().collect();
        if !ids.contains(&drag.id) {
            ids.push(drag.id);
        }
        for card in self.graph_cards.iter().filter(|c| ids.contains(&c.id)) {
            let patch = BoardCardPatch { x: Some(card.x), y: Some(card.y), ..Default::default() };
            if let Err(e) = project.db.update_board_card(card.id, &patch) {
                self.status = format!("Не сохранилась позиция узла: {e}");
            }
        }
    }

    /// Завершает рамку выделения: выбираются карточки, целиком попавшие в прямоугольник.
    fn finish_board_band(&mut self, start: Point, end: Point) {
        let (min_x, max_x) = (start.x.min(end.x), start.x.max(end.x));
        let (min_y, max_y) = (start.y.min(end.y), start.y.max(end.y));
        let inside: HashSet<i64> = self.graph_cards.iter()
            .filter(|c| {
                let size = card_size(c);
                let (x, y) = (c.x as f32, c.y as f32);
                x >= min_x && y >= min_y && x + size.width <= max_x && y + size.height <= max_y
            })
            .map(|c| c.id)
            .collect();
        if self.modifiers.control() {
            self.board_multi.extend(inside);
        } else {
            self.board_multi = inside;
        }
        self.sync_primary();
    }

    /// Delete deletes one scope only, even if a stale card selection got through.
    fn delete_board_selection(&mut self) {
        if let Some(edge) = self.selected_edge {
            self.select_board_edge(edge);
            self.delete_selected_edge();
            return;
        }
        let Some(project) = &self.project else { return };
        let mut removed_cards = 0;
        let mut failed = None;
        if matches!(self.ctx, Some(CtxMenu::BoardCard(_))) { self.ctx = None; }
        for id in self.board_multi.drain() {
            match project.db.delete_board_card(id) {
                Ok(()) => removed_cards += 1,
                Err(e) => failed = Some(e.to_string()),
            }
        }
        if let Some(edit) = &self.card_edit {
            if self.graph_cards.iter().all(|c| c.id != edit.id) {
                self.card_edit = None;
            }
        }
        self.selected = None;
        self.load_graph();
        self.status = match failed {
            Some(error) => format!("Не всё удалено: {error}"),
            None => format!("Удалено карточек: {removed_cards}"),
        };
    }

    /// Нажатие на узел: выделяет его; в режиме связи соединяет два узла, иначе начинает перетаскивание.
    /// Выделение доски: один узел, Ctrl+клик переключает узел в группе.
    fn sync_primary(&mut self) {
        self.selected = if self.board_multi.len() == 1 {
            self.board_multi.iter().next().copied()
        } else {
            None
        };
    }

    fn graph_press(&mut self, id: i64, dx: f32, dy: f32) {
        if self.link_mode {
            self.selected = Some(id);
            self.selected_edge = None;
            self.graph_link_press(id);
            return;
        }
        self.selected_edge = None;
        if self.modifiers.control() {
            if !self.board_multi.remove(&id) {
                self.board_multi.insert(id);
            }
            self.sync_primary();
            return;
        }
        if !self.board_multi.contains(&id) {
            self.board_multi.clear();
            self.board_multi.insert(id);
        }
        self.selected = Some(id);
        self.drag = Some(GraphDrag { id, dx, dy });
    }

    fn graph_link_press(&mut self, id: i64) {
        match self.link_from.take() {
            None => {
                self.link_from = Some(id);
                self.status = "Выберите второй узел для связи".to_string();
            }
            Some(source) => {
                self.connect_board_cards(source, id, None, None);
            }
        }
    }

    fn delete_selected(&mut self) {
        let Some(id) = self.selected.take() else {
            self.status = "Сначала выберите узел".to_string();
            return;
        };
        let Some(project) = &self.project else {
            return;
        };
        match project.db.delete_board_card(id) {
            Ok(()) => {
                self.link_from = None;
                self.load_graph();
            }
            Err(e) => self.status = format!("Не удалось удалить узел: {e}"),
        }
    }

    fn load_map(&mut self) {
        if !self.finish_pending_map_work() || !self.finish_marker_rename(true) { return; }
        self.refresh_pages_if_changed();
        self.cancel_map_tool();
        self.map_selected = None; self.map_connection_selected = None; self.map_multi.clear();
        self.map_studio.details = false; self.browser_open = false; self.map_marker_search.clear();
        let has_file = self.pages.iter().any(|row| row.kind == RowKind::Map);
        if has_file { self.ensure_file(RowKind::Map); } else { self.active_map_file = None; }
        let Some(project) = &self.project else {
            self.status = "Сначала откройте или создайте проект".to_string();
            return;
        };
        self.map_studio.needs_file = false;
        if !has_file {
            project.db.set_active_map("");
            let retired = project.db.get_project_setting("ww_first_map").ok().flatten() == Some(json!(true));
            // No persistence merely for opening/cancelling the blank atlas. Never revive a removed map.
            if retired || matches!(project.db.get_project_setting(writer_world_core::map_model::SETTING_KEY), Ok(None)) {
                self.map_studio.needs_file = true;
                self.map_studio.read_error = None; self.map_studio.save_error = None;
                self.map = MapData::default(); self.refresh_map_image_handles(); self.refresh_map_world_object_names();
                self.map_offset=(0.,0.); self.map_zoom=1.;
                return;
            }
        }
        let key = format!("{}{}", writer_world_core::map_model::SETTING_KEY, project.db.map_suffix());
        self.map_studio.read_error = None; self.map_studio.save_error = None;
        match project.db.get_project_setting(&key) {
            Ok(value) if map_workspace::readable(value.as_ref()) => {
                self.map = MapData::from_value(value);
                self.refresh_map_image_handles(); self.refresh_map_world_object_names();
            }
            result => {
                self.map_studio.read_error = Some(result.err().map(|e| e.to_string()).unwrap_or_else(|| "Данные карты имеют неизвестный формат.".into()));
                self.map = MapData::default();
                self.status = "Не удалось открыть карту. Сохранённые данные не изменены.".into();
            }
        }
    }

    /// Загружает только используемые картой изображения; декодирование не повторяется при каждом кадре.
    fn refresh_map_image_handles(&mut self) {
        let Some(project) = &self.project else {
            self.map_image_handles.clear();
            self.map_image_sizes.clear();
            return;
        };
        let mut sources = HashSet::new();
        if !self.map.background_asset.is_empty() { sources.insert(self.map.background_asset.clone()); }
        for marker in &self.map.markers {
            if !marker.image_path.is_empty() { sources.insert(marker.image_path.clone()); }
        }
        let mut handles = HashMap::new();
        let mut sizes = HashMap::new();
        for source in sources {
            let path = project.db.resolve_asset_path(&source);
            if !path.is_file() { continue; }
            if let Ok((width, height)) = image::image_dimensions(&path) {
                handles.insert(source.clone(), ImageHandle::from_path(path));
                sizes.insert(source, (width, height));
            }
        }
        self.map_image_handles = handles;
        self.map_image_sizes = sizes;
    }

    fn commit_map_background(&mut self, path: &str) -> bool {
        if !self.map_mutation_allowed() { return false; }
        let old = std::mem::replace(&mut self.map.background_asset, path.trim().to_string());
        if self.save_map() {
            self.refresh_map_image_handles();
            true
        } else {
            self.map.background_asset = old;
            false
        }
    }

    fn choose_map_background(&mut self) {
        let Some(path) = self.ask_image(Message::MapChooseBackground) else { return; };
        if !self.map_mutation_allowed() || self.map_drag.is_some() { return; }
        let stored = match self.project.as_ref().map(|p| p.db.add_asset(&path)) {
            Some(Ok(value)) => value,
            Some(Err(e)) => { self.status = format!("Не удалось добавить фон карты: {e}"); return; },
            None => { self.status = "Сначала откройте проект".to_string(); return; }
        };
        if self.commit_map_background(&stored) {
            self.status = "Фоновое изображение карты добавлено в проект".into();
        } else {
            // Assets are content-addressed and may already be referenced by another
            // page, map, object, or process. Never delete them on a failed map write.
            self.status.push_str(". Файл оставлен в ресурсах проекта; повторите выбор изображения.");
        }
    }

    fn clear_map_background(&mut self) -> bool {
        if self.commit_map_background("") {
            self.status = "Фон карты очищен".into();
            true
        } else { false }
    }

    fn choose_selected_marker_image(&mut self) {
        let Some(id) = self.map_selected.clone() else { self.status = "Сначала выберите метку".to_string(); return; };
        let Some(path) = self.ask_image(Message::MapChooseMarkerImage) else { return; };
        if !self.map_mutation_allowed() || self.map_drag.is_some() { return; }
        if self.map.marker(&id).is_none() {
            self.status = "Выбранная метка больше не существует".into();
            return;
        }
        match image::image_dimensions(&path) {
            Ok((width, height)) if width > 0 && height > 0 => {},
            Ok(_) => { self.status = "Изображение метки имеет нулевой размер".to_string(); return; },
            Err(error) => { self.status = format!("Не удалось открыть изображение метки: {error}"); return; },
        }
        let stored = match self.project.as_ref().map(|p| p.db.add_asset(&path)) {
            Some(Ok(value)) => value,
            Some(Err(e)) => { self.status = format!("Не удалось добавить изображение метки: {e}"); return; },
            None => { self.status = "Сначала откройте проект".to_string(); return; }
        };
        match self.commit_map_marker(&id, |map| map.set_marker_image(&id, &stored)) {
            MapMutationResult::Saved => {
                self.refresh_map_image_handles();
                self.status = "Изображение метки сохранено".into();
            }
            MapMutationResult::Rejected => self.status = "Выбранная метка больше не существует".into(),
            MapMutationResult::Failed => self.status.push_str(". Файл оставлен в ресурсах проекта; повторите выбор изображения."),
        }
    }

    fn clear_selected_marker_image(&mut self) {
        let Some(id) = self.map_selected.clone() else { self.status = "Сначала выберите метку".to_string(); return; };
        match self.commit_map_marker(&id, |map| map.set_marker_image(&id, "")) {
            MapMutationResult::Saved => {
                self.refresh_map_image_handles();
                self.status = "Изображение метки удалено".into();
            }
            MapMutationResult::Rejected => self.status = "Выбранная метка больше не существует".into(),
            MapMutationResult::Failed => {}
        }
    }

    /// Вписывает все метки карты в рабочую область, не меняя их координат.
    fn fit_map_content(&mut self) {
        let viewport = self.map_viewport_size();
        let mut points: Vec<(f64, f64)> = self.map.markers.iter().map(|m|(m.x,m.y)).collect();
        for drawing in &self.map.drawings { points.extend(drawing_points(drawing)); }
        if let Some(&(w,h)) = self.map_image_sizes.get(&self.map.background_asset) {
            let scale = (2400.0 / w.max(1) as f64).min(1600.0 / h.max(1) as f64).min(1.0);
            points.extend([(0.,0.),(w as f64 * scale,h as f64 * scale)]);
        }
        let mut x0 = f32::INFINITY; let mut y0 = x0; let mut x1 = -x0; let mut y1 = -x0;
        for (x,y) in points { if x.is_finite() && y.is_finite() {
            x0=x0.min(x as f32); x1=x1.max(x as f32); y0=y0.min(y as f32); y1=y1.max(y as f32);
        }}
        if !x0.is_finite() { self.map_zoom = 1.; self.map_offset=(0.,0.); return; }
        self.map_zoom = ((viewport.width - 48.).max(1.) / (x1-x0).max(1.))
            .min((viewport.height - 48.).max(1.) / (y1-y0).max(1.)).clamp(f32::EPSILON,1.6);
        self.map_offset=((viewport.width-(x0+x1)*self.map_zoom)*0.5,(viewport.height-(y0+y1)*self.map_zoom)*0.5);
        self.status = "Карта вписана в рабочую область".into();
    }

    /// Пересчитывает экранное смещение камеры после изменения масштаба.
    fn recenter_selected_map_marker(&mut self) {
        let Some(id) = self.map_selected.as_deref() else { return; };
        let Some(marker) = self.map.marker(id) else { return; };
        let viewport = self.map_viewport_size();
        self.map_offset = (
            viewport.width * 0.5 - marker.x as f32 * self.map_zoom,
            viewport.height * 0.5 - marker.y as f32 * self.map_zoom,
        );
    }

    fn map_mutation_allowed(&mut self) -> bool {
        if self.project.is_none() {
            self.status = "Сначала откройте проект".into();
            return false;
        }
        if self.map_studio.read_error.is_some() {
            self.status = "Карта недоступна для редактирования. Данные не изменены.".into();
            return false;
        }
        if self.pending_map_stroke.is_some() {
            self.status = "Сначала сохраните или отмените несохранённый штрих".into();
            return false;
        }
        true
    }

    fn map_save_failed(&mut self, error: impl std::fmt::Display) -> bool {
        let error = error.to_string();
        self.status = format!("Не удалось сохранить карту: {error}");
        self.map_studio.save_error = Some(error);
        false
    }

    fn save_map(&mut self) -> bool {
        if !self.map_mutation_allowed() { return false; }
        if self.map_drag.is_some() { return self.map_save_failed("Сначала завершите перемещение метки"); }
        let Some(project) = &self.project else { return false; };
        let value = self.map.to_value();
        if self.map_studio.needs_file {
            if self.active_map_file.is_some() {
                return self.map_save_failed("Исходная карта изменилась. Откройте её снова.");
            }
            return match project.db.create_map_file_verified(None, Some(value)) {
                Ok((id, suffix)) => {
                    project.db.set_active_map(&suffix);
                    self.active_map_file = Some(id);
                    self.map_studio.needs_file = false;
                    self.map_studio.save_error = None;
                    self.refresh_pages();
                    if !self.open_tabs.contains(&id) { self.open_tabs.push(id); }
                    true
                }
                Err(error) => self.map_save_failed(error),
            };
        }
        let merge = |current, previous: Option<&Value>| {
            if !map_workspace::readable(previous) {
                return Err(writer_world_core::error::Error::Validation("Данные карты имеют неизвестный формат".into()));
            }
            Ok(map_workspace::keep_legacy_fields(current, previous))
        };
        let result = if let Some(id) = self.active_map_file {
            project.db.write_map_workspace_verified(Some(id), value, merge)
        } else {
            project.db.write_legacy_map_workspace_verified(value, merge)
        };
        match result {
            Ok(()) => { self.map_studio.save_error = None; true }
            Err(error) => self.map_save_failed(error),
        }
    }

    /// Keep only the changed record, not the entire map (drawings can be huge).
    fn commit_map_marker(&mut self, id: &str, change: impl FnOnce(&mut MapData) -> bool) -> MapMutationResult {
        if !self.map_mutation_allowed() { return MapMutationResult::Failed; }
        let Some(index) = self.map.markers.iter().position(|marker| marker.id == id) else {
            return MapMutationResult::Rejected;
        };
        let original = self.map.markers[index].clone();
        if !change(&mut self.map) { return MapMutationResult::Rejected; }
        if self.save_map() { MapMutationResult::Saved } else {
            self.map.markers[index] = original;
            MapMutationResult::Failed
        }
    }

    fn commit_map_connection(&mut self, id: &str, change: impl FnOnce(&mut MapData) -> bool) -> MapMutationResult {
        if !self.map_mutation_allowed() { return MapMutationResult::Failed; }
        let Some(index) = self.map.connections.iter().position(|c| c.get("id").and_then(Value::as_str) == Some(id)) else {
            return MapMutationResult::Rejected;
        };
        let original = self.map.connections[index].clone();
        if !change(&mut self.map) { return MapMutationResult::Rejected; }
        if self.save_map() { MapMutationResult::Saved } else {
            self.map.connections[index] = original;
            MapMutationResult::Failed
        }
    }

    /// Создаёт метку в координатах карты, полученных из позиции указателя на холсте.
    fn add_marker_at(&mut self, x: f64, y: f64) -> Option<String> {
        if self.project.is_none() {
            self.status = "Сначала откройте или создайте проект".to_string();
            return None;
        }
        if !self.map_mutation_allowed() || !self.finish_marker_rename(true) { return None; }
        let mut number = self.map.markers.len() + 1;
        let title = loop {
            let candidate = format!("Место {number}");
            if !self.map.markers.iter().any(|m| m.title == candidate) { break candidate; }
            number += 1;
        };
        let before = self.map.markers.len();
        let id = self.map.add_marker(&title, "location", x, y);
        if !self.save_map() { self.map.markers.truncate(before); return None; }
        self.cancel_map_tool();
        self.browser_open = false;
        self.map_connection_selected = None;
        self.map_connection_title.clear();
        self.map_connection_color_input.clear();
        self.map_connection_source.clear();
        self.map_connection_target.clear();
        self.map_connection_world_object.clear();
        self.map_selected = Some(id.clone());
        self.map_multi.clear();
        self.map_multi.insert(id.clone());
        self.map_marker_color_input.clear();
        self.map_drawing_mode = false;
        self.status = "Метка создана. Введите название или нажмите Enter.".into();
        Some(id)
    }

    /// Контекстный выбор не запускает перетаскивание: открывает панель действий метки.
    fn map_context_select(&mut self, id: String) {
        self.map_context_select_with_group(id, false);
    }

    fn map_context_select_with_group(&mut self, id: String, keep_group: bool) {
        if self.map.marker(&id).is_none() { return; }
        self.cancel_map_tool(); self.browser_open = false; self.map_studio.folded = false;
        self.map_selected = Some(id.clone());
        self.map_connection_selected = None;
        self.map_connection_title.clear();
        self.map_connection_color_input.clear();
        self.map_connection_source.clear();
        self.map_connection_target.clear();
        self.map_connection_world_object.clear();
        if !keep_group || !self.map_multi.contains(&id) { self.map_multi.clear(); }
        self.map_multi.insert(id.clone());
        self.map_marker_color_input = self.map.marker(&id).map(|marker| marker.color.clone()).unwrap_or_default();
        self.map_link_mode = false;
        self.map_link_from = None;
        self.status = "Метка выбрана: действия доступны на панели карты".to_string();
    }

    /// Обновляет кэш имён объектов, на которые могут ссылаться связи карты.
    fn refresh_map_world_object_names(&mut self) {
        let mut names = HashMap::new();
        let Some(project) = &self.project else { self.map_world_object_names.clear(); return; };
        if let Ok(categories) = project.db.list_categories() {
            for category in categories {
                if let Ok(objects) = project.db.list_world_objects(category.id) {
                    for object in objects { names.insert(object.id, object.name); }
                }
            }
        }
        self.map_world_object_names = names;
    }

    /// Открывает связанный объект в панели «Мир», не создавая копию объекта.
    fn open_world_object_from_map(&mut self, id: i64) {
        if self.object_dirty_since.is_some() && !self.save_world_object_now(false) { return; }
        let Some(project) = &self.project else { return; };
        let object = match project.db.get_world_object(id) {
            Ok(Some(object)) => object,
            _ => { self.status = format!("Связанный объект Мира #{id} не найден"); return; }
        };
        self.refresh_world();
        if self.selected_category != Some(object.category_id) {
            self.select_category(object.category_id);
        }
        self.world_mode = true;
        self.select_object(id);
        self.status = format!("Открыт объект Мира: {}", object.name);
    }

    /// Выбирает связь по контекстному нажатию на её линию.
    fn map_context_select_connection(&mut self, id: String) {
        self.cancel_map_tool(); self.browser_open = false; self.map_studio.folded = false;
        let Some(connection) = self.map.connection(&id) else { return; };
        self.map_connection_title = connection.get("title").and_then(serde_json::Value::as_str).unwrap_or("").to_string();
        self.map_connection_color_input = connection.get("color").and_then(serde_json::Value::as_str).unwrap_or("#4C91C7").to_ascii_uppercase();
        let source = connection.get("source_id").and_then(Value::as_str).unwrap_or("");
        let target = connection.get("target_id").and_then(Value::as_str).unwrap_or("");
        let visible_label = |id: &str| {
            if self.map.marker(id).is_some() { self.map_marker_label(id) }
            else { "Метка не найдена".to_string() }
        };
        let (source_label,target_label) = (visible_label(source),visible_label(target));
        self.map_connection_source = source_label;
        self.map_connection_target = target_label;
        self.map_connection_world_object = self.map_connection_world_object_label(connection.get("world_object_id").and_then(serde_json::Value::as_i64));
        self.map_connection_selected = Some(id);
        self.map_selected = None;
        self.map_multi.clear();
        self.map_link_mode = false;
        self.map_link_from = None;
        self.status = "Связь выбрана: можно изменить концы, подпись, цвет или удалить её".to_string();
    }

    fn map_marker_label(&self, id: &str) -> String {
        self.map.marker(id).map(|marker| {
            let same_title: Vec<_> = self.map.markers.iter().filter(|m| m.title == marker.title).collect();
            if same_title.len() == 1 { return marker.title.clone(); }
            let suffix = id.chars().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect::<String>();
            let suffix = if same_title.iter().any(|m| m.id != id && m.id.ends_with(&suffix)) { id } else { &suffix };
            format!("{} ({})", marker.title, suffix)
        }).unwrap_or_default()
    }

    fn map_marker_options(&self) -> Vec<String> {
        self.map.markers.iter().map(|marker| self.map_marker_label(&marker.id)).collect()
    }

    fn map_marker_id_from_label(&self, label: &str) -> Option<String> {
        self.map.markers.iter().find(|marker| self.map_marker_label(&marker.id) == label).map(|marker| marker.id.clone())
    }

    /// Переназначает один конец выбранной связи; второй конец и метаданные сохраняются.
    fn set_map_connection_endpoint(&mut self, source_end: bool, label: &str) {
        let Some(connection_id) = self.map_connection_selected.clone() else { return; };
        let Some(new_marker_id) = self.map_marker_id_from_label(label) else { return; };
        let Some(connection) = self.map.connection(&connection_id) else { return; };
        let old_source = connection.get("source_id").and_then(Value::as_str).unwrap_or("").to_string();
        let old_target = connection.get("target_id").and_then(Value::as_str).unwrap_or("").to_string();
        let (source, target) = if source_end { (new_marker_id, old_target) } else { (old_source, new_marker_id) };
        if source == target {
            self.status = "Нельзя соединить метку саму с собой".to_string();
            return;
        }
        match self.commit_map_connection(&connection_id, |map| map.retarget_connection(&connection_id,&source,&target)) {
            MapMutationResult::Saved => {
                if source_end { self.map_connection_source = label.to_string(); }
                else { self.map_connection_target = label.to_string(); }
                self.status = "Конец связи переназначен".into();
            }
            MapMutationResult::Rejected => self.status = "Другой конец маршрута отсутствует; нужны две существующие метки.".into(),
            MapMutationResult::Failed => {}
        }
    }

    /// Формирует однозначную подпись привязанного объекта Мира.
    fn map_connection_world_object_label(&self, object_id: Option<i64>) -> String {
        let Some(object_id) = object_id else { return "Без привязки".to_string(); };
        let Some(project) = &self.project else { return "Без привязки".to_string(); };
        let Ok(Some(object)) = project.db.get_world_object(object_id) else { return "Без привязки".to_string(); };
        let category = project.db.list_categories().ok().and_then(|items| items.into_iter().find(|c| c.id == object.category_id));
        match category {
            Some(category) => format!("{} / {} [#{}]", category.name, object.name, object.id),
            None => format!("{} [#{}]", object.name, object.id),
        }
    }

    /// Варианты привязки включают все категории и объекты текущего проекта.
    fn map_connection_world_object_options(&self) -> Vec<String> {
        let mut options = vec!["Без привязки".to_string()];
        let Some(project) = &self.project else { return options; };
        let Ok(categories) = project.db.list_categories() else { return options; };
        for category in categories {
            if let Ok(objects) = project.db.list_world_objects(category.id) {
                for object in objects {
                    options.push(format!("{} / {} [#{}]", category.name, object.name, object.id));
                }
            }
        }
        options
    }

    /// Обновляет или снимает привязку связи к объекту Мира.
    fn set_map_connection_world_object(&mut self, label: &str) {
        let Some(id) = self.map_connection_selected.clone() else { return; };
        let object_id = if label == "Без привязки" {
            None
        } else {
            let Some(raw_id) = label.rsplit_once("[#").and_then(|(_, tail)| tail.strip_suffix(']')) else { return; };
            let Ok(parsed) = raw_id.parse::<i64>() else { return; };
            let Some(project) = &self.project else { return; };
            if !matches!(project.db.get_world_object(parsed), Ok(Some(_))) {
                self.status = "Объект Мира больше не существует".to_string();
                return;
            }
            Some(parsed)
        };
        if matches!(self.commit_map_connection(&id, |map| map.set_connection_world_object(&id, object_id)), MapMutationResult::Saved) {
            self.map_connection_world_object = label.to_string();
            self.status = if object_id.is_some() { "Связь привязана к объекту Мира" } else { "Привязка объекта Мира снята" }.to_string();
        }
    }

    fn rename_selected_map_connection(&mut self) {
        let Some(id) = self.map_connection_selected.clone() else { return; };
        let title = self.map_connection_title.clone();
        match self.commit_map_connection(&id, |map| map.rename_connection(&id,&title)) {
            MapMutationResult::Saved => self.status = "Подпись связи обновлена".into(),
            MapMutationResult::Rejected => self.status = "Введите непустую подпись связи".into(),
            MapMutationResult::Failed => {}
        }
    }

    fn color_selected_map_connection(&mut self, color: &str) {
        let Some(id) = self.map_connection_selected.clone() else { return; };
        if !is_valid_map_hex_color(color) {
            self.status = "Введите цвет в формате #RRGGBB".to_string();
            return;
        }
        let color = color.to_ascii_uppercase();
        if matches!(self.commit_map_connection(&id, |map| map.set_connection_color(&id,&color)),MapMutationResult::Saved) {
            self.map_connection_color_input = color;
            self.status = "Цвет связи изменён".into();
        }
    }

    fn apply_selected_map_connection_color(&mut self) {
        let color = self.map_connection_color_input.trim().to_string();
        self.color_selected_map_connection(&color);
    }

    fn reset_selected_map_connection_color(&mut self) {
        self.color_selected_map_connection("#4C91C7");
    }

    fn delete_map_connection_id(&mut self, id: &str) -> bool {
        if !self.map_mutation_allowed() { return false; }
        let Some(index) = self.map.connections.iter().position(|c| c.get("id").and_then(Value::as_str)==Some(id)) else { return false; };
        let removed = self.map.connections.remove(index);
        if !self.save_map() { self.map.connections.insert(index,removed); return false; }
        self.map_connection_selected = None;
        self.map_connection_title.clear();
        self.map_connection_source.clear();
        self.map_connection_target.clear();
        self.map_connection_world_object.clear();
        self.map_connection_color_input.clear();
        self.status = "Связь удалена".into();
        true
    }

    /// Кластер не объединяет записи: клик раскрывает одну метку для редактирования.
    /// Выбранная метка исключается из следующей группировки, поэтому кластер постепенно раскрывается.
    fn map_cluster_press(&mut self, ids: Vec<String>) {
        let members: Vec<_> = ids.iter().filter_map(|id| self.map.marker(id)).collect();
        if members.len() < 2 { return; }
        let center_x = members.iter().map(|m| m.x as f32).sum::<f32>() / members.len() as f32;
        let center_y = members.iter().map(|m| m.y as f32).sum::<f32>() / members.len() as f32;
        let mut nearest = f32::INFINITY;
        for (index, first) in members.iter().enumerate() {
            for second in members.iter().skip(index + 1) {
                let dx = (first.x - second.x) as f32 * self.map_zoom;
                let dy = (first.y - second.y) as f32 * self.map_zoom;
                nearest = nearest.min((dx * dx + dy * dy).sqrt());
            }
        }
        let required = if nearest.is_finite() && nearest > 0.1 { (58.0 / nearest) * 1.25 } else { 1.6 };
        self.map_zoom = (self.map_zoom * 1.6).max(self.map_zoom * required).min(3.0);
        let viewport = self.map_viewport_size();
        let (viewport_w, viewport_h) = (viewport.width, viewport.height);
        self.map_offset = (viewport_w * 0.5 - center_x * self.map_zoom, viewport_h * 0.5 - center_y * self.map_zoom);
        let Some(id) = ids.into_iter().find(|id| self.map.marker(id).is_some()) else { return; };
        self.map_selected = Some(id.clone());
        self.map_multi.clear();
        self.map_multi.insert(id.clone());
        self.map_connection_selected = None;
        self.map_connection_title.clear();
        self.map_connection_source.clear();
        self.map_connection_target.clear();
        self.map_connection_world_object.clear();
        self.map_connection_color_input.clear();
        self.map_link_mode = false;
        self.map_link_from = None;
        self.map_marker_color_input = self.map.marker(&id).map(|marker| marker.color.clone()).unwrap_or_default();
        self.status = format!("Приближение группы: {} меток", members.len());
    }

    /// Удаляет выделенные метки карты (Ctrl+клик или Ctrl+A) и сохраняет карту.
    fn delete_map_ids(&mut self, ids: HashSet<String>) -> bool {
        if !self.map_mutation_allowed() { return false; }
        // Only existing selected markers authorize removal of their incident
        // edges. Move the removed records out; do not clone drawings or the map.
        let actual: HashSet<String> = self.map.markers.iter()
            .filter(|m| ids.contains(&m.id)).map(|m| m.id.clone()).collect();
        if actual.is_empty() {
            self.status = "Метки не найдены".into();
            return false;
        }
        let removed_markers = take_matching_records(&mut self.map.markers, |m| actual.contains(&m.id));
        let removed_connections = take_matching_records(&mut self.map.connections, |c| {
            c.get("source_id").and_then(Value::as_str).is_some_and(|id| actual.contains(id))
                || c.get("target_id").and_then(Value::as_str).is_some_and(|id| actual.contains(id))
        });
        if !self.save_map() {
            restore_indexed_records(&mut self.map.markers, removed_markers);
            restore_indexed_records(&mut self.map.connections, removed_connections);
            return false;
        }
        self.map_selected = None;
        self.map_multi.clear();
        self.map_link_mode = false;
        self.map_link_from = None;
        self.map_drag = None;
        self.map_connection_selected = None;
        self.map_connection_title.clear();
        self.map_connection_source.clear();
        self.map_connection_target.clear();
        self.map_connection_world_object.clear();
        self.map_connection_color_input.clear();
        self.map_rename_text.clear();
        self.map_marker_color_input.clear();
        self.refresh_map_image_handles();
        self.status = format!("Удалено меток: {}", actual.len());
        true
    }

    fn map_press(&mut self, id: String, dx: f32, dy: f32) {
        if !self.map_mutation_allowed() || !self.finish_map_drag() { return; }
        if self.map_link_mode { self.select_map_route_end(id); return; }
        self.map_studio.confirm = None; self.browser_open = false; self.map_studio.folded = false;
        if self.modifiers.control() {
            if self.map_multi.remove(&id) {
                self.map_selected = self.map_selected.take().filter(|primary| self.map_multi.contains(primary))
                    .or_else(|| self.map_multi.iter().min().cloned());
            } else {
                self.map_multi.insert(id.clone());
                self.map_selected = Some(id);
            }
            self.map_marker_color_input = self.map_selected.as_deref().and_then(|id| self.map.marker(id))
                .map(|marker| marker.color.clone()).unwrap_or_default();
            self.map_connection_selected = None;
            self.map_connection_title.clear();
            self.map_connection_color_input.clear();
            self.map_connection_source.clear();
            self.map_connection_target.clear();
            self.map_connection_world_object.clear();
            return;
        }
        self.map_multi.clear();
        self.map_multi.insert(id.clone());
        self.map_connection_selected = None;
        self.map_connection_title.clear();
        self.map_connection_color_input.clear();
        self.map_connection_source.clear();
        self.map_connection_target.clear();
        self.map_connection_world_object.clear();
        self.map_selected = Some(id.clone());
        self.map_marker_color_input = self.map.marker(&id).map(|marker| marker.color.clone()).unwrap_or_default();
        if let Some(marker) = self.map.marker(&id) {
            self.map_drag = Some(MapDrag { id, dx, dy, original: (marker.x, marker.y), target: self.current_map_target() });
        }
    }

    fn map_move(&mut self, x: f32, y: f32) {
        let Some(drag) = &self.map_drag else { return; };
        if !x.is_finite() || !y.is_finite() { return; }
        // Pointer moves only mutate the existing marker; no map snapshot, disk
        // query, or String clone at pointer frequency.
        let matches_view = match &drag.target {
            Some(target) => self.project.as_ref().is_some_and(|p| p.db.path() == target.project)
                && self.active_map_file == target.file,
            None => self.project.is_none(),
        };
        if matches_view {
            self.map.move_marker(&drag.id, (x - drag.dx) as f64, (y - drag.dy) as f64);
        }
    }

    fn map_release(&mut self) {
        self.finish_map_drag();
    }

    fn finish_map_drag(&mut self) -> bool {
        let Some(drag) = self.map_drag.take() else { return true; };
        // With a replaced model, never apply old coordinates to another map.
        if self.current_map_target() != drag.target {
            self.status = "Перемещение отменено: исходная карта сменилась".into();
            return false;
        }
        let Some(marker) = self.map.marker(&drag.id) else {
            self.status = "Перемещение отменено: метка не найдена".into();
            return false;
        };
        if marker.x.to_bits() == drag.original.0.to_bits() && marker.y.to_bits() == drag.original.1.to_bits() {
            return true; // a click without movement does not write the map
        }
        if self.save_map() {
            self.status = "Положение метки сохранено".into();
            true
        } else {
            self.map.move_marker(&drag.id, drag.original.0, drag.original.1);
            false
        }
    }

    fn current_map_target(&self) -> Option<MapWorkspaceTarget> {
        let project = self.project.as_ref()?;
        Some(MapWorkspaceTarget { project: project.db.path().to_path_buf(),
            file: self.active_map_file, suffix: project.db.map_suffix(), creating: self.map_studio.needs_file })
    }

    fn cancel_map_drag(&mut self) {
        if let Some(drag) = self.map_drag.take() {
            if self.current_map_target() == drag.target {
                self.map.move_marker(&drag.id, drag.original.0, drag.original.1);
            }
        }
    }

    fn finish_map_drawing(&mut self) -> bool {
        if self.map_drawing_points.is_empty() { return true; }
        let Some(target) = self.pending_map_stroke.take().or_else(|| self.current_map_target()) else {
            self.status = "Сначала откройте проект".into();
            return false;
        };
        if self.current_map_target().as_ref() != Some(&target) {
            self.pending_map_stroke = Some(target);
            self.status = "Исходная карта недоступна. Штрих не сохранён и остался в редакторе.".into();
            return false;
        }
        let points = std::mem::take(&mut self.map_drawing_points);
        let before = self.map.drawings.len();
        self.map.add_drawing(&points);
        if self.save_map() {
            if matches!(self.map_studio.confirm, Some(MapRemoval::PendingStroke)) { self.map_studio.confirm = None; }
            self.status = "Рисунок сохранён на карте".into();
            true
        } else {
            self.map.drawings.truncate(before);
            self.map_drawing_points = points;
            self.pending_map_stroke = Some(target);
            self.status.push_str(". Штрих остался в редакторе; повторите сохранение или отмените его.");
            false
        }
    }

    fn finish_pending_map_work(&mut self) -> bool {
        self.finish_map_drag() &&
            (self.pending_map_stroke.is_none() || self.finish_map_drawing())
    }

    /// Применяет пользовательский цвет метки. Принимается только полный HEX #RRGGBB.
    fn apply_selected_marker_color(&mut self) {
        let Some(id) = self.map_selected.clone() else {
            self.status = "Сначала выберите метку".to_string();
            return;
        };
        let color = self.map_marker_color_input.trim().to_string();
        if !is_valid_map_hex_color(&color) {
            self.status = "Введите цвет в формате #RRGGBB, например #4C91C7".to_string();
            return;
        }
        match self.commit_map_marker(&id, |map| map.set_marker_color(&id, &color)) {
            MapMutationResult::Saved => {
                self.map_marker_color_input = color.to_ascii_uppercase();
                self.status = "Цвет метки обновлён".into();
            }
            MapMutationResult::Rejected => self.status = "Выбранная метка больше не существует".into(),
            MapMutationResult::Failed => {}
        }
    }

    /// Очищает пользовательский цвет и возвращает цветовую схему типа метки.
    fn reset_selected_marker_color(&mut self) {
        let Some(id) = self.map_selected.clone() else {
            self.status = "Сначала выберите метку".to_string();
            return;
        };
        match self.commit_map_marker(&id, |map| map.set_marker_color(&id, "")) {
            MapMutationResult::Saved => {
                self.map_marker_color_input.clear();
                self.status = "Восстановлен стандартный цвет типа метки".into();
            }
            MapMutationResult::Rejected => self.status = "Выбранная метка больше не существует".into(),
            MapMutationResult::Failed => {}
        }
    }

    fn set_selected_marker_kind(&mut self, kind: &str) {
        let Some(id) = self.map_selected.clone() else {
            self.status = "Сначала выберите метку".to_string();
            return;
        };
        match self.commit_map_marker(&id, |map| map.set_marker_kind(&id, kind)) {
            MapMutationResult::Saved => self.status = format!("Тип метки изменён: {}", map_marker_kind_label(kind)),
            MapMutationResult::Rejected => self.status = "Выбранная метка больше не существует".into(),
            MapMutationResult::Failed => {}
        }
    }

    fn install_page_rows(&mut self, rows: Vec<PageRow>, before: Option<PageRowsVersion>) {
        let after = self.project.as_ref().and_then(|p| PageRowsVersion::read(&p.db));
        // A concurrent DB commit during the query/parse invalidates this snapshot.
        // Keep the coherent query result but require a new full refresh next time.
        self.page_rows_version = before.filter(|v| Some(v) == after.as_ref());
        self.pages = rows;
    }

    fn refresh_pages(&mut self) {
        let Some(project) = &self.project else {
            self.pages.clear();
            self.page_rows_version = None;
            return;
        };
        let before = PageRowsVersion::read(&project.db);
        if let Ok(list) = project.db.list_pages() {
            let rows = list.into_iter().map(|page| page_row(page, None)).collect();
            self.install_page_rows(rows, before);
        } else {
            self.page_rows_version = None;
        }
    }

    fn refresh_pages_if_changed(&mut self) {
        let current = self.project.as_ref().and_then(|p| PageRowsVersion::read(&p.db));
        if current.is_none() || current != self.page_rows_version {
            self.refresh_pages();
        }
    }

    fn refresh_saved_page(&mut self, before: Option<PageRowsVersion>) {
        let Some(project) = &self.project else { return };
        // Our write must be the only change since the complete snapshot. If another
        // connection changed anything, a local trigger wrote additional rows, or
        // version polling failed, recover the full tree exactly as before.
        let after = PageRowsVersion::read(&project.db);
        let valid = before.as_ref().zip(after.as_ref()).is_some_and(|(b, a)|
            self.page_rows_version.as_ref() == Some(b) && a.follows_single_write(b));
        if valid {
            if let Some(index) = self.pages.iter().position(|row| row.id == project.page_id) {
                if let Ok(Some(page)) = project.db.get_page(project.page_id) {
                    // Parse the actual stored HTML, not the editor's transient document:
                    // serialization can normalize heading/list and whitespace semantics.
                    let row = page_row(page, None);
                    let latest = PageRowsVersion::read(&project.db);
                    if latest == after {
                        self.pages[index] = row;
                        self.page_rows_version = latest;
                        return;
                    }
                }
            }
        }
        self.refresh_pages();
    }

    /// Закрытие поиска не должно оставлять скрытый фильтр.
    fn toggle_page_search(&mut self) {
        self.page_search_open = !self.page_search_open;
        if !self.page_search_open { self.search.clear(); }
    }

    /// Поле поиска страниц: видно, только когда открыто кнопкой с лупой.
    fn page_search_field(&self) -> Element<'_, Message> {
        if self.page_search_open {
            text_input("Поиск по названию", &self.search).id(text_input::Id::new("page-search")).padding([6.5, 8.0]).style(input_style).on_input(Message::SearchInput).into()
        } else {
            Column::new().into()
        }
    }

    fn selected_row(&self) -> Option<&PageRow> {
        let id = self.tree_selected?;
        self.pages.iter().find(|r| r.id == id)
    }

    /// Куда создавать новый элемент: внутрь выбранной папки или рядом с выбранной страницей.
    fn target_parent(&self) -> Option<i64> {
        let row = self.selected_row()?;
        if row.is_folder { Some(row.id) } else { row.parent_id }
    }

    /// Строки дерева в порядке показа; содержимое закрытых папок скрыто.
    /// Строки для боковой панели: при поиске — плоский список подходящих страниц.
    /// Отпустили перетаскиваемую страницу: в папку, рядом с файлом или в корень.
    fn drop_page(&mut self) {
        let Some((id, from)) = self.drag_page.take() else { return };
        if (self.cursor_pos.0 - from.0).abs() + (self.cursor_pos.1 - from.1).abs() <= 8.0 || !self.over_pages {
            return;
        }
        let target = self.hover_page;
        if target == Some(id) {
            return;
        }
        let Some(project) = self.project.as_ref() else { return };
        let parent = match target {
            Some(t) => match project.db.get_page(t) {
                Ok(Some(page)) if page.node_type == "folder" => Some(t),
                Ok(Some(page)) => page.parent_id,
                _ => return,
            },
            None => None,
        };
        match project.db.move_page(id, parent, None) {
            Ok(()) => {
                if let Some(parent) = parent {
                    self.expanded.insert(parent);
                }
                self.refresh_pages();
            }
            Err(error) => self.status = error.to_string(),
        }
    }

    fn sidebar_rows(&self) -> Vec<(usize, &PageRow)> {
        if self.search.trim().is_empty() {
            self.visible_rows()
        } else {
            self.pages
                .iter()
                .filter(|r| !r.is_folder && matches_query(&r.title, &self.search))
                .map(|r| (0usize, r))
                .collect()
        }
    }

    fn visible_rows(&self) -> Vec<(usize, &PageRow)> {
        let mut out = Vec::new();
        self.push_children(None, 0, &mut out);
        out
    }

    fn push_children<'a>(&'a self, parent: Option<i64>, depth: usize, out: &mut Vec<(usize, &'a PageRow)>) {
        for row in self.pages.iter().filter(|r| r.parent_id == parent) {
            out.push((depth, row));
            if row.is_folder && self.expanded.contains(&row.id) {
                self.push_children(Some(row.id), depth + 1, out);
            }
        }
    }

    fn row_title(&self, id: i64) -> String {
        self.pages.iter().find(|r| r.id == id).map(|r| r.title.clone()).unwrap_or_default()
    }

    /// Выполняет пункт контекстного меню над элементом id.
    fn ctx_action(&mut self, action: CtxAction, id: i64) {
        self.ctx = None;
        match action {
            CtxAction::Open => self.tree_select(id),
            CtxAction::NewInside => {
                self.tree_selected = Some(id);
                self.tree_create(false);
            }
            CtxAction::NewFolderInside => {
                self.tree_selected = Some(id);
                self.tree_create(true);
            }
            CtxAction::Rename => {
                self.tree_selected = Some(id);
                self.rename_text = self.row_title(id);
                self.rename_target = Some(id);
            }
            CtxAction::Duplicate => {
                self.tree_selected = Some(id);
                self.tree_duplicate();
            }
            CtxAction::ToggleType => {
                self.tree_selected = Some(id);
                self.tree_toggle_type();
            }
            CtxAction::Delete => {
                self.tree_selected = Some(id);
                self.tree_delete();
            }
            CtxAction::ObjOpen => self.select_object(id),
            CtxAction::ObjRename => {
                self.select_object(id);
                self.world_action(WorldAction::RenameObject);
            }
            CtxAction::ObjDuplicate => self.object_duplicate(id),
            CtxAction::ObjDelete => {
                self.selected_object = Some(id);
                self.world_action(WorldAction::DeleteObject);
            }
            CtxAction::ObjAddToBoard => self.add_world_object_to_board(id),
            CtxAction::CategoryCreateObject => {
                self.select_category(id);
                self.world_action(WorldAction::NewObject);
            }
            CtxAction::CategoryRename => self.begin_category_rename(id),
            CtxAction::CategoryDelete => self.request_category_delete(id),
            CtxAction::BoardLinkSelectedWorld => {
                if let Some(object_id) = self.selected_object {
                    self.link_board_card_to_world(id, object_id);
                } else {
                    self.status = "Сначала выберите объект в панели «Мир».".to_string();
                }
            }
            CtxAction::BoardOpenWorld => self.open_linked_world_object(id),
            CtxAction::BoardUnlinkWorld => self.unlink_board_card(id),
            CtxAction::BoardDelete => self.delete_board_card_from_context(id),
            CtxAction::EditorUndo => {
                self.apply_tool(Tool::Undo);
            }
            CtxAction::EditorRedo => {
                self.apply_tool(Tool::Redo);
            }
            CtxAction::EditorPageBreak => {
                self.apply_tool(Tool::PageBreak);
            }
            CtxAction::TableAddRow => {
                self.apply_tool(Tool::TableAddRow);
            }
            CtxAction::TableAddCol => {
                self.apply_tool(Tool::TableAddCol);
            }
            CtxAction::TableDelRow => {
                self.apply_tool(Tool::TableDelRow);
            }
            CtxAction::TableDelCol => {
                self.apply_tool(Tool::TableDelCol);
            }
            CtxAction::ImageDelete => {
                self.editor.delete_backward();
            }
            CtxAction::ImageReplace => self.replace_image(),
        }
    }

    /// Копия объекта мира: название, описания, картинка.
    fn object_duplicate(&mut self, id: i64) {
        let Some(object) = self.objects.iter().find(|o| o.id == id).cloned() else {
            return;
        };
        let Some(project) = &self.project else {
            return;
        };
        let created = project.db.create_world_object(object.category_id, &format!("{} — копия", object.name));
        match created {
            Ok(new_id) => {
                let patch = WorldObjectPatch {
                    short_description: Some(object.short_description.clone()),
                    description: Some(object.description.clone()),
                    image_path: Some(object.image_path.clone()),
                    extra_json: Some(object.extra_json.clone()),
                    ..Default::default()
                };
                let _ = project.db.update_world_object(new_id, &patch);
                self.load_objects(object.category_id);
                self.select_object(new_id);
            }
            Err(e) => self.status = format!("Не удалось создать копию объекта: {e}"),
        }
    }

    fn tree_select(&mut self, id: i64) {
        self.tree_selected = Some(id);
        let Some(row) = self.pages.iter().find(|r| r.id == id) else {
            return;
        };
        let is_folder = row.is_folder;
        self.rename_text = row.title.clone();
        if is_folder {
            if !self.expanded.remove(&id) {
                self.expanded.insert(id);
            }
        } else {
            self.select_page(id);
        }
    }

    fn tree_action(&mut self, action: TreeAction) {
        if self.map_view && !self.finish_pending_map_work() { return; }
        match action {
            TreeAction::NewPage => self.tree_create(false),
            TreeAction::NewFolder => self.tree_create(true),
            TreeAction::NewSpace | TreeAction::NewMap => {
                let kind = if matches!(action, TreeAction::NewSpace) { RowKind::Space } else { RowKind::Map };
                let parent = self.target_parent();
                if let Some(id) = self.create_file(kind, parent) {
                    if let Some(parent) = parent { self.expanded.insert(parent); }
                    self.tree_selected = Some(id);
                    self.rename_text = self.row_title(id);
                    self.open_file(id);
                }
            }
            TreeAction::Rename => self.tree_rename(),
            TreeAction::Duplicate => self.tree_duplicate(),
            TreeAction::ToggleType => self.tree_toggle_type(),
            TreeAction::Delete => self.tree_delete(),
        }
    }

    fn tree_create(&mut self, folder: bool) {
        let parent = self.target_parent();
        let Some(project) = &self.project else {
            self.status = "Сначала откройте или создайте проект".to_string();
            return;
        };
        let (title, kind) = if folder {
            ("Новая папка", PageKind::Folder)
        } else {
            ("Новая страница", PageKind::Page)
        };
        let result = project.db.create_page(title, kind, parent);
        match result {
            Ok(id) => {
                if let Some(parent_id) = parent {
                    self.expanded.insert(parent_id);
                }
                self.refresh_pages();
                self.tree_selected = Some(id);
                self.rename_text = title.to_string();
                self.status = format!("Создано: {title}");
                if !folder {
                    self.select_page(id);
                }
            }
            Err(e) => self.status = format!("Не удалось создать элемент: {e}"),
        }
    }

    fn tree_rename(&mut self) {
        // Target is the item whose name the user actually edited.
        let Some(id) = self.rename_target else {
            self.status = "Сначала выберите элемент".to_string();
            return;
        };
        let title = self.rename_text.trim().to_string();
        if title.is_empty() {
            self.status = "Введите новое название".to_string();
            return;
        }
        let Some(project) = &self.project else {
            return;
        };
        let patch = PagePatch { title: Some(title.clone()), ..Default::default() };
        let result = project.db.update_page(id, &patch);
        match result {
            Ok(()) => {
                self.refresh_pages();
                self.rename_target = None;
                self.status = format!("Переименовано: {title}");
            }
            Err(e) => self.status = format!("Не удалось переименовать: {e}"),
        }
    }

    fn tree_duplicate(&mut self) {
        let Some(row) = self.selected_row() else {
            self.status = "Сначала выберите элемент".to_string();
            return;
        };
        let (id, title, is_folder) =
            (row.id, format!("{} — копия", row.title), row.is_folder);
        let keep_original_open = self.active_file() == Some(id) && row.kind == RowKind::Page;
        // The copy must read the latest saved text. Also avoid creating a copy if
        // a failed save would prevent the subsequent editor switch.
        if !is_folder && self.editor_dirty_since.is_some() && !self.save_project() {
            return;
        }
        let Some(project) = &self.project else {
            return;
        };
        match project.db.duplicate_page(id, &title) {
            Ok(new_id) => {
                self.refresh_pages();
                if keep_original_open {
                    // Keeping this editor instance also keeps the caret and undo history.
                    self.status = format!("Создана копия: {title}");
                } else {
                    self.tree_selected = Some(new_id);
                    if !is_folder {
                        self.select_page(new_id);
                    }
                }
            }
            Err(e) => self.status = format!("Не удалось создать копию: {e}"),
        }
    }

    // A project needs one real text page to reopen; maps and boards share the table
    // but do not count as text. Use the same rule as open_path.
    fn keep_text_page_after_tree_change(&mut self, id: i64, cascade: bool) -> bool {
        let Some(project) = &self.project else { return false; };
        let pages = match project.db.list_pages() {
            Ok(pages) => pages,
            Err(error) => {
                self.status = format!("Не удалось проверить страницы проекта: {error}");
                return false;
            }
        };
        let mut affected = HashSet::from([id]);
        if cascade {
            let mut children: HashMap<i64, Vec<i64>> = HashMap::new();
            for page in &pages {
                if let Some(parent) = page.parent_id {
                    children.entry(parent).or_default().push(page.id);
                }
            }
            let mut pending = vec![id];
            while let Some(parent) = pending.pop() {
                if let Some(children) = children.get(&parent) {
                    pending.extend(children.iter().copied().filter(|child| affected.insert(*child)));
                }
            }
        }
        if pages.iter().any(|page| !affected.contains(&page.id)
            && page.node_type == "page" && !page.content.starts_with("ww:"))
        {
            return true;
        }
        self.status = "В проекте должна остаться хотя бы одна текстовая страница. Сначала создайте ещё одну.".into();
        false
    }

    fn tree_toggle_type(&mut self) {
        let Some(row) = self.selected_row() else {
            self.status = "Сначала выберите элемент".to_string();
            return;
        };
        let (id, to_folder) = (row.id, !row.is_folder);
        if to_folder && !self.keep_text_page_after_tree_change(id, false) { return; }
        let was_active = to_folder && self.project.as_ref().is_some_and(|p| p.page_id == id);
        if was_active && self.editor_dirty_since.is_some() && !self.save_project() { return; }
        let Some(project) = &self.project else {
            return;
        };
        if !to_folder && project.db.page_has_children(id).unwrap_or(false) {
            self.status = "Папка с содержимым нельзя сделать страницей: сначала переместите или удалите вложенные элементы".to_string();
            return;
        }
        let kind = if to_folder { PageKind::Folder } else { PageKind::Page };
        let patch = PagePatch { node_type: Some(kind), ..Default::default() };
        let result = project.db.update_page(id, &patch);
        match result {
            Ok(()) => {
                self.refresh_pages();
                if was_active {
                    if let Some(first) = self.pages.iter().find(|r| r.kind == RowKind::Page).map(|r| r.id) {
                        self.select_page(first);
                    }
                }
            }
            Err(e) => self.status = format!("Не удалось сменить тип: {e}"),
        }
    }

    /// Удаляет выбранный элемент вместе с вложенными.
    fn tree_delete(&mut self) {
        if !self.finish_pending_map_work() { return; }
        let Some(id) = self.tree_selected else {
            self.status = "Сначала выберите элемент".to_string();
            return;
        };
        if !self.keep_text_page_after_tree_change(id, true) { return; }
        let Some(project) = &self.project else {
            return;
        };
        let open = project.page_id;
        let result = project.db.delete_page_preserving_editor(id, open);
        match result {
            Ok(replacement) => {
                self.tree_selected = None;
                self.refresh_pages();
                // Закрываем вкладки удалённых страниц, включая вложенные.
                let pages = &self.pages;
                self.open_tabs.retain(|tab| pages.iter().any(|r| r.id == *tab));
                self.status = "Удалено".to_string();
                if self.mode_kind() != RowKind::Page && self.active_file().is_some_and(|f| self.row_kind(f).is_none()) {
                    self.show_tab(TabKind::Editor);
                }
                if let Some(page) = replacement {
                    // The transaction proved this local deletion removed the active
                    // page and returned the exact surviving page. Do not autosave its old draft.
                    self.editor = Editor::new(Document::from_html(&page.content));
                    self.editor_dirty_since = None;
                    if let Some(project) = &mut self.project { project.page_id = page.id; }
                    self.remember_saved_editor_html(self.editor.document().to_html());
                    self.image_handles = self.collect_handles();
                    self.show_tab(TabKind::Editor);
                    if !self.open_tabs.contains(&page.id) { self.open_tabs.push(page.id); }
                    self.tree_selected = Some(page.id);
                }
            }
            Err(e) => {
                if self.project.as_ref().and_then(|p| p.db.page_exists(p.page_id).ok()) == Some(false) {
                    self.mark_missing_editor_page();
                } else { self.status = format!("Не удалось удалить: {e}"); }
            }
        }
    }

    fn new_page(&mut self) {
        let Some(project) = &self.project else {
            self.status = "Сначала откройте или создайте проект".to_string();
            return;
        };
        let result = project.db.create_page("Новая страница", PageKind::Page, None);
        match result {
            Ok(id) => {
                self.refresh_pages();
                self.select_page(id);
            }
            Err(e) => self.status = format!("Не удалось создать страницу: {e}"),
        }
    }

    /// Сохраняет текущую страницу и открывает выбранную.
    fn select_page(&mut self, id: i64) {
        if self.map_view && !self.finish_pending_map_work() { return; }
        if matches!(self.row_kind(id), Some(RowKind::Space | RowKind::Map)) {
            self.open_file(id);
            return;
        }
        if self.project.as_ref().is_some_and(|project| project.page_id == id) {
            // Не пересоздаём редактор: повторный клик сохраняет курсор и историю отмены.
            self.show_tab(TabKind::Editor);
            if !self.open_tabs.contains(&id) {
                self.open_tabs.push(id);
            }
            return;
        }
        if self.editor_dirty_since.is_some() && !self.save_project() { return; }
        let Some(project) = &self.project else {
            return;
        };
        let page = match project.db.get_page(id) {
            Ok(Some(page)) => page,
            _ => {
                self.status = "Страница не найдена".to_string();
                return;
            }
        };
        self.editor = Editor::new(Document::from_html(&page.content));
        self.editor_dirty_since = None;
        self.image_handles = self.collect_handles();
        self.status = format!("Открыто: {}", page.title);
        if let Some(project) = &mut self.project {
            project.page_id = id;
        }
        self.remember_saved_editor_html(self.editor.document().to_html());
        self.show_tab(TabKind::Editor);
        if !self.open_tabs.contains(&id) {
            self.open_tabs.push(id);
        }
    }

    fn clear_object_fields(&mut self) {
        self.object_dirty_since = None;
        self.object_name.clear();
        self.object_short.clear();
        self.object_desc.clear();
        self.object_extra_json = text_editor::Content::with_text("{}");
        self.object_typed_values.clear();
    }

    fn row_kind(&self, id: i64) -> Option<RowKind> {
        self.pages.iter().find(|r| r.id == id).map(|r| r.kind)
    }

    fn mode_kind(&self) -> RowKind {
        if self.map_view { RowKind::Map } else if self.graph_view { RowKind::Space } else { RowKind::Page }
    }

    fn active_file(&self) -> Option<i64> {
        match self.mode_kind() {
            RowKind::Map => self.active_map_file,
            RowKind::Space => self.active_space,
            _ => self.project.as_ref().map(|p| p.page_id),
        }
    }

    /// Создаёт файл «Пространство» или «Карта». Первый такой файл получает прежние данные проекта.
    fn create_file(&mut self, kind: RowKind, parent: Option<i64>) -> Option<i64> {
        let project = self.project.as_ref()?;
        if kind == RowKind::Map {
            return match project.db.create_map_file_verified(parent, None) {
                Ok((id, _)) => { self.refresh_pages(); Some(id) }
                Err(error) => { self.status = format!("Не удалось создать файл карты: {error}"); None }
            };
        }
        let (title, mark, flag) = ("Пространство", SPACE_MARK, "ww_first_space");
        let result = (|| {
            let first = project.db.get_project_setting(flag)?.and_then(|v| v.as_bool()) != Some(true);
            let id = project.db.create_page(title, PageKind::Page, parent)?;
            let default = if first { project.db.get_default_board()?.map(|b| b.id) } else { None };
            let target = match default { Some(board) => board, None => project.db.create_board(title)? }.to_string();
            let patch = PagePatch { content: Some(format!("{mark}{target}")), ..Default::default() };
            project.db.update_page(id, &patch)?;
            project.db.set_project_setting(flag, &json!(true))?;
            Ok::<i64, writer_world_core::error::Error>(id)
        })();
        match result {
            Ok(id) => { self.refresh_pages(); Some(id) }
            Err(e) => { self.status = format!("Не удалось создать файл: {e}"); None }
        }
    }

    /// Выбирает файл нужного типа (или создаёт первый) и направляет базу на его данные.
    fn ensure_file(&mut self, kind: RowKind) {
        let current = if kind == RowKind::Space { self.active_space } else { self.active_map_file };
        let found = current.filter(|id| self.row_kind(*id) == Some(kind))
            .or_else(|| self.pages.iter().find(|r| r.kind == kind).map(|r| r.id));
        let Some(id) = found.or_else(|| self.create_file(kind, None)) else { return; };
        let Some(project) = &self.project else { return; };
        let Ok(Some(page)) = project.db.get_page(id) else { return; };
        if kind == RowKind::Space {
            if let Some(board) = page.content.strip_prefix(SPACE_MARK).and_then(|v| v.parse().ok()) {
                project.db.set_active_board(board);
            }
            self.active_space = Some(id);
        } else {
            project.db.set_active_map(page.content.strip_prefix(MAP_MARK).unwrap_or(""));
            self.active_map_file = Some(id);
        }
        if !self.open_tabs.contains(&id) {
            self.open_tabs.push(id);
        }
    }

    fn open_file(&mut self, id: i64) {
        if !self.save_all_now() { return; }
        self.selected = None;
        self.selected_edge = None;
        self.card_edit = None;
        self.edge_edit = None;
        self.board_multi.clear();
        self.link_from = None;
        self.flow_report = None;
        self.var_edit_id = None;
        self.map_selected = None;
        self.map_connection_selected = None;
        self.map_multi.clear();
        self.map_link_from = None;
        self.map_drawing_points.clear();
        if self.row_kind(id) == Some(RowKind::Space) {
            self.active_space = Some(id);
            self.graph_offset = (0.0, 0.0);
            self.show_tab(TabKind::Board);
        } else {
            self.active_map_file = Some(id);
            self.map_offset = (0.0, 0.0);
            self.show_tab(TabKind::Map);
        }
        self.status = format!("Открыто: {}", self.row_title(id));
    }

    fn active_tab(&self) -> TabKind {
        if self.map_view {
            TabKind::Map
        } else if self.graph_view {
            TabKind::Board
        } else {
            TabKind::Editor
        }
    }

    fn show_tab(&mut self, kind: TabKind) {
        if self.map_view && !self.finish_pending_map_work() { return; }
        if !self.finish_marker_rename(true) { return; }
        if self.quick_edit_open() && !self.persist_board_quick() { return; }
        if self.map_view && kind != TabKind::Map { self.cancel_map_tool(); }
        self.board_author.more = false;
        self.board_preview = None;
        self.cancel_board_link();
        match kind {
            TabKind::Editor => {
                self.graph_view = false;
                self.map_view = false;
            }
            TabKind::Board => {
                self.map_view = false;
                self.graph_view = true;
                self.load_graph();
            }
            TabKind::Map => {
                self.graph_view = false;
                self.map_view = true;
                self.load_map();
            }
        }
    }

    /// Строка меню: Файл, Вид, Окна, Справка. Выпадающий список рисует with_menu_popup.
    fn menu_bar(&self) -> Element<'_, Message> {
        let menu_item = |label: &'static str, menu: Menu| {
            mouse_area(
                button(text(label).size(FONT_UI).wrapping(iced::widget::text::Wrapping::None))
                    .width(Length::Fixed(Self::menu_button_w(label)))
                    .padding([4, 10])
                    .style(flat_button_style(self.menu_open == Some(menu)))
                    .on_press(Message::ToggleMenu(menu)),
            )
            .on_enter(Message::MenuHover(menu))
        };
        let bar = row![
            menu_item("Файл", Menu::File),
            menu_item("Вид", Menu::View),
            menu_item("Окна", Menu::Window),
            menu_item("Справка", Menu::Help),
        ]
        .spacing(2)
        .padding([4, 6]);
        column![
            container(bar)
                .width(Length::Fill)
                .style(|_theme| container::Style {
                    background: Some(Background::Color(pal_panel())),
                    ..Default::default()
                }),
            hline(),
        ]
        .into()
    }

    /// Вкладки открытых страниц: название и «×»; активная подчёркнута жёлтым, как в Python.
    fn open_tabs_row(&self) -> Element<'_, Message> {
        let active = self.active_file();
        let kind = self.mode_kind();
        let ids: Vec<i64> = self.open_tabs.iter().copied().filter(|id| self.row_kind(*id) == Some(kind)).collect();
        let bar = iced::widget::responsive(move |size| {
        let count = ids.len().max(1) as f32;
        let tab_width = ((size.width - 16.0 - 4.0 * (count - 1.0)) / count).clamp(0.0, 180.0);
        // 40 px занимают крестик и поля, около 8 px — один символ.
        let max_chars = ((tab_width - 40.0) / 8.0).max(0.0) as usize;
        let mut tabs = Row::new().spacing(4).padding([0, 8]).height(Length::Fixed(28.0)).clip(true);
        for id in &ids {
            let title = self.row_title(*id);
            let is_active = active == Some(*id);
            let tab = row![
                button(text(if max_chars == 0 { String::new() } else { clip_chars(&title, max_chars) }).size(FONT_UI))
                    .width(Length::Fill).clip(true).style(button::text).padding([4, 8]).on_press(Message::SelectTab(*id)),
                button(toolbar_icon(ICON_CLOSE, false)).style(button::text).padding([3, 4]).on_press(Message::CloseTab(*id)),
            ];
            // Вкладка с рамкой; активная выделена фоном и акцентной обводкой.
            // Как в браузере: вкладки делят свободное место и сжимаются, но не шире 180 px.
            tabs = tabs.push(container(tab).width(Length::Fixed(tab_width)).clip(true).style(move |_: &Theme| container::Style {
                background: Some(Background::Color(if is_active { pal_panel_alt() } else { pal_panel() })),
                border: Border {
                    color: if is_active { pal_accent() } else { pal_border() },
                    width: if is_active { 1.5 } else { 1.0 },
                    radius: RADIUS_POPUP.into(),
                },
                ..Default::default()
            }));
        }
        tabs.into()
        });
        container(bar).width(Length::Fill).height(Length::Fixed(28.0)).into()
    }

    /// Вкладки центральной области: режимы и вкладка открытой страницы; справа — статус проекта.
    fn tabs(&self) -> Element<'_, Message> {
        let active = self.active_tab();
        let status = if active == TabKind::Editor {
            "Текстовый редактор"
        } else if self.project.is_some() {
            "Проект открыт · изменения сохраняются локально"
        } else {
            "Проект не открыт"
        };
        let tabs_bar = container(row![
            tab_button("Редактор", active == TabKind::Editor, TabKind::Editor),
            tab_button("Доска", active == TabKind::Board, TabKind::Board),
            tab_button("Карта", active == TabKind::Map, TabKind::Map),
            self.open_tabs_row(),
            text(status).size(FONT_SMALL).color(pal_muted()).wrapping(iced::widget::text::Wrapping::None),
        ]
        .spacing(4)
        .padding(6))
        .width(Length::Fill)
        .style(|_theme| container::Style {
            background: Some(Background::Color(pal_panel())),
            ..Default::default()
        });
        column![tabs_bar, hline()].into()
    }

    /// Стартовый экран без открытого проекта: как в Python — кнопки слева, недавние справа, «Настройки» внизу.
    fn welcome_view(&self) -> Element<'_, Message> {
        let actions = column![
            button(text("Создать проект…").size(FONT_UI))
                .width(Length::Fixed(204.0))
                .padding([9, 10])
                .style(ui_btn_style(false))
                .on_press_maybe(self.project_creation.is_none().then_some(Message::Tool(Tool::New))),
            button(text("Открыть проект…").size(FONT_UI))
                .width(Length::Fixed(204.0))
                .padding([9, 10])
                .style(ui_btn_style(false))
                .on_press_maybe(self.project_creation.is_none().then_some(Message::Tool(Tool::Open))),
        ]
        .spacing(18)
        .width(Length::Fixed(220.0));

        // Недавние: только существующие файлы, до 8; индекс — тот же, что в настройках.
        let recent: Vec<(usize, String, String)> = self
            .settings
            .recent
            .iter()
            .enumerate()
            .filter(|(_, path)| std::path::Path::new(path.as_str()).is_file())
            .take(8)
            .map(|(index, path)| {
                let p = std::path::Path::new(path.as_str());
                let name = p.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let folder = p.parent().map(|d| d.to_string_lossy().to_string()).unwrap_or_default();
                (index, name, folder)
            })
            .collect();
        let mut list = Column::new().spacing(8);
        if recent.is_empty() {
            list = list.push(
                container(text("Недавних проектов пока нет.").size(FONT_SMALL).color(pal_muted()))
                    .padding(14)
                    .width(Length::Fill)
                    .style(|_theme| container::Style {
                        background: Some(Background::Color(pal_panel_alt())),
                        border: Border { color: pal_border(), width: 1.0, radius: 4.0.into() },
                        ..Default::default()
                    }),
            );
        } else {
            for (index, name, folder) in recent {
                list = list.push(
                    button(column![text(name).size(FONT_UI), text(folder).size(FONT_SMALL).color(pal_muted())].spacing(2))
                        .width(Length::Fill)
                        .padding(10)
                        .style(ui_btn_style(false))
                        .on_press_maybe(self.project_creation.is_none().then_some(Message::OpenRecent(index))),
                );
            }
        }
        let panel = container(
            column![
                text("Недавние проекты").size(FONT_UI).color(pal_text()),
                scrollable(list).height(Length::Fill),
            ]
            .spacing(12)
            .padding(18),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(popup_box_style);

        let content = row![actions, panel].spacing(42).height(Length::Fill);
        let footer = row![
            text(self.status.as_str()).size(FONT_SMALL).color(pal_text()).width(Length::Fill),
            button(text(if is_dark() { "Включить светлую тему" } else { "Включить тёмную тему" }).size(FONT_UI))
                .width(Length::Shrink)
                .padding([9, 10])
                .style(ui_btn_style(false))
                .on_press(Message::Tool(Tool::ToggleTheme)),
        ];
        let layout = column![
            column![
                text("Writer World").size(24).color(pal_text()),
                text("Редактор историй · Текст, доска сюжета и мир в одном проекте").size(FONT_UI).color(pal_muted()),
            ].spacing(3),
            content,
            footer,
        ]
        .spacing(22)
        .padding(30);
        container(layout)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_theme| container::Style {
                background: Some(Background::Color(pal_bg())),
                ..Default::default()
            })
            .into()
    }

    /// Варианты выбора страницы для ссылки.
    fn page_options(&self) -> Vec<String> {
        self.pages.iter().filter(|r| r.kind == RowKind::Page).map(|r| r.title.clone()).collect()
    }

    /// Меню страницы или папки под деревом (правый клик по строке).
    /// Пункты контекстного меню текущего объекта. Меню всплывает у курсора, а не встраивается в панели.
    fn context_entries(&self) -> Option<Vec<(String, Message)>> {
        let act = |action: CtxAction, id: i64| Message::CtxAction(action, id);
        let mut entries: Vec<(String, Message)> = Vec::new();
        match self.ctx.clone()? {
            CtxMenu::Page(id) => {
                let is_folder = self.pages.iter().find(|r| r.id == id).map_or(false, |r| r.is_folder);
                entries.push(("Открыть".into(), act(CtxAction::Open, id)));
                if is_folder {
                    entries.push(("Создать страницу внутри".into(), act(CtxAction::NewInside, id)));
                    entries.push(("Создать папку внутри".into(), act(CtxAction::NewFolderInside, id)));
                } else {
                    entries.push(("Создать страницу рядом".into(), act(CtxAction::NewInside, id)));
                    entries.push(("Создать папку рядом".into(), act(CtxAction::NewFolderInside, id)));
                }
                entries.push(("---".into(), Message::Noop));
                entries.push(("Переименовать".into(), act(CtxAction::Rename, id)));
                // У пространств и карт нет копирования и смены типа.
                if matches!(self.row_kind(id), Some(RowKind::Page | RowKind::Folder)) {
                entries.push(("Дублировать".into(), act(CtxAction::Duplicate, id)));
                entries.push((
                    if is_folder { "Сделать страницей".into() } else { "Сделать папкой".into() },
                    act(CtxAction::ToggleType, id),
                ));
                }
                entries.push(("---".into(), Message::Noop));
                entries.push(("Удалить".into(), act(CtxAction::Delete, id)));
            }
            CtxMenu::Object(id) => {
                entries.push(("Открыть".into(), act(CtxAction::ObjOpen, id)));
                entries.push(("Добавить связанную карточку на доску".into(), act(CtxAction::ObjAddToBoard, id)));
                entries.push(("---".into(), Message::Noop));
                entries.push(("Переименовать".into(), act(CtxAction::ObjRename, id)));
                entries.push(("Дублировать".into(), act(CtxAction::ObjDuplicate, id)));
                entries.push(("---".into(), Message::Noop));
                entries.push(("Удалить".into(), act(CtxAction::ObjDelete, id)));
            }
            CtxMenu::Category(id) => {
                let category = self.categories.iter().find(|category| category.id == id)?;
                entries.push(("Создать объект".into(), act(CtxAction::CategoryCreateObject, id)));
                if !category.is_default {
                    entries.push(("Переименовать".into(), act(CtxAction::CategoryRename, id)));
                    entries.push(("Удалить категорию".into(), act(CtxAction::CategoryDelete, id)));
                }
            }
            CtxMenu::BoardCard(id) => {
                let card = self.graph_cards.iter().find(|card| card.id == id)?;
                if matches!(card.card_type.as_str(),"jump"|"choice") {
                    entries.push(("Добавить выбор".into(),Message::BoardAddOption(id)));
                }
                if let Some(object_id) = self.selected_object {
                    let object_name = self.objects.iter().find(|object| object.id == object_id)
                        .map(|object| object.name.clone()).unwrap_or_else(|| "выбранным объектом".into());
                    entries.push((format!("Связать с объектом: {object_name}"), act(CtxAction::BoardLinkSelectedWorld, id)));
                }
                if card.linked_object_type == "world" && card.linked_object_id.is_some() {
                    entries.push(("Открыть исходный объект в «Мире»".into(), act(CtxAction::BoardOpenWorld, id)));
                    entries.push(("Отвязать от объекта «Мира»".into(), act(CtxAction::BoardUnlinkWorld, id)));
                }
                entries.push(("---".into(), Message::Noop));
                entries.push(("Тип карточки".into(), Message::Noop));
                for info in STORY_NODE_TYPES.iter() {
                    let mark = if card.card_type == info.key { "● " } else { "    " };
                    entries.push((format!("{mark}{}", info.title), Message::BoardSetCardType { id, key: info.key.to_string() }));
                }
                entries.push(("---".into(), Message::Noop));
                entries.push(("Удалить карточку".into(), act(CtxAction::BoardDelete, id)));
            }
            CtxMenu::BoardEdge(id) => {
                let current = self.graph_edges.iter().find(|e| e.id == id).map(|e| e.connection_type.clone()).unwrap_or_default();
                for (kind, label) in [("next", "Далее"), ("true", "Да"), ("false", "Нет"), ("choice", "Вариант")] {
                    let mark = if current == kind { "● " } else { "    " };
                    entries.push((format!("{mark}{label}"), Message::BoardSetEdgeType { id, kind: kind.to_string() }));
                }
                entries.push(("---".into(), Message::Noop));
                entries.push(("Подпись…".into(), Message::BoardEdgeLabelOpen(id)));
                entries.push(("Точки: справа → слева".into(), Message::BoardSetEdgeAnchors { id, source: "right".into(), target: "left".into() }));
                entries.push(("Точки: снизу → сверху".into(), Message::BoardSetEdgeAnchors { id, source: "bottom".into(), target: "top".into() }));
                entries.push(("Точки: сверху → снизу".into(), Message::BoardSetEdgeAnchors { id, source: "top".into(), target: "bottom".into() }));
                entries.push(("Точки: слева → справа".into(), Message::BoardSetEdgeAnchors { id, source: "left".into(), target: "right".into() }));
                entries.push(("---".into(), Message::Noop));
                entries.push(("Удалить связь".into(), Message::DeleteSelectedEdge));
            }
            CtxMenu::BoardEmpty => {
                for info in STORY_NODE_TYPES.iter() {
                    entries.push((format!("Новая карточка: {}", info.title), Message::BoardAddCard(info.key.to_string())));
                }
                entries.push(("---".into(), Message::Noop));
                entries.push(("Диалог по сценарию…".into(), Message::DialogueImportToggle));
                entries.push(("Переменные сюжета…".into(), Message::VarsToggle));
                entries.push(("Проверить сюжетную схему".into(), Message::Tool(Tool::FlowValidate)));
                entries.push(("Авторасположить узлы".into(), Message::Tool(Tool::FlowLayout)));
                entries.push(("Сцены по вариантам выбора".into(), Message::Tool(Tool::ChoiceBranches)));
                entries.push((
                    if self.link_mode { "Связь карточек: выкл.".into() } else { "Связь карточек".into() },
                    Message::Tool(Tool::Link),
                ));
            }
            CtxMenu::MapMarker(id) => {
                let Some(marker) = self.map.marker(&id) else { return None; };
                entries.push((format!("Редактировать «{}»", marker.title), Message::MapContextSelect(id.clone())));
                entries.push(("Переименовать…".into(), Message::MapBeginRename(id.clone())));
                entries.push(("Создать связь с другой меткой…".into(), Message::MapContextStartLink(id.clone())));
                entries.push(("Изменить цвет метки…".into(), Message::MapContextSelect(id.clone())));
                entries.push(("Выбрать изображение…".into(), Message::MapContextSelectAndImage(id.clone())));
                if !marker.image_path.is_empty() {
                    entries.push(("Убрать изображение".into(), Message::MapContextSelectAndClearImage(id.clone())));
                }
                entries.push(("---".into(), Message::Noop));
                entries.push(("Тип метки".into(), Message::Noop));
                for (label, kind) in writer_world_core::map_model::MARKER_KINDS {
                    let mark = if marker.kind == kind { "● " } else { "    " };
                    entries.push((format!("{mark}{label}"), Message::MapContextSetKind { id: id.clone(), kind: kind.to_string() }));
                }
                entries.push(("---".into(), Message::Noop));
                if self.map_multi.len() > 1 && self.map_multi.contains(&id) {
                    entries.push((format!("Удалить группу меток ({})", self.map_multi.len()), Message::MapDeleteGroup(self.map_multi.iter().cloned().collect())));
                }
                entries.push(("Удалить метку".into(), Message::MapContextDeleteMarker(id)));
            }
            CtxMenu::MapConnection(id) => {
                let Some(connection) = self.map.connection(&id) else { return None; };
                entries.push(("Редактировать связь…".into(), Message::MapContextSelectConnection(id.clone())));
                if let Some(object_id) = connection.get("world_object_id").and_then(serde_json::Value::as_i64) {
                    let name = self.map_world_object_names.get(&object_id).cloned().unwrap_or_else(|| format!("объект #{object_id}"));
                    entries.push((format!("Открыть объект Мира: {name}"), Message::MapOpenWorldObject(object_id)));
                    entries.push(("Снять привязку к объекту Мира".into(), Message::MapContextUnlinkWorldObject(id.clone())));
                } else {
                    entries.push(("Редактировать связь и привязать объект Мира…".into(), Message::MapContextSelectConnection(id.clone())));
                }
                entries.push(("---".into(), Message::Noop));
                entries.push(("Удалить связь".into(), Message::MapContextDeleteConnection(id)));
            }
            CtxMenu::MapCluster(ids) => {
                entries.push((format!("Удалить группу меток ({})", ids.len()), Message::MapDeleteGroup(ids.clone())));
                entries.push(("---".into(), Message::Noop));
                for id in ids {
                    if let Some(marker) = self.map.marker(&id) {
                        entries.push((marker.title.clone(), Message::MapContextSelect(id)));
                    }
                }
            }
            CtxMenu::MapEmpty { x, y } => {
                entries.push(("Создать метку здесь".into(), Message::MapAddMarkerAt { x, y }));
                entries.push(("Включить режим рисования".into(), Message::Tool(Tool::MapDraw)));
                entries.push(("Вписать карту".into(), Message::MapFitAll));
            }
            CtxMenu::PagesEmpty => {
                entries.push(("Создать страницу".into(), Message::TreeAction(TreeAction::NewPage)));
                entries.push(("Создать папку".into(), Message::TreeAction(TreeAction::NewFolder)));
                entries.push(("Создать доску сюжета".into(), Message::TreeAction(TreeAction::NewSpace)));
                entries.push(("Создать карту".into(), Message::TreeAction(TreeAction::NewMap)));
            }
            CtxMenu::WorldEmpty => {
                entries.push(("Создать объект".into(), Message::WorldAction(WorldAction::NewObject)));
                entries.push(("Создать категорию".into(), Message::WorldAction(WorldAction::NewCategory)));
            }
            CtxMenu::Editor => {
                // Пункты без выделения показываются серыми и не нажимаются.
                let has_selection = self.editor.selection_range().is_some();
                if has_selection {
                    entries.push(("Вырезать".into(), Message::EditorCut));
                    entries.push(("Копировать".into(), Message::EditorCopy));
                } else {
                    entries.push(("~Вырезать".into(), Message::Noop));
                    entries.push(("~Копировать".into(), Message::Noop));
                }
                entries.push(("Вставить".into(), Message::EditorPaste));
                entries.push(if has_selection { ("Удалить".into(), Message::EditorDelete) } else { ("~Удалить".into(), Message::Noop) });
                entries.push(("Выделить всё".into(), Message::EditorSelectAll));
                entries.push(("---".into(), Message::Noop));
                entries.push(("Отменить".into(), act(CtxAction::EditorUndo, 0)));
                entries.push(("Повторить".into(), act(CtxAction::EditorRedo, 0)));
                entries.push(("---".into(), Message::Noop));
                entries.push(("Разрыв страницы".into(), act(CtxAction::EditorPageBreak, 0)));
                if self.editor.in_cell() {
                    entries.push(("Строка +".into(), act(CtxAction::TableAddRow, 0)));
                    entries.push(("Столбец +".into(), act(CtxAction::TableAddCol, 0)));
                    entries.push(("Строка −".into(), act(CtxAction::TableDelRow, 0)));
                    entries.push(("Столбец −".into(), act(CtxAction::TableDelCol, 0)));
                }
                if self.editor.image_before_cursor().is_some() {
                    entries.push(("Поменять изображение".into(), act(CtxAction::ImageReplace, 0)));
                    entries.push(("Удалить изображение".into(), act(CtxAction::ImageDelete, 0)));
                }
            }
        }
        Some(entries)
    }

    /// Накладывает панель поверх окна в точке `pos`; клик вне панели отправляет `close`.
    fn overlay_at<'a>(
        &'a self,
        base: Element<'a, Message>,
        panel: Element<'a, Message>,
        pos: (f32, f32),
        close: Message,
    ) -> Element<'a, Message> {
        let backdrop = mouse_area(container(text("")).width(Length::Fill).height(Length::Fill))
            .on_press(close.clone())
            .on_right_press(close);
        let placed = container(panel)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(iced::Padding { top: pos.1.max(0.0), left: pos.0.max(0.0), right: 0.0, bottom: 0.0 });
        Stack::with_children(vec![base, backdrop.into(), placed.into()]).into()
    }

    /// Собирает колонку пунктов всплывающего меню и оценивает её размер (ширина, высота).
    /// Соглашения: «---» — разделитель; пункт с Noop — заголовок группы; Noop с «~» — недоступный пункт;
    /// «\t» в подписи отделяет подсказку сочетания клавиш.
    fn popup_column(entries: Vec<(String, Message)>) -> (Column<'static, Message>, f32, f32) {
        let mut items = Column::new().spacing(1).padding(4);
        let mut height = 8.0_f32;
        let mut width = 200.0_f32;
        for (label, message) in entries {
            let is_noop = matches!(message, Message::Noop);
            if label == "---" {
                items = items.push(container(hline()).padding([3, 6]));
                height += 8.0 + 1.0;
            } else if is_noop && label.starts_with('~') {
                let shown = label.trim_start_matches('~').to_string();
                width = width.max(Self::ui_text_w(&shown, FONT_UI) + 40.0);
                items = items.push(container(text(shown).size(FONT_UI).color(pal_muted())).padding([5, 10]));
                height += 28.0 + 1.0;
            } else if is_noop {
                width = width.max(Self::ui_text_w(&label, FONT_SMALL) + 40.0);
                items = items.push(container(text(label).size(FONT_SMALL).color(pal_muted())).padding([4, 10]));
                height += 24.0 + 1.0;
            } else {
                let (left, hint) = match label.split_once('\t') {
                    Some((left, hint)) => (left.to_string(), hint.to_string()),
                    None => (label.clone(), String::new()),
                };
                width = width.max(Self::ui_text_w(&left, FONT_UI) + Self::ui_text_w(&hint, FONT_SMALL) + 48.0);
                items = items.push(
                    button(
                        row![
                            text(left).size(FONT_UI),
                            horizontal_space(),
                            text(hint).size(FONT_SMALL).color(pal_muted()),
                        ]
                        .spacing(12)
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([5, 10])
                    .style(flat_button_style(false))
                    .on_press(message),
                );
                height += 28.0 + 1.0;
            }
        }
        (items, width.min(460.0), height)
    }

    /// Всплывающее меню у курсора: список пунктов в рамке; клик вне меню закрывает его.
    fn with_context_popup<'a>(&'a self, base: Element<'a, Message>) -> Element<'a, Message> {
        let Some(entries) = self.context_entries() else {
            return base;
        };
        let (items, width, height) = Self::popup_column(entries);
        let (x, y) = self.ctx_pos;
        // Меню не выходит за правый и нижний край окна.
        let x = x.min((self.window_w - width - 4.0).max(0.0)).max(0.0);
        let y = y.min((self.window_h - height - 4.0).max(0.0)).max(0.0);
        let menu = container(items)
            .width(Length::Fixed(width))
            .style(popup_box_style);
        self.overlay_at(base, menu.into(), (x, y), Message::CtxClose)
    }

    /// Ширина кнопки в строке меню; по ней же считается положение выпадающего списка.
    fn menu_button_w(label: &str) -> f32 {
        // The narrow estimate used elsewhere can undercount the Cyrillic fallback font.
        // Include room for that font and both 10 px button paddings.
        (label.chars().count() as f32 * FONT_UI * 0.75 + 20.0).ceil()
    }

    fn menu_x(menu: Menu) -> f32 {
        let mut x = 6.0;
        for (item, label) in [(Menu::File, "Файл"), (Menu::View, "Вид"), (Menu::Window, "Окна"), (Menu::Help, "Справка")] {
            if item == menu {
                return x;
            }
            x += Self::menu_button_w(label) + 2.0;
        }
        x
    }

    /// Выпадающий список верхнего меню: всплывает под своей кнопкой, не сдвигает окно,
    /// закрывается кликом снаружи или Esc; при открытом меню наведение переключает пункты строки.
    fn with_menu_popup<'a>(&'a self, base: Element<'a, Message>) -> Element<'a, Message> {
        let Some(menu) = self.menu_open else {
            return base;
        };
        let sep = || ("---".to_string(), Message::Noop);
        let item = |label: &str, tool: Tool| (label.to_string(), Message::MenuItem(tool));
        let mark = |on: bool| if on { "● " } else { "    " };
        let mut entries: Vec<(String, Message)> = Vec::new();
        match menu {
            Menu::File => {
                entries.push(item("Новый проект", Tool::New));
                entries.push(item("Открыть проект", Tool::Open));
                if !self.settings.recent.is_empty() {
                    entries.push(sep());
                    entries.push(("Недавние проекты".to_string(), Message::Noop));
                    for (index, path) in self.settings.recent.iter().enumerate().take(5) {
                        let name = std::path::Path::new(path)
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .unwrap_or_else(|| path.clone());
                        entries.push((name, Message::OpenRecent(index)));
                    }
                }
                entries.push(sep());
                entries.push(item("Сохранить", Tool::Save));
                if self.page_recovery_needed { entries.push(("Восстановить страницу".into(), Message::RecoverDeletedPage)); }
                entries.push(item("Закрыть проект", Tool::CloseProject));
                entries.push(sep());
                entries.push(item("Выход", Tool::Quit));
            }
            Menu::View => {
                let tab = self.active_tab();
                entries.push((format!("{}Редактор", mark(tab == TabKind::Editor)), Message::MenuItem(Tool::Editor)));
                entries.push((format!("{}Доска (граф сюжета)", mark(tab == TabKind::Board)), Message::MenuItem(Tool::Graph)));
                entries.push((format!("{}Карта мира", mark(tab == TabKind::Map)), Message::MenuItem(Tool::MapView)));
                entries.push(sep());
                entries.push((format!("{}Светлая тема", mark(!is_dark())), Message::MenuItem(Tool::SetLight)));
                entries.push((format!("{}Тёмная тема", mark(is_dark())), Message::MenuItem(Tool::SetDark)));
            }
            Menu::Window => {
                entries.push((format!("{}Панель страниц", mark(self.show_pages)), Message::MenuItem(Tool::TogglePages)));
                entries.push((format!("{}Панель мира", mark(self.show_world)), Message::MenuItem(Tool::ToggleWorldPanel)));
                entries.push(sep());
                entries.push(("Отдельные окна".to_string(), Message::Noop));
                entries.push(("Вынести «Страницы»".to_string(), Message::PopOutPane(PaneKind::Pages)));
                entries.push(("Вынести «Мир»".to_string(), Message::PopOutPane(PaneKind::World)));
                entries.push(("Объединить «Страницы» и «Мир» во вкладки".to_string(), Message::CreateDetachedTabGroup));
                entries.push(sep());
                entries.push(("Панель инструментов".to_string(), Message::Noop));
                entries.push((format!("{}Сверху", mark(self.settings.tools_position == "top")), Message::SetToolPosition("top".to_string())));
                entries.push((format!("{}Снизу", mark(self.settings.tools_position == "bottom")), Message::SetToolPosition("bottom".to_string())));
            }
            Menu::Help => {
                entries.push(item("О программе", Tool::About));
                entries.push(item("Диагностика страниц A4", Tool::Diagnostics));
                entries.push(item("Быстрые клавиши", Tool::Shortcuts));
            }
        }
        let (items, width, mut height) = Self::popup_column(entries);
        let mut items = items;
        if menu == Menu::View {
            items = items.push(container(hline()).padding([3, 6]));
            items = items.push(container(text_btn("Формат листа…", Message::FormatWindow(true))).padding([4, 10]));
            items = items.push(container(text_btn("Другой цвет…", Message::AccentWindow)).padding([4, 10]));
            items = items.push(container(text("Акцентный цвет").size(FONT_SMALL).color(pal_muted())).padding([4, 10]));
            let mut swatches = Row::new().spacing(6);
            for (name, value) in [("Оливковый", 0x4D5134), ("Синий", 0x3975B7), ("Бирюзовый", 0x168C86), ("Бордовый", 0xA33B52), ("Фиолетовый", 0x7955A5), ("Графитовый", 0x59636E)] {
                let selected = self.settings.accent == value;
                swatches = swatches.push(
                    tip(
                        button(text(if selected { "●" } else { " " }).size(FONT_SMALL))
                            .width(Length::Fixed(28.0)).height(Length::Fixed(28.0))
                            .style(move |theme: &Theme, status| button::Style {
                                background: Some(Background::Color(hex(value))),
                                text_color: Color::WHITE,
                                border: Border { color: if selected { pal_text() } else { pal_border() }, width: if selected { 2.0 } else { 1.0 }, radius: 4.0.into() },
                                ..button::secondary(theme, status)
                            })
                            .on_press(Message::AccentPicked(value)),
                        name,
                        tooltip::Position::Bottom,
                    )
                );
            }
            items = items.push(container(swatches).padding([4, 10]));
            height += 9.0 + 24.0 + 36.0;
        }
        let width = width.max(if menu == Menu::View { 6.0 * 34.0 + 24.0 } else { 0.0 });
        let x = Self::menu_x(menu).min((self.window_w - width - 4.0).max(0.0));
        let panel = container(items)
            .width(Length::Fixed(width))
            .style(popup_box_style);
        let _ = height;
        // Подложка начинается под строкой меню, чтобы кнопки строки оставались доступны для наведения.
        let backdrop = container(
            mouse_area(container(text("")).width(Length::Fill).height(Length::Fill))
                .on_press(Message::MenuClose)
                .on_right_press(Message::MenuClose),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(iced::Padding { top: MENU_BAR_H, left: 0.0, right: 0.0, bottom: 0.0 });
        let placed = container(panel)
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(iced::Padding { top: MENU_BAR_H, left: x, right: 0.0, bottom: 0.0 });
        Stack::with_children(vec![base, backdrop.into(), placed.into()]).into()
    }

    /// Создаёт на доске карточку-ссылку на объект «Мира» (эквивалент Python dropEvent).
    fn add_world_object_to_board(&mut self, object_id: i64) {
        let Some(project) = &self.project else {
            self.status = "Сначала откройте или создайте проект".to_string();
            return;
        };
        let board = match project.db.get_default_board() {
            Ok(Some(board)) => board,
            Ok(None) => {
                self.status = "В проекте нет доски".to_string();
                return;
            }
            Err(error) => {
                self.status = format!("Не удалось открыть доску: {error}");
                return;
            }
        };
        let x = self.graph_cards.iter()
            .map(|card| card.x + if card.width > 80.0 { card.width } else { 360.0 } + 110.0)
            .fold(80.0_f64, f64::max);
        let y = if self.graph_cards.is_empty() { 80.0 } else { 100.0 };
        let object = match project.db.get_world_object(object_id) {
            Ok(Some(object)) => object,
            Ok(None) => {
                self.status = "Объект больше не существует в «Мире».".to_string();
                return;
            }
            Err(error) => {
                self.status = format!("Не удалось прочитать объект: {error}");
                return;
            }
        };
        let card_id = match project.db.create_board_card(board.id, &object.name, "note", x, y) {
            Ok(id) => id,
            Err(error) => {
                self.status = format!("Не удалось создать карточку: {error}");
                return;
            }
        };
        // В случае ошибки привязки удаляем пустую карточку, чтобы не оставлять мусор.
        if let Err(error) = self.apply_world_link(card_id, object_id) {
            let _ = project.db.delete_board_card(card_id);
            self.status = format!("Не удалось связать карточку с объектом: {error}");
            return;
        }
        self.load_graph();
        self.selected = Some(card_id);
        self.ctx = None;
        self.status = format!("На доску добавлена связанная карточка: {}", object.name);
    }

    /// Обновляет источник и поля карточки, не затирая локальные заметки доски.
    fn apply_world_link(&self, card_id: i64, object_id: i64) -> Result<(), String> {
        let project = self.project.as_ref().ok_or_else(|| "Проект не открыт".to_string())?;
        let object = project.db.get_world_object(object_id)
            .map_err(|error| error.to_string())?
            .ok_or_else(|| "Объект не найден".to_string())?;
        let categories = project.db.list_categories().map_err(|error| error.to_string())?;
        let category_name = categories.iter().find(|category| category.id == object.category_id)
            .map(|category| category.name.as_str()).unwrap_or("");
        let card_type = world_category_card_type(category_name);
        let current_card = project.db.list_board_cards(
            project.db.get_default_board().map_err(|error| error.to_string())?
                .ok_or_else(|| "Доска не найдена".to_string())?.id
        ).map_err(|error| error.to_string())?
            .into_iter().find(|card| card.id == card_id);
        let mut extra = serde_json::from_str::<serde_json::Value>(&object.extra_json)
            .unwrap_or_else(|_| serde_json::json!({}));
        if !extra.is_object() { extra = serde_json::json!({}); }
        if let Some(old) = current_card {
            if let Ok(old_extra) = serde_json::from_str::<serde_json::Value>(&old.extra_json) {
                preserve_board_local_fields(&mut extra, &old_extra);
            }
        }
        extra["short_description"] = serde_json::Value::String(object.short_description.clone());
        extra["description"] = serde_json::Value::String(object.description.clone());
        extra["image_path"] = serde_json::Value::String(object.image_path.clone());
        if !category_name.is_empty() {
            extra["world_category"] = serde_json::Value::String(category_name.to_string());
        }
        let patch = BoardCardPatch {
            card_type: Some(card_type.to_string()),
            title: Some(object.name.clone()),
            content: Some(if object.short_description.trim().is_empty() {
                object.description.clone()
            } else { object.short_description.clone() }),
            linked_object_type: Some("world".to_string()),
            linked_object_id: Some(Some(object_id)),
            extra_json: Some(extra.to_string()),
            ..Default::default()
        };
        project.db.update_board_card(card_id, &patch).map_err(|error| error.to_string())
    }

    fn link_board_card_to_world(&mut self, card_id: i64, object_id: i64) {
        match self.apply_world_link(card_id, object_id) {
            Ok(()) => {
                self.ctx = None;
                self.load_graph();
                self.selected = Some(card_id);
                self.status = "Карточка связана с объектом «Мира». Поля источника будут обновляться при сохранении объекта.".to_string();
            }
            Err(error) => self.status = format!("Не удалось связать карточку: {error}"),
        }
    }

    fn unlink_board_card(&mut self, card_id: i64) {
        let Some(project) = &self.project else { return; };
        let patch = BoardCardPatch {
            linked_object_type: Some(String::new()),
            linked_object_id: Some(None),
            ..Default::default()
        };
        match project.db.update_board_card(card_id, &patch) {
            Ok(()) => {
                self.ctx = None;
                self.load_graph();
                self.status = "Связь с объектом «Мира» удалена. Текст карточки сохранён.".to_string();
            }
            Err(error) => self.status = format!("Не удалось удалить связь: {error}"),
        }
    }

    fn open_linked_world_object(&mut self, card_id: i64) {
        let object_id = self.graph_cards.iter().find(|card| card.id == card_id)
            .filter(|card| card.linked_object_type == "world")
            .and_then(|card| card.linked_object_id);
        let Some(object_id) = object_id else {
            self.status = "У карточки нет связанного объекта «Мира».".to_string();
            return;
        };
        let Some(project) = &self.project else { return; };
        let object = match project.db.get_world_object(object_id) {
            Ok(Some(object)) => object,
            Ok(None) => {
                self.status = "Связанный объект больше не существует в «Мире».".to_string();
                return;
            }
            Err(error) => {
                self.status = format!("Не удалось открыть объект: {error}");
                return;
            }
        };
        self.refresh_world();
        self.world_mode = true;
        self.show_world = true;
        self.selected_category = Some(object.category_id);
        self.load_objects(object.category_id);
        self.select_object(object_id);
        self.ctx = None;
    }

    fn delete_board_card_from_context(&mut self, card_id: i64) {
        let Some(project) = &self.project else { return; };
        match project.db.delete_board_card(card_id) {
            Ok(()) => {
                if self.selected == Some(card_id) { self.selected = None; }
                self.ctx = None;
                self.load_graph();
                self.status = "Карточка удалена вместе со связанными стрелками.".to_string();
            }
            Err(error) => self.status = format!("Не удалось удалить карточку: {error}"),
        }
    }

    /// Подтягивает имя, описания и категорию источника во все связанные карточки.
    fn refresh_linked_board_objects(&mut self, object_id: i64) {
        let cards = match self.project.as_ref().and_then(|project| {
            project.db.get_default_board().ok().flatten()
                .and_then(|board| project.db.list_board_cards(board.id).ok())
        }) {
            Some(cards) => cards,
            None => return,
        };
        let linked_ids: Vec<i64> = cards.into_iter()
            .filter(|card| card.linked_object_type == "world" && card.linked_object_id == Some(object_id))
            .map(|card| card.id).collect();
        for card_id in linked_ids {
            if let Err(error) = self.apply_world_link(card_id, object_id) {
                self.status = format!("Не удалось обновить связанную карточку: {error}");
                return;
            }
        }
        self.load_graph();
    }

    fn toggle_world(&mut self) {
        self.world_mode = !self.world_mode;
        if self.world_mode {
            self.refresh_world();
        }
    }

    fn refresh_world(&mut self) {
        let Some(project) = &self.project else {
            self.categories.clear();
            self.objects.clear();
            self.map_world_object_names.clear();
            return;
        };
        if let Ok(list) = project.db.list_categories() {
            self.categories = list;
        }
        self.refresh_map_world_object_names();
        // Категория из другого проекта не действует; иначе выбираем последнюю использованную.
        if self.selected_category.is_some_and(|id| !self.categories.iter().any(|c| c.id == id)) {
            self.selected_category = None;
        }
        if self.selected_category.is_none() {
            let saved = self.settings.last_category.clone();
            self.selected_category = self
                .categories
                .iter()
                .find(|c| c.name == saved)
                .or_else(|| self.categories.first())
                .map(|c| c.id);
        }
        if let Some(category) = self.selected_category {
            self.load_objects(category);
        }
    }

    fn load_objects(&mut self, category_id: i64) {
        let Some(project) = &self.project else {
            return;
        };
        if let Ok(list) = project.db.list_world_objects(category_id) {
            self.object_images.clear();
            for object in &list {
                if !object.image_path.is_empty() {
                    let path = project.db.resolve_asset_path(&object.image_path);
                    if path.exists() {
                        self.object_images.insert(object.id, ImageHandle::from_path(path));
                    }
                }
            }
            self.objects = list;
        }
    }

    fn select_category(&mut self, id: i64) {
        if self.object_dirty_since.is_some() && !self.save_world_object_now(false) { return; }
        self.selected_category = Some(id);
        if let Some(name) = self.categories.iter().find(|c| c.id == id).map(|c| c.name.clone()) {
            self.settings.last_category = name;
            self.settings.save();
        }
        self.selected_object = None;
        self.clear_object_fields();
        self.load_objects(id);
    }

    fn select_object(&mut self, id: i64) {
        if self.selected_object != Some(id) && self.object_dirty_since.is_some()
            && !self.save_world_object_now(false)
        {
            return;
        }
        self.selected_object = Some(id);
        self.object_dirty_since = None;
        self.object_typed_values.clear();
        if let Some(object) = self.objects.iter().find(|o| o.id == id) {
            self.object_name = object.name.clone();
            self.object_short = object.short_description.clone();
            self.object_desc = object.description.clone();
            let extra = match serde_json::from_str::<Value>(&object.extra_json) {
                Ok(value) if value.is_object() => serde_json::to_string_pretty(&value).unwrap_or_else(|_| "{}".to_string()),
                Ok(_) => "{}".to_string(),
                Err(_) if object.extra_json.trim().is_empty() => "{}".to_string(),
                Err(_) => object.extra_json.clone(),
            };
            self.object_extra_json = text_editor::Content::with_text(&extra);
            for (key, _) in world_typed_field_schema(self.categories.iter().find(|c| Some(c.id) == self.selected_category).map(|c| c.name.as_str()).unwrap_or("")) {
                self.object_typed_values.insert((*key).to_string(), world_extra_field_value(&extra, key));
            }
        }
    }

    fn create_world_category_from_prompt(&mut self) {
        let name = self.world_category_name.trim().to_string();
        if name.is_empty() {
            self.status = "Введите название категории".to_string();
            return;
        }
        let result = match &self.project {
            Some(project) => project.db.create_category(&name),
            None => {
                self.status = "Сначала откройте или создайте проект".to_string();
                return;
            }
        };
        match result {
            Ok(id) => {
                self.world_category_prompt = false;
                self.world_category_name.clear();
                self.world_category_edit_id = None;
                self.refresh_world();
                self.select_category(id);
                self.status = format!("Создана категория: {name}");
            }
            Err(e) => self.status = format!("Не удалось создать категорию: {e}"),
        }
    }

    fn begin_category_rename(&mut self, id: i64) {
        let Some(category) = self.categories.iter().find(|category| category.id == id).cloned() else {
            self.status = "Категория больше не существует".to_string();
            return;
        };
        if category.is_default {
            self.status = "Встроенные категории нельзя переименовывать".to_string();
            return;
        }
        if self.object_dirty_since.is_some() && !self.save_world_object_now(false) { return; }
        self.world_category_prompt = true;
        self.world_object_prompt = false;
        self.world_category_edit_id = Some(id);
        self.world_category_name = category.name.clone();
    }

    fn rename_world_category_from_prompt(&mut self) {
        let Some(id) = self.world_category_edit_id else {
            self.status = "Не выбрана категория для переименования".to_string();
            return;
        };
        let name = self.world_category_name.trim().to_string();
        if name.is_empty() {
            self.status = "Введите название категории".to_string();
            return;
        }
        if self.object_dirty_since.is_some() && !self.save_world_object_now(false) { return; }
        let Some(project) = &self.project else {
            self.status = "Сначала откройте или создайте проект".to_string();
            return;
        };
        let result = project.db.rename_category(id, &name);
        match result {
            Ok(()) => {
                self.world_category_prompt = false;
                self.world_category_edit_id = None;
                self.world_category_name.clear();
                if self.settings.last_category == self.categories.iter().find(|c| c.id == id).map(|c| c.name.as_str()).unwrap_or("") {
                    self.settings.last_category = name.clone();
                    self.settings.save();
                }
                self.refresh_world();
                self.select_category(id);
                self.status = format!("Категория переименована: {name}");
            }
            Err(error) => self.status = format!("Не удалось переименовать категорию: {error}"),
        }
    }

    fn request_category_delete(&mut self, id: i64) {
        let Some(category) = self.categories.iter().find(|category| category.id == id).cloned() else {
            self.status = "Категория больше не существует".to_string();
            return;
        };
        if category.is_default {
            self.status = "Встроенные категории нельзя удалять".to_string();
            return;
        }
        if self.object_dirty_since.is_some() && !self.save_world_object_now(false) { return; }
        let Some(project) = &self.project else { return; };
        let result = project.db.delete_category(id);
        match result {
            Ok(true) => {
                if self.selected_category == Some(id) {
                    self.selected_category = None;
                    self.selected_object = None;
                    self.clear_object_fields();
                    self.object_dirty_since = None;
                }
                if self.settings.last_category == category.name {
                    self.settings.last_category.clear();
                    self.settings.save();
                }
                self.refresh_world();
                if self.selected_category.is_none() {
                    if let Some(next) = self.categories.first().map(|category| category.id) {
                        self.select_category(next);
                    }
                }
                self.status = format!("Категория «{}» и её объекты удалены", category.name);
            }
            Ok(false) => {
                self.status = "Категория не найдена или защищена".to_string();
            }
            Err(error) => self.status = format!("Не удалось удалить категорию: {error}"),
        }
    }

    fn create_world_object_from_prompt(&mut self) {
        let name = self.world_create_object_name.trim().to_string();
        if name.is_empty() {
            self.status = "Введите название объекта".to_string();
            return;
        }
        let Some(category) = self.selected_category else {
            self.status = "Сначала выберите категорию".to_string();
            return;
        };
        let result = match &self.project {
            Some(project) => project.db.create_world_object(category, &name),
            None => {
                self.status = "Сначала откройте или создайте проект".to_string();
                return;
            }
        };
        match result {
            Ok(id) => {
                self.world_object_prompt = false;
                self.world_create_object_name.clear();
                self.load_objects(category);
                self.select_object(id);
                self.status = format!("Создан объект: {name}");
            }
            Err(e) => self.status = format!("Не удалось создать объект: {e}"),
        }
    }

    fn world_action(&mut self, action: WorldAction) {
        match action {
            WorldAction::NewCategory => {
                if self.project.is_none() {
                    self.status = "Сначала откройте или создайте проект".to_string();
                    return;
                }
                self.world_category_prompt = true;
                self.world_object_prompt = false;
                self.world_category_name.clear();
            }
            WorldAction::NewObject => {
                if self.selected_category.is_none() {
                    self.status = "Сначала выберите категорию".to_string();
                    return;
                }
                if self.project.is_none() {
                    self.status = "Сначала откройте или создайте проект".to_string();
                    return;
                }
                self.world_object_prompt = true;
                self.world_category_prompt = false;
                self.world_create_object_name.clear();
            }
            WorldAction::RenameObject => {
                let Some(id) = self.selected_object else {
                    self.status = "Сначала выберите объект".to_string();
                    return;
                };
                let name = self.object_name.trim().to_string();
                if name.is_empty() {
                    self.status = "Введите название объекта".to_string();
                    return;
                }
                let Some(project) = &self.project else {
                    return;
                };
                let patch = WorldObjectPatch { name: Some(name.clone()), ..Default::default() };
                let result = project.db.update_world_object(id, &patch);
                match result {
                    Ok(()) => {
                        if let Some(category) = self.selected_category {
                            self.load_objects(category);
                        }
                        self.refresh_linked_board_objects(id);
                        self.status = format!("Переименовано: {name}");
                    }
                    Err(e) => self.status = format!("Не удалось переименовать: {e}"),
                }
            }
            WorldAction::SaveObject => {
                if self.selected_object.is_none() {
                    self.status = "Сначала выберите объект".to_string();
                } else {
                    if self.save_world_object_now(false) {
                        self.status = "Объект сохранён; связанные карточки доски обновлены".to_string();
                    }
                }
            }
            WorldAction::PickImage => {
                let Some(id) = self.selected_object else {
                    self.status = "Сначала выберите объект".to_string();
                    return;
                };
                let Some(path) = self.ask_image(Message::WorldAction(WorldAction::PickImage))
                else {
                    return;
                };
                let Some(project) = &self.project else {
                    return;
                };
                let stored = match project.db.add_asset(&path) {
                    Ok(stored) => stored,
                    Err(e) => {
                        self.status = format!("Не удалось скопировать картинку: {e}");
                        return;
                    }
                };
                let patch = WorldObjectPatch { image_path: Some(stored), ..Default::default() };
                let result = project.db.update_world_object(id, &patch);
                match result {
                    Ok(()) => {
                        if let Some(category) = self.selected_category {
                            self.load_objects(category);
                        }
                        self.refresh_linked_board_objects(id);
                        self.status = "Картинка добавлена; связанные карточки доски обновлены".to_string();
                    }
                    Err(e) => self.status = format!("Не удалось сохранить картинку: {e}"),
                }
            }
            WorldAction::DeleteObject => {
                let Some(id) = self.selected_object.take() else {
                    self.status = "Сначала выберите объект".to_string();
                    return;
                };
                let Some(project) = &self.project else {
                    return;
                };
                let result = project.db.delete_world_object(id);
                match result {
                    Ok(()) => {
                        self.clear_object_fields();
                        if let Some(category) = self.selected_category {
                            self.load_objects(category);
                        }
                        self.status = "Объект удалён".to_string();
                    }
                    Err(e) => self.status = format!("Не удалось удалить объект: {e}"),
                }
            }
        }
    }

    /// Режим «Список» из Python: компактная портретная плитка с изображением
    /// и названием под ним; ширина плитки зависит от доступной ширины панели.
    fn object_card(
        &self,
        object: &WorldObject,
        tile_width: f32,
        image_width: f32,
        image_height: f32,
    ) -> Element<'_, Message> {
        let preview: Element<'_, Message> = match self.object_images.get(&object.id) {
            Some(handle) => Image::new(handle.clone())
                .width(Length::Fixed(image_width))
                .height(Length::Fixed(image_height))
                .content_fit(iced::ContentFit::Contain)
                .into(),
            None => container(text("нет фото").size(FONT_SMALL).color(pal_muted()))
                .width(Length::Fixed(image_width))
                .height(Length::Fixed(image_height))
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .into(),
        };
        let selected = self.selected_object == Some(object.id);
        let card = button(
            column![
                container(preview).width(Length::Fill).center_x(Length::Fill),
                text(object.name.clone()).size(FONT_SMALL),
            ]
            .spacing(5)
            .width(Length::Fixed((tile_width - 8.0).max(80.0))),
        )
        .width(Length::Fixed(tile_width))
        .height(Length::Fixed(image_height + 49.0))
        .padding(4)
        .style(move |theme: &Theme, status| button::Style {
            background: Some(Background::Color(if selected { pal_panel() } else { pal_panel_alt() })),
            text_color: pal_text(),
            border: Border { color: if selected { pal_accent() } else { pal_border() }, width: if selected { 1.4 } else { 1.0 }, radius: 4.0.into() },
            ..button::secondary(theme, status)
        })
        .on_press(Message::ObjectSelect(object.id));
        mouse_area(card)
            .on_right_press(Message::CtxOpen(CtxMenu::Object(object.id)))
            .on_enter(Message::HoverItem(Some((format!("writerworld-world://{}", object.id), object.name.clone()))))
            .on_exit(Message::HoverItem(None))
            .into()
    }

    /// Правая панель: категории мира, объекты и карточка выбранного объекта.
    /// Правая панель мира: категории, объекты (с поиском по кнопке) и поля выбранного объекта.
    fn world_panel(&self) -> Element<'_, Message> {
        self.world_panel_inner(true)
    }

    /// Панель «Мир»; без собственного заголовка, если его показывает полоса панели.
    fn world_panel_inner(&self, header: bool) -> Element<'_, Message> {
        let mut categories = Column::new().spacing(2);
        for category in &self.categories {
            let selected = self.selected_category == Some(category.id);
            let label = category.name.clone();
            let category_row = button(text(label).size(FONT_UI))
                .width(Length::Fill)
                .padding([4, 10])
                .style(flat_button_style(selected))
                .on_press(Message::CategorySelect(category.id));
            categories = categories.push(
                mouse_area(category_row)
                    .on_right_press(Message::CtxOpen(CtxMenu::Category(category.id))),
            );
        }
        let category_name = self
            .categories
            .iter()
            .find(|c| Some(c.id) == self.selected_category)
            .map(|c| c.name.clone())
            .unwrap_or_else(|| "Объекты".to_string());
        let filtered: Vec<&WorldObject> = self
            .objects
            .iter()
            .filter(|o| matches_query(&o.name, &self.object_search) || matches_query(&o.short_description, &self.object_search))
            .collect();
        // Python WorldPanel starts in "list" mode: a compact two-column
        // portrait gallery. "Cards" mode is a full-width horizontal catalogue
        // row with image, title and short description.
        // Узкая панель «Мир» автоматически переходит в режим карточек (строки):
        // портретная сетка в узкой колонке становится слишком высокой.
        // Режим меняется только кнопками, ширина панели на него не влияет.
        let gallery_mode = self.world_list_view;
        // Нужна только для размера плиток в сетке, на выбор режима не влияет.
        let effective_world_width = self.pane_width(PaneKind::World).unwrap_or(self.side_widths().1).max(360.0);
        let body: Element<'_, Message> = if gallery_mode {
            // Python adapts portrait tiles to the actual object viewport width.
            // In the narrower Rust dock, use one tile per row rather than letting
            // two fixed cards spill beyond the right edge.
            let gallery_width = (effective_world_width - 186.0).max(160.0);
            // Широкая панель (например, «Мир» внизу окна): карточки идут вправо, а не вниз.
            let fit = ((gallery_width + 8.5) / (WORLD_TILE_W + 8.0)).floor() as usize;
            let columns = if fit >= 2 { fit } else if gallery_width >= 184.0 { 2 } else { 1 };
            let tile_width = if fit >= 2 {
                WORLD_TILE_W
            } else if columns == 2 {
                ((gallery_width - 8.0) / 2.0).clamp(88.0, 160.0)
            } else {
                gallery_width.clamp(108.0, 220.0)
            };
            let image_width = (tile_width - 26.0).clamp(60.0, 112.0);
            let image_height = image_width * 1.36;
            let mut gallery = Column::new().spacing(8);
            for pair in filtered.chunks(columns) {
                let mut line = Row::new().spacing(8);
                for object in pair {
                    line = line.push(self.object_card(object, tile_width, image_width, image_height));
                }
                gallery = gallery.push(line);
            }
            scrollable(gallery).height(Length::Fill).into()
        } else {
            let mut catalogue = Column::new().spacing(6);
            for object in &filtered {
                catalogue = catalogue.push(self.object_row(object));
            }
            scrollable(catalogue).height(Length::Fill).into()
        };
        let top = row![
            panel_title("Мир"),
            horizontal_space(),
            text_btn("+ Категория", Message::WorldAction(WorldAction::NewCategory)),
        ]
        .width(Length::Fill);
        let object_bar = column![
            container(text(category_name).size(FONT_SMALL).color(pal_muted()))
                .width(Length::Fill)
                .clip(true),
            row![
                world_toolbar_button(
                    ICON_SEARCH,
                    if self.world_search_open { "Скрыть поиск по объектам" } else { "Показать поиск по объектам" },
                    Message::ToggleWorldSearch,
                    self.world_search_open,
                ),
                world_toolbar_button(
                    ICON_VIEW_GRID,
                    "Список объектов",
                    Message::SetWorldView(true),
                    gallery_mode,
                ),
                world_toolbar_button(
                    ICON_VIEW_LIST,
                    "Карточки объектов",
                    Message::SetWorldView(false),
                    !gallery_mode,
                ),
                horizontal_space(),
                add_plus_button("Создать объект мира", Message::WorldAction(WorldAction::NewObject)),
            ]
            .spacing(4)
            .width(Length::Fill),
        ]
        .spacing(4);
        let mut objects_column = column![object_bar].spacing(8);
        if self.world_object_prompt {
            objects_column = objects_column.push(
                row![
                    text_input("Название нового объекта", &self.world_create_object_name).padding([6.5, 8.0]).style(input_style)
                        .on_input(Message::WorldObjectNameInput)
                        .width(Length::Fill),
                    text_btn("Создать", Message::WorldCreateObject),
                    text_btn("Отмена", Message::WorldCreateCancel),
                ]
                .spacing(4),
            );
        }
        if self.world_search_open {
            objects_column = objects_column.push(
                text_input("Поиск объектов в выбранной категории…", &self.object_search).padding([6.5, 8.0]).style(input_style)
                    .on_input(Message::ObjectSearchInput)
                    .width(Length::Fill),
            );
        }
        objects_column = objects_column.push(hline());
        objects_column = objects_column.push(mouse_area(body).on_right_press(Message::CtxOpen(CtxMenu::WorldEmpty)));
        let categories_column = column![
            panel_heading("Категории"),
            mouse_area(scrollable(categories).height(Length::Fill)).on_right_press(Message::CtxOpen(CtxMenu::WorldEmpty)),
        ]
        .spacing(6)
        .width(Length::Fixed(160.0));
        let columns = row![
            categories_column,
            vline(),
            container(objects_column).width(Length::Fill).height(Length::Fill),
        ]
        .spacing(8)
        .height(Length::Fill);
        let mut content = Column::new().spacing(8);
        if header {
            content = content.push(top).push(hline());
        }
        if self.world_category_prompt {
            let category_prompt = row![
                text_input("Название новой категории", &self.world_category_name).padding([6.5, 8.0]).style(input_style)
                    .on_input(Message::WorldCategoryNameInput)
                    .width(Length::Fill),
                if self.world_category_edit_id.is_some() {
                    text_btn("Сохранить", Message::WorldCategoryRenameSave)
                } else {
                    text_btn("Создать", Message::WorldCreateCategory)
                },
                text_btn("Отмена", Message::WorldCreateCancel),
            ].spacing(4);
            content = content.push(category_prompt);
        }
        content = content.push(columns).padding(8);
        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_theme| container::Style {
                background: Some(Background::Color(pal_panel())),
                ..Default::default()
            })
            .into()
    }

    /// Режим «Карточки» из Python: горизонтальная карточка-каталог,
    /// изображение слева, название и краткое описание справа.
    fn object_row(&self, object: &WorldObject) -> Element<'_, Message> {
        let preview: Element<'_, Message> = match self.object_images.get(&object.id) {
            Some(handle) => Image::new(handle.clone())
                .width(Length::Fixed(86.0))
                .height(Length::Fixed(126.0))
                .content_fit(iced::ContentFit::Contain)
                .into(),
            None => container(text("нет фото").size(FONT_SMALL).color(pal_muted()))
                .width(Length::Fixed(86.0))
                .height(Length::Fixed(126.0))
                .center_x(Length::Fill)
                .center_y(Length::Fill)
                .into(),
        };
        let selected = self.selected_object == Some(object.id);
        let card = button(
            row![
                preview,
                column![
                    text(object.name.clone()).size(FONT_UI),
                    text(object.short_description.clone()).size(FONT_SMALL).color(pal_muted()),
                ]
                .spacing(4)
                .width(Length::Fill),
            ]
            .spacing(10)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .height(Length::Fixed(156.0))
        .padding(6)
        .style(move |theme: &Theme, status| button::Style {
            background: Some(Background::Color(if selected { pal_panel() } else { pal_panel_alt() })),
            text_color: pal_text(),
            border: Border { color: if selected { pal_accent() } else { pal_border() }, width: if selected { 1.4 } else { 1.0 }, radius: 4.0.into() },
            ..button::secondary(theme, status)
        })
        .on_press(Message::ObjectSelect(object.id));
        mouse_area(card)
            .on_right_press(Message::CtxOpen(CtxMenu::Object(object.id)))
            .on_enter(Message::HoverItem(Some((format!("writerworld-world://{}", object.id), object.name.clone()))))
            .on_exit(Message::HoverItem(None))
            .into()
    }

    /// Поля выбранного объекта: название, описания, картинка и сохранение.
    fn object_editor(&self) -> Element<'_, Message> {
        let category_name = self.categories.iter()
            .find(|category| Some(category.id) == self.selected_category)
            .map(|category| category.name.as_str()).unwrap_or("");
        let mut typed_fields = Column::new().spacing(5);
        let schema = world_typed_field_schema(category_name);
        if !schema.is_empty() {
            typed_fields = typed_fields.push(panel_heading("Дополнительно"));
            for (key, label) in schema {
                let value = self.object_typed_values.get(*key).map(String::as_str).unwrap_or("");
                typed_fields = typed_fields.push(
                    text_input(label, value)
                        .padding([6.0, 8.0])
                        .style(input_style)
                        .on_input({ let key = (*key).to_string(); move |value| Message::ObjectTypedFieldInput { key: key.clone(), value } })
                );
            }
        }
        column![
            text_input("Название объекта", &self.object_name).padding([6.5, 8.0]).style(input_style).on_input(Message::ObjectNameInput),
            text_input("Краткое описание", &self.object_short).padding([6.5, 8.0]).style(input_style).on_input(Message::ObjectShortInput),
            text_input("Описание", &self.object_desc).padding([6.5, 8.0]).style(input_style).on_input(Message::ObjectDescInput),
            typed_fields,
            panel_heading("Дополнительные данные · JSON"),
            text_editor(&self.object_extra_json)
                .placeholder("{\n  \"role\": \"Главный персонаж\",\n  \"status\": \"Жив\"\n}")
                .height(Length::Fixed(132.0))
                .on_action(Message::ObjectExtraEdit),
            text("Типизированные поля и JSON-редактор изменяют одни и те же данные. Неизвестные ключи сохраняются.")
                .size(FONT_SMALL).color(pal_muted()),
            row![
                text_btn("Картинка", Message::WorldAction(WorldAction::PickImage)),
                text_btn("Сохранить объект", Message::WorldAction(WorldAction::SaveObject)),
            ].spacing(4),
        ]
        .spacing(6)
        .into()
    }

    fn theme(&self) -> Theme {
        use iced::theme::Palette;
        if self.settings.dark {
            Theme::custom(
                "Writer World Dark".to_string(),
                Palette {
                    background: hex(0x202328),
                    text: hex(0xE7E9ED),
                    primary: hex(0x30353D),
                    success: hex(0x3E7B5A),
                    danger: hex(0xA33B3B),
                },
            )
        } else {
            Theme::custom(
                "Writer World Light".to_string(),
                Palette {
                    background: hex(0xE8E8E8),
                    text: hex(0x252525),
                    primary: hex(0xD9D9D9),
                    success: hex(0x3E7B5A),
                    danger: hex(0xA33B3B),
                },
            )
        }
    }

    fn theme_for_window(&self, _window: iced::window::Id) -> Option<Theme> {
        Some(self.theme())
    }

    fn title_for_window(&self, id: iced::window::Id) -> String {
        self.detached_windows.get(&id).map(|window| {
            if window.panes.len() > 1 {
                "Writer World — Группа панелей".to_string()
            } else {
                match window.active {
                    PaneKind::Pages => "Writer World — Страницы".to_string(),
                    PaneKind::World => "Writer World — Мир".to_string(),
                    PaneKind::Editor => "Writer World — Редактор".to_string(),
                }
            }
        }).unwrap_or_else(|| match &self.project {
            Some(project) => format!("{} · Writer World", project.db.path().file_stem()
                .unwrap_or_default().to_string_lossy()),
            None => "Writer World".to_string(),
        })
    }

    /// Ставит проект в начало списка недавних и сохраняет настройки.
    fn remember_recent(&mut self, path: &PathBuf) {
        let text = path.to_string_lossy().to_string();
        self.settings.recent.retain(|p| p != &text);
        self.settings.recent.insert(0, text);
        self.settings.recent.truncate(8);
        self.settings.save();
    }

    /// Captured editing shortcuts belong to the focused text input, not the manuscript.
    fn relay_shortcut(latin: &str, status: event::Status) -> bool {
        matches!(status, event::Status::Ignored) || matches!(latin, "s" | "o" | "n" | "f" | "q")
    }

    fn subscription(&self) -> Subscription<Message> {
        let keys = event::listen_with(|event, status, window_id| {
            if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = &event {
                return Some(Message::PointerDown);
            }
            if let Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) = &event {
                return Some(Message::SplitEnd(window_id));
            }
            // Сочетания Ctrl+буква определяются по физической клавише, поэтому работают в любой раскладке
            // (в русской Ctrl+S приходит как «ы»). Не дублируем ввод, обработанный полем.
            if let Event::Keyboard(keyboard::Event::KeyPressed { key, physical_key, modifiers, text, .. }) = &event {
                if *key == Key::Named(Named::Escape) {
                    return Some(Message::Key(window_id, key.clone(), *modifiers, None));
                }
                if (modifiers.command() || modifiers.control()) && !modifiers.alt() {
                    if let Some(latin) = latin_from_physical(physical_key).filter(|c| App::relay_shortcut(c, status)) {
                        return Some(Message::Key(window_id, Key::Character(latin.into()), *modifiers, text.as_ref().map(|t| t.to_string())));
                    }
                }
            }
            if !matches!(status, event::Status::Ignored) {
                return None;
            }
            match event {
                Event::Window(iced::window::Event::Moved(point)) => {
                    Some(Message::WindowMoved(window_id, point.x, point.y))
                }
                Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, text, .. }) => {
                    Some(Message::Key(window_id, key, modifiers, text.map(|t| t.to_string())))
                }
                Event::Keyboard(keyboard::Event::ModifiersChanged(modifiers)) => Some(Message::ModifiersChanged(window_id, modifiers)),
                Event::Mouse(mouse::Event::CursorMoved { position }) => Some(Message::PointerMoved { window_id, x: position.x, y: position.y }),
                _ => None,
            }
        });
        let window = iced::window::resize_events().map(|(id, size)| Message::WindowResized(id, size.width, size.height));
        let autosave = iced::time::every(Duration::from_millis(100)).map(Message::AutosaveTick);
        let close_requested = iced::window::close_requests().map(Message::WindowCloseRequested);
        let closed = iced::window::close_events().map(Message::WindowClosed);
        Subscription::batch([keys, window, autosave, close_requested, closed])
    }

    /// Панель инструментов в три строки, чтобы все кнопки помещались в окно:
    /// форматирование, таблица, документ и экраны.
    /// Подпись связи: одно поле и кнопки; показывается под панелью доски.
    fn edge_label_panel(&self) -> Element<'_, Message> {
        let Some(edit) = &self.edge_edit else {
            return Column::new().into();
        };
        let body = column![
            panel_heading("Подпись связи"),
            text_input("Текст на связи", &edit.label)
                .padding([6.5, 8.0])
                .style(input_style)
                .on_input(Message::EdgeLabelInput)
                .on_submit(Message::EdgeLabelSave)
                .width(Length::Fill),
            row![
                horizontal_space(),
                text_btn("Отмена", Message::EdgeLabelCancel),
                text_btn("Сохранить", Message::EdgeLabelSave),
            ]
            .spacing(4),
        ]
        .spacing(8);
        container(body)
            .padding(10)
            .width(Length::Fill)
            .style(|_theme| container::Style {
                background: Some(Background::Color(pal_panel())),
                border: Border { color: pal_border(), width: 1.0, radius: 4.0.into() },
                ..Default::default()
            })
            .into()
    }

    /// Редактор карточки: название, текст и кнопки сохранения; показывается под панелью доски.
    fn card_edit_panel(&self) -> Element<'_, Message> {
        let Some(edit) = &self.card_edit else {
            return Column::new().into();
        };
        let mut body = column![
            panel_heading("Карточка"),
            text_input("Название карточки", &edit.title)
                .padding([6.5, 8.0])
                .style(input_style)
                .on_input(Message::CardEditTitle)
                .width(Length::Fill),
            text_editor(&edit.content)
                .height(Length::Fixed(76.0))
                .on_action(Message::CardEditAction),
        ]
        .spacing(8);
        for (index, (_key, label, value)) in edit.fields.iter().enumerate() {
            body = body.push(
                row![
                    text(label.clone()).size(FONT_SMALL).width(Length::Fixed(130.0)),
                    text_input(label, value)
                        .padding([6.5, 8.0])
                        .style(input_style)
                        .on_input(move |v| Message::CardFieldInput { index, value: v })
                        .width(Length::Fill),
                ]
                .spacing(6)
                .align_y(iced::alignment::Vertical::Center),
            );
        }
        if let Some(lines) = &edit.choice_lines {
            body = body.push(text("Варианты ответа · каждый с новой строки").size(FONT_SMALL))
                .push(text_editor(lines).height(Length::Fixed(76.0)).on_action(Message::BoardChoiceLines));
        }
        for (index, (label, value)) in edit.custom.iter().enumerate() {
            body = body.push(
                row![
                    text_input("Поле", label)
                        .padding([6.5, 8.0])
                        .style(input_style)
                        .on_input(move |v| Message::CustomFieldLabel { index, value: v })
                        .width(Length::Fixed(130.0)),
                    text_input("Значение", value)
                        .padding([6.5, 8.0])
                        .style(input_style)
                        .on_input(move |v| Message::CustomFieldValue { index, value: v })
                        .width(Length::Fill),
                    button(toolbar_icon(ICON_CLOSE, false)).padding(3).style(ui_btn_style(false)).on_press(Message::CustomFieldRemove(index)),
                ]
                .spacing(6)
                .align_y(iced::alignment::Vertical::Center),
            );
        }
        let actions = row![
            text_btn("+ Поле", Message::CustomFieldAdd),
            horizontal_space(),
            text_btn("Закрыть", Message::CardEditCancel),
            text_btn("Сохранить", Message::CardEditSave).style(ui_btn_style(true)),
        ].spacing(4);
        let details_height = (self.window_h * 0.27).clamp(112.0, 265.0);
        container(column![scrollable(body).height(Length::Fixed(details_height)),actions].spacing(6))
            .padding(10)
            .width(Length::Fill)
            .style(|_theme| container::Style {
                background: Some(Background::Color(pal_panel())),
                border: Border { color: pal_border(), width: 1.0, radius: 4.0.into() },
                ..Default::default()
            })
            .into()
    }

    /// Отчёт проверки: вступление, список результатов с признаками и кнопка «Закрыть».
    fn flow_report_panel(&self, report: &[(Level, String)]) -> Element<'_, Message> {
        let mut list = Column::new().spacing(6);
        for (level, message) in report {
            let (mark, color) = match level {
                Level::Success => ("✓", Color::from_rgb8(0x6F, 0xC2, 0x8A)),
                Level::Warning => ("⚠", Color::from_rgb8(0xE0, 0xB0, 0x5A)),
                Level::Info => ("•", pal_muted()),
            };
            list = list.push(
                row![
                    text(mark).size(FONT_UI).color(color).font(iced::Font::with_name("Segoe UI Symbol")),
                    text(message.clone()).size(FONT_UI).width(Length::Fill),
                ]
                .spacing(10)
                .align_y(iced::alignment::Vertical::Top),
            );
        }
        let body = column![
            panel_heading("Проверка сюжетной схемы"),
            text("Проверка ищет недостающие ветки и изолированные узлы. Она не исполняет игровой скрипт.")
                .size(FONT_SMALL)
                .color(pal_muted()),
            container(scrollable(list).height(Length::Fixed(300.0))).padding([4, 0]),
            row![
                horizontal_space(),
                text_btn("Закрыть", Message::FlowReportClose),
            ],
        ]
        .spacing(10);
        container(body)
            .padding(16)
            .width(Length::Fixed(620.0))
            .style(popup_box_style)
            .into()
    }

    /// Сетка установленных шрифтов в три колонки, прокручивается; каждое имя — этим же шрифтом.
    fn font_grid(&self) -> Element<'_, Message> {
        let current = self.editor.cursor_font_family();
        let mut grid = Column::new().spacing(3);
        for chunk in installed_fonts().chunks(3) {
            let mut line = Row::new().spacing(3);
            for name in chunk {
                let selected = current == *name;
                line = line.push(mouse_area(
                    button(text(name.as_str()).size(FONT_UI).font(iced::Font::with_name(name.as_str())))
                        .width(Length::Fixed(150.0))
                        .height(Length::Fixed(TOOL_BTN))
                        .padding([4, 8])
                        .style(move |_theme, status| menu_item_style(selected, status))
                        .on_press(Message::FontGridPicked(name.clone())),
                )
                .on_enter(Message::FontPreview(name.clone())));
            }
            grid = grid.push(line);
        }
        let panel = container(mouse_area(scrollable(grid).height(Length::Fixed(300.0))).on_exit(Message::FontPreviewEnd))
            .padding(6)
            .width(Length::Fixed(468.0))
            .style(|_theme| container::Style {
                background: Some(Background::Color(Color::from_rgb8(0x6A, 0x6D, 0x72))),
                border: Border { color: Color::from_rgb8(0x4A, 0x4D, 0x52), width: 1.0, radius: 4.0.into() },
                ..Default::default()
            });
        panel.into()
    }

    fn toolbar(&self) -> Element<'_, Message> {
        // Строка инструментов: одна строка внутри редактора, над листом.
        let group_style: Vec<Element<'_, Message>> = vec![
            tool_button("", Tool::Undo).into(),
            tool_button("", Tool::Redo).into(),
            separator(),
            tip(
                pick_list(style_options(), Some(style_name(self.editor.cursor_heading())), Message::StylePicked)
                    .width(Length::Fixed(toolbar_slots(4))).style(combo_style).menu_style(combo_menu_style).text_size(FONT_UI).padding([5.5, 8.0]).handle(pick_list::Handle::Arrow { size: Some(iced::Pixels(FONT_SMALL)) }),
                "Стиль абзаца", tooltip::Position::Bottom,
            ).into(),
            font_button(self.editor.cursor_font_family(), self.font_grid_open),
            tip(
                pick_list(size_options(), Some(format!("{:.0}", self.editor.cursor_font_size())), Message::SizePicked)
                    .width(Length::Fixed(toolbar_slots(2))).style(combo_style).menu_style(combo_menu_style).text_size(FONT_UI).padding([5.5, 8.0]).handle(pick_list::Handle::Arrow { size: Some(iced::Pixels(FONT_SMALL)) }),
                "Размер шрифта в пунктах", tooltip::Position::Bottom,
            ).into(),
        ];
        let cursor_color = self.editor.cursor_color();
        let swatch = cursor_color.as_deref().map(parse_color).unwrap_or(INK);
        let color_hint = format!("Цвет текста: {}", cursor_color.as_deref().unwrap_or("автоматический"));
        let group_format: Vec<Element<'_, Message>> = vec![
            toggle_button(Tool::Bold, self.editor.is_bold()).into(),
            toggle_button(Tool::Italic, self.editor.is_italic()).into(),
            toggle_button(Tool::Underline, self.editor.is_underline()).into(),
            tip(
                button(row![
                    toolbar_icon(include_bytes!("../assets/icons/text-color-palette.svg"), self.color_window),
                    container(text("")).width(Length::Fixed(13.0)).height(Length::Fixed(13.0))
                        .style(move |_| container::Style {
                            background: Some(Background::Color(swatch)),
                            border: Border { color: pal_muted(), width: 1.0, radius: 2.0.into() },
                            ..Default::default()
                        }),
                ].spacing(5).align_y(iced::alignment::Vertical::Center))
                    .width(Length::Fixed(48.0))
                    .height(Length::Fixed(TOOL_BTN)).padding([4, 6]).style(ui_btn_style(self.color_window)).on_press(Message::ColorWindow(true)),
                color_hint, tooltip::Position::Bottom,
            ).into(),
            separator(),
            tip(
                pick_list(align_options(), Some(align_name(self.editor.cursor_align())), Message::AlignPicked)
                    .width(Length::Fixed(toolbar_slots(4))).style(combo_style).menu_style(combo_menu_style).text_size(FONT_UI).padding([5.5, 8.0]).handle(pick_list::Handle::Arrow { size: Some(iced::Pixels(FONT_SMALL)) }),
                "Выравнивание абзаца", tooltip::Position::Bottom,
            ).into(),
            tip(
                pick_list(list_options(), Some(list_name(self.editor.cursor_list())), Message::ListPicked)
                    .width(Length::Fixed(toolbar_slots(2))).style(combo_style).menu_style(combo_menu_style).text_size(FONT_UI).padding([5.5, 8.0]).handle(pick_list::Handle::Arrow { size: Some(iced::Pixels(FONT_SMALL)) }),
                "Тип списка", tooltip::Position::Bottom,
            ).into(),
        ];
        let group_insert: Vec<Element<'_, Message>> = vec![
            tool_button("", Tool::Quote).into(),
            tool_button("Ссылка", Tool::InsertLink).into(),
            separator(),
            tool_button("", Tool::Image).into(),
            tool_button("", Tool::Table).into(),
        ];
        // Широкий редактор — одна строка; при узком — три строки с одинаковыми ширинами элементов
        // (списки TOOLBAR_PICK_W, размер TOOLBAR_SIZE_W), интервал 4 px между строками.
        // Одна строка на всю ширину окна: 30 ячеек сетки ≈ 1000 px, минимум окна 1200 px.
        let mut all = group_style;
        all.push(separator());
        all.extend(group_format);
        all.push(separator());
        all.extend(group_insert);
        let format_row: Element<'_, Message> = Row::with_children(all).spacing(3).align_y(iced::alignment::Vertical::Center).into();
        let table_row = Row::new()
            .spacing(3)
            .push(tool_button("", Tool::New))
            .push(tool_button("", Tool::Open))
            .push(tool_button("", Tool::Save));
        // The story stays on the canvas; the tools are a secondary layer.
        let board_row = self.board_tools();
        // У каждой вкладки своя панель. Сохранение и открытие — только в меню «Файл», как в Python.
        let tab_rows: Element<'_, Message> = match self.active_tab() {
            TabKind::Editor => column![format_row].into(),
            TabKind::Board if self.board_preview.is_some() => board_row,
            TabKind::Board => column![board_row, self.card_edit_panel(), self.edge_label_panel(), self.dialogue_import_panel(), self.variables_panel()].into(),
            TabKind::Map => self.map_tools(),
        };
        if self.graph_view && self.graph_cards.is_empty() && !self.vars_open && !self.dialogue_import_open {
            return horizontal_space().height(Length::Fixed(0.)).into();
        }
        let tool_container = container(tab_rows)
            .width(Length::Fill)
            .padding(6)
            .style(|_theme| container::Style {
                background: Some(Background::Color(pal_panel())),
                ..Default::default()
            });
        column![tool_container, hline()].into()
    }

    fn status_bar(&self) -> Element<'_, Message> {
        let mut status = row![
            container(text(self.status.clone()).size(FONT_UI).color(pal_muted()).wrapping(iced::widget::text::Wrapping::None))
                .width(Length::Fill)
                .clip(true),
        ].spacing(4).align_y(iced::alignment::Vertical::Center);
        if matches!(self.active_tab(), TabKind::Editor) {
            status = status
                .push(text_btn("−", Message::PageZoom(-10)))
                .push(tip(text_btn(format!("{}%", page_zoom_percent()), Message::PageZoom(0)),
                    "Масштаб листа: Ctrl + колесо. Нажатие вернёт 100%", tooltip::Position::Top))
                .push(text_btn("+", Message::PageZoom(10)));
        }
        column![
            hline(),
            container(status).width(Length::Fill).padding([5, 10]).style(|_theme| container::Style {
                background: Some(Background::Color(pal_panel())),
                ..Default::default()
            }),
        ].into()
    }

    /// Левая панель: дерево страниц и папок, действия над выбранным элементом.
    fn sidebar(&self) -> Element<'_, Message> {
        self.sidebar_inner(true)
    }

    /// Дерево страниц; без собственного заголовка, если его показывает полоса панели.
    fn sidebar_inner(&self, header: bool) -> Element<'_, Message> {
        let current = self.active_file();
        let mut list = Column::new();
        // A connected tree must stay in one column; only flat search can wrap.
        let columns = if self.search.trim().is_empty() {
            1
        } else {
            self.pane_width(PaneKind::Pages)
                .map_or(1, |width| (((width - 16.0) / PAGES_COLUMN_W).floor() as usize).clamp(1, 8))
        };
        let mut items: Vec<Element<'_, Message>> = Vec::new();
        let rows = self.sidebar_rows();
        for (position, &(depth, row)) in rows.iter().enumerate() {
            // Есть ли ниже ещё элементы этого уровня внутри той же ветки.
            let more = |level: usize| rows[position + 1..].iter()
                .take_while(|(d, _)| *d >= level)
                .any(|(d, _)| *d == level);
            let is_selected = match self.tree_selected {
                Some(selected) => selected == row.id,
                None => !row.is_folder && Some(row.id) == current,
            };
            let mut guides = Row::new();
            for level in 1..=depth {
                let kind = match (level == depth, more(level)) {
                    (true, true) => Guide::Tee,
                    (true, false) => Guide::Elbow,
                    (false, true) => Guide::Pass,
                    (false, false) => Guide::Blank,
                };
                guides = guides.push(tree_guide(kind));
            }
            let body = row![
                tree_icon(row.kind, self.expanded.contains(&row.id)),
                text(row.title.clone()).size(FONT_UI).wrapping(iced::widget::text::Wrapping::None),
            ]
            .spacing(TREE_ICON_GAP)
            .align_y(iced::alignment::Vertical::Center);
            // Иерархию глав показываем только у файла, выбранного в дереве страниц.
            // Берём заголовки именно из этой строки, а не из открытого редактора:
            // открытая вкладка сама по себе не означает, что файл выбран в дереве.
            let chapters: Vec<(u8, String)> = if !row.is_folder && self.tree_selected == Some(row.id) {
                row.headings.clone()
            } else {
                Vec::new()
            };
            let source = (!row.is_folder).then(|| (format!("writerworld-page://{}", row.id), row.title.clone()));
            let page_row = mouse_area(
                    row![guides, button(body)
                        .width(Length::Fill)
                        .height(Length::Fixed(TREE_ROW_H))
                        .padding([0, TREE_ROW_PAD])
                        .clip(true)
                        .style(flat_button_style(is_selected))
                        .on_press(Message::TreeSelect(row.id))],
                )
                    .on_right_press(Message::CtxOpen(CtxMenu::Page(row.id)))
                    .on_enter(Message::HoverItem(source))
                    .on_exit(Message::HoverItem(None));
            let mut entry = Column::new().push(
                mouse_area(page_row)
                    .on_enter(Message::HoverPage(row.id))
                    .on_exit(Message::LeavePage(row.id)),
            );
            let indents = tree_heading_depths(chapters.iter().map(|(level, _)| *level));
            for (index, (_, title)) in chapters.into_iter().enumerate() {
                let mut guides = Row::new();
                for level in 1..=depth {
                    guides = guides.push(tree_guide(if more(level) { Guide::Pass } else { Guide::Blank }));
                }
                let indent = indents[index];
                for level in 1..=indent {
                    let later_peer = indents[index + 1..].iter().take_while(|d| **d >= level).any(|d| *d == level);
                    guides = guides.push(tree_guide(match (level == indent, later_peer) {
                        (true, true) => Guide::Tee,
                        (true, false) => Guide::Elbow,
                        (false, true) => Guide::Pass,
                        (false, false) => Guide::Blank,
                    }));
                }
                entry = entry.push(row![
                    guides,
                    button(row![toolbar_icon(ICON_CHAPTER, false),
                        text(title).size(FONT_SMALL).wrapping(iced::widget::text::Wrapping::None)]
                        .spacing(TREE_ICON_GAP).align_y(iced::alignment::Vertical::Center))
                        .width(Length::Fill)
                        .height(Length::Fixed(TREE_ROW_H))
                        .padding([0, TREE_ROW_PAD])
                        .clip(true)
                        .style(flat_button_style(false))
                        .on_press(Message::ChapterOpen(row.id, index)),
                ]);
            }
            items.push(entry.into());
        }
        let mut items = items.into_iter();
        loop {
            let mut line = Row::new().spacing(2);
            let mut count = 0;
            while count < columns {
                match items.next() {
                    Some(item) => line = line.push(item),
                    None => break,
                }
                count += 1;
            }
            if count == 0 {
                break;
            }
            while count < columns {
                line = line.push(horizontal_space().width(Length::Fill));
                count += 1;
            }
            list = list.push(line);
        }
        let mut content = Column::new().spacing(8).padding(8);
        if header {
            content = content.push(
                row![
                    panel_title("Страницы"),
                    horizontal_space(),
                    self.pages_header_buttons(),
                ]
                .spacing(4)
                .width(Length::Fill),
            ).push(hline());
        }
        content = content.push(self.page_search_field());
        if self.rename_target.is_some() {
            content = content.push(column![
                text("Новое название").size(FONT_SMALL).color(pal_muted()),
                text_input("Название", &self.rename_text)
                    .id(text_input::Id::new("rename-page")).padding([5, 7]).style(input_style)
                    .on_input(Message::RenameInput).on_submit(Message::TreeAction(TreeAction::Rename)),
                row![
                    text_btn("Сохранить", Message::TreeAction(TreeAction::Rename)),
                    text_btn("Отмена", Message::RenameCancel),
                ].spacing(3),
            ].spacing(3));
        }
        if rows.is_empty() && !self.search.trim().is_empty() {
            list = list.push(text("Ничего не найдено").size(FONT_UI)).push(
                text_btn("Сбросить поиск", Message::SearchInput(String::new())));
        }
        content = content.push(
            mouse_area(scrollable(list).height(Length::Fill))
                .on_right_press(Message::CtxOpen(CtxMenu::PagesEmpty))
                .on_enter(Message::HoverPages(true))
                .on_exit(Message::HoverPages(false)),
        );
        container(content)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_theme| container::Style {
                background: Some(Background::Color(pal_panel())),
                ..Default::default()
            })
            .into()
    }

    /// Кнопки заголовка панели «Страницы»: поиск и новая страница.
    fn pages_header_buttons(&self) -> Element<'_, Message> {
        row![
            outlined_icon_button(ICON_SEARCH, "Поиск страниц", Message::TogglePageSearch, self.page_search_open, PANEL_BTN, PANEL_BTN),
            add_plus_button("Создать файл или папку", Message::PagesPlus),
        ]
        .spacing(4)
        .into()
    }

    /// Центральная часть окна: вкладки, панель инструментов, лист или экран, строка статуса.
    fn editor_column(&self) -> Element<'_, Message> {
        let caret = if self.project.is_some() && !self.map_view && !self.graph_view {
            match self.editor.visual_cell() {
                Some(cell) => self.layout.visual_cell_caret(self.editor.document(), &measurer(), cell),
                None => self.layout.visual_caret(self.editor.document(), &measurer(), self.editor.visual_cursor()),
            }
        } else { None };
        // Высота холста должна включать все рассчитанные листы. Раньше Canvas
        // занимал только высоту окна: последующие A4 рисовались за его границей,
        // поэтому пользователь не мог прокрутить документ и видел обрезанный лист.
        // Берём масштаб 1.0 для расчёта минимально гарантированной высоты:
        // фактический масштаб холста не может быть больше 1.0.
        let view_width = self.pane_width(PaneKind::Editor).unwrap_or_else(|| self.editor_width());
        let zoomed_width = self.layout.config.page_width * page_zoom() + 2.0 * SCREEN_PAD;
        let wide = page_zoom() > 1.0 && zoomed_width > view_width;
        let page_scale = page_geometry(if wide { zoomed_width } else { view_width }, self.layout.config.page_width).0;
        let canvas_height = PAGE_TOP_GAP
            + (self.layout.pages.len().max(1) as f32)
                * (self.layout.config.page_height * page_scale + SCREEN_GAP)
            + SCREEN_PAD;
        // Центрируем лист в базовой ширине редактора (при стандартной ширине «Мир»).
        // Текущая ширина правой панели намеренно не участвует в расчёте: перетаскивание
        // её разделителя не двигает лист. При изменении размера главного окна позиция
        // пересчитывается, а масштаб A4 остаётся 100%.
        let canvas: Element<'_, Message> =
            Element::new(ViewportPageCanvas {
                program: PageCanvas { doc: self.font_preview.as_ref().filter(|_| self.font_grid_open).map_or(self.editor.document(), |p| &p.0), layout: self.font_preview.as_ref().filter(|_| self.font_grid_open).map_or(&self.layout, |p| &p.1), caret, selection: self.editor.selection_range(), image_handles: &self.image_handles, ctrl: self.modifiers.control(), dragging: self.drag_link.is_some(), hover: self.link_hover.as_ref().map(|h| h.0.as_str()) },
                width: if wide { Length::Fixed(zoomed_width) } else { Length::Fill },
                height: Length::Fixed(canvas_height),
            });
        let body: Element<'_, Message> = if self.project.is_none() {
            self.welcome_view()
        } else if self.map_view {
            self.map_workspace()
        } else if self.graph_view {
            self.board_body()
        } else {
            scrollable(canvas)
                .direction(if wide {
                    scrollable::Direction::Both { vertical: Default::default(), horizontal: Default::default() }
                } else {
                    scrollable::Direction::Vertical(Default::default())
                })
                .id(scrollable::Id::new("editor")).width(Length::Fill).height(Length::Fill).into()
        };
        let toolbar = self.toolbar();
        let main = if self.settings.tools_position == "bottom" {
            column![self.tabs(), body, toolbar, self.status_bar()]
        } else {
            column![self.tabs(), toolbar, body, self.status_bar()]
        };
        main.into()
    }

    fn main_view(&self) -> Element<'_, Message> {
        // Как в Python: без проекта остаются строка меню и стартовый экран; панели и инструменты скрыты.
        if self.project.is_none() {
            return self.with_menu_popup(column![self.menu_bar(), self.welcome_view()].into());
        }
        // Боковые панели ужимаются и скрываются при узком окне; редактор не уже EDITOR_MIN_W.
        let (effective_pages_w, effective_world_w) = self.side_widths();
        let body: Element<'_, Message> = if self.pages_visible() && self.world_visible() {
            // Когда обе боковые панели открыты, используем настоящий PaneGrid Iced:
            // заголовки являются зонами перетаскивания, а разделители — интерактивными.
            pane_grid::PaneGrid::new(&self.panes, |_pane, kind, _is_maximized| {
                // Заголовок панели — зона перетаскивания; кнопки справа (controls) не мешают перетаскиванию.
                let (title, controls, content): (&'static str, Option<Element<'_, Message>>, Element<'_, Message>) = match kind {
                    PaneKind::Pages => ("Страницы", Some(self.pages_header_buttons()), self.sidebar_inner(false)),
                    PaneKind::Editor => ("Редактор", None, self.editor_column()),
                    PaneKind::World => ("Мир", Some(text_btn("+ Категория", Message::WorldAction(WorldAction::NewCategory)).into()), self.world_panel_inner(false)),
                };
                let title_element: Element<'_, Message> = panel_title(title).into();
                let mut title_bar = pane_grid::TitleBar::new(title_element)
                    .padding([6, 8])
                    .style(|_theme: &Theme| container::Style {
                        background: Some(Background::Color(pal_panel())),
                        ..Default::default()
                    });
                if let Some(controls) = controls {
                    title_bar = title_bar.controls(controls).always_show_controls();
                }
                // Содержимое обрезается по границам панели и не держит её размер.
                pane_grid::Content::new(container(content).width(Length::Fill).height(Length::Fill).clip(true))
                    .title_bar(title_bar)
            })
            .spacing(1)
            .on_resize(8, Message::PaneResized)
            .on_drag(Message::PaneDragged)
            .width(Length::Fill)
            .height(Length::Fill)
            .into()
        } else {
            // При скрытой боковой панели сохраняем прежнюю компактную компоновку;
            // состояние PaneGrid не сбрасывается и останется доступно при повторном показе.
            let mut row = Row::new();
            if self.pages_visible() && !self.detached_kinds.contains(&PaneKind::Pages) {
                row = row
                    .push(container(self.sidebar()).width(Length::Fixed(effective_pages_w)).height(Length::Fill).clip(true))
                    .push(split_handle(Split::Pages));
            }
            row = row.push(container(self.editor_column()).width(Length::Fill).height(Length::Fill).clip(true));
            if self.world_visible() && !self.detached_kinds.contains(&PaneKind::World) {
                row = row
                    .push(split_handle(Split::World))
                    .push(container(self.world_panel()).width(Length::Fixed(effective_world_w)).height(Length::Fill).clip(true));
            }
            row.height(Length::Fill).into()
        };
        let base: Element<'_, Message> = column![self.menu_bar(), container(body).height(Length::Fill)].into();
        if let Some(report) = &self.flow_report {
            let panel = self.flow_report_panel(report);
            let x = ((self.window_w - 620.0) * 0.5).max(0.0);
            return self.overlay_at(base, panel, (x, 120.0), Message::FlowReportClose);
        }
        if self.font_grid_open {
            let (x, y) = self.font_pos;
            let x = x.min((self.window_w - 472.0).max(0.0));
            return self.overlay_at(base, self.font_grid(), (x, y), Message::CloseFontGrid);
        }
        self.with_context_popup(self.with_menu_popup(self.with_floats(base)))
    }

    /// Плавающие окна поверх основного вида: персонаж/объект и новая таблица.
    fn with_floats<'a>(&'a self, base: Element<'a, Message>) -> Element<'a, Message> {
        let mut layers = vec![base];
        if self.object_window && self.selected_object.is_some() {
            let body = scrollable(self.object_editor()).height(Length::Shrink);
            layers.push(self.float_window(FloatKind::Object, "Редактирование", 380.0, self.object_window_pos, Message::ObjectWindowClose, body.into()));
        }
        if self.table_window {
            layers.push(self.float_window(FloatKind::Table, "Новая таблица", 260.0, self.table_window_pos, Message::TableWindowClose, self.table_form()));
        }
        if self.color_window {
            layers.push(self.float_window(FloatKind::Color, if self.color_accent { "Акцентный цвет" } else { "Цвет текста" }, 240.0, self.color_window_pos, Message::ColorWindow(false), self.color_form()));
        }
        if self.link_open {
            let form = column![
                text("Страница проекта").size(FONT_SMALL),
                pick_list(self.page_options(), None::<String>, Message::LinkPagePicked)
                    .width(Length::Fill).style(combo_style).menu_style(combo_menu_style).text_size(FONT_UI),
                text("или адрес").size(FONT_SMALL),
                text_input("Адрес ссылки", &self.link_input).padding([6.5, 8.0]).style(input_style)
                    .on_input(Message::LinkInput).on_submit(Message::Tool(Tool::LinkInsertNow)),
                text_btn("Вставить", Message::Tool(Tool::LinkInsertNow)),
            ].spacing(6);
            layers.push(self.float_window(FloatKind::Link, "Гиперссылка", 320.0, self.link_window_pos, Message::Tool(Tool::InsertLink), form.into()));
        }
        if self.format_window {
            let mut list = Column::new().spacing(4);
            for (index, format) in PAGE_FORMATS.iter().enumerate() {
                list = list.push(button(text(format.0).size(FONT_UI)).width(Length::Fill).padding([5, 10])
                    .style(ui_btn_style(index == self.page_format())).on_press(Message::PageFormat(index)));
            }
            layers.push(self.float_window(FloatKind::Format, "Формат листа", 260.0, self.format_window_pos, Message::FormatWindow(false), list.into()));
        }
        // Перетаскиваемое название и карточка ссылки под указателем.
        let note = |body: Column<'a, Message>, pos: (f32, f32)| -> Element<'a, Message> {
            let x = (pos.0 + 14.0).min((self.window_w - 330.0).max(0.0));
            let y = (pos.1 + 14.0).min((self.window_h - 220.0).max(0.0));
            container(container(body).max_width(320.0).max_height(200.0).clip(true).padding(8).style(popup_box_style))
                .width(Length::Fill).height(Length::Fill)
                .padding(iced::Padding { top: y, left: x, right: 0.0, bottom: 0.0 })
                .into()
        };
        if let Some((_, title, from)) = &self.drag_link {
            if (self.cursor_pos.0 - from.0).abs() + (self.cursor_pos.1 - from.1).abs() > 8.0 {
                layers.push(note(column![text(title.clone()).size(FONT_UI)], self.cursor_pos));
            }
        } else if let Some((id, from)) = self.drag_page {
            if (self.cursor_pos.0 - from.0).abs() + (self.cursor_pos.1 - from.1).abs() > 8.0 {
                layers.push(note(column![text(self.row_title(id)).size(FONT_UI)], self.cursor_pos));
            }
        } else if let Some((_, title, info, pos)) = &self.link_hover {
            layers.push(note(column![text(title.clone()).size(15), text(info.clone()).size(FONT_SMALL)].spacing(6), *pos));
        }
        if self.float_drag.is_some() {
            layers.push(mouse_area(container(text("")).width(Length::Fill).height(Length::Fill))
                .on_move(Message::FloatMove)
                .on_release(Message::FloatDrop)
                .into());
        }
        Stack::with_children(layers).into()
    }

    fn float_window<'a>(&'a self, kind: FloatKind, title: &'static str, width: f32, pos: (f32, f32), close: Message, body: Element<'a, Message>) -> Element<'a, Message> {
        let header = row![
            mouse_area(container(panel_title(title)).width(Length::Fill)).on_press(Message::FloatGrab(kind)),
            button(toolbar_icon(ICON_CLOSE, false)).padding(3).style(ui_btn_style(false)).on_press(close),
        ];
        let window = container(column![header, body].spacing(8))
            .width(Length::Fixed(width))
            .max_height((self.window_h - pos.1 - 12.0).max(200.0))
            .padding(10)
            .style(popup_box_style);
        container(iced::widget::opaque(window))
            .width(Length::Fill)
            .height(Length::Fill)
            .padding(iced::Padding { top: pos.1, left: pos.0, right: 0.0, bottom: 0.0 })
            .into()
    }

    /// Цвет ссылки на объект «Мира» по его категории.
    fn link_color(&self, url: &str) -> Option<&'static str> {
        let id = url.strip_prefix("writerworld-world://")?.parse().ok()?;
        let object = self.project.as_ref()?.db.get_world_object(id).ok()??;
        let name = self.categories.iter().find(|c| c.id == object.category_id)?.name.to_lowercase();
        Some(if name.contains("персонаж") { "#2f6fd0" }
            else if name.contains("локаци") { "#2e7d32" }
            else if name.contains("предмет") { "#d96b00" }
            else if name.contains("организац") { "#7b3fb5" }
            else if name.contains("крафт") { "#00857a" }
            else { "#b0305c" })
    }

    /// Полные сведения о цели ссылки для всплывающей карточки.
    fn link_info(&self, url: &str) -> (String, String) {
        let db = self.project.as_ref().map(|p| &p.db);
        if let Some(id) = url.strip_prefix("writerworld-world://").and_then(|v| v.parse().ok()) {
            if let Some(o) = db.and_then(|db| db.get_world_object(id).ok().flatten()) {
                let mut info = [o.short_description.as_str(), o.description.as_str()].iter()
                    .filter(|t| !t.is_empty()).copied().collect::<Vec<_>>().join("\n");
                if let Ok(Value::Object(extra)) = serde_json::from_str::<Value>(&o.extra_json) {
                    for (key, value) in extra {
                        let value = value.as_str().map(str::to_string).unwrap_or_else(|| value.to_string());
                        if !value.is_empty() {
                            info.push_str(&format!("\n{key}: {value}"));
                        }
                    }
                }
                return (o.name.clone(), info);
            }
        }
        if let Some(id) = url.strip_prefix("writerworld-page://").and_then(|v| v.parse::<i64>().ok()) {
            if let Some(row) = self.pages.iter().find(|r| r.id == id) {
                return (row.title.clone(), row.headings.iter().map(|(_, title)| title.as_str()).collect::<Vec<_>>().join("\n"));
            }
        }
        ("Ссылка".to_string(), url.to_string())
    }

    /// Цветовой круг (тон и насыщенность) и ползунок яркости.
    fn color_form(&self) -> Element<'_, Message> {
        let (h, s, v) = self.color_hsv;
        let color = hsv_color(h, s, v);
        let code = format!("#{:02x}{:02x}{:02x}", (color.r * 255.0).round() as u8, (color.g * 255.0).round() as u8, (color.b * 255.0).round() as u8);
        let sample = container(text("")).width(Length::Fixed(28.0)).height(Length::Fixed(28.0))
            .style(move |_: &Theme| container::Style { background: Some(Background::Color(color)), ..Default::default() });
        // Готовые цвета: щелчок применяет сразу.
        const PALETTE: [[u32; 8]; 3] = [
            [0x000000, 0x434343, 0x666666, 0x999999, 0xB7B7B7, 0xD9D9D9, 0xEFEFEF, 0xFFFFFF],
            [0xE53935, 0xEF6C00, 0xF9A825, 0x2E7D32, 0x00897B, 0x3975B7, 0x5E35B1, 0xD81B60],
            [0x8E1B1B, 0x8D4A0B, 0x8A6D0B, 0x1B4D1F, 0x00574B, 0x1F4570, 0x35206B, 0x7A0F38],
        ];
        let mut palette = Column::new().spacing(4);
        for colors in PALETTE {
            let mut line = Row::new().spacing(4);
            for value in colors {
                line = line.push(
                    button(text(""))
                        .width(Length::Fixed(24.0))
                        .height(Length::Fixed(24.0))
                        .style(move |_: &Theme, status| button::Style {
                            background: Some(Background::Color(hex(value))),
                            border: Border {
                                color: if matches!(status, button::Status::Hovered) { pal_accent() } else { pal_border() },
                                width: if matches!(status, button::Status::Hovered) { 2.0 } else { 1.0 },
                                radius: RADIUS_CTRL.into(),
                            },
                            ..Default::default()
                        })
                        .on_press(Message::ColorSet(Some(format!("#{value:06x}")))),
                );
            }
            palette = palette.push(line);
        }
        column![
            palette,
            Stack::with_children(vec![
                iced::widget::image(color_wheel_texture(v))
                    .width(Length::Fixed(COLOR_WHEEL_SIZE as f32)).height(Length::Fixed(COLOR_WHEEL_SIZE as f32)).into(),
                Canvas::new(ColorWheel { hsv: self.color_hsv })
                    .width(Length::Fixed(COLOR_WHEEL_SIZE as f32)).height(Length::Fixed(COLOR_WHEEL_SIZE as f32)).into(),
            ]),
            text("Яркость").size(FONT_SMALL),
            iced::widget::slider(0.0..=1.0, v, Message::ColorValue).step(0.01_f32),
            row![sample, text(code.clone()).size(FONT_UI)].spacing(8),
            row![text_btn("Применить", Message::ColorSet(Some(code))), text_btn("Авто", Message::ColorSet(None))].spacing(6),
        ]
        .spacing(8)
        .into()
    }

    /// Выбор размера: наведение на сетку, щелчок вставляет; «+/−» для больших таблиц.
    fn table_form(&self) -> Element<'_, Message> {
        let (rows, cols) = self.table_size;
        let mut grid = Column::new().spacing(2);
        for r in 1..=8 {
            let mut line = Row::new().spacing(2);
            for c in 1..=10 {
                let on = r <= rows && c <= cols;
                let cell = container(text("")).width(Length::Fixed(20.0)).height(Length::Fixed(20.0))
                    .style(move |_: &Theme| container::Style {
                        background: Some(Background::Color(if on { pal_accent() } else { pal_panel_alt() })),
                        border: Border { color: pal_border(), width: 1.0, radius: 2.0.into() },
                        ..Default::default()
                    });
                line = line.push(mouse_area(cell).on_enter(Message::TableSize(r, c)).on_press(Message::TableInsert(r, c)));
            }
            grid = grid.push(line);
        }
        column![
            grid,
            row![text(format!("Строк: {rows}")).size(FONT_UI).width(Length::Fill),
                text_btn("−", Message::TableSize(rows.saturating_sub(1), cols)),
                text_btn("+", Message::TableSize(rows + 1, cols))].spacing(4),
            row![text(format!("Столбцов: {cols}")).size(FONT_UI).width(Length::Fill),
                text_btn("−", Message::TableSize(rows, cols.saturating_sub(1))),
                text_btn("+", Message::TableSize(rows, cols + 1))].spacing(4),
            text_btn("Вставить", Message::TableInsert(rows, cols)),
        ]
        .spacing(6)
        .into()
    }

    fn view_for_window(&self, id: iced::window::Id) -> Element<'_, Message> {
        let Some(window) = self.detached_windows.get(&id) else {
            return self.main_view();
        };
        let active = window.active;
        let panel: Element<'_, Message> = match active {
            PaneKind::Pages => self.sidebar(),
            PaneKind::World => self.world_panel(),
            PaneKind::Editor => self.editor_column(),
        };
        let mut tabs = Row::new().spacing(4).padding([6, 8]);
        for kind in &window.panes {
            let (label, selected) = match kind {
                PaneKind::Pages => ("Страницы", active == PaneKind::Pages),
                PaneKind::World => ("Мир", active == PaneKind::World),
                PaneKind::Editor => ("Редактор", active == PaneKind::Editor),
            };
            tabs = tabs.push(
                button(text(label).size(FONT_UI))
                    .padding([6, 12])
                    .style(flat_button_style(selected))
                    .on_press(Message::SelectDetachedTab(id, *kind))
            );
        }
        let return_label = if window.panes.len() > 1 { "Вернуть все панели" } else { "Вернуть в основное окно" };
        column![
            row![tabs, horizontal_space(), text_btn(return_label, Message::ReturnDetachedGroup(id))],
            container(panel).width(Length::Fill).height(Length::Fill).padding(6),
        ].width(Length::Fill).height(Length::Fill).into()
    }


}

fn hsv_color(h: f32, s: f32, v: f32) -> Color {
    let channel = |n: f32| {
        let k = (n + h * 6.0) % 6.0;
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    Color::from_rgb(channel(5.0), channel(3.0), channel(1.0))
}

const TREE_ROW_H: f32 = 26.0;
const TREE_INDENT: f32 = 22.0;
const TREE_ROW_PAD: u16 = 6;
const TREE_ICON_GAP: f32 = 6.0;

fn tree_heading_depths(levels: impl IntoIterator<Item = u8>) -> Vec<usize> {
    let mut ancestors = Vec::new();
    levels.into_iter().map(|level| {
        while ancestors.last().is_some_and(|parent| *parent >= level) { ancestors.pop(); }
        ancestors.push(level);
        ancestors.len()
    }).collect()
}

#[derive(Clone, Copy)]
enum Guide { Blank, Pass, Tee, Elbow }

struct TreeGuide(Guide);

impl canvas::Program<Message> for TreeGuide {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: iced::mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut frame = clipped_frame(renderer, bounds);
        let (x, mid) = (TREE_ROW_PAD as f32 + 8.5, (bounds.height * 0.5).floor());
        let line = Color { a: 0.7, ..pal_muted() };
        let down = match self.0 {
            Guide::Blank => 0.0,
            Guide::Elbow => mid + 1.0,
            _ => bounds.height,
        };
        if down > 0.0 { frame.fill_rectangle(Point::new(x, 0.0), Size::new(1.0, down), line); }
        if matches!(self.0, Guide::Tee | Guide::Elbow) {
            frame.fill_rectangle(Point::new(x, mid), Size::new(bounds.width - x, 1.0), line);
        }
        vec![frame.into_geometry()]
    }
}

fn tree_guide(kind: Guide) -> Element<'static, Message> {
    Canvas::new(TreeGuide(kind)).width(Length::Fixed(TREE_INDENT)).height(Length::Fixed(TREE_ROW_H)).into()
}

const COLOR_WHEEL_SIZE: u32 = 220;

fn color_wheel_texture(value: f32) -> ImageHandle {
    static CACHE: std::sync::Mutex<Option<(u8, ImageHandle)>> = std::sync::Mutex::new(None);
    let brightness = (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let mut cached = CACHE.lock().unwrap_or_else(|poison| poison.into_inner());
    if let Some((old, handle)) = cached.as_ref() {
        if *old == brightness { return handle.clone(); }
    }
    // Render once per brightness, rather than 1008 translucent paths on every hover.
    let radius = COLOR_WHEEL_SIZE as f32 * 0.5;
    let mut rgba = Vec::with_capacity((COLOR_WHEEL_SIZE * COLOR_WHEEL_SIZE * 4) as usize);
    for y in 0..COLOR_WHEEL_SIZE {
        for x in 0..COLOR_WHEEL_SIZE {
            let (dx, dy) = (x as f32 + 0.5 - radius, y as f32 + 0.5 - radius);
            let d = dx.hypot(dy);
            let alpha = (255.0 * (radius + 0.5 - d).clamp(0.0, 1.0)).round() as u8;
            let h = (dy.atan2(dx) / std::f32::consts::TAU).rem_euclid(1.0);
            let c = hsv_color(h, (d / radius).min(1.0), f32::from(brightness) / 255.0);
            rgba.extend([(c.r * 255.0).round() as u8, (c.g * 255.0).round() as u8, (c.b * 255.0).round() as u8, alpha]);
        }
    }
    let handle = ImageHandle::from_rgba(COLOR_WHEEL_SIZE, COLOR_WHEEL_SIZE, rgba);
    *cached = Some((brightness, handle.clone()));
    handle
}

struct ColorWheel {
    hsv: (f32, f32, f32),
}

impl canvas::Program<Message> for ColorWheel {
    type State = bool;

    fn update(&self, pressed: &mut bool, event: canvas::Event, bounds: Rectangle, cursor: iced::mouse::Cursor) -> (event::Status, Option<Message>) {
        use iced::mouse::{Button, Event as Mouse};
        match event {
            canvas::Event::Mouse(Mouse::ButtonPressed(Button::Left)) if cursor.is_over(bounds) => *pressed = true,
            canvas::Event::Mouse(Mouse::ButtonReleased(Button::Left)) => {
                *pressed = false;
                return (event::Status::Ignored, None);
            }
            canvas::Event::Mouse(Mouse::CursorMoved { .. }) if *pressed => {}
            _ => return (event::Status::Ignored, None),
        }
        let Some(p) = cursor.position_from(bounds.position()) else { return (event::Status::Ignored, None) };
        let radius = bounds.width.min(bounds.height) * 0.5;
        let (dx, dy) = (p.x - radius, p.y - radius);
        let hue = (dy.atan2(dx) / std::f32::consts::TAU).rem_euclid(1.0);
        let saturation = ((dx * dx + dy * dy).sqrt() / radius).min(1.0);
        (event::Status::Captured, Some(Message::ColorWheel(hue, saturation)))
    }

    fn draw(&self, _: &bool, renderer: &Renderer, _: &Theme, bounds: Rectangle, _: iced::mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut frame = clipped_frame(renderer, bounds);
        let radius = bounds.width.min(bounds.height) * 0.5;
        let at = |h: f32, r: f32| {
            let a = h * std::f32::consts::TAU;
            Point::new(radius + a.cos() * r, radius + a.sin() * r)
        };
        let mark = canvas::Path::circle(at(self.hsv.0, self.hsv.1 * radius), 6.0);
        frame.stroke(&mark, canvas::Stroke::default().with_color(Color::BLACK).with_width(3.0));
        frame.stroke(&mark, canvas::Stroke::default().with_color(Color::WHITE).with_width(1.5));
        vec![frame.into_geometry()]
    }
}

/// Заголовки документа (главы): номер блока и текст.
fn page_headings(doc: &Document) -> Vec<(u8, String)> {
    heading_blocks(doc).into_iter().map(|h| (h.1, h.2)).collect()
}

fn page_row(page: Page, headings: Option<Vec<(u8, String)>>) -> PageRow {
    PageRow {
        id: page.id,
        parent_id: page.parent_id,
        headings: headings.unwrap_or_else(|| page_headings(&Document::from_html(&page.content))),
        title: page.title,
        is_folder: page.node_type == "folder",
        kind: if page.node_type == "folder" { RowKind::Folder }
            else if page.content.starts_with(SPACE_MARK) { RowKind::Space }
            else if page.content.starts_with(MAP_MARK) { RowKind::Map }
            else { RowKind::Page },
    }
}

fn heading_blocks(doc: &Document) -> Vec<(usize, u8, String)> {
    doc.blocks.iter().enumerate().filter_map(|(index, block)| {
        let Block::Paragraph(p) = block else { return None };
        let level = p.heading?;
        if !(1..=4).contains(&level) { return None; }
        let title: String = p.inlines.iter()
            .take_while(|inline| !matches!(inline, writer_world_core::document::Inline::LineBreak))
            .filter_map(|inline| match inline {
                writer_world_core::document::Inline::Text { text, .. } => Some(text.as_str()),
                _ => None,
            }).collect();
        (!title.trim().is_empty()).then(|| (index, level, clip_chars(title.trim(), 40)))
    }).collect()
}

struct PageCanvas<'a> {
    doc: &'a Document,
    layout: &'a DocumentLayout,
    caret: Option<CaretRect>,
    /// Выделение текста: рисуется полупрозрачной заливкой под буквами.
    selection: Option<(writer_world_core::editor::Position, writer_world_core::editor::Position)>,
    image_handles: &'a HashMap<String, ImageHandle>,
    dragging: bool,
    ctrl: bool,
    hover: Option<&'a str>,
}

impl<'a> PageCanvas<'a> {
    /// Лист и координаты на нём под точкой холста.
    fn locate(&self, p: Point, width: f32) -> (usize, f32, f32) {
        let (s, left) = page_geometry(width, self.layout.config.page_width);
        let stride = self.layout.config.page_height * s + SCREEN_GAP;
        let document_y = (p.y - PAGE_TOP_GAP).max(0.0);
        let page = (document_y / stride).floor().max(0.0) as usize;
        (page, (p.x - left) / s, (document_y - page as f32 * stride) / s)
    }

    fn link_at(&self, page: usize, x: f32, y: f32) -> Option<String> {
        let m = measurer();
        let position = self.layout.visual_position_at(self.doc, &m, page, x, y)?;
        let caret = self.layout.visual_caret(self.doc, &m, position)?;
        let pos = position.position;
        if caret.page != page || y < caret.y || y > caret.y + caret.height || (x - caret.x).abs() > 24.0 {
            return None;
        }
        let Some(Block::Paragraph(paragraph)) = self.doc.blocks.get(pos.block) else { return None };
        let mut start = 0;
        for inline in &paragraph.inlines {
            let (len, link) = match inline {
                writer_world_core::document::Inline::Text { text, style } => (text.chars().count(), style.link.clone()),
                _ => (1, None),
            };
            if pos.offset >= start && pos.offset <= start + len && link.is_some() {
                return link;
            }
            start += len;
        }
        None
    }
}

/// Scrollable supplies its current translated viewport to Widget::draw. The stock Canvas
/// drops that argument when invoking Program::draw; this editor-only widget forwards it.
/// Full-height layout, mouse events and the boolean drag-selection state stay identical.
struct ViewportPageCanvas<'a> {
    program: PageCanvas<'a>,
    width: Length,
    height: Length,
}

impl iced::advanced::Widget<Message, Theme, Renderer> for ViewportPageCanvas<'_> {
    fn tag(&self) -> iced::advanced::widget::tree::Tag {
        struct PageCanvasTag;
        iced::advanced::widget::tree::Tag::of::<PageCanvasTag>()
    }

    fn state(&self) -> iced::advanced::widget::tree::State {
        iced::advanced::widget::tree::State::new(false)
    }

    fn size(&self) -> Size<Length> { Size { width: self.width, height: self.height } }

    fn layout(&self, _tree: &mut iced::advanced::widget::Tree, _renderer: &Renderer,
              limits: &iced::advanced::layout::Limits) -> iced::advanced::layout::Node {
        iced::advanced::layout::atomic(limits, self.width, self.height)
    }

    fn on_event(&mut self, tree: &mut iced::advanced::widget::Tree, event: Event,
                layout: iced::advanced::Layout<'_>, cursor: mouse::Cursor,
                _renderer: &Renderer, _clipboard: &mut dyn iced::advanced::Clipboard,
                shell: &mut iced::advanced::Shell<'_, Message>, viewport: &Rectangle) -> event::Status {
        let event = match event {
            Event::Mouse(event) => canvas::Event::Mouse(event),
            Event::Touch(event) => canvas::Event::Touch(event),
            Event::Keyboard(event) => canvas::Event::Keyboard(event),
            Event::Window(_) => return event::Status::Ignored,
        };
        let cursor = if cursor.is_over(*viewport) { cursor } else { mouse::Cursor::Unavailable };
        let (status, msg) = canvas::Program::update(&self.program, tree.state.downcast_mut::<bool>(), event, layout.bounds(), cursor);
        if let Some(msg) = msg { shell.publish(msg); }
        status
    }

    fn mouse_interaction(&self, tree: &iced::advanced::widget::Tree, layout: iced::advanced::Layout<'_>,
                         cursor: mouse::Cursor, viewport: &Rectangle, _renderer: &Renderer) -> mouse::Interaction {
        if !cursor.is_over(*viewport) { return mouse::Interaction::None; }
        canvas::Program::mouse_interaction(&self.program, tree.state.downcast_ref::<bool>(), layout.bounds(), cursor)
    }

    fn draw(&self, _tree: &iced::advanced::widget::Tree, renderer: &mut Renderer, theme: &Theme,
            _style: &iced::advanced::renderer::Style, layout: iced::advanced::Layout<'_>,
            _cursor: mouse::Cursor, viewport: &Rectangle) {
        use iced::advanced::graphics::geometry::Renderer as _;
        use iced::advanced::Renderer as _;
        let bounds = layout.bounds();
        if bounds.width < 1.0 || bounds.height < 1.0 { return; }
        let Some(visible) = canvas_local_viewport(bounds, *viewport) else { return; };
        let clip = bounds.intersection(viewport).expect("visible canvas intersection");
        renderer.with_layer(clip, |renderer| {
            renderer.with_translation(iced::Vector::new(bounds.x, bounds.y), |renderer| {
                for geometry in self.program.draw_visible(renderer, theme, bounds, visible) {
                    renderer.draw_geometry(geometry);
                }
            });
        });
    }
}

/// The scrollable's viewport is in the same translated coordinate space as widget bounds.
/// Convert to the local canvas coordinates used by PageCanvas without adding scroll offsets twice.
fn canvas_local_viewport(bounds: Rectangle, viewport: Rectangle) -> Option<Rectangle> {
    bounds.intersection(&viewport).map(|visible| Rectangle {
        x: visible.x - bounds.x, y: visible.y - bounds.y, ..visible
    })
}

/// Visible pages plus a one-page overscan on both sides (including partially visible pages/gaps).
fn visible_page_range(page_count: usize, stride: f32, visible: Rectangle) -> std::ops::Range<usize> {
    if page_count == 0 { return 0..0; }
    if !stride.is_finite() || stride <= 0.0 || !visible.y.is_finite() || !visible.height.is_finite() {
        return 0..page_count;
    }
    let index = |y: f32| ((y - PAGE_TOP_GAP) / stride).floor().max(0.0) as usize;
    let first = index(visible.y).saturating_sub(1).min(page_count);
    let end = index(visible.y + visible.height.max(0.0)).saturating_add(2).min(page_count);
    first.min(end)..end
}

impl<'a> canvas::Program<Message> for PageCanvas<'a> {
    /// true, пока левая кнопка нажата внутри холста: движение тогда расширяет выделение.
    type State = bool;

    fn update(
        &self,
        state: &mut bool,
        event: canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> (event::Status, Option<Message>) {
        if let canvas::Event::Mouse(mouse::Event::WheelScrolled { delta }) = &event {
            if self.ctrl && cursor.is_over(bounds) {
                let up = match delta {
                    mouse::ScrollDelta::Lines { y, .. } | mouse::ScrollDelta::Pixels { y, .. } => *y,
                };
                if up != 0.0 {
                    return (event::Status::Captured, Some(Message::PageZoom(if up > 0.0 { 10 } else { -10 })));
                }
            }
        }
        if matches!(event, canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))) && cursor.is_over(bounds) {
            return (event::Status::Captured, Some(Message::EditorMenu));
        }
        if let canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) = event {
            *state = false;
            if self.dragging {
                if let Some(p) = cursor.position_in(bounds) {
                    let (page, x, y) = self.locate(p, bounds.width);
                    return (event::Status::Captured, Some(Message::DropLink { page, x, y }));
                }
            }
        }
        if let canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) = event {
            if let Some(p) = cursor.position_in(bounds) {
                let (s, left) = page_geometry(bounds.width, self.layout.config.page_width);
                if p.y < PAGE_TOP_GAP {
                    return (event::Status::Captured, None);
                }
                *state = true;
                let stride = self.layout.config.page_height * s + SCREEN_GAP;
                let document_y = p.y - PAGE_TOP_GAP;
                let page = (document_y / stride).floor().max(0.0) as usize;
                let x = (p.x - left) / s;
                let y = (document_y - page as f32 * stride) / s;
                return (event::Status::Captured, Some(Message::Click { page, x, y }));
            }
        }
        if let canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) = event {
            if *state {
                if let Some(p) = cursor.position_in(bounds) {
                    let (s, left) = page_geometry(bounds.width, self.layout.config.page_width);
                    let stride = self.layout.config.page_height * s + SCREEN_GAP;
                    let document_y = (p.y - PAGE_TOP_GAP).max(0.0);
                    let page = (document_y / stride).floor().max(0.0) as usize;
                    let x = (p.x - left) / s;
                    let y = (document_y - page as f32 * stride) / s;
                    return (event::Status::Captured, Some(Message::DragSelect { page, x, y }));
                }
            }
        }
        if let canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) = event {
            let link = cursor.position_in(bounds).and_then(|p| {
                let (page, x, y) = self.locate(p, bounds.width);
                self.link_at(page, x, y)
            });
            if link.as_deref() != self.hover {
                return (event::Status::Ignored, Some(Message::LinkHover(link)));
            }
        }
        (event::Status::Ignored, None)
    }

    fn draw(
        &self,
        _state: &bool,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        _cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        self.draw_visible(renderer, _theme, bounds, Rectangle::new(Point::ORIGIN, bounds.size()))
    }
}

impl PageCanvas<'_> {
    fn draw_visible(&self, renderer: &Renderer, _theme: &Theme, bounds: Rectangle, visible: Rectangle) -> Vec<canvas::Geometry> {
        let mut frame = clipped_frame(renderer, bounds);
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), pal_bg());

        let (s, left) = page_geometry(bounds.width, self.layout.config.page_width);
        let w = self.layout.config.page_width * s;
        let h = self.layout.config.page_height * s;
        let stride = h + SCREEN_GAP;

        let pages = visible_page_range(self.layout.pages.len(), stride, visible);
        for index in pages.clone() {
            let top = PAGE_TOP_GAP + index as f32 * stride;
            frame.fill_rectangle(Point::new(left, top), Size::new(w, h), Color::WHITE);
            let page_border = canvas::Path::rectangle(Point::new(left, top), Size::new(w, h));
            frame.stroke(&page_border, canvas::Stroke::default().with_color(hex(0xBFC3C8)).with_width(1.2));
        }

        // Подсказка видна только в действительно пустом документе и не попадает в его содержимое.
        let document_is_empty = pages.contains(&0) && self.doc.blocks.iter().all(|block| match block {
            Block::Paragraph(paragraph) => paragraph.inlines.is_empty(),
            _ => false,
        });
        if document_is_empty {
            if let Some(PlacedItem::Lines { lines, .. }) = self.layout.pages.first().and_then(|page| page.items.first()) {
                if let Some(line) = lines.first() {
                    frame.fill_text(canvas::Text {
                        content: "Начните писать здесь...".to_string(),
                        position: Point::new(left + line.x * s, PAGE_TOP_GAP + line.y * s),
                        color: pal_muted(),
                        size: iced::Pixels(12.0 * 4.0 / 3.0 * s),
                        ..canvas::Text::default()
                    });
                }
            }
        }

        let m = measurer();
        for index in pages.clone() {
            let page = &self.layout.pages[index];
            let top = PAGE_TOP_GAP + index as f32 * stride;
            for item in &page.items {
                match item {
                    PlacedItem::Lines { block, lines } => {
                        let Some(Block::Paragraph(paragraph)) = self.doc.blocks.get(*block) else {
                            continue;
                        };
                        for line in lines {
                            let y = top + line.y * s;
                            if let Some(marker) = &line.marker {
                                frame.fill_text(canvas::Text {
                                    content: marker.clone(),
                                    position: Point::new(left + (line.x - 22.0) * s, y),
                                    color: INK,
                                    size: iced::Pixels(12.0 * 4.0 / 3.0 * s),
                                    ..canvas::Text::default()
                                });
                            }
                            // Выделенная часть строки: заливка под текстом, границы считаются теми же
                            // посимвольными ширинами, что и отрисовка букв.
                            if let Some((sel_start, sel_end)) = self.selection {
                                if *block >= sel_start.block && *block <= sel_end.block {
                                    let from = if *block == sel_start.block { sel_start.offset } else { 0 };
                                    let to = if *block == sel_end.block { sel_end.offset } else { usize::MAX };
                                    let lo = from.max(line.start);
                                    let hi = to.min(line.end);
                                    // Выделенный конец абзаца показывается небольшим выступом справа.
                                    let spans_break = to == usize::MAX && line.last_in_paragraph;
                                    if lo < hi || (spans_break && lo <= line.end) {
                                        let offsets = line_atom_offsets(paragraph, line, &m);
                                        let start_x = offsets[lo - line.start] * s;
                                        let mut end_x = offsets[hi - line.start] * s;
                                        if spans_break {
                                            end_x += 6.0 * s;
                                        }
                                        if end_x > start_x {
                                            frame.fill_rectangle(
                                                Point::new(left + line.x * s + start_x, y),
                                                Size::new(end_x - start_x, line.height * s),
                                                Color::from_rgba8(0x39, 0x75, 0xB7, 0.38),
                                            );
                                        }
                                    }
                                }
                            }
                            let mut x = left + line.x * s;
                            for segment in line_segments(paragraph, line.start, line.end) {
                                match segment {
                                    LineSegment::Text { text, style } => {
                                        let run_height = m.line_height(&style) * s;
                                        let color = style.color.as_deref().map(parse_color).unwrap_or(INK);
                                        let font = doc_font(&style);
                                        let width = m.text_width(&text, &style) * s;
                                        if style.underline {
                                            frame.fill_rectangle(Point::new(x, y + run_height * 0.92), Size::new(width, (1.0 * s).max(1.0)), color);
                                        }
                                        frame.fill_text(canvas::Text {
                                            content: text.to_string(),
                                            position: Point::new(x, y),
                                            color,
                                            size: iced::Pixels(doc_size(&style) * s),
                                            font,
                                            shaping: DOC_SHAPING,
                                            ..canvas::Text::default()
                                        });
                                        x += width;
                                    }
                                    LineSegment::Image { src, width, height } => {
                                        let (image_width, image_height) = image_dims(width, height, line.avail);
                                        if let Some(handle) = self.image_handles.get(&src) {
                                            frame.draw_image(
                                                Rectangle::new(Point::new(x, y), Size::new(image_width * s, image_height * s)),
                                                handle,
                                            );
                                        } else {
                                            frame.fill_rectangle(Point::new(x, y), Size::new(image_width * s, image_height * s), Color::from_rgb8(0xF0, 0xF3, 0xF7));
                                            frame.fill_text(canvas::Text {
                                                content: "Изображение недоступно".to_string(),
                                                position: Point::new(x + 4.0 * s, y + 4.0 * s),
                                                color: Color::from_rgb8(0x8A, 0x42, 0x42),
                                                size: iced::Pixels(10.0 * s),
                                                ..canvas::Text::default()
                                            });
                                        }
                                        x += image_width * s;
                                    }
                                }
                            }
                        }
                    }
                    PlacedItem::Table { block, rows, .. } => {
                        let Some(Block::Table(table)) = self.doc.blocks.get(*block) else {
                            continue;
                        };
                        for row in rows {
                            for cell in &row.cells {
                                let cell_left = left + cell.x * s;
                                let cell_top = top + cell.y * s;
                                let cell_width = cell.width * s;
                                let cell_height = cell.height * s;
                                let is_header = table.rows
                                    .get(row.source_row)
                                    .and_then(|source_row| source_row.get(cell.source_cell))
                                    .map(|source_cell| source_cell.header)
                                    .unwrap_or(false);
                                if is_header {
                                    frame.fill_rectangle(
                                        Point::new(cell_left, cell_top),
                                        Size::new(cell_width, cell_height),
                                        Color::from_rgb8(0xF0, 0xF3, 0xF7),
                                    );
                                }
                                let border = Color::from_rgb8(0xAA, 0xB3, 0xBE);
                                let stroke = (1.0 * s).max(0.75);
                                frame.fill_rectangle(Point::new(cell_left, cell_top), Size::new(cell_width, stroke), border);
                                frame.fill_rectangle(Point::new(cell_left, cell_top + cell_height - stroke), Size::new(cell_width, stroke), border);
                                frame.fill_rectangle(Point::new(cell_left, cell_top), Size::new(stroke, cell_height), border);
                                frame.fill_rectangle(Point::new(cell_left + cell_width - stroke, cell_top), Size::new(stroke, cell_height), border);

                                for cell_block in &cell.blocks {
                                    let Some(Block::Paragraph(paragraph)) = table.rows
                                        .get(row.source_row)
                                        .and_then(|source_row| source_row.get(cell.source_cell))
                                        .and_then(|source_cell| source_cell.blocks.get(cell_block.block))
                                    else {
                                        continue;
                                    };
                                    for line in &cell_block.lines {
                                        let y = top + line.y * s;
                                        let mut x = left + line.x * s;
                                        for segment in line_segments(paragraph, line.start, line.end) {
                                            match segment {
                                                LineSegment::Text { text, style } => {
                                                    let color = style.color.as_deref().map(parse_color).unwrap_or(INK);
                                                    let font = doc_font(&style);
                                                    let width = m.text_width(&text, &style) * s;
                                                    frame.fill_text(canvas::Text {
                                                        content: text.to_string(),
                                                        position: Point::new(x, y),
                                                        color,
                                                        size: iced::Pixels(doc_size(&style) * s),
                                                        font,
                                                        shaping: DOC_SHAPING,
                                                        ..canvas::Text::default()
                                                    });
                                                    x += width;
                                                }
                                                LineSegment::Image { src, width, height } => {
                                                    let (image_width, image_height) = image_dims(width, height, line.avail);
                                                    if let Some(handle) = self.image_handles.get(&src) {
                                                        frame.draw_image(
                                                            Rectangle::new(Point::new(x, y), Size::new(image_width * s, image_height * s)),
                                                            handle,
                                                        );
                                                    } else {
                                                        frame.fill_rectangle(Point::new(x, y), Size::new(image_width * s, image_height * s), Color::from_rgb8(0xF0, 0xF3, 0xF7));
                                                        frame.fill_text(canvas::Text {
                                                            content: "Изображение недоступно".to_string(),
                                                            position: Point::new(x + 4.0 * s, y + 4.0 * s),
                                                            color: Color::from_rgb8(0x8A, 0x42, 0x42),
                                                            size: iced::Pixels(10.0 * s),
                                                            ..canvas::Text::default()
                                                        });
                                                    }
                                                    x += image_width * s;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if let Some(c) = self.caret.filter(|c| pages.contains(&c.page)) {
            let top = PAGE_TOP_GAP + c.page as f32 * stride;
            frame.fill_rectangle(
                Point::new(left + c.x * s, top + c.y * s),
                Size::new(1.5, c.height * s),
                Color::BLACK,
            );
        }

        vec![frame.into_geometry()]
    }
}


/// Переводит координату указателя из экрана в модель графа с учётом камеры.
fn graph_screen_to_model(point: Point, zoom: f32, offset: (f32, f32)) -> Point {
    let scale = zoom.clamp(0.01, 100.0);
    Point::new((point.x - offset.0) / scale, (point.y - offset.1) / scale)
}

/// Переводит координату узла из модели графа в экранную систему координат.
fn graph_model_to_screen(point: Point, zoom: f32, offset: (f32, f32)) -> Point {
    let scale = zoom.clamp(0.01, 100.0);
    Point::new(point.x * scale + offset.0, point.y * scale + offset.1)
}

/// Масштабирует граф вокруг экранной точки, сохраняя под ней ту же точку модели.
fn graph_zoom_at(zoom: f32, offset: (f32, f32), anchor: Point, factor: f32) -> (f32, (f32, f32)) {
    let old_zoom = zoom.clamp(0.3, 3.0);
    let new_zoom = (old_zoom * factor.clamp(0.1, 10.0)).clamp(0.3, 3.0);
    let model_anchor = graph_screen_to_model(anchor, old_zoom, offset);
    let new_offset = (
        anchor.x - model_anchor.x * new_zoom,
        anchor.y - model_anchor.y * new_zoom,
    );
    (new_zoom, new_offset)
}

/// Экранная координата первой линии сетки после преобразования полотна.
fn graph_grid_origin(offset: f32, step: f32) -> f32 {
    if !step.is_finite() || step <= 0.0 || !offset.is_finite() {
        return 0.0;
    }
    // Первая линия кратна шагу в координатах полотна и попадает в видимую область.
    (-offset / step).ceil() * step
}

/// Холст графа сюжета: узлы из доски, связи, перетаскивание мышью, масштаб.
#[derive(Clone, Copy)]
struct GraphCanvas<'a> {
    cards: &'a [BoardCard],
    edges: &'a [BoardConnection],
    selected: Option<i64>,
    zoom: f32,
    viewport: &'a std::cell::Cell<Option<Size>>,
    offset: (f32, f32),
    pan_active: bool,
    image_handles: &'a HashMap<i64, (ImageHandle, (u32, u32))>,
    /// Карточка, от выхода которой тянется новая связь, и текущая точка указателя (модель).
    port_from: Option<i64>,
    port_pointer: Option<(f32, f32)>,
    port_anchor: Option<&'static str>,
    choice_label: Option<&'a str>,
    pending_target_anchor: Option<&'static str>,
    drag_active: bool,
    link_mode: bool,
    selected_edge: Option<i64>,
    multi: &'a HashSet<i64>,
    band: Option<(Point, Point)>,
}

/// Переносит локальные данные карточки поверх данных объекта-источника.
/// Префикс `board_` зарезервирован для пользовательских полей карточки;
/// три исторических ключа поддерживаются для совместимости со старыми проектами.
fn preserve_board_local_fields(source: &mut Value, card: &Value) {
    let (Some(source), Some(card)) = (source.as_object_mut(), card.as_object()) else { return; };
    for (key, value) in card {
        if key.starts_with("board_") || matches!(key.as_str(), "board_note" | "board_caption" | "local_notes") {
            source.insert(key.clone(), value.clone());
        }
    }
}

/// Сопоставление встроенных категорий «Мира» с типами карточек Python-доски.
fn world_category_card_type(category_name: &str) -> &'static str {
    match category_name.trim().to_lowercase().as_str() {
        "персонажи" | "персонаж" => "character",
        "локации" | "локация" => "location",
        "события" | "событие" => "event",
        "предметы" | "предмет" => "item",
        "организации" | "организация" => "organization",
        "крафты" | "крафт" => "craft",
        _ => "note",
    }
}

/// Проверка попадания в узел; `p` — координаты модели (без масштаба).
fn card_size(card: &BoardCard) -> Size {
    Size::new(
        (card.width as f32).max(NODE_W),
        (card.height as f32).max(CARD_H),
    )
}

fn card_accent(card: &BoardCard) -> Color {
    if !card.color.trim().is_empty() { return parse_color(&card.color); }
    match card.card_type.as_str() {
        "choice" => Color::from_rgb8(0xB0, 0x7A, 0xD1),
        "condition" => Color::from_rgb8(0xD2, 0xA1, 0x45),
        "action" => Color::from_rgb8(0x4F, 0x9B, 0x87),
        "dialogue" => Color::from_rgb8(0x4F, 0x85, 0xB8),
        "event" => Color::from_rgb8(0xC5, 0x79, 0x55),
        _ => pal_accent(),
    }
}

/// Обрезает строку по числу символов с многоточием.
fn clip_chars(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Переносит текст по словам в строки не длиннее `max_chars`, не больше `max_lines` строк.
fn wrap_chars(text: &str, max_chars: usize, max_lines: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut current = String::new();
    for word in text.split_whitespace() {
        let candidate = if current.is_empty() { word.to_string() } else { format!("{current} {word}") };
        if candidate.chars().count() <= max_chars {
            current = candidate;
        } else {
            if !current.is_empty() {
                lines.push(std::mem::take(&mut current));
            }
            current = clip_chars(word, max_chars);
        }
        if lines.len() == max_lines {
            break;
        }
    }
    if !current.is_empty() && lines.len() < max_lines {
        lines.push(current);
    }
    if lines.len() > max_lines {
        lines.truncate(max_lines);
    }
    lines
}

/// Приводит сохранённое имя точки привязки к одному из четырёх направлений.
fn normalize_graph_anchor(anchor: &str) -> &'static str {
    match anchor.trim().to_ascii_lowercase().as_str() {
        "top" | "верх" => "top",
        "bottom" | "низ" => "bottom",
        "left" | "слева" => "left",
        _ => "right",
    }
}

/// Координата точки привязки на границе карточки.
fn graph_anchor_point(card: &BoardCard, anchor: &str) -> Point {
    let size = card_size(card);
    let x = card.x as f32;
    let y = card.y as f32;
    match normalize_graph_anchor(anchor) {
        "top" => Point::new(x + size.width * 0.5, y),
        "bottom" => Point::new(x + size.width * 0.5, y + size.height),
        "left" => Point::new(x, y + size.height * 0.5),
        _ => Point::new(x + size.width, y + size.height * 0.5),
    }
}

/// Выбирает грань карточки, ближайшую к заданной точке в координатах полотна.
fn graph_anchor_toward_point(card: &BoardCard, point: Point) -> &'static str {
    let size = card_size(card);
    let center = Point::new(card.x as f32 + size.width * 0.5, card.y as f32 + size.height * 0.5);
    let dx = point.x - center.x;
    let dy = point.y - center.y;
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 { "right" } else { "left" }
    } else if dy >= 0.0 {
        "bottom"
    } else {
        "top"
    }
}

/// Пара противоположных точек для связи между двумя карточками.
fn graph_anchor_pair(source: &BoardCard, target: &BoardCard) -> (&'static str, &'static str) {
    let source_size = card_size(source);
    let target_size = card_size(target);
    let source_center = Point::new(source.x as f32 + source_size.width * 0.5, source.y as f32 + source_size.height * 0.5);
    let target_center = Point::new(target.x as f32 + target_size.width * 0.5, target.y as f32 + target_size.height * 0.5);
    let source_anchor = graph_anchor_toward_point(source, target_center);
    let target_anchor = graph_anchor_toward_point(target, source_center);
    (source_anchor, target_anchor)
}

/// Возвращает грань, противоположную выбранной.
fn opposite_graph_anchor(anchor: &str) -> &'static str {
    match normalize_graph_anchor(anchor) {
        "top" => "bottom",
        "bottom" => "top",
        "left" => "right",
        _ => "left",
    }
}

/// Кубическая кривая с контрольными точками, направленными наружу от выбранных граней.
fn edge_curve_for_anchors(from: Point, to: Point, source_anchor: &str, target_anchor: &str, reach: f32) -> (Point, Point) {
    let direction = |anchor: &str| match normalize_graph_anchor(anchor) {
        "top" => (0.0, -1.0),
        "bottom" => (0.0, 1.0),
        "left" => (-1.0, 0.0),
        _ => (1.0, 0.0),
    };
    let (sx, sy) = direction(source_anchor);
    let (tx, ty) = direction(target_anchor);
    let span = ((to.x - from.x).hypot(to.y - from.y) * 0.35).max(reach);
    (
        Point::new(from.x + sx * span, from.y + sy * span),
        Point::new(to.x + tx * span, to.y + ty * span),
    )
}

/// Совместимость со старыми связями: стандартный выход справа и вход слева.
fn edge_curve(from: Point, to: Point, z: f32) -> (Point, Point) {
    edge_curve_for_anchors(from, to, "right", "left", 40.0 * z)
}

/// Прямоугольник со скруглёнными углами радиуса `r`.
fn rounded_rect(origin: Point, size: Size, r: f32) -> canvas::Path {
    let r = r.min(size.width * 0.5).min(size.height * 0.5);
    let (x, y, w, h) = (origin.x, origin.y, size.width, size.height);
    canvas::Path::new(|b| {
        b.move_to(Point::new(x + r, y));
        b.line_to(Point::new(x + w - r, y));
        b.quadratic_curve_to(Point::new(x + w, y), Point::new(x + w, y + r));
        b.line_to(Point::new(x + w, y + h - r));
        b.quadratic_curve_to(Point::new(x + w, y + h), Point::new(x + w - r, y + h));
        b.line_to(Point::new(x + r, y + h));
        b.quadratic_curve_to(Point::new(x, y + h), Point::new(x, y + h - r));
        b.line_to(Point::new(x, y + r));
        b.quadratic_curve_to(Point::new(x, y), Point::new(x + r, y));
        b.close();
    })
}

/// Полоса шапки: скруглены только верхние углы.
fn top_rounded_rect(origin: Point, width: f32, height: f32, r: f32) -> canvas::Path {
    let r = r.min(width * 0.5).min(height);
    let (x, y, w, h) = (origin.x, origin.y, width, height);
    canvas::Path::new(|b| {
        b.move_to(Point::new(x, y + h));
        b.line_to(Point::new(x, y + r));
        b.quadratic_curve_to(Point::new(x, y), Point::new(x + r, y));
        b.line_to(Point::new(x + w - r, y));
        b.quadratic_curve_to(Point::new(x + w, y), Point::new(x + w, y + r));
        b.line_to(Point::new(x + w, y + h));
        b.close();
    })
}

/// Треугольник-стрелка в конце кривой; направление задаётся последней точкой контроля.
fn arrow_head(control: Point, tip: Point, z: f32) -> canvas::Path {
    let (dx, dy) = (tip.x - control.x, tip.y - control.y);
    let len = dx.hypot(dy).max(0.001);
    let (ux, uy) = (dx / len, dy / len);
    let base = Point::new(tip.x - ux * 10.0 * z, tip.y - uy * 10.0 * z);
    let (px, py) = (-uy * 4.5 * z, ux * 4.5 * z);
    canvas::Path::new(|builder| {
        builder.move_to(tip);
        builder.line_to(Point::new(base.x + px, base.y + py));
        builder.line_to(Point::new(base.x - px, base.y - py));
        builder.close();
    })
}

fn arrow_head_before_port(control: Point, endpoint: Point, zoom: f32) -> canvas::Path {
    let (dx,dy)=(endpoint.x-control.x,endpoint.y-control.y);
    let len=dx.hypot(dy).max(0.001);
    let (dx,dy)=(dx/len,dy/len);
    let tip=Point::new(endpoint.x-dx*5.2,endpoint.y-dy*5.2);
    arrow_head(Point::new(tip.x-dx,tip.y-dy),tip,zoom.max(0.67))
}

fn node_contains(card: &BoardCard, p: Point) -> bool {
    let x = card.x as f32;
    let y = card.y as f32;
    let size = card_size(card);
    p.x >= x && p.x <= x + size.width && p.y >= y && p.y <= y + size.height
}

fn card_cable_target(cards:&[BoardCard],edges:&[BoardConnection],point:Point,z:f32,src:i64,label:Option<&str>) -> Option<board_workspace::CableTarget> {
    if let Some(label)=label {
        let (id,anchor)=board_workspace::board_target_at(cards,point,z,src)?;
        return Some(board_workspace::CableTarget{id,anchor,error:board_journey::choice_link_allowed(cards,edges,src,id,label).err()});
    }
    cable_target(cards,edges,point,z,src)
}

fn board_edge_origin(source:&BoardCard,edge:&BoardConnection,z:f32,
    outgoing:&[&BoardConnection],by_id:&HashMap<i64,&BoardCard>) -> Point {
    if edge.source_anchor==board_cards::CHOICE_ROW_ANCHOR && z>=0.44 {
        if let Some(origin)=board_cards::choice_wire_origin(source,outgoing,by_id,None,Some(edge.id)) {return origin;}
    }
    graph_anchor_point(source,&edge.source_anchor)
}

/// A cubic lies inside the convex hull of its control points. The caller
/// adds the stroke, arrow and antialiasing margin in the same coordinate space.
fn board_curve_hull(from: Point, c1: Point, c2: Point, to: Point) -> Option<Rectangle> {
    let points = [from,c1,c2,to];
    if points.iter().any(|p| !p.x.is_finite() || !p.y.is_finite()) { return None; }
    let (xmin,xmax,ymin,ymax) = points.iter().fold((from.x,from.x,from.y,from.y), |(xmin,xmax,ymin,ymax),p|
        (xmin.min(p.x),xmax.max(p.x),ymin.min(p.y),ymax.max(p.y)));
    let width=xmax-xmin; let height=ymax-ymin;
    (width.is_finite() && height.is_finite()).then(|| Rectangle::new(Point::new(xmin,ymin),Size::new(width,height)))
}

fn board_curve_visible(from: Point, c1: Point, c2: Point, to: Point,
    zoom: f32, width: f32, visible: &Rectangle) -> bool
{
    // arrow_head_before_port: 5.2px gap and a 10×4.5 arrow at max(z,.67).
    // The full hull includes collinear backtracking and crossing edges even
    // when both cards are offscreen. Two extra pixels cover stroke AA.
    let margin=5.2 + 14.5*zoom.max(0.67) + width*0.5 + 2.;
    board_curve_hull(from,c1,c2,to).is_none_or(|h|h.expand(margin).intersects(visible))
}

/// Exact boolean occlusion of label pills by cards. The grid only supplies
/// candidates; the final intersection is the same strict rectangle predicate.
/// Oversized/invalid cards are checked separately, bounding grid memory.
struct BoardLabelOcclusion {
    rects: Vec<Rectangle>,
    cells: HashMap<(i64,i64),Vec<usize>>,
    overflow: Vec<usize>,
}
impl BoardLabelOcclusion {
    const CELL: f32=256.;
    const MAX_CELLS: i128=64;
    fn grid_cells(rect: Rectangle) -> Option<(i64,i64,i64,i64)> {
        if ![rect.x,rect.y,rect.width,rect.height,rect.x+rect.width,rect.y+rect.height].iter().all(|v|v.is_finite())
            || rect.width < 0. || rect.height < 0. { return None; }
        let cell=|v:f32|(v/Self::CELL).floor() as i64;
        let x0=cell(rect.x);let x1=cell(rect.x+rect.width);
        let y0=cell(rect.y);let y1=cell(rect.y+rect.height);
        let nx=i128::from(x1)-i128::from(x0)+1;
        let ny=i128::from(y1)-i128::from(y0)+1;
        if nx<=0 || ny<=0 || nx>Self::MAX_CELLS || ny>Self::MAX_CELLS || nx*ny>Self::MAX_CELLS { return None; }
        Some((x0,x1,y0,y1))
    }

    fn new(cards: &[BoardCard], zoom: f32) -> Self {
        let mut index=Self{rects:Vec::with_capacity(cards.len()),cells:HashMap::new(),overflow:Vec::new()};
        for card in cards {
            let size=card_size(card);
            let rect=Rectangle::new(Point::new(card.x as f32*zoom,card.y as f32*zoom),Size::new(size.width*zoom,size.height*zoom));
            let i=index.rects.len();index.rects.push(rect);
            if let Some((x0,x1,y0,y1))=Self::grid_cells(rect) {
                for x in x0..=x1 {for y in y0..=y1 {index.cells.entry((x,y)).or_default().push(i);}}
            }else{index.overflow.push(i);}
        }
        index
    }

    fn intersects(&self,pill: Rectangle) -> bool {
        let hit=|i:usize|pill.intersects(&self.rects[i]);
        let Some((x0,x1,y0,y1))=Self::grid_cells(pill) else {
            return self.rects.iter().any(|rect|pill.intersects(rect));
        };
        if self.overflow.iter().copied().any(hit) { return true; }
        for x in x0..=x1 {for y in y0..=y1 {
            if self.cells.get(&(x,y)).is_some_and(|ids|ids.iter().copied().any(hit)) {return true;}
        }}
        false
    }
}

impl<'a> GraphCanvas<'a> {
    fn inline_at(&self,m:Point,z:f32)->Option<(i64,board_cards::CardControl)> {
        if self.link_mode || self.port_from.is_some() || z<0.44 {return None;}
        let by_id:HashMap<_,_>=self.cards.iter().map(|c|(c.id,c)).collect();
        let control=|card:&BoardCard| {
            let edges=self.edges.iter().filter(|e|e.source_card_id==card.id).collect::<Vec<_>>();
            board_cards::control_at(card,m,z,&edges,&by_id).map(|control|(card.id,control))
        };
        if let Some(front)=self.cards.iter().rev().find(|c|node_contains(c,m)) {return control(front);}
        let distance=|p:Point|(m.x-p.x).hypot(m.y-p.y);
        // Outside a card only its row socket can match (11 screen pixels
        // past the right edge). The existing 20px near-card predicate is a
        // conservative prefilter before JSON rows/outgoing edges are parsed.
        let nearest=self.cards.iter().rev().filter(|c|is_answer_card(c) && board_workspace::near_card(c,m,z)).filter_map(|card| {
            let item=control(card)?;
            let outgoing=self.edges.iter().filter(|e|e.source_card_id==card.id).collect::<Vec<_>>();
            let origin=match &item.1 {
                board_cards::CardControl::ChoiceCable(label)=>board_cards::choice_wire_origin(card,&outgoing,&by_id,Some(label),None),
                board_cards::CardControl::Follow(edge)=>board_cards::choice_wire_origin(card,&outgoing,&by_id,None,Some(*edge)),
                _=>None,
            }?;
            // A covered old/new socket is never picked through another card.
            let idx=self.cards.iter().position(|c|c.id==card.id)?;
            if self.cards[idx+1..].iter().any(|c| node_contains(c,origin)) {return None;}
            Some((distance(origin),item))
        }).min_by(|a,b|a.0.total_cmp(&b.0));
        nearest.and_then(|(d,item)| {
            let conventional=board_port_at(self.cards,m,z).and_then(|(id,side)|by_id.get(&id).map(|c|distance(graph_anchor_point(c,side))));
            (!conventional.is_some_and(|p|p+0.01<d)).then_some(item)
        })
    }

    fn source_port_offered(&self,id:i64,_side:&str)->bool {
        self.cards.iter().find(|c|c.id==id).is_some_and(|c|
            c.card_type!="ending")
    }

    fn terminal_port(&self, id: i64, side: &str) -> bool {
        self.cards.iter().any(|c|c.id == id && c.card_type == "ending") &&
            self.edges.iter().any(|e| (e.target_card_id == id && normalize_graph_anchor(&e.target_anchor)==side) ||
                (e.source_card_id == id && normalize_graph_anchor(&e.source_anchor)==side))
    }

    /// Ближайшая связь к точке `m` (в координатах модели), если она проходит рядом.
    fn edge_at(&self, m: Point, z: f32) -> Option<i64> {
        let by_id: HashMap<i64, &BoardCard> = self.cards.iter().map(|c| (c.id, c)).collect();
        let tolerance = 7.0 / z;
        let mut outgoing:HashMap<i64,Vec<&BoardConnection>>=HashMap::new();
        for edge in self.edges {outgoing.entry(edge.source_card_id).or_default().push(edge);}
        let mut best: Option<(f32, i64)> = None;
        for edge in self.edges {
            let (Some(a), Some(b)) = (by_id.get(&edge.source_card_id), by_id.get(&edge.target_card_id)) else { continue };
            let from=board_edge_origin(a,edge,z,outgoing.get(&a.id).map(Vec::as_slice).unwrap_or(&[]),&by_id);
            let to = graph_anchor_point(b, &edge.target_anchor);
            let (c1, c2) = edge_curve_for_anchors(from, to, &edge.source_anchor, &edge.target_anchor, 40.0);
            if let Some(hull)=board_curve_hull(from,c1,c2,to) {
                // Be conservative about floating-point interpolation at extreme model coordinates.
                let roundoff=[from,c1,c2,to].iter().fold(0.01_f32,|v,p|v.max(p.x.abs().max(p.y.abs())*f32::EPSILON*8.));
                if !hull.expand(tolerance+roundoff).contains(m) { continue; }
            }
            let mut previous = from;
            for step in 1..=32 {
                let p = bezier_point(from, c1, c2, to, step as f32 / 32.0);
                let d = point_segment_distance(m, previous, p);
                previous = p;
                if d <= tolerance && best.map_or(true, |(bd, _)| d < bd) {
                    best = Some((d, edge.id));
                }
            }
        }
        best.map(|(_, id)| id)
    }
}

/// Точка кубической кривой Безье при t в [0, 1].
fn bezier_point(p0: Point, c1: Point, c2: Point, p3: Point, t: f32) -> Point {
    let u = 1.0 - t;
    let a = u * u * u;
    let b = 3.0 * u * u * t;
    let c = 3.0 * u * t * t;
    let d = t * t * t;
    Point::new(
        a * p0.x + b * c1.x + c * c2.x + d * p3.x,
        a * p0.y + b * c1.y + c * c2.y + d * p3.y,
    )
}

/// tiny-skia culls a stroked path before expanding its stroke width. A perfectly
/// horizontal or vertical cubic consequently needs filled, nonzero geometry.
fn flat_board_edge(from: Point, c1: Point, c2: Point, to: Point, width: f32) -> Option<Rectangle> {
    let horizontal = [c1.y,c2.y,to.y].iter().all(|y| *y == from.y);
    let vertical = [c1.x,c2.x,to.x].iter().all(|x| *x == from.x);
    if !horizontal && !vertical { return None; }

    // Use the same samples as hit-testing to preserve a collinear curve that
    // doubles back (possible when both saved anchors are on the same side).
    let axis = |p: Point| if horizontal { p.x } else { p.y };
    let (lo, hi) = (0..=32).map(|i| axis(bezier_point(from,c1,c2,to,i as f32 / 32.)))
        .fold((axis(from),axis(from)), |(lo,hi), val| (lo.min(val),hi.max(val)));
    let length = hi - lo;
    Some(if horizontal {
        Rectangle::new(Point::new(lo,from.y-width/2.),Size::new(length,width))
    } else {
        Rectangle::new(Point::new(from.x-width/2.,lo),Size::new(width,length))
    })
}

fn draw_board_edge(frame: &mut Frame, from: Point, c1: Point, c2: Point, to: Point, color: Color, width: f32) {
    if let Some(rect) = flat_board_edge(from,c1,c2,to,width) {
        if rect.width > 0. && rect.height > 0. {
            frame.fill(&canvas::Path::rectangle(rect.position(),rect.size()),color);
        }
    } else {
        let path = canvas::Path::new(|builder| {
            builder.move_to(from);
            builder.bezier_curve_to(c1,c2,to);
        });
        frame.stroke(&path,canvas::Stroke::default().with_color(color).with_width(width));
    }
}

#[derive(Default)]
struct GraphCanvasState {
    card_action:Option<(i64,board_cards::CardControl)>,
    cable_press: Option<Point>,
    cable_moved: bool,
}

impl GraphCanvasState {
    fn has_cable_travel(&self, p: Point) -> bool {
        self.cable_moved || self.cable_press.map_or(true,|at|(p.x-at.x).hypot(p.y-at.y)>=7.)
    }
}

impl<'a> canvas::Program<Message> for GraphCanvas<'a> {
    type State = GraphCanvasState;

    fn update(
        &self,
        state: &mut GraphCanvasState,
        event: canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> (event::Status, Option<Message>) {
        if self.pending_target_anchor.is_some() { return (event::Status::Ignored,None); }
        let z = self.zoom;
        match event {
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) => {
                if let Some(p) = cursor.position_in(bounds) {
                    return (event::Status::Captured, Some(Message::GraphPanStart { x: p.x, y: p.y }));
                }
                (event::Status::Ignored, None)
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Middle)) => {
                (event::Status::Captured, Some(Message::GraphPanEnd))
            }
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                state.cable_press=None; state.cable_moved=false; state.card_action=None;
                if let Some(p) = cursor.position_in(bounds) {
                    let m = graph_screen_to_model(p, z, self.offset);
                    if let Some((id,action))=self.inline_at(m,z) {
                        if let board_cards::CardControl::ChoiceCable(label)=action {
                            state.cable_press=Some(p);
                            return (event::Status::Captured,Some(Message::BoardChoicePortPress{id,label}));
                        }
                        state.card_action=Some((id,action));
                        return (event::Status::Captured,None);
                    }
                    // Средняя кнопка мыши перемещает всё полотно, не меняя координаты узлов.
                    // Выход справа (круг на правом крае) тянет новую связь.
                    if let Some((id, anchor)) = board_port_at(self.cards, m, z) {
                        if self.link_mode {
                            return (event::Status::Captured, Some(Message::GraphPress { id, dx: 0.0, dy: 0.0 }));
                        }
                        if self.source_port_offered(id,anchor) {
                            state.cable_press=Some(p);
                            return (event::Status::Captured, Some(Message::GraphPortPress { id, anchor }));
                        }
                        if self.terminal_port(id,anchor) {
                            return (event::Status::Captured, Some(Message::GraphTerminalPort(id)));
                        }
                    }
                    if let Some(card) = self.cards.iter().rev().find(|c| node_contains(c, m)) {
                        let message = Message::GraphPress {
                            id: card.id,
                            dx: m.x - card.x as f32,
                            dy: m.y - card.y as f32,
                        };
                        return (event::Status::Captured, Some(message));
                    }
                    if self.link_mode {
                        return (event::Status::Captured, Some(Message::Tool(Tool::BoardSelect)));
                    }
                    // Клик по кривой связи выбирает связь (с допуском в несколько пикселей).
                    if let Some(id) = self.edge_at(m, z) {
                        return (event::Status::Captured, Some(Message::EdgePress { id }));
                    }
                    // Пустое место: начинаем рамку выделения.
                    return (event::Status::Captured, Some(Message::GraphBandStart { x: m.x, y: m.y }));
                }
                (event::Status::Ignored, None)
            }
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) => {
                if let Some(p) = cursor.position_in(bounds) {
                    let model = graph_screen_to_model(p, z, self.offset);
                    let context = |menu| (event::Status::Captured, Some(Message::BoardContextAt {
                        menu, screen: Point::new(bounds.x + p.x, bounds.y + p.y),
                    }));
                    if let Some(card) = self.cards.iter().rev().find(|card| node_contains(card, model)) {
                        return context(CtxMenu::BoardCard(card.id));
                    }
                    if let Some(id) = self.edge_at(model, z) {
                        return context(CtxMenu::BoardEdge(id));
                    }
                    return context(CtxMenu::BoardEmpty);
                }
                (event::Status::Ignored, None)
            }
            canvas::Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                if let Some(p) = cursor.position_in(bounds) {
                    let amount = match delta {
                        mouse::ScrollDelta::Lines { y, .. } => y,
                        mouse::ScrollDelta::Pixels { y, .. } => y / 40.0,
                    };
                    if amount.abs() > f32::EPSILON {
                        let factor = 1.12_f32.powf(amount.clamp(-4.0, 4.0));
                        return (event::Status::Captured, Some(Message::GraphZoomAt { x: p.x, y: p.y, factor }));
                    }
                }
                (event::Status::Ignored, None)
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => match cursor.position_in(bounds) {
                Some(p) if self.pan_active => (event::Status::Captured, Some(Message::GraphPanMove { x: p.x, y: p.y })),
                Some(p) => {
                    if self.port_from.is_some() && self.port_anchor.is_some() && state.cable_press.is_some() {
                        if !state.has_cable_travel(p) { return (event::Status::Ignored,None); }
                        state.cable_moved=true;
                    }
                    let model=graph_screen_to_model(p,z,self.offset);
                    (event::Status::Ignored,Some(Message::GraphMove {x:model.x,y:model.y}))
                },
                None if self.port_pointer.is_some() && self.port_from.is_some() =>
                    (event::Status::Ignored, Some(Message::GraphCableLeave)),
                None => (event::Status::Ignored, None),
            },
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let position=cursor.position_in(bounds);
                if let Some(action)=state.card_action.take() {
                    let matched=position.and_then(|p|self.inline_at(graph_screen_to_model(p,z,self.offset),z));
                    if matched.as_ref()==Some(&action) {
                        let (id,kind)=action;
                        let action=match kind {
                            board_cards::CardControl::AddOption=>return (event::Status::Captured,Some(Message::BoardAddOption(id))),
                            board_cards::CardControl::EditBound(edge)=>return (event::Status::Captured,Some(Message::BoardQuickEditAnswer(edge))),
                            board_cards::CardControl::EditOption(label)=>return (event::Status::Captured,Some(Message::BoardEditOption(id,label))),
                            board_cards::CardControl::SceneText=>BoardInlineAction::OpenSceneText,
                            board_cards::CardControl::NoteText=>return (event::Status::Captured,Some(Message::BoardNoteEdit(id))),
                            board_cards::CardControl::EndingTest=>BoardInlineAction::RehearseEnding,
                            board_cards::CardControl::Follow(edge)=>BoardInlineAction::FollowChoiceEdge(edge),
                            board_cards::CardControl::ChoiceCable(_)=>return (event::Status::Captured,None),
                        };
                        return (event::Status::Captured,Some(Message::BoardCardAction{id,action}));
                    }
                    return (event::Status::Captured,None);
                }
                let travelled=position.is_some_and(|p|state.has_cable_travel(p));
                let was_press=state.cable_press.take().is_some();
                state.cable_moved=false;
                if !self.drag_active { return (event::Status::Ignored,None); }
                if let Some(p)=position.filter(|_| !was_press || travelled) {
                    let model=graph_screen_to_model(p,z,self.offset);
                    (event::Status::Ignored,Some(Message::GraphDrop {x:model.x,y:model.y}))
                } else { (event::Status::Ignored,Some(Message::GraphRelease)) }
            }
            canvas::Event::Mouse(mouse::Event::CursorLeft) if self.port_from.is_some() && self.port_pointer.is_some() =>
                (event::Status::Ignored,Some(Message::GraphCableLeave)),
            _ => (event::Status::Ignored, None),
        }
    }

    fn mouse_interaction(&self, _: &GraphCanvasState, bounds: Rectangle, cursor: mouse::Cursor) -> mouse::Interaction {
        let Some(p) = cursor.position_in(bounds) else { return mouse::Interaction::default() };
        let m = graph_screen_to_model(p, self.zoom, self.offset);
        if self.pan_active { return mouse::Interaction::Grabbing; }
        if let Some(source) = self.port_from {
            return match card_cable_target(self.cards,self.edges,m,self.zoom,source,self.choice_label) {
                Some(hit) if hit.error.is_some() => mouse::Interaction::NotAllowed,
                Some(_) => mouse::Interaction::Pointer, None => mouse::Interaction::Crosshair,
            };
        }
        if self.link_mode { return mouse::Interaction::Crosshair; }
        if let Some((_,action))=self.inline_at(m,self.zoom) {
            return if matches!(action,board_cards::CardControl::ChoiceCable(_)) {mouse::Interaction::Crosshair} else {mouse::Interaction::Pointer};
        }
        if let Some((id,side)) = board_port_at(self.cards,m,self.zoom) {
            if self.terminal_port(id,side) { return mouse::Interaction::Pointer; }
            if self.source_port_offered(id,side) { return mouse::Interaction::Crosshair; }
        }
        if self.cards.iter().rev().any(|c|node_contains(c,m)) { return mouse::Interaction::Grab; }
        if self.edge_at(m,self.zoom).is_some() { return mouse::Interaction::Pointer; }
        mouse::Interaction::default()
    }

    fn draw(
        &self,
        _state: &GraphCanvasState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        self.draw_clipped(_state,renderer,_theme,bounds,cursor,bounds)
    }
}

impl GraphCanvas<'_> {
    fn draw_clipped(&self, _state: &GraphCanvasState, renderer: &Renderer, _theme: &Theme,
        bounds: Rectangle, cursor: mouse::Cursor, clip: Rectangle) -> Vec<canvas::Geometry> {
        self.draw_board(renderer,bounds,cursor,clip,true)
    }

    fn draw_board(&self, renderer: &Renderer, bounds: Rectangle, cursor: mouse::Cursor,
        clip: Rectangle, optimize: bool) -> Vec<canvas::Geometry> {
        let z = self.zoom;
        self.viewport.set(Some(bounds.size()));
        let mut frame = clipped_frame(renderer, bounds);
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), board_cards::board_tone(0xEFF2F6,0x191E27));
        // Board-only dots leave visual space for connections. Pan with the nodes,
        // keeping a minimum screen-space spacing at small overview zoom.
        frame.translate(iced::Vector::new(self.offset.0, self.offset.1));
        let grid_step = (28.0 * z).max(19.0);
        let grid_color = board_cards::board_tone(0xD5DCE7,0x303949);
        let (view_x, view_y) = (-self.offset.0, -self.offset.1);
        let edge_visible = Rectangle::new(Point::new(clip.x-bounds.x+view_x,clip.y-bounds.y+view_y),clip.size());
        let occlusion = optimize.then(||BoardLabelOcclusion::new(self.cards,z));
        let (start_x, start_y) = (graph_grid_origin(self.offset.0, grid_step),graph_grid_origin(self.offset.1, grid_step));
        let dots=canvas::Path::new(|path| {
            let mut gy=start_y;
            while gy < view_y + bounds.height {
                let mut gx=start_x;
                while gx < view_x + bounds.width {
                    path.rectangle(Point::new(gx.round(),gy.round()),Size::new(1.0,1.0));
                    gx+=grid_step;
                }
                gy+=grid_step;
            }
        });
        frame.fill(&dots,grid_color);

        // Индекс карточек строится один раз за кадр: связи не выполняют повторный линейный поиск.
        let by_id: HashMap<i64, &BoardCard> = self.cards.iter().map(|card| (card.id, card)).collect();
        let mut outgoing:HashMap<i64,Vec<&BoardConnection>>=HashMap::new();
        for edge in self.edges {outgoing.entry(edge.source_card_id).or_default().push(edge);}
        for edge in self.edges {
            if let (Some(a), Some(b)) = (by_id.get(&edge.source_card_id), by_id.get(&edge.target_card_id)) {
                let from_model=board_edge_origin(a,edge,z,outgoing.get(&a.id).map(Vec::as_slice).unwrap_or(&[]),&by_id);
                let to_model = graph_anchor_point(b, &edge.target_anchor);
                let from = Point::new(from_model.x * z, from_model.y * z);
                let to = Point::new(to_model.x * z, to_model.y * z);
                let (c1, c2) = edge_curve_for_anchors(from, to, &edge.source_anchor, &edge.target_anchor, 40.0 * z);
                let chosen = self.selected_edge == Some(edge.id);
                let touches = chosen || self.multi.contains(&a.id) || self.multi.contains(&b.id);
                let base_color = board_cards::board_tone(0x758199,0x91A0B7);
                let edge_color = if touches { board_cards::board_accent() } else { base_color };
                let width = if chosen { (3.0*z).max(1.8) } else if touches { (2.3*z).max(1.5) } else { (1.55*z).max(1.15) };
                if !optimize || board_curve_visible(from,c1,c2,to,z,width,&edge_visible) {
                    draw_board_edge(&mut frame,from,c1,c2,to,edge_color,width);
                    frame.fill(&arrow_head_before_port(c2,to,z),edge_color);
                }
                // Подпись связи: своя или по типу (Да / Нет / Вариант), на плашке посреди кривой.
                let label = if !edge.label.trim().is_empty() {
                    edge.label.trim()
                } else {
                    match edge.connection_type.as_str() {
                        "true" => "ДА",
                        "false" => "НЕТ",
                        "choice" => "ВАРИАНТ",
                        _ => "",
                    }
                };
                if !label.is_empty() && (z >= 0.53 || edge.connection_type != "choice" || chosen) {
                    let mid = bezier_point(from, c1, c2, to, 0.5);
                    let mut half = 80.0*z;
                    for attached in [*a,*b] {
                        let top = attached.y as f32*z;
                        let size = card_size(attached);
                        if mid.y + 10.*z >= top && mid.y - 10.*z <= top + size.height*z {
                            let left = attached.x as f32*z;
                            let right = left + size.width*z;
                            let gap = if mid.x < left { left-mid.x } else if mid.x > right { mid.x-right } else { 0. };
                            half = half.min((gap - 3.*z).max(0.));
                        }
                    }
                    let capacity = ((2.*half/z-14.)/6.5).floor() as usize;
                    if capacity < 4 { continue; }
                    let label = clip_chars(&label,capacity);
                    let pill_w = (label.chars().count() as f32 * 6.5 + 14.0) * z;
                    let pill = Point::new(mid.x - pill_w * 0.5, mid.y - 9.0 * z);
                    // TinySkia composites Canvas text above shapes, even above a card
                    // painted later. Do not send an occluded pill or its label at all.
                    let pill_bounds = Rectangle::new(pill,Size::new(pill_w,18.*z));
                    let overlaps = occlusion.as_ref().map_or_else(||self.cards.iter().any(|card| {
                        let size=card_size(card);
                        let card_bounds=Rectangle::new(
                            Point::new(card.x as f32*z,card.y as f32*z),Size::new(size.width*z,size.height*z));
                        pill_bounds.intersects(&card_bounds)
                    }),|index|index.intersects(pill_bounds));
                    if overlaps { continue; }
                    if !optimize || pill_bounds.expand(z*0.5+2.).intersects(&edge_visible) {
                        let surface = board_cards::board_tone(0xFFFFFF,0x232933);
                        frame.fill(&rounded_rect(pill, Size::new(pill_w, 18.0 * z), 9.0 * z), surface);
                        frame.stroke(
                            &rounded_rect(pill, Size::new(pill_w, 18.0 * z), 9.0 * z),
                            canvas::Stroke::default().with_color(edge_color).with_width(1.0 * z),
                        );
                    }
                    // Do not guess ink bounds from the approximate pill width.
                    // Canvas text can overhang the pill (wide glyphs/newlines);
                    // retain its exact existing renderer clipping and z-order.
                    frame.fill_text(canvas::Text {
                        content: label,
                        position: Point::new(pill.x + 7.0 * z, pill.y + 3.0 * z),
                        color: board_cards::board_ink(),
                        size: iced::Pixels(11.0 * z),
                        font: iced::Font { weight: iced::font::Weight::Bold, ..iced::Font::DEFAULT },
                        ..canvas::Text::default()
                    });
                }
            }
        }

        // A bad target never gets a snapped tip or a lit input. The outline only explains rejection.
        let hit = self.port_from.zip(self.port_pointer).and_then(|(src, (x, y))|
            card_cable_target(self.cards,self.edges,Point::new(x,y),z,src,self.choice_label));
        let snap=hit.as_ref().filter(|h|h.error.is_none());
        let mut rejection_mark=None;
        let target_color=if is_dark() { hex(0x87DCAF) } else { hex(0x176343) };
        let rejected_color=if is_dark() { hex(0xF99B92) } else { hex(0xB64437) };
        if let (Some(a), Some((px, py))) = (self.port_from.and_then(|id| by_id.get(&id)), self.port_pointer) {
            let pointer = Point::new(px, py);
            let attached = snap.and_then(|h| by_id.get(&h.id).map(|card| (*card,h.anchor)));
            let sa = self.port_anchor.unwrap_or_else(|| attached.map_or_else(|| graph_anchor_toward_point(a, pointer), |(b,_)| graph_anchor_pair(a,b).0));
            let ta = attached.map_or(self.pending_target_anchor.unwrap_or_else(||opposite_graph_anchor(sa)), |(_, anchor)| anchor);
            let from=if sa==board_cards::CHOICE_ROW_ANCHOR && z>=0.44 {
                board_cards::choice_wire_origin(a,outgoing.get(&a.id).map(Vec::as_slice).unwrap_or(&[]),&by_id,self.choice_label,None)
                    .unwrap_or_else(||graph_anchor_point(a,sa))
            } else {graph_anchor_point(a,sa)};
            let to = attached.map_or(pointer, |(b, anchor)| graph_anchor_point(b, anchor));
            let from = Point::new(from.x*z, from.y*z);
            let to = Point::new(to.x*z, to.y*z);
            let reach = if attached.is_some() || self.pending_target_anchor.is_some() {40.*z}
                else {(40.*z).min((to.x-from.x).hypot(to.y-from.y)*0.34)};
            let (c1,c2) = edge_curve_for_anchors(from, to, sa, ta, reach);
            let rejected = hit.as_ref().is_some_and(|h|h.error.is_some());
            let stroke = if rejected {rejected_color} else if snap.is_some() {target_color} else {board_cards::board_ink()};
            let halo = board_cards::board_tone(0xF9FBFF,0x1C212A);
            draw_board_edge(&mut frame,from,c1,c2,to,halo,4.6);
            draw_board_edge(&mut frame,from,c1,c2,to,stroke,2.4);
            if rejected {
                rejection_mark=Some((to,halo));
            } else if snap.is_some() || self.pending_target_anchor.is_some() {
                frame.fill(&arrow_head_before_port(c2,to,z),stroke);
            } else {
                frame.fill(&arrow_head(c2,to,z.max(0.67)),stroke);
            }
        }

        let pointer = cursor.position_in(bounds).map(|p|graph_screen_to_model(p,z,self.offset));
        let visible = Rectangle::new(Point::new(view_x,view_y), bounds.size());
        let new_layer = || {
            let mut layer = clipped_frame(renderer, bounds);
            layer.translate(iced::Vector::new(self.offset.0, self.offset.1));
            layer
        };
        let mut layers = Vec::new();
        let mut card_batch = board_cards::CardPaintBatch::default();
        for card in self.cards {
            let size = card_size(card);
            // Include the screen-space strokes and sockets just outside the card.
            let cover = Rectangle::new(Point::new(card.x as f32*z,card.y as f32*z),
                Size::new(size.width*z,size.height*z)).expand(16.);
            let Some(cover) = cover.intersection(&visible) else { continue; };
            if card_batch.start_card(cover) {
                layers.push(frame.into_geometry());
                frame = new_layer();
            }
            let selected = self.multi.contains(&card.id);
            let is_target = hit.as_ref().is_some_and(|h| h.id==card.id);
            let (outline, outline_w) = if is_target {
                    if snap.is_some() { (target_color,2.8) } else { (rejected_color,1.8) }
                }
                else if selected || self.port_from == Some(card.id) { (board_cards::board_accent(), (2.2*z).max(1.4)) }
                else { (board_cards::board_line(), (1.0*z).max(0.9)) };
            let surface = board_cards::draw_card(&mut frame,card,z,outline,outline_w,
                outgoing.get(&card.id).map(Vec::as_slice).unwrap_or(&[]),&by_id,self.image_handles.get(&card.id),
                pointer,if self.port_from==Some(card.id) {self.choice_label} else {None});
            let terminal = card.card_type == "ending";
            let armed = self.port_from == Some(card.id);
            let near = pointer.is_some_and(|p|board_workspace::near_card(card,p,z));
            let nearest = pointer.map(|p|board_workspace::nearest_card_side(card,p));
            if !near && !armed && !is_target {continue;}
            for side in ["top","bottom","left","right"] {
                let p=graph_anchor_point(card,side);
                let hovered=near && nearest==Some(side);
                let captured=snap.is_some_and(|h|h.id==card.id && h.anchor==side);
                let source=armed && self.port_anchor==Some(side);
                let radius = if captured {7.5} else if source || hovered {6.} else {(3.8*z).clamp(2.6,5.1)};
                let point = Point::new(p.x*z,p.y*z);
                let line = if captured { target_color } else if source || hovered { board_cards::board_accent() } else { board_cards::board_soft_ink() };
                if captured {
                    frame.stroke(&canvas::Path::circle(point,11.),canvas::Stroke::default().with_color(line).with_width(1.6));
                }
                let fill = if captured || source || (hovered && !terminal) { line } else {surface};
                if terminal {
                    board_cards::terminal_port(&mut frame,point,radius,line,fill);
                } else {
                    let anchor=canvas::Path::circle(point,radius);
                    frame.fill(&anchor,fill);
                    frame.stroke(&anchor,canvas::Stroke::default().with_color(line).with_width(if captured {1.8} else {1.3}));
                }

            }
        }

        // Feedback and the selection band belong above all groups of cards.
        if rejection_mark.is_some() || self.band.is_some() {
            layers.push(frame.into_geometry());
            frame = new_layer();
        }
        if let Some((to,halo))=rejection_mark {
            let (x,y)=(to.x,to.y);
            frame.fill(&canvas::Path::circle(to,7.5),halo);
            for flip in [-1.,1.] {
                frame.stroke(&canvas::Path::line(Point::new(x-3.5,y-3.5*flip),Point::new(x+3.5,y+3.5*flip)),
                    canvas::Stroke::default().with_color(rejected_color).with_width(1.7));
            }
        }

        if let Some((start, end)) = self.band {
            let (x0, y0) = (start.x.min(end.x) * z, start.y.min(end.y) * z);
            let size = Size::new((start.x - end.x).abs() * z, (start.y - end.y).abs() * z);
            frame.fill_rectangle(Point::new(x0, y0), size, Color::from_rgba(0.31, 0.45, 0.6, 0.14));
            frame.stroke(
                &canvas::Path::rectangle(Point::new(x0, y0), size),
                canvas::Stroke::default().with_color(board_cards::board_accent()).with_width(1.0),
            );
        }

        layers.push(frame.into_geometry());
        layers
    }
}

/// Группирует близкие метки по экранным координатам.
/// Пространственная сетка ограничивает сравнения соседними ячейками вместо O(n²).

/// Сдвигает только камеру карты; координаты меток и рисунков остаются неизменными.
fn map_pan_offset(offset: (f32, f32), delta: (f32, f32)) -> (f32, f32) {
    (offset.0 + delta.0, offset.1 + delta.1)
}

/// Ограничивает масштаб карты тем же диапазоном, что и Python MapView.
fn clamp_map_zoom(zoom: f32) -> f32 { zoom.clamp(0.3, 3.0) }

/// Масштабирует относительно позиции указателя, сохраняя точку под курсором.
fn map_zoom_at(zoom: f32, offset: (f32, f32), cursor: (f32, f32), factor: f32) -> (f32, (f32, f32)) {
    let proposed = zoom * factor.max(0.01);
    let next = if zoom < 0.3 { proposed.clamp(f32::EPSILON,3.0) } else { clamp_map_zoom(proposed) };
    let ratio = next / zoom.max(f32::EPSILON);
    let next_offset = (cursor.0 - (cursor.0 - offset.0) * ratio, cursor.1 - (cursor.1 - offset.1) * ratio);
    (next, next_offset)
}

/// Возвращает коэффициент приближения, необходимый для раскрытия кластера.
fn map_cluster_zoom_factor(nearest_screen_distance: f32) -> f32 {
    if nearest_screen_distance > 0.1 { (58.0 / nearest_screen_distance) * 1.25 } else { 1.6 }
}

fn map_cluster_groups(map: &MapData, zoom: f32, selected: Option<&str>) -> Vec<Vec<usize>> {
    const CELL: f32 = 58.0;
    const LIMIT2: f32 = CELL * CELL;
    let candidates: Vec<usize> = map.markers.iter().enumerate()
        .filter(|(_, marker)| selected != Some(marker.id.as_str()))
        .map(|(index, _)| index).collect();
    if candidates.len() < 2 { return Vec::new(); }

    let mut parent: Vec<usize> = (0..map.markers.len()).collect();
    fn root(parent: &mut [usize], mut index: usize) -> usize {
        while parent[index] != index {
            let grand = parent[parent[index]];
            parent[index] = grand;
            index = grand;
        }
        index
    }
    let mut buckets: HashMap<(i32, i32), Vec<usize>> = HashMap::new();
    for &index in &candidates {
        let marker = &map.markers[index];
        let x = marker.x as f32 * zoom;
        let y = marker.y as f32 * zoom;
        let cell = ((x / CELL).floor() as i32, (y / CELL).floor() as i32);
        for cy in (cell.1 - 1)..=(cell.1 + 1) {
            for cx in (cell.0 - 1)..=(cell.0 + 1) {
                if let Some(neighbors) = buckets.get(&(cx, cy)) {
                    for &other in neighbors {
                        let candidate = &map.markers[other];
                        let dx = x - candidate.x as f32 * zoom;
                        let dy = y - candidate.y as f32 * zoom;
                        if dx * dx + dy * dy <= LIMIT2 {
                            let a = root(&mut parent, index);
                            let b = root(&mut parent, other);
                            if a != b { parent[b] = a; }
                        }
                    }
                }
            }
        }
        buckets.entry(cell).or_default().push(index);
    }

    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    for index in candidates {
        let r = root(&mut parent, index);
        groups.entry(r).or_default().push(index);
    }
    let mut result: Vec<Vec<usize>> = groups.into_values().filter(|group| group.len() > 1).collect();
    result.sort_by_key(|group| group[0]);
    result
}

/// Проверяет полный HEX-цвет, используемый в настройках меток карты.
fn is_valid_map_hex_color(value: &str) -> bool {
    value.len() == 7
        && value.starts_with('#')
        && value[1..].chars().all(|character| character.is_ascii_hexdigit())
}

/// Подпись подсказки связи с именем связанного объекта Мира.
fn map_connection_hover_label(label: &str, color: Option<&str>, linked_id: Option<i64>, names: &HashMap<i64, String>) -> String {
    let color = color.filter(|value| is_valid_map_hex_color(value)).unwrap_or("#4C91C7");
    let linked = match linked_id {
        Some(id) => format!(" · Объект Мира: {}", names.get(&id).map(String::as_str).unwrap_or("объект не найден")),
        None => String::new(),
    };
    format!("{label} · {color}{linked}")
}

/// Холст карты: фон, рисунки, связи и метки, масштаб.
struct MapCanvas<'a> {
    map: &'a MapData,
    selected: Option<&'a str>,
    multi: &'a HashSet<String>,
    zoom: f32,
    offset: (f32, f32),
    show_labels: bool,
    name_preview: Option<(&'a str, &'a str)>,
    placing: bool,
    linking: bool,
    link_from: Option<&'a str>,
    selected_route: Option<&'a str>,
    viewport: &'a std::cell::Cell<Option<Size>>,
    drawing_mode: bool,
    drawing_preview: &'a [(f64, f64)],
    image_handles: &'a HashMap<String, ImageHandle>,
    world_object_names: &'a HashMap<i64, String>,
}

/// Проверка попадания в метку; `p` — координаты модели.
fn point_segment_distance(point: Point, start: Point, end: Point) -> f32 {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let length_sq = dx * dx + dy * dy;
    if length_sq <= f32::EPSILON {
        return ((point.x - start.x).powi(2) + (point.y - start.y).powi(2)).sqrt();
    }
    let t = (((point.x - start.x) * dx + (point.y - start.y) * dy) / length_sq).clamp(0.0, 1.0);
    let nearest = Point::new(start.x + t * dx, start.y + t * dy);
    ((point.x - nearest.x).powi(2) + (point.y - nearest.y).powi(2)).sqrt()
}

fn marker_label_origin(center: Point, width: f32, scale: f32, offset: (f32, f32), viewport: Size) -> Point {
    let (screen_x, screen_y) = (center.x + offset.0, center.y + offset.1);
    let gap = 15.0 * scale;
    let (mut x, mut y) = (center.x + gap, center.y - 10.0 * scale);
    // Keep on-screen captions readable, but don't pin labels from panned-off markers.
    if screen_x >= 0.0 && screen_x <= viewport.width
        && screen_y >= 0.0 && screen_y <= viewport.height
    {
        if screen_x + gap + width + 4.0 > viewport.width {
            x = (center.x - gap - width).max(4.0 - offset.0);
        }
        let top = 4.0 - offset.1;
        y = y.clamp(top, (viewport.height - offset.1 - 20.0 * scale - 4.0).max(top));
    }
    Point::new(x, y)
}

fn marker_contains(marker: &writer_world_core::map_model::MapMarker, p: Point, zoom: f32) -> bool {
    let dx = p.x - marker.x as f32;
    let dy = p.y - marker.y as f32;
    let radius = (10. * zoom.clamp(0.6,1.6) + 2.) / zoom.max(f32::EPSILON);
    dx * dx + dy * dy <= radius * radius
}

#[derive(Debug, Default)]
struct MapCanvasState {
    drawing_active: bool,
    pan_active: bool,
    last_pan_cursor: Option<Point>,
    left_panning: bool,
}

impl<'a> canvas::Program<Message> for MapCanvas<'a> {
    type State = MapCanvasState;

    fn update(
        &self,
        state: &mut MapCanvasState,
        event: canvas::Event,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> (event::Status, Option<Message>) {
        let z = self.zoom;
        self.viewport.set(Some(bounds.size()));
        if !self.drawing_mode { state.drawing_active = false; }
        match event {
            // Колесо масштабирует карту относительно положения курсора, как Python MapView.wheelEvent.
            canvas::Event::Mouse(mouse::Event::WheelScrolled { delta }) => {
                let amount = match delta {
                    mouse::ScrollDelta::Lines { y, .. } => y,
                    mouse::ScrollDelta::Pixels { y, .. } => y / 40.0,
                };
                if amount.abs() < 0.001 { return (event::Status::Ignored, None); }
                if let Some(p) = cursor.position_in(bounds) {
                    let factor = if amount > 0.0 { 1.15f32.powf(amount.abs().min(4.0)) } else { (1.0 / 1.15f32).powf(amount.abs().min(4.0)) };
                    return (event::Status::Captured, Some(Message::MapZoomAt { x: p.x, y: p.y, factor }));
                }
                (event::Status::Ignored, None)
            }
            // Средняя кнопка мыши панорамирует карту, не перемещая метки.
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Middle)) => {
                let Some(p) = cursor.position_in(bounds) else { return (event::Status::Ignored,None); };
                state.pan_active = true; state.left_panning = false;
                state.last_pan_cursor = Some(p);
                (event::Status::Captured, None)
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) if state.pan_active => {
                if let Some(current) = cursor.position_in(bounds) {
                    let delta = state.last_pan_cursor.map(|last| (current.x - last.x, current.y - last.y)).unwrap_or((0.0, 0.0));
                    state.last_pan_cursor = Some(current);
                    if delta.0.abs() > 0.0 || delta.1.abs() > 0.0 {
                        (event::Status::Captured, Some(Message::MapPan { dx: delta.0, dy: delta.1 }))
                    } else { (event::Status::Captured, None) }
                } else { (event::Status::Captured, None) }
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(b)) if state.pan_active && b == if state.left_panning { mouse::Button::Left } else { mouse::Button::Middle } => {
                state.pan_active = false;
                state.last_pan_cursor = None;
                (event::Status::Captured, None)
            }
            // Правая кнопка повторяет контекстное поведение Python MapView/MapMarkerItem:
            // метка выбирается для действий, кластер раскрывается, пустое место создаёт метку.
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) if !self.drawing_mode => {
                if let Some(p) = cursor.position_in(bounds) {
                    // Click-time viewport position is authoritative. The
                    // global cursor cache can lag a captured map gesture.
                    let context = |menu| (event::Status::Captured, Some(Message::MapContextAt {
                        menu, screen: Point::new(bounds.x + p.x, bounds.y + p.y),
                    }));
                    let model = Point::new((p.x - self.offset.0) / z, (p.y - self.offset.1) / z);
                    match self.marker_layout().hit(self, p) {
                        Some(MapMarkerHit::Cluster(group)) => return context(CtxMenu::MapCluster(self.cluster_ids(group))),
                        Some(MapMarkerHit::Marker(marker)) => return context(CtxMenu::MapMarker(marker.id.clone())),
                        None => {}
                    }
                    if let Some(id) = self.route_at(model) {
                        return context(CtxMenu::MapConnection(id.to_owned()));
                    }
                    return context(CtxMenu::MapEmpty { x: model.x as f64, y: model.y as f64 });
                }
                (event::Status::Ignored, None)
            }
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if self.placing => {
                let Some(p) = cursor.position_in(bounds) else { return (event::Status::Ignored,None); };
                (event::Status::Captured, Some(Message::MapAddMarkerAt { x:((p.x-self.offset.0)/z) as f64, y:((p.y-self.offset.1)/z) as f64 }))
            }
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) if self.drawing_mode => {
                if let Some(p) = cursor.position_in(bounds) {
                    state.drawing_active = true;
                    return (event::Status::Captured, Some(Message::MapDrawStart { x: ((p.x - self.offset.0) / z) as f64, y: ((p.y - self.offset.1) / z) as f64 }));
                }
                (event::Status::Ignored, None)
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) if self.drawing_mode && state.drawing_active => {
                if let Some(p) = cursor.position_in(bounds) {
                    (event::Status::Captured, Some(Message::MapDrawMove { x: ((p.x - self.offset.0) / z) as f64, y: ((p.y - self.offset.1) / z) as f64 }))
                } else { (event::Status::Ignored, None) }
            }
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) if self.drawing_mode && state.drawing_active => {
                state.drawing_active = false;
                (event::Status::Captured, Some(Message::MapDrawFinish))
            }
            canvas::Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)) => {
                if let Some(p) = cursor.position_in(bounds) {
                    let m = Point::new((p.x - self.offset.0) / z, (p.y - self.offset.1) / z);
                    match self.marker_layout().hit(self, p) {
                        Some(MapMarkerHit::Cluster(group)) => return (event::Status::Captured, Some(Message::MapClusterPress { ids: self.cluster_ids(group) })),
                        Some(MapMarkerHit::Marker(marker)) => {
                            let message = Message::MapPress {
                                id: marker.id.clone(),
                                dx: m.x - marker.x as f32,
                                dy: m.y - marker.y as f32,
                            };
                            return (event::Status::Captured, Some(message));
                        }
                        None => {}
                    }
                    if !self.linking {
                        if let Some(id) = self.route_at(m) { return (event::Status::Captured, Some(Message::MapContextSelectConnection(id.to_owned()))); }
                        state.pan_active = true; state.left_panning = true; state.last_pan_cursor = Some(p);
                        return (event::Status::Captured,None);
                    }
                }
                (event::Status::Ignored, None)
            }
            canvas::Event::Mouse(mouse::Event::CursorMoved { .. }) => match cursor.position_in(bounds) {
                Some(p) => (event::Status::Ignored, Some(Message::MapMove { x: (p.x - self.offset.0) / z, y: (p.y - self.offset.1) / z })),
                None => (event::Status::Ignored, None),
            },
            canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                (event::Status::Ignored, Some(Message::MapRelease))
            }
            _ => (event::Status::Ignored, None),
        }
    }

    fn draw(
        &self,
        _state: &MapCanvasState,
        renderer: &Renderer,
        _theme: &Theme,
        bounds: Rectangle,
        cursor: mouse::Cursor,
    ) -> Vec<canvas::Geometry> {
        let z = self.zoom;
        self.viewport.set(Some(bounds.size()));
        // A separate stacked canvas owns the opaque background. In Iced WGPU, images
        // inside this layer would paint over all path meshes regardless of call order.
        let mut frame = clipped_frame(renderer, bounds);
        frame.translate(iced::Vector::new(self.offset.0, self.offset.1));

        for drawing in &self.map.drawings {
            let points: Vec<Point> = drawing_points(drawing)
                .into_iter()
                .map(|(x, y)| Point::new(x as f32 * z, y as f32 * z))
                .collect();
            if points.len() == 1 {
                frame.fill(&canvas::Path::circle(points[0], ((drawing_width(drawing) as f32) * z * 0.5).max(0.8)), parse_color(&drawing_color(drawing)));
            } else if points.len() >= 2 {
                let path = canvas::Path::new(|b| {
                    b.move_to(points[0]);
                    for p in &points[1..] {
                        b.line_to(*p);
                    }
                });
                frame.stroke(&path, canvas::Stroke::default()
                    .with_color(parse_color(&drawing_color(drawing)))
                    .with_width((drawing_width(drawing) as f32 * z).max(0.5)));
            }
        }

        // Предпросмотр текущего штриха рисуется отдельно и не меняет модель до отпускания мыши.
        if !self.drawing_preview.is_empty() {
            let preview_points: Vec<Point> = self.drawing_preview.iter()
                .map(|(x, y)| Point::new(*x as f32 * z, *y as f32 * z)).collect();
            if preview_points.len() == 1 {
                frame.fill(&canvas::Path::circle(preview_points[0], 1.8 * z), Color::from_rgb8(0xE5, 0x39, 0x35));
            } else {
                let preview = canvas::Path::new(|builder| {
                    builder.move_to(preview_points[0]);
                    for point in &preview_points[1..] { builder.line_to(*point); }
                });
                frame.stroke(&preview, canvas::Stroke::default().with_color(Color::from_rgb8(0xE5, 0x39, 0x35)).with_width(4.0 * z));
            }
        }

        // Наведение показывает название отдельной метки, даже если общие подписи выключены.
        // Координаты курсора переводятся обратно в систему координат карты; модель не меняется.
        let marker_layout = self.marker_layout();
        let hovered_marker_id = cursor.position_in(bounds).and_then(|screen| {
            match marker_layout.hit(self, screen) {
                Some(MapMarkerHit::Marker(marker)) => Some(marker.id.as_str()),
                _ => None,
            }
        });

        // Layout, mouse selection and tooltips all use the same screen-space paths.
        let routes = map_workspace::route_paths(self.map, z);
        let hovered_route = cursor.position_in(bounds).and_then(|screen| {
            map_workspace::nearest_route(
                &routes,
                Point::new(screen.x - self.offset.0, screen.y - self.offset.1),
            )
        }).and_then(|route| route.get("id").and_then(Value::as_str));
        let mut route_labels: Vec<Rectangle> = Vec::new();
        for route in &routes {
            let connection = route.data;
            let path = canvas::Path::new(|builder| {
                builder.move_to(route.points[0]);
                for point in &route.points[1..] { builder.line_to(*point); }
            });
            let fallback = if is_dark() { Color::from_rgb8(0xAA, 0xB3, 0xBE) } else { Color::from_rgb8(0x6B, 0x75, 0x82) };
            let edge_color = connection.get("color").and_then(Value::as_str)
                .filter(|value| is_valid_map_hex_color(value))
                .map(parse_color).unwrap_or(fallback);
            let route_id = connection.get("id").and_then(Value::as_str);
            let active = route_id.is_some() && self.selected_route == route_id;
            let hovered = route_id.is_some() && hovered_route == route_id;
            if active || hovered {
                let halo = Color { a: 0.35, ..pal_accent() };
                frame.stroke(&path, canvas::Stroke::default().with_color(halo).with_width(9.));
            }
            frame.stroke(&path, canvas::Stroke::default().with_color(edge_color).with_width(if active || hovered { 3. } else { (1.8*z).max(1.2) }));
            let label = connection.get("title").and_then(Value::as_str).unwrap_or("");
            if (self.show_labels || hovered) && (!label.is_empty() || hovered) {
                let mid = route.midpoint();
                let linked = connection.get("world_object_id").and_then(Value::as_i64);
                let tooltip = if hovered {
                    map_connection_hover_label(
                        if label.is_empty() { "Маршрут" } else { label },
                        connection.get("color").and_then(Value::as_str), linked, self.world_object_names,
                    )
                } else { label.to_string() };
                let scale = z.clamp(0.65, 1.25);
                let width = (tooltip.chars().count() as f32 * 6.5 + 12.0).min(255.0) * scale;
                let height = 19.0 * scale;
                // Parallel, near-vertical routes have nearly the same label row.
                // Keep their text apart, not just their geometry and hit boxes.
                let label_bounds = [
                    (5.0 * scale, -9.0 * scale), (-width - 5.0 * scale, -9.0 * scale),
                    (5.0 * scale, 9.0 * scale), (-width - 5.0 * scale, 9.0 * scale),
                    (5.0 * scale, -28.0 * scale), (-width - 5.0 * scale, -28.0 * scale),
                ].into_iter().map(|(dx,dy)|Rectangle::new(Point::new(mid.x+dx,mid.y+dy),Size::new(width,height)))
                    .find(|candidate|route_labels.iter().all(|other|candidate.intersection(other).is_none()));
                let label_bounds = label_bounds.or_else(||hovered.then(||Rectangle::new(Point::new(mid.x+5.0*scale,mid.y-9.0*scale),Size::new(width,height))));
                let Some(label_bounds) = label_bounds else { continue; };
                let label_pos = Point::new(label_bounds.x,label_bounds.y);
                route_labels.push(label_bounds);
                if hovered {
                    frame.fill_rectangle(label_pos, Size::new(width, 19.0 * scale), if is_dark() { Color::from_rgb8(0x2A, 0x30, 0x37) } else { Color::WHITE });
                    frame.stroke(&canvas::Path::rectangle(label_pos, Size::new(width, 19.0 * scale)), canvas::Stroke::default().with_color(edge_color).with_width(scale));
                }
                frame.fill_text(canvas::Text { content: tooltip, position: Point::new(label_pos.x + 5.0 * scale, label_pos.y + 3.0 * scale), color: edge_color, size: iced::Pixels(10.0 * scale), ..canvas::Text::default() });
            }
        }

        // Кластеры имеют фиксированный экранный размер и не меняют исходные записи меток.
        if let Some((source, cursor)) = self.link_from.and_then(|id| self.map.marker(id)).zip(cursor.position_in(bounds)) {
            let start = Point::new(source.x as f32 * z, source.y as f32 * z);
            let end = hovered_marker_id.and_then(|id| self.map.marker(id)).map(|m| Point::new(m.x as f32*z,m.y as f32*z))
                .unwrap_or(Point::new(cursor.x-self.offset.0,cursor.y-self.offset.1));
            frame.stroke(&canvas::Path::line(start,end),canvas::Stroke::default().with_color(pal_accent()).with_width(2.5));
        }
        for (center, group) in &marker_layout.clusters {
            let center = *center;
            let outer = canvas::Path::circle(center, 20.0);
            let inner = canvas::Path::circle(center, 15.0);
            frame.fill(&outer, Color::from_rgba(0.0, 0.0, 0.0, 0.18));
            frame.stroke(&outer, canvas::Stroke::default().with_color(pal_accent()).with_width(2.5));
            frame.fill(&inner, if is_dark() { Color::from_rgb8(0x3B, 0x42, 0x4B) } else { Color::from_rgb8(0xF5, 0xF7, 0xFA) });
            let count = group.len().to_string();
            frame.fill_text(canvas::Text { content: count, position: Point::new(center.x - 6.0, center.y - 8.0), color: pal_text(), size: iced::Pixels(12.0), ..canvas::Text::default() });
        }

        for (marker_index, marker) in self.map.markers.iter().enumerate() {
            if marker_layout.hidden.contains(&marker_index) { continue; }
            let center = Point::new(marker.x as f32 * z, marker.y as f32 * z);
            let fill = if marker.color.is_empty() {
                match marker.kind.as_str() {
                    "character" => Color::from_rgb8(0x2F, 0xAF, 0xA3),
                    "event" => Color::from_rgb8(0xD9, 0x8A, 0x4E),
                    "item" => Color::from_rgb8(0x98, 0x76, 0xBD),
                    "organization" => Color::from_rgb8(0x56, 0x8F, 0xC5),
                    _ => pal_accent(),
                }
            } else { parse_color(&marker.color) };
            let ui_scale = z.clamp(0.6,1.6);
            let circle = canvas::Path::circle(center, 10.0 * ui_scale);
            frame.fill(&circle, fill);
            if let Some(handle) = self.image_handles.get(&marker.image_path).filter(|_| !marker.image_path.is_empty()) {
                let image_bounds = Rectangle::new(Point::new(center.x - 9.0 * ui_scale, center.y - 9.0 * ui_scale), Size::new(18.0 * ui_scale, 18.0 * ui_scale));
                frame.draw_image(image_bounds, canvas::Image::new(handle.clone()).filter_method(iced::widget::image::FilterMethod::Linear));
            }
            let selected = self.selected == Some(marker.id.as_str()) || self.multi.contains(marker.id.as_str());
            frame.stroke(&circle, canvas::Stroke::default().with_color(if selected { pal_text() } else { Color::WHITE }).with_width(if selected { 3.0 } else { 1.5 }));
            if marker.image_path.is_empty() || !self.image_handles.contains_key(&marker.image_path) {
                let glyph = match marker.kind.as_str() { "character" => "П", "event" => "С", "item" => "В", "organization" => "О", _ => "М" };
                frame.fill_text(canvas::Text { content: glyph.to_string(), position: Point::new(center.x - 3.5 * ui_scale, center.y - 6.5 * ui_scale), color: Color::WHITE, size: iced::Pixels(9.0 * ui_scale), ..canvas::Text::default() });
            }
            // Названия меток и связей включаются общей настройкой, как в Python.
            if self.link_from == Some(marker.id.as_str()) || (self.linking && hovered_marker_id == Some(marker.id.as_str())) {
                frame.stroke(&canvas::Path::circle(center, 10. * ui_scale + 6.), canvas::Stroke::default().with_color(pal_accent()).with_width(3.));
            }
            let title = self.name_preview
                .filter(|(id, _)| *id == marker.id)
                .map_or(marker.title.as_str(), |(_, draft)| draft);
            if self.show_labels || selected || hovered_marker_id == Some(marker.id.as_str()) {
                let label_width = (title.chars().count() as f32 * 7.0 + 12.0).min(180.0) * ui_scale;
                let label_pos = marker_label_origin(center, label_width, ui_scale, self.offset, bounds.size());
                frame.fill_rectangle(label_pos, Size::new(label_width, 20.0 * ui_scale), if is_dark() { Color::from_rgb8(0x2A, 0x30, 0x37) } else { Color::WHITE });
                frame.stroke(&canvas::Path::rectangle(label_pos, Size::new(label_width, 20.0 * ui_scale)), canvas::Stroke::default().with_color(if selected { pal_accent() } else { pal_border() }).with_width(1.0 * ui_scale));
                frame.fill_text(canvas::Text {
                    content: title.chars().take(24).collect(),
                    position: Point::new(label_pos.x + 5.0 * ui_scale, label_pos.y + 3.0 * ui_scale),
                    color: pal_text(),
                    size: iced::Pixels(11.0 * ui_scale),
                    ..canvas::Text::default()
                });
            }
        }

        vec![frame.into_geometry()]
    }

    fn mouse_interaction(&self, state: &MapCanvasState, bounds: Rectangle, cursor: mouse::Cursor) -> mouse::Interaction {
        let Some(p) = cursor.position_in(bounds) else { return mouse::Interaction::default(); };
        if state.pan_active { return mouse::Interaction::Grabbing; }
        if self.drawing_mode || self.placing || self.linking { return mouse::Interaction::Crosshair; }
        let model = Point::new((p.x-self.offset.0)/self.zoom, (p.y-self.offset.1)/self.zoom);
        if self.marker_layout().hit(self, p).is_some() || self.route_at(model).is_some() { mouse::Interaction::Pointer }
        else { mouse::Interaction::Grab }
    }
}

enum MapMarkerHit<'a> {
    Cluster(&'a [usize]),
    Marker(&'a writer_world_core::map_model::MapMarker),
}

struct MapMarkerLayout {
    // Points are zoomed canvas coordinates before the pan offset.
    clusters: Vec<(Point, Vec<usize>)>,
    hidden: HashSet<usize>,
}

impl MapMarkerLayout {
    fn hit<'a>(&'a self, canvas: &'a MapCanvas<'_>, point: Point) -> Option<MapMarkerHit<'a>> {
        let local = Point::new(point.x - canvas.offset.0, point.y - canvas.offset.1);
        // Keep the existing cluster click radius and precedence.
        for (center, group) in &self.clusters {
            if (local.x - center.x).powi(2) + (local.y - center.y).powi(2) <= 22.0f32.powi(2) {
                return Some(MapMarkerHit::Cluster(group));
            }
        }
        let model = Point::new(local.x / canvas.zoom, local.y / canvas.zoom);
        canvas.map.markers.iter().enumerate().rev()
            .find(|(index, marker)| !self.hidden.contains(index) && marker_contains(marker, model, canvas.zoom))
            .map(|(_, marker)| MapMarkerHit::Marker(marker))
    }
}

impl MapCanvas<'_> {
    fn marker_layout(&self) -> MapMarkerLayout {
        let groups = if self.linking { Vec::new() } else { map_cluster_groups(self.map, self.zoom, self.selected) };
        let mut hidden = HashSet::new();
        let clusters = groups.into_iter().map(|group| {
            let (sx, sy) = group.iter().fold((0.0, 0.0), |(x, y), &index| {
                hidden.insert(index);
                let marker = &self.map.markers[index];
                (x + marker.x as f32 * self.zoom, y + marker.y as f32 * self.zoom)
            });
            (Point::new(sx / group.len() as f32, sy / group.len() as f32), group)
        }).collect();
        MapMarkerLayout { clusters, hidden }
    }

    fn cluster_ids(&self, group: &[usize]) -> Vec<String> {
        group.iter().map(|&index| self.map.markers[index].id.clone()).collect()
    }

    fn route_at(&self, model: Point) -> Option<&str> {
        let routes = map_workspace::route_paths(self.map, self.zoom);
        let screen = Point::new(model.x * self.zoom, model.y * self.zoom);
        map_workspace::nearest_route(&routes, screen)?.get("id")?.as_str()
    }
}

fn collect_image_handles(document: &Document, base: Option<PathBuf>) -> HashMap<String, ImageHandle> {
    fn scan_blocks(blocks: &[Block], sources: &mut HashSet<String>) {
        for block in blocks {
            match block {
                Block::Paragraph(paragraph) => {
                    for inline in &paragraph.inlines {
                        if let writer_world_core::document::Inline::Image { src, .. } = inline {
                            sources.insert(src.clone());
                        }
                    }
                }
                Block::Table(table) => {
                    for row in &table.rows {
                        for cell in row {
                            scan_blocks(&cell.blocks, sources);
                        }
                    }
                }
                Block::PageBreak => {}
            }
        }
    }

    let mut sources = HashSet::new();
    scan_blocks(&document.blocks, &mut sources);
    sources.into_iter().filter_map(|source| {
        let path: PathBuf = if let Ok(parsed) = url::Url::parse(&source) {
            if parsed.scheme() == "file" {
                parsed.to_file_path().ok()?
            } else {
                PathBuf::from(&source)
            }
        } else if let Some(base) = &base {
            // Относительный путь: лежит в папке проекта (как в Python: «название_assets/файл»).
            base.join(&source)
        } else {
            PathBuf::from(&source)
        };
        if path.is_file() {
            Some((source, ImageHandle::from_path(path)))
        } else {
            None
        }
    }).collect()
}

impl Drop for App {
    fn drop(&mut self) {
        // Закрытие окна ОС не проходит через команду меню; перед уничтожением
        // состояния приложения синхронно сбрасываем все активные редакторы.
        let _ = self.save_all_now();
    }
}

fn main() -> iced::Result {
    // Daemon нужен для нескольких независимых нативных окон с общим состоянием проекта.
    // Первое окно открывается из App::new; последующие — по команде «Вынести панель».
    iced::daemon(
        |state: &App, id| state.title_for_window(id),
        App::update,
        App::view_for_window,
    )
        .subscription(App::subscription)
        .theme(|state, id| state.theme_for_window(id).unwrap_or_else(Theme::default))
        .settings(iced::Settings {
            default_text_size: iced::Pixels(FONT_UI),
            ..Default::default()
        })
        .run_with(App::new)
}

#[cfg(test)]
mod context_popup_tests;

#[cfg(test)]
mod manuscript_saving_tests {
    use super::*;

    fn project_app() -> (tempfile::TempDir, App, i64, i64) {
        let dir = tempfile::tempdir().unwrap();
        let db = ProjectDatabase::open(dir.path().join("Черновик.nw")).unwrap();
        let first = db.create_page("Глава 1", PageKind::Page, None).unwrap();
        let second = db.create_page("Глава 2", PageKind::Page, None).unwrap();
        let (mut app, _open) = App::new();
        app.project = Some(OpenProject { db, page_id: first });
        app.main_window_id = Some(iced::window::Id::unique());
        app.editor = Editor::new(Document::empty());
        app.refresh_pages();
        (dir, app, first, second)
    }

    #[test]
    fn new_project_cancellation_and_retry_keep_application_messages_responsive() {
        use project_creation::Phase;
        let (dir, mut app, first, _) = project_app();
        let original = app.project.as_ref().unwrap().db.path().to_path_buf();
        let destination = dir.path().join("Мой проект.nv");
        // The native save task is deliberately not run; the reducer must still accept messages.
        let _pending_picker = app.update(Message::Tool(Tool::New));
        assert_eq!(app.project_creation, Some(Phase::Choosing));
        let _ = app.update(Message::Tool(Tool::New));
        let _ = app.update(Message::ObjectSearchInput("Поиск остаётся рабочим".into()));
        assert_eq!(app.object_search, "Поиск остаётся рабочим");
        let _ = app.update(Message::NewProjectPath(None));
        assert_eq!(app.project_creation, None);
        assert!(app.status.contains("отменено"));
        assert!(!destination.with_extension("nw").exists());
        assert_eq!(app.project.as_ref().unwrap().page_id, first);

        let _pending_picker = app.update(Message::Tool(Tool::New));
        let _pending_worker = app.update(Message::NewProjectPath(Some(destination.clone())));
        assert_eq!(app.project_creation, Some(Phase::Creating));
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Написано во время создания".into())));
        let reply = project_creation::Reply::from_result(project_creation::create_at(destination.clone()));
        let _ = app.update(Message::NewProjectPrepared(reply));
        assert_eq!(app.project_creation, None);
        assert_eq!(app.project.as_ref().unwrap().db.path(), destination.with_extension("nw"));
        let old = ProjectDatabase::open(original).unwrap();
        assert!(old.get_page(first).unwrap().unwrap().content.contains("Написано во время создания"));
        assert!(!app.editor.document().to_html().contains("Написано во время создания"));
    }

    #[test]
    fn new_project_does_not_create_a_file_when_the_current_draft_cannot_be_saved() {
        let (dir, mut app, first, _) = project_app();
        let destination = dir.path().join("Не писать.nw");
        app.project.as_ref().unwrap().db.connection().execute_batch(
            "CREATE TRIGGER stop_save BEFORE UPDATE OF content ON pages
            BEGIN SELECT RAISE(ABORT, 'qa-write-error'); END;"
        ).unwrap();
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Текст не должен исчезнуть".into())));
        let _ = app.update(Message::Tool(Tool::New));
        let _ = app.update(Message::NewProjectPath(Some(destination.clone())));
        assert_eq!(app.project_creation, None);
        assert!(app.status.contains("qa-write-error"));
        assert!(!destination.exists());
        assert_eq!(app.project.as_ref().unwrap().page_id, first);
        assert!(app.editor.document().to_html().contains("Текст не должен исчезнуть"));
    }

    #[test]
    fn failed_final_save_leaves_changed_draft_open_and_reports_the_created_file() {
        use project_creation::Phase;
        let (dir, mut app, first, _) = project_app();
        let destination = dir.path().join("Новый файл.nw");
        let _ = app.update(Message::Tool(Tool::New));
        let _ = app.update(Message::NewProjectPath(Some(destination.clone())));
        assert_eq!(app.project_creation, Some(Phase::Creating));
        app.project.as_ref().unwrap().db.connection().execute_batch(
            "CREATE TRIGGER stop_late_save BEFORE UPDATE OF content ON pages
            BEGIN SELECT RAISE(ABORT, 'qa-late-write-error'); END;"
        ).unwrap();
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Поздняя строка".into())));
        let reply = project_creation::Reply::from_result(project_creation::create_at(destination.clone()));
        let _ = app.update(Message::NewProjectPrepared(reply));
        assert_eq!(app.project_creation, None);
        assert!(app.status.contains("Новый файл создан") && app.status.contains("qa-late-write-error"));
        assert!(destination.is_file());
        assert_eq!(app.project.as_ref().unwrap().page_id, first);
        assert!(app.editor.document().to_html().contains("Поздняя строка"));
    }

    #[test]
    fn worker_error_clears_the_pending_state_and_does_not_switch_the_project() {
        let (dir, mut app, first, _) = project_app();
        let destination = dir.path().join("Файл.nw");
        let _ = app.update(Message::Tool(Tool::New));
        let _ = app.update(Message::NewProjectPath(Some(destination)));
        let reply = project_creation::Reply::from_result(Err("Новый проект невозможно записать".into()));
        let _ = app.update(Message::NewProjectPrepared(reply));
        assert_eq!(app.project_creation, None);
        assert_eq!(app.project.as_ref().unwrap().page_id, first);
        assert_eq!(app.status, "Новый проект невозможно записать");
        let _ = app.update(Message::Tool(Tool::New));
        assert_eq!(app.project_creation, Some(project_creation::Phase::Choosing));
    }

    #[test]
    fn click_and_keyboard_keep_the_two_sides_of_a_wrap_distinct() {
        let (_dir, mut app, _, _) = project_app();
        app.editor = Editor::new(Document::from_html(&format!("<p>{}</p>", "Ж".repeat(150))));
        app.relayout();
        let PlacedItem::Lines { lines, .. } = &app.layout.pages[0].items[0] else { panic!("paragraph") };
        let (start, end, x, y, next_y) = (lines[0].start, lines[0].end,
            lines[0].x + lines[0].width + 4.0, lines[0].y, lines[1].y);
        let id = app.main_window_id.unwrap();
        let named = |app: &mut App, key, mods| {
            let _ = app.update(Message::Key(id, Key::Named(key), mods, None));
        };
        let cursor_y = |app: &App| {
            app.layout.visual_caret(app.editor.document(), &measurer(), app.editor.visual_cursor()).unwrap().y
        };

        let _ = app.update(Message::Click { page: 0, x, y: y + 1.0 });
        assert_eq!(app.editor.cursor().offset, end);
        assert_eq!(cursor_y(&app), y);
        named(&mut app, Named::ArrowRight, Modifiers::empty());
        assert_eq!(app.editor.cursor().offset, end);
        assert_eq!(cursor_y(&app), next_y);
        named(&mut app, Named::ArrowLeft, Modifiers::empty());
        assert_eq!(cursor_y(&app), y);
        named(&mut app, Named::Home, Modifiers::empty());
        assert_eq!(app.editor.cursor().offset, start);
        named(&mut app, Named::End, Modifiers::SHIFT);
        assert_eq!(app.editor.selected_text().chars().count(), end - start);
        assert_eq!(cursor_y(&app), y);
        named(&mut app, Named::End, Modifiers::CTRL);
        assert_eq!(app.editor.cursor().offset, 150);
        named(&mut app, Named::Home, Modifiers::CTRL);
        assert_eq!(app.editor.cursor().offset, 0);

        let _ = app.update(Message::Click { page: 0, x, y: y + 1.0 });
        let _ = app.update(Message::Key(id, Key::Character("ы".into()), Modifiers::empty(), Some("ы".into())));
        assert_eq!(app.editor.document().plain_text().chars().position(|c| c == 'ы'), Some(end));
    }

    #[test]
    fn cell_home_end_and_vertical_arrows_respect_text_rows_before_changing_table_rows() {
        let (_dir, mut app, _, _) = project_app();
        app.editor = Editor::new(Document::from_html(&format!(
            "<table><tr><td>{}</td></tr><tr><td>Ряд 2</td></tr></table><p></p>", "Ж".repeat(110)
        )));
        app.relayout();
        let PlacedItem::Table { rows, .. } = &app.layout.pages[0].items[0] else { panic!("table") };
        let cell = &rows[0].cells[0];
        let first = &cell.blocks[0].lines[0];
        let second = &cell.blocks[0].lines[1];
        let (face, side, height, next_height) =
            (first.end, (first.x + first.width + 1.0).min(cell.x + cell.width - 1.0), first.y, second.y);
        let id = app.main_window_id.unwrap();
        let named = |app: &mut App, key| {
            let _ = app.update(Message::Key(id, Key::Named(key), Modifiers::empty(), None));
        };
        let cursor_y = |app: &App| {
            app.layout.visual_cell_caret(app.editor.document(), &measurer(), app.editor.visual_cell().unwrap()).unwrap().y
        };
        let _ = app.update(Message::Click { page: 0, x: side, y: height + 1.0 });
        assert_eq!(app.editor.cell().unwrap().offset, face);
        assert_eq!(cursor_y(&app), height);
        named(&mut app, Named::ArrowDown);
        assert_eq!(app.editor.cell().unwrap().row, 0);
        assert_eq!(cursor_y(&app), next_height);
        named(&mut app, Named::Home);
        assert_eq!(app.editor.cell().unwrap().offset, face);
        assert_eq!(cursor_y(&app), next_height);
        named(&mut app, Named::ArrowLeft);
        assert_eq!(app.editor.cell().unwrap().offset, face);
        assert_eq!(cursor_y(&app), height);
        named(&mut app, Named::End);
        assert_eq!(cursor_y(&app), height);
        for _ in 0..4 {
            named(&mut app, Named::ArrowDown);
        }
        assert_eq!(app.editor.cell().unwrap().row, 1);
    }

    #[test]
    fn context_rename_validates_and_only_updates_the_named_row_on_commit() {
        let (_dir, mut app, first, second) = project_app();
        let _ = app.update(Message::CtxAction(CtxAction::Rename, second));
        assert_eq!(app.rename_target, Some(second));
        assert_eq!(app.rename_text, "Глава 2");
        let _ = app.update(Message::RenameInput("   ".into()));
        let _ = app.update(Message::TreeAction(TreeAction::Rename));
        assert_eq!(app.rename_target, Some(second));
        assert_eq!(app.row_title(second), "Глава 2");
        let _ = app.update(Message::RenameInput("  Эпилог ".into()));
        app.tree_selected = Some(first);
        let _ = app.update(Message::TreeAction(TreeAction::Rename));
        assert_eq!(app.rename_target, None);
        let db = &app.project.as_ref().unwrap().db;
        assert_eq!(db.get_page(first).unwrap().unwrap().title, "Глава 1");
        assert_eq!(db.get_page(second).unwrap().unwrap().title, "Эпилог");
    }

    #[test]
    fn cancelling_rename_with_escape_does_not_change_the_name_or_draft() {
        let (_dir, mut app, first, _) = project_app();
        let id = app.main_window_id.unwrap();
        let _ = app.update(Message::CtxAction(CtxAction::Rename, first));
        let _ = app.update(Message::RenameInput("Не сохранять".into()));
        let _ = app.update(Message::Key(id, Key::Named(Named::Escape), Modifiers::empty(), None));
        assert_eq!(app.rename_target, None);
        assert_eq!(app.row_title(first), "Глава 1");
        assert!(app.editor_dirty_since.is_none());
    }

    #[test]
    fn page_search_shortcut_reopens_panel_and_closing_it_restores_tree() {
        let (_dir, mut app, _, _) = project_app();
        app.show_pages = false;
        let id = app.main_window_id.unwrap();
        let _ = app.update(Message::Key(id, Key::Character("f".into()), Modifiers::CTRL, None));
        assert!(app.show_pages && app.page_search_open);
        let _ = app.update(Message::SearchInput("Нет такой главы".into()));
        assert!(app.sidebar_rows().is_empty());
        let _ = app.update(Message::TogglePageSearch);
        assert!(!app.page_search_open && app.search.is_empty());
        assert_eq!(app.sidebar_rows().len(), 2);
    }

    #[test]
    fn missing_recent_project_does_not_create_a_database_or_replace_the_draft() {
        let (dir, mut app, first, _) = project_app();
        let missing = dir.path().join("Удалённый проект.nw");
        app.open_path(missing.clone());
        assert!(!missing.exists());
        assert!(app.status.contains("не найден"));
        assert_eq!(app.project.as_ref().unwrap().page_id, first);
    }

    #[test]
    fn project_activation_forgets_old_tabs_filters_and_rename_target() {
        let (_dir, mut app, first, second) = project_app();
        app.open_tabs = vec![second];
        app.page_search_open = true;
        app.search = "Старая глава".into();
        app.rename_target = Some(second);
        app.map_view = true;
        app.activate_project_page(first);
        assert_eq!(app.open_tabs, vec![first]);
        assert_eq!(app.tree_selected, Some(first));
        assert_eq!(app.rename_target, None);
        assert!(app.search.is_empty() && !app.page_search_open);
        assert!(app.active_tab() == TabKind::Editor);
    }

    #[test]
    fn focused_input_owns_edit_shortcuts_and_board_typing_cannot_change_manuscript() {
        for shortcut in ["a", "c", "v", "x", "z"] {
            assert!(!App::relay_shortcut(shortcut, event::Status::Captured));
            assert!(App::relay_shortcut(shortcut, event::Status::Ignored));
        }
        assert!(App::relay_shortcut("s", event::Status::Captured));
        let (_dir, mut app, _, _) = project_app();
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Рукопись".into())));
        let before = app.editor.document().to_html();
        for tab in [TabKind::Board, TabKind::Map] {
            app.graph_view = tab == TabKind::Board;
            app.map_view = tab == TabKind::Map;
            app.on_key(Key::Named(Named::Backspace), Modifiers::empty(), None);
            app.on_key(Key::Character("я".into()), Modifiers::empty(), Some("я".into()));
            app.on_key(Key::Character("z".into()), Modifiers::CTRL, None);
            assert_eq!(app.editor.document().to_html(), before);
        }
    }

    #[test]
    fn reselecting_current_page_preserves_cursor_undo_and_pending_save() {
        let (_dir, mut app, first, _) = project_app();
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Новая строка".into())));
        let cursor = app.editor.cursor();
        let pending_save = app.editor_dirty_since;
        assert!(pending_save.is_some());

        let _ = app.update(Message::SelectTab(first));

        assert_eq!(app.editor.cursor(), cursor);
        assert_eq!(app.editor_dirty_since, pending_save);
        assert!(app.editor.undo());
        assert!(!app.editor.document().to_html().contains("Новая строка"));
    }

    #[test]
    fn selecting_another_page_flushes_the_previous_draft() {
        let (_dir, mut app, first, second) = project_app();
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Текст первой главы".into())));
        let _ = app.update(Message::SelectTab(second));

        let project = app.project.as_ref().unwrap();
        assert_eq!(project.page_id, second);
        assert!(project.db.get_page(first).unwrap().unwrap().content.contains("Текст первой главы"));
        assert!(!app.editor.document().to_html().contains("Текст первой главы"));
        assert!(app.editor_dirty_since.is_none());
    }

    #[test]
    fn duplicate_active_page_copies_pending_formatted_text_and_preserves_undo() {
        let (_dir, mut app, first, _) = project_app();
        let _ = app.update(Message::Tool(Tool::Bold));
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Новая строка".into())));
        let expected = app.editor.document().to_html();
        let cursor = app.editor.cursor();
        assert!(app.editor.document().plain_text().contains("Новая строка"));
        assert!(expected.contains("font-weight:700"), "{expected}");
        assert!(app.editor_dirty_since.is_some());
        assert!(!app.project.as_ref().unwrap().db.get_page(first).unwrap().unwrap().content.contains("Новая строка"));

        let _ = app.update(Message::CtxAction(CtxAction::Duplicate, first));

        let project = app.project.as_ref().unwrap();
        let copy = project.db.list_pages().unwrap().into_iter()
            .find(|page| page.title == "Глава 1 — копия").unwrap();
        assert_eq!(copy.content, expected);
        assert_eq!(project.db.get_page(first).unwrap().unwrap().content, expected);
        assert_eq!(project.page_id, first);
        assert_eq!(app.editor.cursor(), cursor);
        assert!(app.editor_dirty_since.is_none());
        let _ = app.update(Message::Tool(Tool::Undo));
        assert!(!app.editor.document().plain_text().contains("Новая строка"));
        let _ = app.update(Message::Tool(Tool::Redo));
        assert_eq!(app.editor.document().to_html(), expected);
    }

    #[test]
    fn duplicate_active_page_keeps_draft_with_no_copy_if_source_save_fails() {
        let (_dir, mut app, first, _) = project_app();
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Несохранённая глава".into())));
        let expected = app.editor.document().to_html();
        let pending_save = app.editor_dirty_since;
        assert!(pending_save.is_some());
        let db = &app.project.as_ref().unwrap().db;
        db.connection().execute_batch("CREATE TRIGGER reject_test_duplicate_save BEFORE UPDATE OF content ON pages
            BEGIN SELECT RAISE(ABORT, 'test write failure'); END;").unwrap();

        let _ = app.update(Message::CtxAction(CtxAction::Duplicate, first));

        let project = app.project.as_ref().unwrap();
        assert_eq!(project.db.list_pages().unwrap().len(), 2);
        assert_eq!(project.page_id, first);
        assert_eq!(app.editor.document().to_html(), expected);
        assert_eq!(app.editor_dirty_since, pending_save);
        assert!(app.status.starts_with("Ошибка сохранения:"));

        project.db.connection().execute_batch("DROP TRIGGER reject_test_duplicate_save;").unwrap();
        let _ = app.update(Message::CtxAction(CtxAction::Duplicate, first));
        let project = app.project.as_ref().unwrap();
        assert_eq!(project.db.list_pages().unwrap().len(), 3);
        assert_eq!(project.db.get_page(first).unwrap().unwrap().content, expected);
        assert!(app.editor_dirty_since.is_none());
    }

    #[test]
    fn duplicate_active_page_does_not_create_empty_row_if_copy_insert_fails() {
        let (_dir, mut app, first, _) = project_app();
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Текст главы".into())));
        let expected = app.editor.document().to_html();
        let db = &app.project.as_ref().unwrap().db;
        db.connection().execute_batch("CREATE TRIGGER reject_test_duplicate_insert BEFORE INSERT ON pages
            BEGIN SELECT RAISE(ABORT, 'test insert failure'); END;").unwrap();

        let _ = app.update(Message::CtxAction(CtxAction::Duplicate, first));

        let project = app.project.as_ref().unwrap();
        assert_eq!(project.db.list_pages().unwrap().len(), 2);
        assert_eq!(project.page_id, first);
        assert_eq!(project.db.get_page(first).unwrap().unwrap().content, expected);
        assert_eq!(app.editor.document().to_html(), expected);
        assert!(app.status.starts_with("Не удалось создать копию:"));
    }

    #[test]
    fn closing_main_window_keeps_the_draft_on_write_error_and_can_retry() {
        let (_dir, mut app, first, _) = project_app();
        let id = app.main_window_id.unwrap();
        let db = &app.project.as_ref().unwrap().db;
        let db_path = db.path().to_path_buf();
        db.connection().execute_batch("CREATE TRIGGER reject_test_save BEFORE UPDATE OF content ON pages
            BEGIN SELECT RAISE(ABORT, 'test write failure'); END;").unwrap();
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Несохранённый финал".into())));

        let _ = app.update(Message::WindowCloseRequested(id));

        assert!(app.status.starts_with("Окно не закрыто: Ошибка сохранения:"));
        assert!(app.editor_dirty_since.is_some());
        assert!(app.editor.document().to_html().contains("Несохранённый финал"));

        app.project.as_ref().unwrap().db.connection()
            .execute_batch("DROP TRIGGER reject_test_save;").unwrap();
        let _ = app.update(Message::WindowCloseRequested(id));

        assert!(app.editor_dirty_since.is_none());
        let reopened = ProjectDatabase::open(&db_path).unwrap();
        assert!(reopened.get_page(first).unwrap().unwrap().content.contains("Несохранённый финал"));
    }
}

#[cfg(test)]
mod map_connection_tooltip_tests {
    use super::{is_valid_map_hex_color, map_connection_hover_label};
    use std::collections::HashMap;

    #[test]
    fn map_marker_color_accepts_full_hex() {
        assert!(is_valid_map_hex_color("#4C91C7"));
        assert!(is_valid_map_hex_color("#abcdef"));
    }

    #[test]
    fn map_marker_color_rejects_incomplete_or_invalid_values() {
        for value in ["", "4C91C7", "#123", "#GG91C7", "#12345678", " #123456 "] {
            assert!(!is_valid_map_hex_color(value), "accepted {value:?}");
        }
    }

    #[test]
    fn map_marker_color_is_case_insensitive() {
        assert!(is_valid_map_hex_color("#aBcDeF"));
    }

    #[test]
    fn connection_tooltip_shows_custom_color() {
        let names = HashMap::new();
        assert_eq!(map_connection_hover_label("Мост", Some("#ABCDEF"), None, &names), "Мост · #ABCDEF");
    }

    #[test]
    fn connection_tooltip_falls_back_for_invalid_color() {
        let names = HashMap::new();
        assert_eq!(map_connection_hover_label("Мост", Some("red"), None, &names), "Мост · #4C91C7");
    }

    #[test]
    fn linked_connection_tooltip_uses_world_object_name() {
        let names = HashMap::from([(42, "Старая башня".to_string())]);
        assert_eq!(map_connection_hover_label("Дорога", Some("#4C91C7"), Some(42), &names), "Дорога · #4C91C7 · Объект Мира: Старая башня");
    }

    #[test]
    fn missing_linked_object_has_explicit_fallback() {
        let names = HashMap::new();
        assert_eq!(map_connection_hover_label("Связь", Some("#4C91C7"), Some(404), &names), "Связь · #4C91C7 · Объект Мира: объект не найден");
    }

    #[test]
    fn unlinked_connection_tooltip_keeps_original_label() {
        let names = HashMap::new();
        assert_eq!(map_connection_hover_label("Переход", None, None, &names), "Переход · #4C91C7");
    }
}

#[cfg(test)]
mod map_marker_browser_tests {
    use super::{map_marker_display_color, map_marker_kind_label, map_marker_matches_query};
    use writer_world_core::map_model::MapMarker;

    fn marker(kind: &str, color: &str, image_path: &str) -> MapMarker {
        MapMarker { id: "m1".into(), title: "Северная башня".into(), kind: kind.into(), color: color.into(), image_path: image_path.into(), x: 0.0, y: 0.0 }
    }

    #[test]
    fn marker_browser_search_matches_title_and_localized_kind() {
        let item = marker("organization", "", "");
        assert!(map_marker_matches_query(&item, "СЕВЕРНАЯ"));
        assert!(map_marker_matches_query(&item, "организация"));
        assert!(map_marker_matches_query(&item, "organization"));
        assert!(!map_marker_matches_query(&item, "персонаж"));
    }

    #[test]
    fn marker_browser_shows_localized_kind_names() {
        assert_eq!(map_marker_kind_label("character"), "Персонаж");
        assert_eq!(map_marker_kind_label("event"), "Событие");
        assert_eq!(map_marker_kind_label("item"), "Предмет");
        assert_eq!(map_marker_kind_label("organization"), "Организация");
        assert_eq!(map_marker_kind_label("location"), "Место");
    }

    #[test]
    fn marker_browser_uses_custom_marker_color_when_present() {
        let custom = marker("event", "#123456", "image.png");
        let default = marker("event", "", "");
        assert_eq!(map_marker_display_color(&custom), super::parse_color("#123456"));
        assert_eq!(map_marker_display_color(&default), super::parse_color("#D98A4E"));
    }
}

#[cfg(test)]
mod map_marker_editor_feedback_tests {
    use super::{map_marker_image_label, map_marker_kind_is_selected};
    use writer_world_core::map_model::MapMarker;

    fn marker(kind: &str, image_path: &str) -> MapMarker {
        MapMarker { id: "m1".into(), title: "Тест".into(), kind: kind.into(), color: String::new(), image_path: image_path.into(), x: 0.0, y: 0.0 }
    }

    #[test]
    fn marker_editor_reports_missing_image() {
        assert_eq!(map_marker_image_label(&marker("location", "")), "Без изображения");
    }

    #[test]
    fn marker_editor_reports_only_image_filename() {
        assert_eq!(map_marker_image_label(&marker("location", "assets/map/fortress.webp")), "Изображение: fortress.webp");
    }

    #[test]
    fn marker_editor_handles_paths_without_filename() {
        assert_eq!(map_marker_image_label(&marker("location", "///")), "Изображение: Изображение");
    }

    #[test]
    fn marker_kind_selection_matches_current_kind() {
        let item = marker("event", "");
        assert!(map_marker_kind_is_selected(&item, "event"));
        assert!(!map_marker_kind_is_selected(&item, "location"));
    }
}

#[cfg(test)]
mod map_cluster_tests {
    use super::*;
    use writer_world_core::map_model::{MapData, MapMarker};

    fn marker(id: &str, x: f64, y: f64) -> MapMarker {
        MapMarker {
            id: id.to_string(), title: id.to_string(), kind: "location".to_string(),
            color: String::new(), image_path: String::new(), x, y,
        }
    }

    #[test]
    fn clustered_canvas_only_picks_rendered_targets() {
        let map = MapData {
            markers: vec![
                marker("a", 100.0, 100.0), marker("b", 150.0, 100.0),
                marker("c", 200.0, 100.0), marker("visible", 300.0, 100.0),
            ],
            ..MapData::default()
        };
        let canvas = MapCanvas {
            map: &map,
            selected: None,
            multi: &HashSet::new(),
            zoom: 1.0,
            offset: (17.0, 23.0),
            show_labels: false,
            name_preview: None,
            placing: false,
            linking: false,
            link_from: None,
            selected_route: None,
            viewport: &std::cell::Cell::new(None),
            drawing_mode: false,
            drawing_preview: &[],
            image_handles: &HashMap::new(),
            world_object_names: &HashMap::new(),
        };
        let bounds = Rectangle { x: 30., y: 40., width: 500., height: 300. };
        let cursor = |x: f32| mouse::Cursor::Available(Point::new(x + 47., 163.));
        let click = |canvas: &MapCanvas<'_>, state: &mut MapCanvasState, button, x| {
            canvas::Program::update(
                canvas, state, canvas::Event::Mouse(mouse::Event::ButtonPressed(button)), bounds, cursor(x),
            )
        };

        // Three chained markers draw one badge centered on b; a and c are
        // outside the badge's hit circle and do not have their own targets.
        let mut state = MapCanvasState::default();
        for x in [100., 200.] {
            assert_eq!(canvas::Program::mouse_interaction(&canvas, &state, bounds, cursor(x)), mouse::Interaction::Grab);
            assert!(matches!(click(&canvas, &mut state, mouse::Button::Right, x),
                (event::Status::Captured, Some(Message::MapContextAt {
                    menu: CtxMenu::MapEmpty { x: model_x, y: model_y }, ..
                })) if model_x == f64::from(x) && model_y == 100.));
            for _ in 0..2 {
                assert!(matches!(click(&canvas, &mut state, mouse::Button::Left, x),
                    (event::Status::Captured, None)));
                assert!(state.pan_active);
                let _ = canvas::Program::update(&canvas, &mut state,
                    canvas::Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)), bounds, cursor(x));
            }
        }

        assert_eq!(canvas::Program::mouse_interaction(&canvas, &state, bounds, cursor(150.)), mouse::Interaction::Pointer);
        assert!(matches!(click(&canvas, &mut state, mouse::Button::Left, 150.),
            (event::Status::Captured, Some(Message::MapClusterPress { ids })) if ids == ["a", "b", "c"]));
        assert!(matches!(click(&canvas, &mut state, mouse::Button::Right, 150.),
            (event::Status::Captured, Some(Message::MapContextAt {
                menu: CtxMenu::MapCluster(ids), ..
            })) if ids == ["a", "b", "c"]));
        assert!(matches!(click(&canvas, &mut state, mouse::Button::Left, 300.),
            (event::Status::Captured, Some(Message::MapPress { id, .. })) if id == "visible"));

        // Linking intentionally reveals individual markers again.
        let linking = MapCanvas { linking: true, ..canvas };
        assert!(matches!(click(&linking, &mut state, mouse::Button::Left, 100.),
            (event::Status::Captured, Some(Message::MapPress { id, .. })) if id == "a"));
    }

    #[test]
    fn nearby_map_markers_are_grouped_without_merging_records() {
        let map = MapData {
            markers: vec![marker("a", 100.0, 100.0), marker("b", 120.0, 100.0), marker("c", 500.0, 500.0)],
            ..MapData::default()
        };
        let groups = map_cluster_groups(&map, 1.0, None);
        assert_eq!(groups, vec![vec![0, 1]]);
        assert_eq!(map.markers.len(), 3);
    }

    #[test]
    fn selected_marker_is_revealed_and_removed_from_cluster() {
        let map = MapData {
            markers: vec![marker("a", 100.0, 100.0), marker("b", 120.0, 100.0)],
            ..MapData::default()
        };
        assert_eq!(map_cluster_groups(&map, 1.0, Some("a")), Vec::<Vec<usize>>::new());
    }
}


#[cfg(test)]
#[cfg(test)]
mod board_world_link_tests {
    use super::{preserve_board_local_fields, world_category_card_type};
    use serde_json::json;

    #[test]
    fn built_in_world_categories_map_to_python_board_card_types() {
        assert_eq!(world_category_card_type("Персонажи"), "character");
        assert_eq!(world_category_card_type("Локации"), "location");
        assert_eq!(world_category_card_type("События"), "event");
        assert_eq!(world_category_card_type("Предметы"), "item");
        assert_eq!(world_category_card_type("Организации"), "organization");
        assert_eq!(world_category_card_type("Крафты"), "craft");
    }

    #[test]
    fn custom_world_categories_fall_back_to_note_cards() {
        assert_eq!(world_category_card_type("Моя категория"), "note");
    }

    #[test]
    fn linked_refresh_preserves_arbitrary_board_prefixed_fields() {
        let mut source = json!({"appearance": "Высокий", "board_note": ""});
        let card = json!({"board_note": "Локальная заметка", "board_custom_color": "#123456", "board_custom_data": {"pinned": true}});
        preserve_board_local_fields(&mut source, &card);
        assert_eq!(source["board_note"], "Локальная заметка");
        assert_eq!(source["board_custom_color"], "#123456");
        assert_eq!(source["board_custom_data"]["pinned"], true);
        assert_eq!(source["appearance"], "Высокий");
    }

    #[test]
    fn linked_refresh_keeps_legacy_local_note_keys() {
        let mut source = json!({"description": "Из объекта"});
        let card = json!({"board_caption": "Подпись", "local_notes": ["заметка"]});
        preserve_board_local_fields(&mut source, &card);
        assert_eq!(source["board_caption"], "Подпись");
        assert_eq!(source["local_notes"][0], "заметка");
    }

    #[test]
    fn linked_refresh_does_not_copy_unreserved_card_fields() {
        let mut source = json!({"appearance": "Новая"});
        let card = json!({"appearance": "Старая", "custom": "не локальное поле"});
        preserve_board_local_fields(&mut source, &card);
        assert_eq!(source["appearance"], "Новая");
        assert!(source.get("custom").is_none());
    }

    #[test]
    fn local_field_values_keep_their_json_types() {
        let mut source = json!({});
        let card = json!({"board_count": 4, "board_flags": [true, false], "board_meta": {"x": 1}});
        preserve_board_local_fields(&mut source, &card);
        assert_eq!(source["board_count"].as_i64(), Some(4));
        assert_eq!(source["board_flags"][0], true);
        assert_eq!(source["board_meta"]["x"], 1);
    }

    #[test]
    fn invalid_source_or_card_shapes_are_ignored_safely() {
        let mut source = json!({"appearance": "Новая"});
        preserve_board_local_fields(&mut source, &json!(["board_note"]));
        preserve_board_local_fields(&mut json!(null), &json!({"board_note": "x"}));
        assert_eq!(source["appearance"], "Новая");
    }

    #[test]
    fn empty_local_values_are_preserved_as_intentional_clears() {
        let mut source = json!({"board_note": "Значение источника"});
        preserve_board_local_fields(&mut source, &json!({"board_note": ""}));
        assert_eq!(source["board_note"], "");
    }

    #[test]
    fn null_local_values_are_preserved_without_string_coercion() {
        let mut source = json!({});
        preserve_board_local_fields(&mut source, &json!({"board_custom": null}));
        assert!(source["board_custom"].is_null());
    }

    #[test]
    fn source_fields_not_present_on_card_remain_untouched() {
        let mut source = json!({"motivation": "Спасти город", "relationships": [1, 2]});
        preserve_board_local_fields(&mut source, &json!({"board_note": "План"}));
        assert_eq!(source["motivation"], "Спасти город");
        assert_eq!(source["relationships"][1], 2);
    }
}

#[cfg(test)]
#[cfg(test)]
mod map_pan_tests {
    use super::map_pan_offset;
    #[test] fn pan_adds_screen_delta() { assert_eq!(map_pan_offset((12.0, -4.0), (8.0, 6.0)), (20.0, 2.0)); }
    #[test] fn reverse_pan_restores_offset() { assert_eq!(map_pan_offset((20.0, 2.0), (-8.0, -6.0)), (12.0, -4.0)); }
    #[test] fn zero_pan_is_identity() { assert_eq!(map_pan_offset((12.5, 33.25), (0.0, 0.0)), (12.5, 33.25)); }
}

#[cfg(test)]
#[cfg(test)]
mod map_zoom_tests {
    use super::{clamp_map_zoom, map_cluster_zoom_factor, map_zoom_at};

    #[test]
    fn zoom_at_cursor_keeps_the_map_point_under_pointer_stationary() {
        let (zoom, offset) = map_zoom_at(1.0, (10.0, 20.0), (110.0, 120.0), 2.0);
        assert_eq!(zoom, 2.0);
        assert_eq!((110.0 - offset.0) / zoom, 100.0);
        assert_eq!((120.0 - offset.1) / zoom, 100.0);
    }

    #[test]
    fn map_zoom_is_clamped_to_python_view_limits() {
        assert_eq!(clamp_map_zoom(0.01), 0.3);
        assert_eq!(clamp_map_zoom(9.0), 3.0);
    }

    #[test]
    fn cluster_zoom_factor_increases_when_members_are_close() {
        assert!(map_cluster_zoom_factor(10.0) > map_cluster_zoom_factor(40.0));
        assert_eq!(map_cluster_zoom_factor(0.0), 1.6);
    }
}

#[cfg(test)]
#[cfg(test)]
mod pane_detach_layout_tests {
    use super::{detached_group_active, detached_window_key, detached_position_for_key, detached_size_for_key, detached_window_position, detached_window_size, pane_layout_from_json, pane_layout_from_json_subset, pane_layout_without, PaneKind};
    use crate::settings::Settings;
    use serde_json::json;
    use std::collections::HashSet;

    fn full_layout() -> serde_json::Value {
        json!({
            "split": "vertical", "ratio": 0.22,
            "a": { "pane": "pages" },
            "b": {
                "split": "vertical", "ratio": 0.70,
                "a": { "pane": "editor" },
                "b": { "pane": "world" }
            }
        })
    }

    #[test]
    fn detached_panel_is_removed_from_main_layout_without_losing_other_panes() {
        let mut detached = HashSet::new();
        detached.insert(PaneKind::Pages);
        let reduced = pane_layout_without(&full_layout(), &detached).unwrap();
        assert!(pane_layout_from_json_subset(&reduced).is_some());
        assert!(pane_layout_from_json(&reduced).is_none());
    }

    #[test]
    fn two_detached_side_panels_leave_a_valid_single_editor_layout() {
        let mut detached = HashSet::new();
        detached.insert(PaneKind::Pages);
        detached.insert(PaneKind::World);
        let reduced = pane_layout_without(&full_layout(), &detached).unwrap();
        assert_eq!(reduced, json!({ "pane": "editor" }));
        assert!(pane_layout_from_json_subset(&reduced).is_some());
    }

    #[test]
    fn complete_layout_still_requires_each_panel_once() {
        assert!(pane_layout_from_json(&full_layout()).is_some());
        assert!(pane_layout_from_json(&json!({ "pane": "editor" })).is_none());
    }

    #[test]
    fn detached_group_active_tab_defaults_to_pages_and_restores_world() {
        let mut settings = Settings::default();
        assert_eq!(detached_group_active(&settings), PaneKind::Pages);
        settings.detached_group_active = "world".to_string();
        assert_eq!(detached_group_active(&settings), PaneKind::World);
        settings.detached_group_active = "unknown".to_string();
        assert_eq!(detached_group_active(&settings), PaneKind::Pages);
    }

    #[test]
    fn detached_window_size_uses_defaults_and_clamps_saved_values() {
        let mut settings = Settings::default();
        assert_eq!(detached_window_size(&settings, PaneKind::Pages), (460.0, 720.0));
        settings.detached_sizes = json!({ "pages": [180.0, 5000.0] });
        assert_eq!(detached_window_size(&settings, PaneKind::Pages), (320.0, 1200.0));
        assert_eq!(detached_window_size(&settings, PaneKind::World), (460.0, 720.0));
    }


    #[test]
    fn grouped_window_has_its_own_geometry_key() {
        assert_eq!(detached_window_key(&[PaneKind::Pages, PaneKind::World]), Some("pages_world_group"));
        assert_eq!(detached_window_key(&[PaneKind::Pages]), Some("pages"));
        assert_eq!(detached_window_key(&[PaneKind::World]), Some("world"));
    }

    #[test]
    fn grouped_window_geometry_is_saved_independently_from_pages() {
        let mut settings = Settings::default();
        settings.detached_sizes = json!({ "pages": [420.0, 680.0], "pages_world_group": [900.0, 760.0] });
        settings.detached_positions = json!({ "pages": [50.0, 60.0], "pages_world_group": [300.0, 140.0] });
        assert_eq!(detached_size_for_key(&settings, "pages_world_group"), (900.0, 760.0));
        assert_eq!(detached_position_for_key(&settings, "pages_world_group"), (300.0, 140.0));
        assert_eq!(detached_size_for_key(&settings, "pages"), (420.0, 680.0));
    }


    #[test]
    fn grouped_window_geometry_migrates_previous_pages_anchor_values() {
        let mut settings = Settings::default();
        settings.detached_sizes = json!({ "pages": [840.0, 700.0] });
        settings.detached_positions = json!({ "pages": [240.0, 90.0] });
        assert_eq!(detached_size_for_key(&settings, "pages_world_group"), (840.0, 700.0));
        assert_eq!(detached_position_for_key(&settings, "pages_world_group"), (240.0, 90.0));
    }

    #[test]
    fn detached_window_position_uses_per_panel_defaults_and_clamps_saved_values() {
        let mut settings = Settings::default();
        assert_eq!(detached_window_position(&settings, PaneKind::Pages), (80.0, 80.0));
        assert_eq!(detached_window_position(&settings, PaneKind::World), (620.0, 80.0));
        settings.detached_positions = json!({ "pages": [-20000.0, 120.0], "world": [900.0, 640.0] });
        assert_eq!(detached_window_position(&settings, PaneKind::Pages), (-10000.0, 120.0));
        assert_eq!(detached_window_position(&settings, PaneKind::World), (900.0, 640.0));
    }
}


#[cfg(test)]
#[cfg(test)]
mod world_extra_json_tests {
    use super::*;

    #[test]
    fn empty_extra_json_becomes_empty_object() {
        assert_eq!(normalize_world_extra_json("  ").unwrap(), "{}");
    }

    #[test]
    fn valid_object_is_compacted_without_losing_unicode() {
        assert_eq!(normalize_world_extra_json("{ \"role\": \"Герой\" } ").unwrap(), "{\"role\":\"Герой\"}");
    }

    #[test]
    fn nested_values_and_arrays_are_preserved() {
        let normalized = normalize_world_extra_json(r#"{"traits":["смелость","честность"],"meta":{"level":3}}"#).unwrap();
        let value: Value = serde_json::from_str(&normalized).unwrap();
        assert_eq!(value["traits"][1], "честность");
        assert_eq!(value["meta"]["level"], 3);
    }

    #[test]
    fn arrays_and_scalars_are_rejected() {
        assert!(normalize_world_extra_json("[1,2]").is_err());
        assert!(normalize_world_extra_json("true").is_err());
        assert!(normalize_world_extra_json("null").is_err());
    }

    #[test]
    fn malformed_json_returns_readable_error() {
        assert!(normalize_world_extra_json("{broken").unwrap_err().contains("Некорректный JSON"));
    }

    #[test]
    fn typed_schema_matches_supported_world_categories() {
        assert!(world_typed_field_schema("Персонажи").iter().any(|(key, _)| *key == "motivation"));
        assert!(world_typed_field_schema("Локации").iter().any(|(key, _)| *key == "architecture"));
        assert!(world_typed_field_schema("Организации").iter().any(|(key, _)| *key == "territory"));
        assert!(world_typed_field_schema("Неизвестная категория").is_empty());
    }

    #[test]
    fn typed_field_updates_preserve_other_and_nested_keys() {
        let updated = update_world_extra_field(r#"{"role":"Герой","meta":{"level":2}}"#, "motivation", "Найти сестру").unwrap();
        let value: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(value["role"], "Герой");
        assert_eq!(value["meta"]["level"], 2);
        assert_eq!(value["motivation"], "Найти сестру");
    }

    #[test]
    fn clearing_typed_field_removes_only_that_key() {
        let updated = update_world_extra_field(r#"{"appearance":"Высокий","personality":"Спокойный"}"#, "appearance", " ").unwrap();
        let value: Value = serde_json::from_str(&updated).unwrap();
        assert!(value.get("appearance").is_none());
        assert_eq!(value["personality"], "Спокойный");
    }

    #[test]
    fn typed_update_preserves_existing_array_type() {
        let updated = update_world_extra_field(r#"{"participants":["А","Б"]}"#, "participants", r#"["В","Г"]"#).unwrap();
        let value: Value = serde_json::from_str(&updated).unwrap();
        assert!(value["participants"].is_array());
        assert_eq!(value["participants"][0], "В");
    }

    #[test]
    fn typed_update_preserves_existing_object_type() {
        let updated = update_world_extra_field(r#"{"metadata":{"rank":1}}"#, "metadata", r#"{"rank":2}"#).unwrap();
        let value: Value = serde_json::from_str(&updated).unwrap();
        assert!(value["metadata"].is_object());
        assert_eq!(value["metadata"]["rank"], 2);
    }

    #[test]
    fn typed_update_preserves_existing_number_type() {
        let updated = update_world_extra_field(r#"{"age":21}"#, "age", "22").unwrap();
        let value: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(value["age"].as_i64(), Some(22));
    }

    #[test]
    fn typed_update_preserves_existing_boolean_type() {
        let updated = update_world_extra_field(r#"{"alive":true}"#, "alive", "false").unwrap();
        let value: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(value["alive"].as_bool(), Some(false));
    }

    #[test]
    fn structured_field_rejects_malformed_json() {
        let result = update_world_extra_field(r#"{"participants":["А"]}"#, "participants", "А, Б");
        assert!(result.unwrap_err().contains("корректный JSON"));
    }

    #[test]
    fn structured_field_rejects_wrong_json_type() {
        let result = update_world_extra_field(r#"{"participants":["А"]}"#, "participants", r#"{"name":"Б"}"#);
        assert!(result.unwrap_err().contains("Тип значения не совпадает"));
    }

    #[test]
    fn new_typed_field_defaults_to_text() {
        let updated = update_world_extra_field("{}", "motivation", "Найти дом").unwrap();
        let value: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(value["motivation"].as_str(), Some("Найти дом"));
    }

    #[test]
    fn editing_text_that_looks_like_json_keeps_text_type() {
        let updated = update_world_extra_field(r#"{"note":"old"}"#, "note", "[1,2]").unwrap();
        let value: Value = serde_json::from_str(&updated).unwrap();
        assert_eq!(value["note"].as_str(), Some("[1,2]"));
    }

    #[test]
    fn graph_screen_to_model_accounts_for_zoom_and_pan() {
        let model = graph_screen_to_model(Point::new(250.0, 170.0), 2.0, (50.0, 30.0));
        assert_eq!(model, Point::new(100.0, 70.0));
    }

    #[test]
    fn graph_model_and_screen_coordinates_round_trip() {
        let model = Point::new(-120.0, 345.5);
        let screen = graph_model_to_screen(model, 1.5, (80.0, -25.0));
        let restored = graph_screen_to_model(screen, 1.5, (80.0, -25.0));
        assert!((restored.x - model.x).abs() < 0.001);
        assert!((restored.y - model.y).abs() < 0.001);
    }

    #[test]
    fn graph_coordinate_conversion_guards_invalid_zoom_range() {
        let model = graph_screen_to_model(Point::new(10.0, 20.0), 0.0, (0.0, 0.0));
        assert_eq!(model, Point::new(1000.0, 2000.0));
    }

    #[test]
    fn graph_zoom_keeps_anchor_point_stationary() {
        let anchor = Point::new(420.0, 275.0);
        let offset = (65.0, -30.0);
        let before = graph_screen_to_model(anchor, 1.0, offset);
        let (zoom, next_offset) = graph_zoom_at(1.0, offset, anchor, 1.5);
        let after = graph_screen_to_model(anchor, zoom, next_offset);
        assert!((before.x - after.x).abs() < 0.001);
        assert!((before.y - after.y).abs() < 0.001);
        assert_eq!(zoom, 1.5);
    }

    #[test]
    fn graph_zoom_respects_minimum_and_maximum_scale() {
        let anchor = Point::new(100.0, 80.0);
        assert_eq!(graph_zoom_at(1.0, (0.0, 0.0), anchor, 0.001).0, 0.3);
        assert_eq!(graph_zoom_at(2.9, (0.0, 0.0), anchor, 5.0).0, 3.0);
    }

    #[test]
    fn graph_grid_origin_stays_inside_one_grid_cell() {
        for offset in [-10000.0, -65.0, 0.0, 31.0, 10000.0] {
            let origin = graph_grid_origin(offset, 32.0);
            let screen_origin = origin + offset;
            assert!(screen_origin >= -0.001 && screen_origin < 32.001);
        }
    }

    #[test]
    fn graph_grid_origin_handles_invalid_step_and_offset() {
        assert_eq!(graph_grid_origin(10.0, 0.0), 0.0);
        assert_eq!(graph_grid_origin(f32::NAN, 32.0), 0.0);
    }

    #[test]
    fn graph_anchor_names_are_normalized_and_unknown_values_fall_back_right() {
        assert_eq!(normalize_graph_anchor("TOP"), "top");
        assert_eq!(normalize_graph_anchor("низ"), "bottom");
        assert_eq!(normalize_graph_anchor("unexpected"), "right");
    }

    #[test]
    fn graph_anchor_point_uses_requested_card_edge() {
        let card = BoardCard { id: 1, board_id: 1, card_type: "scene".into(), title: "A".into(), content: String::new(), x: 10.0, y: 20.0, width: 400.0, height: 300.0, color: String::new(), linked_object_type: String::new(), linked_object_id: None, extra_json: "{}".into() };
        assert_eq!(graph_anchor_point(&card, "top"), Point::new(210.0, 20.0));
        assert_eq!(graph_anchor_point(&card, "bottom"), Point::new(210.0, 320.0));
        assert_eq!(graph_anchor_point(&card, "left"), Point::new(10.0, 170.0));
        assert_eq!(graph_anchor_point(&card, "right"), Point::new(410.0, 170.0));
    }

    #[test]
    fn perfectly_aligned_board_edges_have_filled_geometry_on_both_axes() {
        let p = Point::new;
        let h = flat_board_edge(p(50.,40.),p(85.,40.),p(100.,40.),p(130.,40.),2.).unwrap();
        assert_eq!(h, Rectangle::new(p(50.,39.),Size::new(80.,2.)));
        let v = flat_board_edge(p(50.,140.),p(50.,100.),p(50.,60.),p(50.,20.),2.).unwrap();
        assert_eq!(v, Rectangle::new(p(49.,20.),Size::new(2.,120.)));
        let overshooting = flat_board_edge(p(50.,40.),p(160.,40.),p(160.,40.),p(90.,40.),2.).unwrap();
        assert!(overshooting.x + overshooting.width > 130.);
        assert!(flat_board_edge(p(50.,40.),p(85.,40.),p(100.,60.),p(130.,60.),2.).is_none());
    }

    #[test]
    fn graph_anchor_curve_control_points_leave_source_and_target_edges() {
        let from = Point::new(100.0, 100.0);
        let to = Point::new(300.0, 300.0);
        let (c1, c2) = edge_curve_for_anchors(from, to, "bottom", "top", 40.0);
        assert!(c1.y > from.y);
        assert!(c2.y < to.y);
    }

    #[test]
    fn graph_anchor_curve_supports_horizontal_and_vertical_pairs() {
        let from = Point::new(0.0, 0.0);
        let to = Point::new(100.0, 100.0);
        let (right, left) = edge_curve_for_anchors(from, to, "right", "left", 40.0);
        let (top, bottom) = edge_curve_for_anchors(from, to, "top", "bottom", 40.0);
        assert!(right.x > from.x && left.x < to.x);
        assert!(top.y < from.y && bottom.y > to.y);
    }

    #[test]
    fn graph_anchor_toward_point_selects_nearest_card_side() {
        let card = BoardCard { x: 10.0, y: 20.0, width: 200.0, height: 100.0, ..Default::default() };
        assert_eq!(graph_anchor_toward_point(&card, Point::new(300.0, 70.0)), "right");
        assert_eq!(graph_anchor_toward_point(&card, Point::new(-20.0, 70.0)), "left");
        assert_eq!(graph_anchor_toward_point(&card, Point::new(110.0, 200.0)), "bottom");
        assert_eq!(graph_anchor_toward_point(&card, Point::new(110.0, -20.0)), "top");
    }

    #[test]
    fn graph_anchor_pair_chooses_horizontal_or_vertical_sides() {
        let source = BoardCard { x: 0.0, y: 0.0, width: 200.0, height: 100.0, ..Default::default() };
        let right = BoardCard { x: 400.0, y: 20.0, width: 200.0, height: 100.0, ..Default::default() };
        let below = BoardCard { x: 20.0, y: 300.0, width: 200.0, height: 100.0, ..Default::default() };
        assert_eq!(graph_anchor_pair(&source, &right), ("right", "left"));
        assert_eq!(graph_anchor_pair(&source, &below), ("bottom", "top"));
    }

    #[test]
    fn opposite_graph_anchor_is_symmetric() {
        for (anchor, opposite) in [("top", "bottom"), ("bottom", "top"), ("left", "right"), ("right", "left")] {
            assert_eq!(opposite_graph_anchor(anchor), opposite);
            assert_eq!(opposite_graph_anchor(opposite), anchor);
        }
    }
}


#[cfg(test)]
#[cfg(test)]
mod tool_hint_coverage_tests {
    use super::{tool_hint, Tool};

    #[test]
    fn every_tool_has_a_non_empty_accessible_hint() {
        let tools = [
            Tool::Undo, Tool::Redo, Tool::Bold, Tool::Italic, Tool::Underline,
            Tool::Bullet, Tool::Numbered, Tool::AlignLeft, Tool::AlignCenter,
            Tool::AlignRight, Tool::Quote, Tool::Bigger, Tool::Smaller,
            Tool::PageBreak, Tool::Table, Tool::Image, Tool::New, Tool::Open,
            Tool::Save, Tool::Graph, Tool::AddNode, Tool::BoardSelect, Tool::Link,
            Tool::DeleteNode, Tool::MapView, Tool::AddMarker, Tool::MapSelect,
            Tool::DeleteMarker, Tool::MapLink, Tool::NewPage, Tool::Editor, Tool::About,
            Tool::TableAddRow, Tool::TableAddCol, Tool::TableDelRow, Tool::TableDelCol,
            Tool::ToggleTheme, Tool::CloseProject, Tool::Quit, Tool::SetLight, Tool::SetDark,
            Tool::TogglePages, Tool::ToggleWorldPanel, Tool::Diagnostics, Tool::Shortcuts,
            Tool::InsertLink, Tool::LinkInsertNow, Tool::FlowValidate, Tool::FlowLayout,
            Tool::ChoiceBranches, Tool::BoardZoomIn, Tool::BoardZoomOut, Tool::BoardZoomReset,
            Tool::MapZoomIn, Tool::MapZoomOut, Tool::MapZoomReset, Tool::MapDraw,
            Tool::MapUndoDrawing, Tool::MapClearDrawings,
        ];
        for tool in tools {
            assert!(!tool_hint(tool).trim().is_empty(), "missing hint for {tool:?}");
        }
    }

    #[test]
    fn tool_hints_do_not_contain_placeholder_text() {
        let hints = [tool_hint(Tool::MapUndoDrawing), tool_hint(Tool::MapClearDrawings),
            tool_hint(Tool::TableAddRow), tool_hint(Tool::CloseProject)];
        assert!(hints.iter().all(|hint| !hint.contains("TODO") && !hint.contains("???")));
    }
}

#[cfg(test)]
mod qa_delayed_map_picker {
    use super::*;

    fn fixture(path: &std::path::Path, label: &str) {
        let db = ProjectDatabase::open(path).unwrap();
        db.create_page("Text", PageKind::Page, None).unwrap();
        let mut map = MapData::default();
        map.add_marker(label, "location", 0., 0.);
        map.add_marker("Other", "location", 20., 20.);
        db.set_project_setting(writer_world_core::map_model::SETTING_KEY, &map.to_value()).unwrap();
        db.close().unwrap();
    }

    fn background(app: &App) -> MapData {
        let db = &app.project.as_ref().unwrap().db;
        MapData::from_value(db.get_project_setting(writer_world_core::map_model::SETTING_KEY).unwrap())
    }

    fn image_in(dir: &std::path::Path) -> PathBuf {
        let img = dir.join("bg.png");
        image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 255])).save(&img).unwrap();
        img
    }

    #[test]
    fn delayed_background_picker_does_not_replace_other_projects_map() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("A.nw");
        let b = d.path().join("B.nw");
        fixture(&a, "Only A");
        fixture(&b, "Only B");

        let (mut app, _) = App::new();
        app.open_path(a);
        app.load_map();
        assert_eq!(app.map.markers[0].title, "Only A");
        let retry = Message::MapChooseBackground;
        let id = app.begin_image_pick(&retry).unwrap();
        let delayed = Message::ImagePicked(id, Box::new(retry), Some(image_in(d.path())));
        app.open_path(b);
        assert_eq!(background(&app).markers[0].title, "Only B");
        let _ = app.update(delayed);
        let after = background(&app);
        assert_eq!(after.markers[0].title, "Only B");
        assert!(after.background_asset.is_empty());
    }

    #[test]
    fn older_picker_cannot_consume_a_new_request_for_the_same_map() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("A.nw");
        fixture(&a, "Only A");
        let (mut app, _) = App::new();
        app.open_path(a);
        app.load_map();
        let retry = Message::MapChooseBackground;
        let old = app.begin_image_pick(&retry).unwrap();
        let latest = app.begin_image_pick(&retry).unwrap();
        let img = image_in(d.path());
        let _ = app.update(Message::ImagePicked(old, Box::new(retry.clone()), Some(img.clone())));
        assert!(background(&app).background_asset.is_empty());
        assert_eq!(app.pending_image_pick.as_ref().unwrap().0, latest);
        let _ = app.update(Message::ImagePicked(latest, Box::new(retry), Some(img)));
        assert!(!background(&app).background_asset.is_empty());
        assert!(app.pending_image_pick.is_none());
    }

    #[test]
    fn marker_picker_is_cancelled_when_selected_marker_changes() {
        let d = tempfile::tempdir().unwrap();
        let a = d.path().join("A.nw");
        fixture(&a, "Only A");
        let (mut app, _) = App::new();
        app.open_path(a);
        app.load_map();
        app.map_selected = Some(app.map.markers[0].id.clone());
        let retry = Message::MapChooseMarkerImage;
        let id = app.begin_image_pick(&retry).unwrap();
        app.map_selected = Some(app.map.markers[1].id.clone());
        let _ = app.update(Message::ImagePicked(id, Box::new(retry), Some(image_in(d.path()))));
        assert!(background(&app).markers.iter().all(|marker| marker.image_path.is_empty()));
        assert!(app.pending_image_pick.is_none());
    }
}

#[cfg(test)]
static PAGE_ZOOM_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod page_viewport_tests {
    use super::*;
    use iced::advanced::{graphics::geometry::Renderer as _, layout, renderer, widget::Tree, Renderer as _, Widget};
    use writer_world_core::editor::Position;

    fn software_renderer() -> Renderer {
        Renderer::Secondary(iced_tiny_skia::Renderer::new(iced::Font::DEFAULT, iced::Pixels(12.0)))
    }

    fn canvas_for<'a>(doc: &'a Document, layout: &'a DocumentLayout, images: &'a HashMap<String, ImageHandle>, selection: Option<(Position,Position)>, caret: Option<CaretRect>) -> PageCanvas<'a> {
        PageCanvas { doc, layout, caret, selection, image_handles: images, dragging: false, ctrl: false, hover: None }
    }

    fn pixels_from(renderer: Renderer, size: Size<u32>) -> Vec<u8> {
        let Renderer::Secondary(mut renderer) = renderer else { panic!("expected software renderer"); };
        let mut pixmap = tiny_skia::Pixmap::new(size.width, size.height).unwrap();
        let mut mask = tiny_skia::Mask::new(size.width, size.height).unwrap();
        let viewport = iced::advanced::graphics::Viewport::with_physical_size(size, 1.0);
        let screen = Rectangle::new(Point::ORIGIN, Size::new(size.width as f32, size.height as f32));
        renderer.draw::<&str>(&mut pixmap.as_mut(), &mut mask, &viewport, &[screen], Color::WHITE, &[]);
        pixmap.data().to_vec()
    }

    #[test]
    fn live_viewport_range_includes_partial_pages_gaps_and_overscan() {
        let bounds = Rectangle { x: 43.0, y: 29.0, width: 900.0, height: 800_000.0 };
        let viewport = Rectangle { x: 43.0 + 80.0, y: 29.0 + 100_590.0, width: 600.0, height: 900.0 };
        let local = canvas_local_viewport(bounds, viewport).unwrap();
        assert_eq!(local, Rectangle { x: 80.0, y: 100_590.0, width: 600.0, height: 900.0 });
        let range = visible_page_range(615, 1000.0, local);
        assert_eq!(range, 99..103);
        assert_eq!(visible_page_range(615, 1000.0, Rectangle::new(Point::ORIGIN, Size::new(900.0, 900.0))), 0..2);
        assert_eq!(visible_page_range(615, 1000.0, Rectangle::new(Point::new(0.0, 614_900.0), Size::new(900.0, 500.0))), 613..615);
        assert!(canvas_local_viewport(bounds, Rectangle::new(Point::new(2000.0, 0.0), Size::new(10.0, 10.0))).is_none());
    }

    #[test]
    fn actual_viewport_widget_matches_reference_pixels_at_scroll_positions_and_zoom_levels() {
        let _zoom_lock = PAGE_ZOOM_TEST_LOCK.lock().unwrap();
        let old_zoom = page_zoom_percent();
        struct RestoreZoom(i32);
        impl Drop for RestoreZoom { fn drop(&mut self) { PAGE_ZOOM.store(self.0 as u32, std::sync::atomic::Ordering::Relaxed); } }
        let _restore = RestoreZoom(old_zoom);
        let html = format!("<p>Начало <b>проверки</b> <a href=\"https://example.com\">ссылка</a></p><p>{}</p><ol><li>Первый</li><li>Второй</li></ol><table><tr><td><p>Таблица</p></td><td><p>Текст</p></td></tr></table><p><img src=\"missing.png\" width=\"150\" height=\"90\" /></p><div data-ww-manual-page-break=\"1\"></div><p>{}</p>", "слово ".repeat(900), "конец ".repeat(900));
        let doc = Document::from_html(&html);
        let layout = DocumentLayout::compute(&doc, LayoutConfig::default(), &measurer());
        assert!(layout.page_count() >= 4);
        let images = HashMap::new();
        let selection = Some((Position { block: 0, offset: 2 }, Position { block: doc.blocks.len()-1, offset: 20 }));
        let caret = layout.caret(&doc, &measurer(), Position { block: doc.blocks.len()-1, offset: 20 });
        let size = Size::new(760u32, 500u32);
        let screen = Rectangle::new(Point::ORIGIN, Size::new(size.width as f32, size.height as f32));
        for zoom in [100, 150] {
            PAGE_ZOOM.store(zoom, std::sync::atomic::Ordering::Relaxed);
            let width = if zoom == 100 { 900.0 } else { 1250.0 };
            let scale = page_geometry(width, layout.config.page_width).0;
            let stride = layout.config.page_height * scale + SCREEN_GAP;
            let height = PAGE_TOP_GAP + layout.page_count() as f32 * stride + SCREEN_PAD;
            let bounds = Rectangle::new(Point::new(43.0, 29.0), Size::new(width, height));
            let node = layout::Node::new(bounds.size()).move_to(Point::new(bounds.x, bounds.y));
            for (scroll_x, scroll_y) in [(0.0, 0.0), (100.0, stride * 1.75), (20.0, stride * (layout.page_count() as f32 - 1.0) + 35.0)] {
                let viewport = Rectangle { x: bounds.x + scroll_x, y: bounds.y + scroll_y, ..screen };
                let make_program = || canvas_for(&doc, &layout, &images, selection, caret);
                let mut reference_renderer = software_renderer();
                // The old stock Canvas draws every page; the same clipping/translation applied by Scrollable clips its output.
                reference_renderer.with_layer(screen, |renderer| renderer.with_translation(iced::Vector::new(-viewport.x+bounds.x, -viewport.y+bounds.y), |renderer| {
                    for geo in canvas::Program::draw(&make_program(), &false, renderer, &Theme::Light, bounds, mouse::Cursor::Unavailable) {
                        renderer.draw_geometry(geo);
                    }
                }));
                let reference = pixels_from(reference_renderer, size);
                let widget = ViewportPageCanvas { program: make_program(), width: Length::Fixed(width), height: Length::Fixed(height) };
                let tree = Tree::new(&widget as &dyn Widget<Message, Theme, Renderer>);
                let mut actual_renderer = software_renderer();
                actual_renderer.with_layer(screen, |renderer| renderer.with_translation(iced::Vector::new(-viewport.x, -viewport.y), |renderer| {
                    widget.draw(&tree, renderer, &Theme::Light, &renderer::Style::default(), iced::advanced::Layout::new(&node), mouse::Cursor::Unavailable, &viewport);
                }));
                let actual = pixels_from(actual_renderer, size);
                assert_eq!(actual, reference, "visible pixels differ at zoom={zoom} scroll=({scroll_x}, {scroll_y})");
                assert!(actual.chunks_exact(4).any(|pixel| pixel != [255, 255, 255, 255]));
            }
        }
    }

    #[test]
    fn viewport_widget_keeps_absolute_hit_testing_and_drag_state_across_scroll_and_page_boundaries() {
        let _zoom_lock = PAGE_ZOOM_TEST_LOCK.lock().unwrap();
        let doc = Document::from_html(&format!("<p>{}</p>", "слово ".repeat(1500)));
        let layout = DocumentLayout::compute(&doc, LayoutConfig::default(), &measurer());
        let images = HashMap::new();
        let width = 900.0;
        let (s, left) = page_geometry(width, layout.config.page_width);
        let stride = layout.config.page_height * s + SCREEN_GAP;
        let height = PAGE_TOP_GAP + layout.page_count() as f32 * stride + SCREEN_PAD;
        let bounds = Rectangle::new(Point::new(40.0, 30.0), Size::new(width, height));
        let node = layout::Node::new(bounds.size()).move_to(Point::new(bounds.x, bounds.y));
        let mut widget = ViewportPageCanvas { program: canvas_for(&doc, &layout, &images, None, None), width: Length::Fixed(width), height: Length::Fixed(height) };
        let mut tree = Tree::new(&widget as &dyn Widget<Message, Theme, Renderer>);
        let renderer = software_renderer();
        let mut clipboard = iced::advanced::clipboard::Null;
        let cursor = |page: usize, x: f32, y: f32| mouse::Cursor::Available(Point::new(bounds.x+left+x*s, bounds.y+PAGE_TOP_GAP+page as f32*stride+y*s));
        let viewport = |page: usize| Rectangle::new(Point::new(bounds.x, bounds.y+page as f32*stride), Size::new(width, 700.0));
        let mut send = |widget: &mut ViewportPageCanvas, tree: &mut Tree, event, page| {
            let mut messages = Vec::new();
            let mut shell = iced::advanced::Shell::new(&mut messages);
            let status = widget.on_event(tree, event, iced::advanced::Layout::new(&node), cursor(page, 100.0, 110.0), &renderer, &mut clipboard, &mut shell, &viewport(page));
            (status, messages.pop())
        };
        let (status, message) = send(&mut widget, &mut tree, Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left)), 1);
        assert_eq!(status, event::Status::Captured);
        assert!(*tree.state.downcast_ref::<bool>());
        assert!(matches!(message, Some(Message::Click { page: 1, x, y }) if (x-100.0).abs()<0.01 && (y-110.0).abs()<0.01));
        let (status, message) = send(&mut widget, &mut tree, Event::Mouse(mouse::Event::CursorMoved { position: Point::ORIGIN }), 2);
        assert_eq!(status, event::Status::Captured);
        assert!(matches!(message, Some(Message::DragSelect { page: 2, x, y }) if (x-100.0).abs()<0.01 && (y-110.0).abs()<0.01));
        let _ = send(&mut widget, &mut tree, Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)), 2);
        assert!(!*tree.state.downcast_ref::<bool>());
    }
}


#[cfg(test)]
mod beta8_stage2_tests {
    use super::*;
    use writer_world_core::editor::{Position, CellPos};

    fn assert_fresh(app: &App) {
        assert_eq!(app.layout_instance, app.editor.document_instance());
        assert_eq!(app.layout_revision, app.editor.document_revision());
        assert_eq!(app.layout, DocumentLayout::compute(app.editor.document(), app.layout_config(), &measurer()));
    }

    fn fixture() -> (tempfile::TempDir, App, i64, i64) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("stage2.nw");
        let db = ProjectDatabase::open(&path).unwrap();
        let a = db.create_page("А", PageKind::Page, None).unwrap();
        let b = db.create_page("Б", PageKind::Page, None).unwrap();
        let html = format!("<h1>Глава</h1><p>{}</p><p>Конец</p>", "Ж latin й ".repeat(120));
        db.update_page(a, &PagePatch { content: Some(html), ..Default::default() }).unwrap();
        db.update_page(b, &PagePatch { content: Some("<h2>Вторая</h2><p>Текст</p>".into()), ..Default::default() }).unwrap();
        drop(db);
        let (mut app, _) = App::new();
        app.open_path(path);
        app.relayout();
        app.main_window_id = Some(iced::window::Id::unique());
        (dir, app, a, b)
    }

    #[test]
    fn actual_shaped_geometry_reused_for_navigation_and_updated_for_edits() {
        let (_dir, mut app, a, b) = fixture();
        let id = app.main_window_id.unwrap();
        assert_fresh(&app);
        let ptr = app.layout.pages.as_ptr();
        let revision = app.editor.document_revision();
        let _ = app.update(Message::Noop);
        let _ = app.update(Message::Key(id, Key::Named(Named::ArrowRight), Modifiers::empty(), None));
        let _ = app.update(Message::Key(id, Key::Named(Named::End), Modifiers::SHIFT, None));
        assert_eq!(app.layout.pages.as_ptr(), ptr);
        assert_eq!(app.editor.document_revision(), revision);
        assert!(app.editor_dirty_since.is_none());
        let before = app.layout.clone();
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Замена текущего выделения".into())));
        assert!(app.editor_dirty_since.is_some());
        assert_fresh(&app);
        assert!(app.paragraph_layout_cache.stats().hits > 0);
        let _ = app.update(Message::Tool(Tool::Undo));
        assert_eq!(app.layout, before);
        assert_fresh(&app);
        let _ = app.update(Message::Tool(Tool::Redo));
        assert_fresh(&app);
        let _ = app.update(Message::EditorSelectAll);
        let _ = app.update(Message::SizePicked("24".into()));
        assert_fresh(&app);
        let _ = app.update(Message::FontPicked("Arial".into()));
        assert_fresh(&app);
        app.editor.move_to_document_end(false);
        let _ = app.update(Message::TableInsert(2, 2));
        let table = app.editor.document().blocks.iter().position(|b| matches!(b, Block::Table(_))).unwrap();
        app.editor.enter_cell(CellPos { block: table, row: 0, col: 0, offset: 0 });
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Ячейка".into())));
        assert_fresh(&app);
        assert!(app.layout.visual_cell_caret(app.editor.document(), &measurer(), app.editor.visual_cell().unwrap()).is_some());
        let _ = app.update(Message::Tool(Tool::TableAddRow));
        assert_fresh(&app);
        let _ = app.update(Message::PageFormat(2));
        assert_fresh(&app);
        let instance = app.editor.document_instance();
        let _ = app.update(Message::SelectTab(a));
        assert_eq!(app.editor.document_instance(), instance, "same page must retain editor and undo history");
        let _ = app.update(Message::SelectTab(b));
        assert_ne!(app.editor.document_instance(), instance);
        assert_fresh(&app);
        assert!(app.editor_dirty_since.is_none());
        let _ = app.update(Message::SelectTab(a));
        assert_fresh(&app);
        assert!(app.editor.document().plain_text().contains("Ячейка"));
    }

    #[test]
    fn heading_refresh_tracks_external_same_second_write_and_failed_save() {
        let (_dir, mut app, a, b) = fixture();
        let path = app.project.as_ref().unwrap().db.path().to_path_buf();
        assert_eq!(app.pages.iter().find(|r| r.id == b).unwrap().headings, vec![(2,"Вторая".into())]);
        let external = ProjectDatabase::open(&path).unwrap();
        external.update_page(b, &PagePatch { title: Some("Переименовано".into()), content: Some("<h3>Внешняя правка</h3>".into()), ..Default::default() }).unwrap();
        app.editor.set_cursor(Position { block: 0, offset: 0 }, false);
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("Новая ".into())));
        let _ = app.update(Message::AutosaveTick(Instant::now() + Duration::from_secs(2)));
        assert!(app.editor_dirty_since.is_none());
        let row = app.pages.iter().find(|r| r.id == b).unwrap();
        assert_eq!(row.title, "Переименовано");
        assert_eq!(row.headings, vec![(3,"Внешняя правка".into())]);
        let rows_before = app.pages.iter().find(|r| r.id == a).unwrap().headings.clone();
        assert_eq!(rows_before, vec![(1,"Новая Глава".into())]);
        app.project.as_ref().unwrap().db.connection().execute_batch("CREATE TRIGGER reject_update BEFORE UPDATE OF content ON pages BEGIN SELECT RAISE(ABORT, 'stage2-test'); END;").unwrap();
        let request = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(request, Some("ещё ".into())));
        let _ = app.update(Message::AutosaveTick(Instant::now() + Duration::from_secs(2)));
        assert!(app.editor_dirty_since.is_some());
        assert_eq!(app.pages.iter().find(|r| r.id == a).unwrap().headings, rows_before);
        assert!(app.status.contains("stage2-test"));
        app.project.as_ref().unwrap().db.connection().execute_batch("DROP TRIGGER reject_update").unwrap();
        let _ = app.update(Message::AutosaveTick(Instant::now() + Duration::from_secs(2)));
        assert!(app.editor_dirty_since.is_none());
        let stored = external.get_page(a).unwrap().unwrap().content;
        assert_eq!(stored, app.editor.document().to_html());
        let expected = external.list_pages().unwrap().into_iter().map(|p| page_row(p,None)).collect::<Vec<_>>();
        assert_eq!(app.pages, expected);
    }
}

#[cfg(test)]
mod beta8_stage3_tests {
    use super::*;
    use writer_world_core::editor::{Position, VisualCaret};

    fn fixture() -> (tempfile::TempDir, App, i64, i64) {
        let dir = tempfile::tempdir().unwrap();
        let db = ProjectDatabase::open(dir.path().join("draft.nw")).unwrap();
        let a = db.create_page("А", PageKind::Page, None).unwrap();
        let b = db.create_page("Б", PageKind::Page, None).unwrap();
        db.update_page(a, &PagePatch { content: Some("<p>Рукопись</p>".into()), ..Default::default() }).unwrap();
        db.update_page(b, &PagePatch { content: Some("<p>Другая глава</p>".into()), ..Default::default() }).unwrap();
        let path = db.path().to_path_buf();
        drop(db);
        let (mut app, _) = App::new();
        app.open_path(path);
        app.relayout();
        app.main_window_id = Some(iced::window::Id::unique());
        (dir, app, a, b)
    }

    fn image(dir: &std::path::Path) -> PathBuf {
        let path = dir.join("sample.png");
        image::RgbaImage::from_pixel(8, 8, image::Rgba([1, 2, 3, 255])).save(&path).unwrap();
        path
    }

    fn paste(app: &mut App, text: &str) {
        let id = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(id, Some(text.into())));
    }

    #[test]
    fn clipboard_rejects_stale_page_revision_cursor_and_newer_request_but_valid_paste_autosaves() {
        let (_dir, mut app, a, b) = fixture();
        let cross = app.begin_paste_request().unwrap();
        let _ = app.update(Message::SelectTab(b));
        let before = app.editor.document().to_html();
        let _ = app.update(Message::EditorPasteText(cross, Some("НЕ ТУДА".into())));
        assert_eq!(app.editor.document().to_html(), before);
        assert!(app.status.contains("отменена"));
        let _ = app.update(Message::SelectTab(a));
        let moved = app.begin_paste_request().unwrap();
        app.editor.set_cursor(Position { block: 0, offset: 2 }, false);
        let before = app.editor.document().to_html();
        let _ = app.update(Message::EditorPasteText(moved, Some("НЕ ТУДА".into())));
        assert_eq!(app.editor.document().to_html(), before);
        let stale = app.begin_paste_request().unwrap();
        let latest = app.begin_paste_request().unwrap();
        let _ = app.update(Message::EditorPasteText(stale, Some("НЕ ТУДА".into())));
        assert_eq!(app.pending_paste_pick.as_ref().unwrap().0, latest);
        let _ = app.update(Message::EditorPasteText(latest, Some("✓".into())));
        assert!(app.editor.document().plain_text().contains('✓'));
        assert!(app.editor_dirty_since.is_some());
        let stale = app.begin_paste_request().unwrap();
        app.editor.insert_text("ещё");
        app.editor.move_left(false);
        let changed = app.editor.document().to_html();
        let _ = app.update(Message::EditorPasteText(stale, Some("НЕ ТУДА".into())));
        assert_eq!(app.editor.document().to_html(), changed);
        let _ = app.update(Message::AutosaveTick(Instant::now() + Duration::from_secs(2)));
        let db = &app.project.as_ref().unwrap().db;
        assert_eq!(db.get_page(a).unwrap().unwrap().content, changed);
        assert_eq!(db.get_page(b).unwrap().unwrap().content, "<p>Другая глава</p>");
    }

    #[test]
    fn delayed_image_rejects_visual_caret_and_deleted_page_and_current_origin_imports() {
        let (dir, mut app, a, b) = fixture();
        let path = image(dir.path());
        let retry = Message::Tool(Tool::Image);
        let request = app.begin_image_pick(&retry).unwrap();
        app.editor.set_visual_cursor(VisualCaret { position: app.editor.cursor(), affinity: CaretAffinity::Upstream }, false);
        let before = app.editor.document().to_html();
        let _ = app.update(Message::ImagePicked(request, Box::new(retry.clone()), Some(path.clone())));
        assert_eq!(before, app.editor.document().to_html());
        let request = app.begin_image_pick(&retry).unwrap();
        let _ = app.update(Message::SelectTab(b));
        let before = app.editor.document().to_html();
        let _ = app.update(Message::ImagePicked(request, Box::new(retry.clone()), Some(path.clone())));
        assert_eq!(before, app.editor.document().to_html());
        assert!(!dir.path().join("draft_assets").exists());
        let request = app.begin_image_pick(&retry).unwrap();
        let _ = app.update(Message::ImagePicked(request, Box::new(retry.clone()), Some(path.clone())));
        assert!(app.editor.image_before_cursor().is_some());
        assert!(app.editor_dirty_since.is_some());
        let _ = app.update(Message::SelectTab(a));
        let request = app.begin_image_pick(&retry).unwrap();
        let external = ProjectDatabase::open(app.project.as_ref().unwrap().db.path()).unwrap();
        external.delete_page(a).unwrap();
        let before = app.editor.document().to_html();
        let _ = app.update(Message::ImagePicked(request, Box::new(retry), Some(path)));
        assert_eq!(before, app.editor.document().to_html());
        assert!(app.status.contains("цель"));
    }

    #[test]
    fn deleted_draft_blocks_switch_close_and_failed_explicit_recovery_then_reopens_exactly() {
        let (_dir, mut app, a, b) = fixture();
        paste(&mut app, "важный текст");
        let draft = app.editor.document().to_html();
        let db_path = app.project.as_ref().unwrap().db.path().to_path_buf();
        let external = ProjectDatabase::open(&db_path).unwrap();
        external.delete_page(a).unwrap();
        let _ = app.update(Message::AutosaveTick(Instant::now()+Duration::from_secs(2)));
        assert!(app.page_recovery_needed && app.editor_dirty_since.is_some());
        assert!(app.status.contains("Восстановить"));
        let _ = app.update(Message::SelectTab(b));
        assert_eq!(app.project.as_ref().unwrap().page_id, a);
        assert_eq!(app.editor.document().to_html(), draft);
        let id = app.main_window_id.unwrap();
        let _ = app.update(Message::WindowCloseRequested(id));
        assert_eq!(app.shutdown, ShutdownState::Running);
        let _ = app.update(Message::MenuItem(Tool::Quit));
        assert_eq!(app.shutdown, ShutdownState::Running);
        let _ = app.update(Message::Key(id, Key::Character("q".into()), Modifiers::CTRL, None));
        assert_eq!(app.shutdown, ShutdownState::Running);
        external.connection().execute_batch("CREATE TRIGGER reject_restore BEFORE INSERT ON pages BEGIN SELECT RAISE(ABORT,'reject-restore'); END;").unwrap();
        let _ = app.update(Message::RecoverDeletedPage);
        assert_eq!(external.list_pages().unwrap().len(), 1);
        assert_eq!(app.editor.document().to_html(), draft);
        assert!(app.page_recovery_needed);
        external.connection().execute_batch("DROP TRIGGER reject_restore;").unwrap();
        let _ = app.update(Message::RecoverDeletedPage);
        let recovered = app.project.as_ref().unwrap().page_id;
        assert_ne!(recovered, a);
        assert_ne!(recovered, b);
        assert!(!app.page_recovery_needed);
        assert!(app.editor_dirty_since.is_none());
        assert_eq!(external.get_page(recovered).unwrap().unwrap().content, draft);
        assert_eq!(external.get_page(b).unwrap().unwrap().content, "<p>Другая глава</p>");
        let _ = app.update(Message::WindowCloseRequested(id));
        assert_eq!(app.shutdown, ShutdownState::ExitDispatched);
        let changes = app.project.as_ref().unwrap().db.connection().total_changes();
        let _ = app.update(Message::WindowClosed(id));
        let _ = app.update(Message::WindowCloseRequested(id));
        assert_eq!(app.project.as_ref().unwrap().db.connection().total_changes(), changes);
        drop(app);
        let reopen = ProjectDatabase::open(db_path).unwrap();
        assert_eq!(reopen.get_page(recovered).unwrap().unwrap().content, draft);
    }

    #[test]
    fn unexpected_closed_main_reopens_if_save_fails_and_keeps_detached_close_separate() {
        let (_dir, mut app, a, _) = fixture();
        let id = app.main_window_id.unwrap();
        let detached = iced::window::Id::unique();
        app.detached_windows.insert(detached, DetachedWindow { panes: vec![PaneKind::Pages], active: PaneKind::Pages });
        let db = &app.project.as_ref().unwrap().db;
        db.connection().execute_batch("CREATE TRIGGER reject_close BEFORE UPDATE OF content ON pages BEGIN SELECT RAISE(ABORT,'reject-close'); END;").unwrap();
        paste(&mut app, "сохранить");
        let draft = app.editor.document().to_html();
        let _ = app.update(Message::WindowClosed(detached));
        assert_eq!(app.main_window_id, Some(id));
        assert_eq!(app.shutdown, ShutdownState::Running);
        let _ = app.update(Message::WindowClosed(id));
        assert_eq!(app.shutdown, ShutdownState::Running);
        assert_eq!(app.main_window_id, None);
        let replacement = app.main_window_opening.unwrap();
        assert_ne!(id, replacement);
        let _ = app.update(Message::WindowClosed(id));
        assert_eq!(app.main_window_opening, Some(replacement));
        let _ = app.update(Message::MainWindowOpened(replacement));
        assert_eq!(app.main_window_id, Some(replacement));
        assert_eq!(app.project.as_ref().unwrap().page_id, a);
        assert_eq!(app.editor.document().to_html(), draft);
        assert!(app.editor_dirty_since.is_some());
        assert!(!main_window_settings().exit_on_close_request);
        assert!(main_window_settings().icon.is_some());
    }

    #[test]
    fn delayed_map_and_object_picker_check_persistent_targets_before_import() {
        let (dir, mut app, _, _) = fixture();
        let path = image(dir.path());
        app.show_tab(TabKind::Map);
        let id = app.create_file(RowKind::Map, None).unwrap();
        app.active_map_file = Some(id);
        app.load_map();
        let retry = Message::MapChooseBackground;
        let request = app.begin_image_pick(&retry).unwrap();
        let external = ProjectDatabase::open(app.project.as_ref().unwrap().db.path()).unwrap();
        external.update_page(id, &PagePatch { content: Some("ww:map::99999".into()), ..Default::default() }).unwrap();
        let _ = app.update(Message::ImagePicked(request, Box::new(retry), Some(path.clone())));
        assert!(app.map.background_asset.is_empty());
        assert!(app.status.contains("цель"));
        app.show_tab(TabKind::Editor);
        let category = external.list_categories().unwrap()[0].id;
        let object = external.create_world_object(category,"Объект").unwrap();
        app.selected_object = Some(object);
        let retry = Message::WorldAction(WorldAction::PickImage);
        let request = app.begin_image_pick(&retry).unwrap();
        external.delete_world_object(object).unwrap();
        let _ = app.update(Message::ImagePicked(request, Box::new(retry), Some(path)));
        assert!(external.get_world_object(object).unwrap().is_none());
        assert!(app.status.contains("цель"));
        assert!(!dir.path().join("draft_assets").exists());
    }

    #[test]
    fn deliberate_ancestor_deletion_uses_transaction_replacement_and_protects_last_page() {
        let (_dir, mut app, a, b) = fixture();
        let db_path = app.project.as_ref().unwrap().db.path().to_path_buf();
        let external = ProjectDatabase::open(db_path).unwrap();
        let folder = external.create_page("Папка", PageKind::Folder, None).unwrap();
        external.move_page(a, Some(folder), None).unwrap();
        app.refresh_pages();
        paste(&mut app, "удаляемый черновик");
        let draft = app.editor.document().to_html();
        external.connection().execute_batch("CREATE TRIGGER reject_delete BEFORE DELETE ON pages BEGIN SELECT RAISE(IGNORE); END;").unwrap();
        app.tree_selected = Some(folder);
        let _ = app.update(Message::TreeAction(TreeAction::Delete));
        assert_eq!(app.project.as_ref().unwrap().page_id, a);
        assert_eq!(app.editor.document().to_html(), draft);
        assert!(app.editor_dirty_since.is_some());
        assert!(external.get_page(a).unwrap().is_some());
        external.connection().execute_batch("DROP TRIGGER reject_delete;").unwrap();
        let _ = app.update(Message::TreeAction(TreeAction::Delete));
        assert!(external.get_page(folder).unwrap().is_none());
        assert!(external.get_page(a).unwrap().is_none());
        assert_eq!(app.project.as_ref().unwrap().page_id, b);
        assert_eq!(app.editor.document().plain_text(), "Другая глава");
        assert!(app.editor_dirty_since.is_none());
        assert!(!app.page_recovery_needed);
        app.tree_selected = Some(b);
        let _ = app.update(Message::TreeAction(TreeAction::Delete));
        assert!(external.get_page(b).unwrap().is_some());
        assert!(app.status.contains("одна текстовая страница"));
    }

    #[test]
    fn menu_and_keyboard_quit_success_dispatch_once_without_exiting_reducer() {
        for keyboard in [false, true] {
            let (_dir, mut app, a, _) = fixture();
            paste(&mut app, "финал");
            let expected = app.editor.document().to_html();
            let id = app.main_window_id.unwrap();
            let message = if keyboard { Message::Key(id, Key::Character("q".into()), Modifiers::CTRL, None) }
                else { Message::MenuItem(Tool::Quit) };
            let _ = app.update(message);
            assert_eq!(app.shutdown, ShutdownState::ExitDispatched);
            assert_eq!(app.project.as_ref().unwrap().db.get_page(a).unwrap().unwrap().content, expected);
            let before = app.project.as_ref().unwrap().db.connection().total_changes();
            let _ = app.update(Message::WindowCloseRequested(id));
            assert_eq!(app.project.as_ref().unwrap().db.connection().total_changes(), before);
        }
    }

    #[test]
    fn project_change_disarms_both_pending_callbacks_without_copying_asset() {
        let (dir, mut app, _, _) = fixture();
        let other_path = dir.path().join("other.nw");
        let other = ProjectDatabase::open(&other_path).unwrap();
        let b = other.create_page("Другая", PageKind::Page, None).unwrap();
        drop(other);
        let image_path = image(dir.path());
        let retry = Message::Tool(Tool::Image);
        let img = app.begin_image_pick(&retry).unwrap();
        let clipboard = app.begin_paste_request().unwrap();
        app.open_path(other_path.clone());
        let before = app.editor.document().to_html();
        let _ = app.update(Message::ImagePicked(img, Box::new(retry), Some(image_path)));
        assert!(app.status.contains("прежний запрос"));
        let _ = app.update(Message::EditorPasteText(clipboard, Some("не эта глава".into())));
        assert!(app.status.contains("прежний запрос"));
        assert_eq!(app.editor.document().to_html(), before);
        assert_eq!(app.project.as_ref().unwrap().page_id, b);
        assert!(!dir.path().join("draft_assets").exists());
        assert!(!dir.path().join("other_assets").exists());
    }
}

#[cfg(test)]
mod beta8_stage4_tests {
    use super::*;
    use writer_world_core::map_model::SETTING_KEY;

    fn fixture(existing: bool) -> (tempfile::TempDir, App, Option<i64>, Option<i64>) {
        let dir = tempfile::tempdir().unwrap();
        let db = ProjectDatabase::open(dir.path().join("map.nw")).unwrap();
        db.create_page("Text", PageKind::Page, None).unwrap();
        let (first,other) = if existing {
            let f = db.create_page("Map 1", PageKind::Page, None).unwrap();
            db.update_page(f,&PagePatch{content:Some("ww:map:".into()),..Default::default()}).unwrap();
            db.set_project_setting("ww_first_map",&json!(true)).unwrap();
            let mut map=MapData::default();
            let a=map.add_marker("A","location",10.123456789,-0.0);
            let b=map.add_marker("B","location",30.,40.);
            map.add_marker("C","event",70.,80.);
            map.add_connection(&a,&b,"Route");
            map.add_connection(&b,&a,"Reverse");
            map.add_drawing(&[(0.,0.),(1.,2.)]);
            map.add_drawing(&[(12.,13.),(14.,15.)]);
            map.set_background_asset("old-bg.png");
            map.set_marker_image(&a,"old-marker.png");
            let mut raw = map.to_value();
            raw["future"]=json!({"weather": "rain"});
            raw["markers"][0]["future_marker"]=json!(17);
            raw["connections"][0]["future_route"]=json!(23);
            raw["drawings"][0]["future_stroke"]=json!(42);
            db.set_project_setting(SETTING_KEY,&raw).unwrap();
            let other=db.create_page("Map 2",PageKind::Page,None).unwrap();
            db.update_page(other,&PagePatch{content:Some(format!("ww:map::{other}")),..Default::default()}).unwrap();
            db.set_project_setting(&format!("{SETTING_KEY}:{other}"),&raw).unwrap();
            (Some(f),Some(other))
        } else {(None,None)};
        let path=db.path().to_path_buf();
        drop(db);
        let (mut app,_)=App::new();app.open_path(path);app.show_tab(TabKind::Map);
        (dir,app,first,other)
    }
    fn raw(app:&App)->Value {
        let db=&app.project.as_ref().unwrap().db;
        let key=format!("{SETTING_KEY}{}",db.map_suffix());
        db.get_project_setting(&key).unwrap().unwrap()
    }
    fn reject(app:&App,mode:&str) {
        let db=&app.project.as_ref().unwrap().db;
        if mode=="rewrite" {
            db.connection().execute_batch(&format!(
                "CREATE TRIGGER reject_update AFTER UPDATE OF value ON project_meta WHEN NEW.key = '{SETTING_KEY}' BEGIN UPDATE project_meta SET value=OLD.value WHERE key=NEW.key; END;
                 CREATE TRIGGER reject_insert AFTER INSERT ON project_meta WHEN NEW.key = '{SETTING_KEY}' BEGIN UPDATE project_meta SET value='{{}}' WHERE key=NEW.key; END;")).unwrap();
        }else{
            for event in ["INSERT","UPDATE"] {
                let body=if mode=="abort"{"RAISE(ABORT,'qa-map')"}else{"RAISE(IGNORE)"};
                db.connection().execute_batch(&format!("CREATE TRIGGER reject_{event} BEFORE {event} ON project_meta WHEN NEW.key = '{SETTING_KEY}' BEGIN SELECT {body}; END;")).unwrap();
            }
        }
    }
    fn allow(app:&App) {
        app.project.as_ref().unwrap().db.connection().execute_batch("DROP TRIGGER reject_update; DROP TRIGGER reject_insert;").unwrap();
    }
    fn update(app:&mut App,m:Message) { let _=app.update(m); }
    fn unchanged(app:&App, model:&Value, original:&Value) {
        assert_eq!(&app.map.to_value(),model);
        assert_eq!(&raw(app),original);
        assert!(app.status.contains("Не удалось") || app.status.contains("не сохран"),"false success: {}",app.status);
    }
    fn cancel(app:&mut App) { update(app,Message::Tool(Tool::MapSelect)); }

    #[test]
    fn plain_map_actions_roll_back_exactly_on_abort_ignore_and_rewrite() {
        for mode in ["abort","ignore","rewrite"] {
            let (_dir,mut app,_,Some(other))=fixture(true) else {panic!()};
            let original=raw(&app);let model=app.map.to_value();
            let a=app.map.markers[0].id.clone();let b=app.map.markers[1].id.clone();
            let route=app.map.connections[0]["id"].as_str().unwrap().to_string();
            reject(&app,mode);
            update(&mut app,Message::Tool(Tool::MapUndoDrawing));unchanged(&app,&model,&original);
            update(&mut app,Message::Tool(Tool::MapClearDrawings));update(&mut app,Message::MapRemovalConfirm);
            unchanged(&app,&model,&original);assert!(app.map_studio.confirm.is_some());cancel(&mut app);
            update(&mut app,Message::Tool(Tool::AddMarker));update(&mut app,Message::MapAddMarkerAt{x:99.,y:77.});
            unchanged(&app,&model,&original);assert!(app.map_studio.placing);assert!(app.map_studio.renaming.is_none());cancel(&mut app);
            update(&mut app,Message::MapContextSelect(a.clone()));
            update(&mut app,Message::MapMarkerColorPreset("#FF0102".into()));unchanged(&app,&model,&original);
            update(&mut app,Message::MapMarkerColorReset);unchanged(&app,&model,&original);
            update(&mut app,Message::MapSetKind("event".into()));unchanged(&app,&model,&original);
            assert_eq!(app.map_selected.as_deref(),Some(a.as_str()));
            update(&mut app,Message::MapContextSelectConnection(route.clone()));
            let target=app.map_connection_target.clone();
            update(&mut app,Message::MapConnectionTarget("C".into()));unchanged(&app,&model,&original);
            assert_eq!(app.map_connection_target,target);
            update(&mut app,Message::MapConnectionTitleInput("Draft route name".into()));
            update(&mut app,Message::MapConnectionRename);unchanged(&app,&model,&original);
            assert_eq!(app.map_connection_title,"Draft route name");
            update(&mut app,Message::MapConnectionColorPreset("#FF0102".into()));unchanged(&app,&model,&original);
            update(&mut app,Message::MapConnectionColorReset);unchanged(&app,&model,&original);
            update(&mut app,Message::MapConnectionWorldObject("Без привязки".into()));unchanged(&app,&model,&original);
            update(&mut app,Message::MapConnectionDelete);update(&mut app,Message::MapRemovalConfirm);
            unchanged(&app,&model,&original);assert_eq!(app.map_connection_selected.as_deref(),Some(route.as_str()));cancel(&mut app);
            update(&mut app,Message::Tool(Tool::MapLink));
            update(&mut app,Message::MapPress{id:a.clone(),dx:0.,dy:0.});
            update(&mut app,Message::MapPress{id:b.clone(),dx:0.,dy:0.});
            unchanged(&app,&model,&original);assert_eq!(app.map_link_from.as_deref(),Some(a.as_str()));cancel(&mut app);
            update(&mut app,Message::MapContextSelect(a.clone()));
            update(&mut app,Message::MapDeleteGroup(vec![a.clone(),b.clone()]));
            update(&mut app,Message::MapRemovalConfirm);unchanged(&app,&model,&original);
            assert_eq!(app.map_selected.as_deref(),Some(a.as_str()));assert!(app.map_studio.confirm.is_some());cancel(&mut app);
            update(&mut app,Message::MapBeginRename(a.clone()));
            update(&mut app,Message::MapRenameInput{id:a.clone(),value:"Draft marker name".into()});
            update(&mut app,Message::MapFinishRename{id:a.clone(),blur:false});
            unchanged(&app,&model,&original);assert_eq!(app.map_rename_text,"Draft marker name");
            assert_eq!(app.map_studio.renaming.as_deref(),Some(a.as_str()));
            allow(&app);
            update(&mut app,Message::MapTrySave);
            assert_eq!(app.map.marker(&a).unwrap().title,"Draft marker name");
            assert!(app.map_studio.renaming.is_none());
            let saved=raw(&app);
            assert_eq!(saved["future"],original["future"]);
            assert_eq!(saved["markers"][0]["future_marker"],17);
            assert_eq!(saved["connections"][0]["future_route"],23);
            assert_eq!(saved["drawings"],original["drawings"]);
            let db=&app.project.as_ref().unwrap().db;
            let reopen=ProjectDatabase::open(db.path()).unwrap();
            assert_eq!(reopen.get_project_setting(SETTING_KEY).unwrap(),Some(saved));
            assert_eq!(reopen.get_project_setting(&format!("{SETTING_KEY}:{other}")).unwrap(),Some(original));
        }
    }

    #[test]
    fn failed_first_stroke_has_no_partial_file_flag_or_workspace_and_retry_is_exact() {
        for mode in ["abort","ignore","rewrite"] {
            let (_dir,mut app,_,_)=fixture(false);
            assert!(app.map_studio.needs_file);reject(&app,mode);
            update(&mut app,Message::Tool(Tool::MapDraw));
            update(&mut app,Message::MapDrawStart{x:0.,y:0.});
            update(&mut app,Message::MapDrawMove{x:12.,y:15.});
            update(&mut app,Message::MapDrawFinish);
            let points=vec![(0.,0.),(12.,15.)];
            assert_eq!(app.map_drawing_points,points);assert!(app.pending_map_stroke.is_some());
            assert!(app.map.drawings.is_empty());assert!(app.active_map_file.is_none());
            assert!(app.map_studio.needs_file);
            let db=&app.project.as_ref().unwrap().db;
            assert_eq!(db.list_pages().unwrap().len(),1);
            assert!(db.get_project_setting("ww_first_map").unwrap().is_none());
            assert!(db.get_project_setting(SETTING_KEY).unwrap().is_none());
            update(&mut app,Message::MapDrawStart{x:200.,y:300.});
            update(&mut app,Message::MapDrawMove{x:230.,y:330.});
            update(&mut app,Message::MapDrawFinish);
            assert_eq!(app.map_drawing_points,points);
            update(&mut app,Message::Tab(TabKind::Editor));assert!(app.map_view);
            update(&mut app,Message::MapDiscardStroke);assert!(app.map_studio.confirm.is_some());
            cancel(&mut app);assert_eq!(app.map_drawing_points,points);
            allow(&app);update(&mut app,Message::MapTrySave);
            let id=app.active_map_file.unwrap();
            assert!(app.pending_map_stroke.is_none());assert!(app.map_drawing_points.is_empty());
            assert!(!app.map_studio.needs_file);
            assert_eq!(app.map.drawings.len(),1);assert_eq!(drawing_points(&app.map.drawings[0]),points);
            let db=&app.project.as_ref().unwrap().db;
            let reopen=ProjectDatabase::open(db.path()).unwrap();
            assert_eq!(reopen.get_page(id).unwrap().unwrap().content,"ww:map:");
            assert_eq!(reopen.get_project_setting(SETTING_KEY).unwrap(),Some(app.map.to_value()));
            assert_eq!(reopen.get_project_setting("ww_first_map").unwrap(),Some(json!(true)));
        }
    }

    #[test]
    fn explicit_stroke_discard_does_not_create_map_and_rolled_back_save_is_not_retried() {
        let (_dir,mut app,_,_)=fixture(false);reject(&app,"abort");
        update(&mut app,Message::Tool(Tool::MapDraw));update(&mut app,Message::MapDrawStart{x:1.,y:2.});
        update(&mut app,Message::MapDrawFinish);
        update(&mut app,Message::MapDiscardStroke);update(&mut app,Message::MapRemovalConfirm);
        assert!(app.pending_map_stroke.is_none());assert!(app.map_drawing_points.is_empty());
        assert!(app.active_map_file.is_none());assert!(app.map_studio.needs_file);
        assert!(app.project.as_ref().unwrap().db.get_project_setting(SETTING_KEY).unwrap().is_none());
        let (_dir,mut app,_,_)=fixture(true);let original=raw(&app);
        reject(&app,"abort");update(&mut app,Message::Tool(Tool::MapUndoDrawing));allow(&app);
        let before=app.project.as_ref().unwrap().db.connection().total_changes();
        update(&mut app,Message::MapTrySave);
        assert_eq!(app.project.as_ref().unwrap().db.connection().total_changes(),before);
        assert_eq!(raw(&app),original);
    }

    #[test]
    fn drag_failure_and_cancel_restore_exact_bits_and_saved_drag_survives_reopen() {
        let (_dir,mut app,_,Some(other))=fixture(true) else {panic!()};let original=raw(&app);
        let old=app.map.markers[0].clone();let a=old.id.clone();
        let coords=|app:&App| {let m=app.map.marker(&a).unwrap();(m.x.to_bits(),m.y.to_bits())};
        let bits=coords(&app);reject(&app,"abort");
        update(&mut app,Message::MapPress{id:a.clone(),dx:0.,dy:0.});update(&mut app,Message::MapMove{x:99.,y:88.});update(&mut app,Message::MapRelease);
        assert_eq!(coords(&app),bits);assert_eq!(raw(&app),original);
        allow(&app);
        update(&mut app,Message::MapPress{id:a.clone(),dx:0.,dy:0.});update(&mut app,Message::MapMove{x:21.,y:32.});cancel(&mut app);
        assert_eq!(coords(&app),bits);assert_eq!(raw(&app),original);assert!(app.map_drag.is_none());
        update(&mut app,Message::MapPress{id:a.clone(),dx:0.,dy:0.});update(&mut app,Message::MapMove{x:55.,y:66.});
        update(&mut app,Message::Tool(Tool::Save));
        assert_eq!(app.map.marker(&a).unwrap().x,55.);assert_eq!(app.map.marker(&a).unwrap().y,66.);
        let stored=raw(&app);assert_eq!(stored["markers"][0]["x"],55.);assert_eq!(stored["markers"][0]["y"],66.);
        assert_eq!(stored["markers"][0]["future_marker"],17);
        let db=&app.project.as_ref().unwrap().db;let reopen=ProjectDatabase::open(db.path()).unwrap();
        assert_eq!(reopen.get_project_setting(SETTING_KEY).unwrap(),Some(stored));
        assert_eq!(reopen.get_project_setting(&format!("{SETTING_KEY}:{other}")).unwrap(),Some(original));
    }

    #[test]
    fn repointed_deleted_competing_map_and_unknown_raw_cannot_overwrite_original() {
        for deletion in [false,true] {
            let (_dir,mut app,Some(f),_)=fixture(true) else {panic!()};let original=raw(&app);let model=app.map.to_value();
            let db=ProjectDatabase::open(app.project.as_ref().unwrap().db.path()).unwrap();
            if deletion { db.delete_page(f).unwrap(); }
            else { db.update_page(f,&PagePatch{content:Some("ww:map::999".into()),..Default::default()}).unwrap(); }
            update(&mut app,Message::Tool(Tool::MapUndoDrawing));unchanged(&app,&model,&original);
        }
        let (_dir,mut app,_,_)=fixture(true);let model=app.map.to_value();
        let db=ProjectDatabase::open(app.project.as_ref().unwrap().db.path()).unwrap();
        let unknown=json!({"markers":"future encoding","extra":42});db.set_project_setting(SETTING_KEY,&unknown).unwrap();
        update(&mut app,Message::Tool(Tool::MapUndoDrawing));unchanged(&app,&model,&unknown);
        update(&mut app,Message::MapReload);assert!(app.map_studio.read_error.is_some());
        assert_eq!(db.get_project_setting(SETTING_KEY).unwrap(),Some(unknown));
        let (_dir,mut app,_,_)=fixture(false);
        let db=ProjectDatabase::open(app.project.as_ref().unwrap().db.path()).unwrap();
        let value=MapData::default().to_value();
        let (f,_) = db.create_map_file_verified(None,Some(value.clone())).unwrap();
        update(&mut app,Message::Tool(Tool::MapDraw));
        update(&mut app,Message::MapDrawStart{x:1.,y:2.});update(&mut app,Message::MapDrawFinish);
        assert!(app.pending_map_stroke.is_some());assert!(app.active_map_file.is_none());
        assert_eq!(db.list_pages().unwrap().len(),2);assert!(db.get_page(f).unwrap().is_some());
        assert_eq!(db.get_project_setting(SETTING_KEY).unwrap(),Some(value));
    }

    #[test]
    fn failed_assets_never_change_handles_or_delete_shared_resources() {
        let (dir,mut app,_,Some(other))=fixture(true) else {panic!()};let original=raw(&app);let model=app.map.to_value();
        let path=dir.path().join("shared.png");image::RgbaImage::from_pixel(2,2,image::Rgba([1,2,3,255])).save(&path).unwrap();
        let db=ProjectDatabase::open(app.project.as_ref().unwrap().db.path()).unwrap();
        let stored=db.add_asset(&path).unwrap();let resolved=db.resolve_asset_path(&stored);
        let mut other_raw=original.clone();other_raw["background_asset"]=json!(stored);
        db.set_project_setting(&format!("{SETTING_KEY}:{other}"),&other_raw).unwrap();
        let bytes=std::fs::read(&resolved).unwrap();
        let handles=app.map_image_handles.keys().cloned().collect::<HashSet<_>>();
        let a=app.map.markers[0].id.clone();reject(&app,"abort");
        update(&mut app,Message::MapClearBackground);update(&mut app,Message::MapRemovalConfirm);
        unchanged(&app,&model,&original);cancel(&mut app);
        update(&mut app,Message::MapContextSelect(a));
        update(&mut app,Message::MapClearMarkerImage);unchanged(&app,&model,&original);
        for retry in [Message::MapChooseBackground,Message::MapChooseMarkerImage] {
            let request=app.begin_image_pick(&retry).unwrap();
            update(&mut app,Message::ImagePicked(request,Box::new(retry),Some(path.clone())));
            unchanged(&app,&model,&original);
            assert!(app.status.contains("оставлен в ресурсах"));
            assert_eq!(std::fs::read(&resolved).unwrap(),bytes);
        }
        assert_eq!(app.map_image_handles.keys().cloned().collect::<HashSet<_>>(),handles);
        assert_eq!(db.get_project_setting(&format!("{SETTING_KEY}:{other}")).unwrap(),Some(other_raw));
        allow(&app);let retry=Message::MapChooseBackground;
        let request=app.begin_image_pick(&retry).unwrap();update(&mut app,Message::ImagePicked(request,Box::new(retry),Some(path)));
        assert_eq!(app.map.background_asset,stored);assert!(app.map_image_handles.contains_key(&stored));
        assert_eq!(raw(&app)["background_asset"],stored);
    }
    #[test]
    fn unfinished_stroke_is_cancelled_on_tab_switch_and_late_finish_cannot_target_other_view() {
        let (_dir,mut app,_,_)=fixture(false);
        update(&mut app,Message::Tool(Tool::MapDraw));
        update(&mut app,Message::MapDrawStart{x:10.,y:20.});
        update(&mut app,Message::MapDrawMove{x:12.,y:25.});
        assert_eq!(app.map_drawing_points.len(),2);
        update(&mut app,Message::Tab(TabKind::Editor));
        assert!(app.map_drawing_points.is_empty());assert!(!app.map_drawing_mode);
        update(&mut app,Message::MapDrawStart{x:99.,y:88.});
        update(&mut app,Message::MapDrawMove{x:100.,y:120.});
        update(&mut app,Message::MapDrawFinish);
        assert!(app.map.drawings.is_empty());assert!(app.active_map_file.is_none());
        assert!(app.pending_map_stroke.is_none());
        assert!(app.project.as_ref().unwrap().db.get_project_setting(SETTING_KEY).unwrap().is_none());
    }

}

#[cfg(test)]
mod beta8_stage5_board_tests {
    use super::*;
    use iced::advanced::{layout,renderer,widget::Tree,Widget};

    fn card(id:i64,kind:&str,x:f64,y:f64,w:f64,h:f64)->BoardCard {
        BoardCard { id,card_type:kind.into(),title:format!("Карточка {id}"),x,y,width:w,height:h,
            content:"Текст сцены: встреча героев".into(),
            extra_json:if kind=="choice" {json!({"choice_options":["Путь","Другой путь","Свободный вариант"]}).to_string()}else{"{}".into()},
            ..Default::default() }
    }
    fn edge(id:i64,a:i64,b:i64,sa:&str,ta:&str,label:&str,kind:&str)->BoardConnection {
        BoardConnection {id,source_card_id:a,target_card_id:b,source_anchor:sa.into(),target_anchor:ta.into(),
            label:label.into(),connection_type:kind.into(),..Default::default()}
    }
    fn fixture()->(Vec<BoardCard>,Vec<BoardConnection>){
        let cards=vec![
            card(1,"scene",-660.,110.,230.,145.),
            card(2,"ending",920.,150.,230.,145.),
            card(3,"choice",90.,80.,270.,210.),
            card(4,"scene",545.,85.,255.,150.),
            card(5,"note",310.,195.,220.,140.),
            card(6,"scene",180.,-310.,220.,140.),
            card(7,"scene",195.,780.,220.,140.),
            card(8,"scene",-500.,-155.,220.,140.),
            card(9,"scene",920.,-155.,220.,140.),
            card(10,"action",3000.,3200.,220.,140.),
            card(11,"condition",3300.,3500.,220.,140.),
            card(12,"note",-100000.,-100000.,80000.,30000.),
        ];
        let edges=vec![
            edge(1,1,2,"right","left","CROSSING WWWWWW","next"),
            edge(2,3,4,board_cards::CHOICE_ROW_ANCHOR,"left","Путь","choice"),
            edge(3,3,4,board_cards::CHOICE_ROW_ANCHOR,"top","Другой путь","choice"),
            edge(4,4,3,"left","bottom","Обратная","next"),
            edge(5,6,7,"bottom","top","Вертикаль","true"),
            edge(6,7,6,"left","right","НЕТ","false"),
            edge(7,8,9,"right","left","WWWWWW\nШИРОКИЙ ТЕКСТ","next"),
            edge(8,10,11,"right","left","Далеко за пределами","next"),
            edge(9,11,10,"bottom","top","Далеко обратно","next"),
            edge(10,4,5,"bottom","top","","true"),
            edge(11,2,1,"right","left","Обход","next"),
        ];
        (cards,edges)
    }

    fn program<'a>(cards:&'a[BoardCard],edges:&'a[BoardConnection],viewport:&'a std::cell::Cell<Option<Size>>,
        images:&'a HashMap<i64,(ImageHandle,(u32,u32))>,multi:&'a HashSet<i64>,zoom:f32,offset:(f32,f32)) ->GraphCanvas<'a>{
        GraphCanvas {cards,edges,selected:Some(3),zoom,viewport,offset,pan_active:false,image_handles:images,
            port_from:None,port_pointer:None,port_anchor:None,choice_label:None,pending_target_anchor:None,
            drag_active:false,link_mode:false,selected_edge:Some(1),multi,band:None}
    }

    fn pixels(element:Element<'_,Message>,bounds:Rectangle,clip:Rectangle,cursor:mouse::Cursor)->Vec<u8>{
        let physical=Size::new(1040u32,820u32);
        let mut r=Renderer::Secondary(iced_tiny_skia::Renderer::new(iced::Font::DEFAULT,iced::Pixels(12.)));
        let mut tree=Tree::new(element.as_widget());
        let node=element.as_widget().layout(&mut tree,&r,&layout::Limits::new(bounds.size(),bounds.size())).move_to(bounds.position());
        element.as_widget().draw(&tree,&mut r,&Theme::Light,&renderer::Style::default(),iced::advanced::Layout::new(&node),cursor,&clip);
        let Renderer::Secondary(mut r)=r else{panic!()};
        let mut pixmap=tiny_skia::Pixmap::new(physical.width,physical.height).unwrap();
        let mut mask=tiny_skia::Mask::new(physical.width,physical.height).unwrap();
        let viewport=iced::advanced::graphics::Viewport::with_physical_size(physical,1.);
        let screen=Rectangle::with_size(Size::new(physical.width as f32,physical.height as f32));
        r.draw::<&str>(&mut pixmap.as_mut(),&mut mask,&viewport,&[screen],Color::WHITE,&[]);
        pixmap.data().to_vec()
    }

    #[test]
    fn exact_board_pixels_across_zoom_pan_crossings_choice_ports_and_partial_viewport(){
        let(cards,edges)=fixture();let viewport=std::cell::Cell::new(None);let images=HashMap::new();let multi=HashSet::from([3,5]);
        let bounds=Rectangle::new(Point::new(31.,37.),Size::new(900.,720.));
        let partial=Rectangle::new(Point::new(112.,95.),Size::new(650.,500.));
        let cases = [
            (0.3,(0.,0.),bounds,0),(0.65,(0.,0.),bounds,0),(1.,(0.,0.),bounds,0),
            (1.5,(-110.,-80.),bounds,0),(1.,(420.,80.),bounds,0),(1.,(-220.,-290.),bounds,0),
            (1.,(-2800.,-3100.),bounds,0),(0.65,(-20.,80.),partial,0),
            (1.,(0.,0.),partial,0),(1.5,(-120.,-120.),partial,0),
            (1.,(0.,0.),bounds,1),(1.,(0.,0.),bounds,2),(1.,(0.,0.),bounds,3),
            (1.,(0.,155.),partial,0),
        ];
        for (i,(zoom,offset,clip,interaction)) in cases.into_iter().enumerate(){
            let mut c=program(&cards,&edges,&viewport,&images,&multi,zoom,offset);
            if interaction==1 {c.port_from=Some(3);c.port_pointer=Some((600.,145.));c.port_anchor=Some(board_cards::CHOICE_ROW_ANCHOR);c.choice_label=Some("Свободный вариант");c.drag_active=true;}
            if interaction==2 {c.port_from=Some(3);c.port_pointer=Some((180.,130.));c.port_anchor=Some(board_cards::CHOICE_ROW_ANCHOR);c.choice_label=Some("Свободный вариант");c.drag_active=true;}
            if interaction==3 {c.band=Some((Point::new(20.,30.),Point::new(650.,420.)));c.drag_active=true;}
            let cursor=mouse::Cursor::Available(Point::new(231.,157.));
            let original=pixels(clipped_canvas::ordered_clipped_canvas_with_viewport(c,|p,_state,r,_theme,b,cur,v|p.draw_board(r,b,cur,v,false)),bounds,clip,cursor);
            let optimized=pixels(clipped_canvas::ordered_clipped_canvas_with_viewport(c,GraphCanvas::draw_clipped),bounds,clip,cursor);
            assert_eq!(optimized,original,"board pixel mismatch case {i}, zoom={zoom}, offset={offset:?}");
            assert!(optimized.chunks_exact(4).any(|p|p!=[255,255,255,255]));
        }
    }

    #[test]
    fn spatial_label_occlusion_matches_strict_linear_intersection_with_huge_cards_and_boundaries(){
        let mut cards=Vec::new();
        for i in 0..800 {
            let x=((i*7919)%10000)as f64-5000.;
            let y=((i*3571)%10000)as f64-5000.;
            cards.push(card(i,"scene",x,y,220.+(i%8)as f64*20.,140.+(i%13)as f64*17.));
        }
        cards.push(card(900,"scene",-60000.,-70000.,100000.,20000.));
        cards.push(card(901,"scene",256.,512.,1000.,1000.));
        for z in [0.3,1.,1.5,3.] {
            let index=BoardLabelOcclusion::new(&cards,z);assert!(!index.overflow.is_empty());
            for i in 0..3000 {
                let x=((i*7411)%14000)as f32-7000.;let y=((i*4001)%14000)as f32-7000.;
                let pill=Rectangle::new(Point::new(x*z,y*z),Size::new((i%200+1)as f32*z,18.*z));
                let reference=cards.iter().any(|c|{let s=card_size(c);pill.intersects(&Rectangle::new(Point::new(c.x as f32*z,c.y as f32*z),Size::new(s.width*z,s.height*z)))});
                assert_eq!(index.intersects(pill),reference,"z={z} rec {i}");
            }
            let edge_card=cards.last().unwrap();
            let pill=Rectangle::new(Point::new((edge_card.x+edge_card.width) as f32*z,edge_card.y as f32*z),Size::new(18.*z,18.*z));
            assert_eq!(index.intersects(pill),index.rects.iter().any(|r|pill.intersects(r)));
        }
    }

    fn reference_edge_at(c:&GraphCanvas<'_>,m:Point,z:f32)->Option<i64>{
        let by_id:HashMap<i64,&BoardCard>=c.cards.iter().map(|card|(card.id,card)).collect();
        let mut best:Option<(f32,i64)>=None;
        for edge in c.edges {
            let (Some(a),Some(b))=(by_id.get(&edge.source_card_id),by_id.get(&edge.target_card_id))else{continue;};
            let outgoing=if edge.source_anchor==board_cards::CHOICE_ROW_ANCHOR {c.edges.iter().filter(|e|e.source_card_id==a.id).collect::<Vec<_>>()}else{Vec::new()};
            let from=board_edge_origin(a,edge,z,&outgoing,&by_id);
            let to=graph_anchor_point(b,&edge.target_anchor);
            let (c1,c2)=edge_curve_for_anchors(from,to,&edge.source_anchor,&edge.target_anchor,40.);
            let mut previous=from;
            for step in 1..=32 {
                let p=bezier_point(from,c1,c2,to,step as f32/32.);
                let d=point_segment_distance(m,previous,p);previous=p;
                if d<=7./z && best.map_or(true,|(bd,_)|d<bd){best=Some((d,edge.id));}
            }
        }
        best.map(|(_,id)|id)
    }

    #[test]
    fn curve_hulls_keep_crossing_and_arrow_but_preserve_exact_hit_testing(){
        let visible=Rectangle::new(Point::ORIGIN,Size::new(900.,720.));
        assert!(board_curve_visible(Point::new(-200.,200.),Point::new(-50.,300.),Point::new(900.,300.),Point::new(1100.,200.),1.,1.55,&visible));
        assert!(board_curve_visible(Point::new(-20.,-3.),Point::new(-15.,-3.),Point::new(0.,-3.),Point::new(20.,-3.),1.,3.,&visible));
        assert!(!board_curve_visible(Point::new(3000.,3000.),Point::new(3200.,3100.),Point::new(3400.,3100.),Point::new(3500.,3400.),1.,3.,&visible));
        let(cards,edges)=fixture();let viewport=std::cell::Cell::new(None);let images=HashMap::new();let multi=HashSet::new();
        for z in [0.3,0.44,0.67,1.,1.5,3.] {
            let c=program(&cards,&edges,&viewport,&images,&multi,z,(0.,0.));
            for i in 0..1000 {
                let m=Point::new(-700.+((i*127)%1900)as f32,-350.+((i*103)%1400)as f32);
                assert_eq!(c.edge_at(m,z),reference_edge_at(&c,m,z),"z={z} m={m:?}");
            }
            let by_id:HashMap<_,_>=cards.iter().map(|c|(c.id,c)).collect();
            let choice=&cards[2];
            let outgoing:Vec<_>=edges.iter().filter(|e|e.source_card_id==choice.id).collect();
            if z>=0.44 {
                let p=board_cards::choice_wire_origin(choice,&outgoing,&by_id,None,Some(2)).unwrap();
                // Socket is outside the card by 8 screen pixels, with no covering card.
                let at=Point::new(p.x+8./z,p.y);
                assert_eq!(c.inline_at(at,z),Some((3,board_cards::CardControl::Follow(2))));
            }
        }
    }
}
