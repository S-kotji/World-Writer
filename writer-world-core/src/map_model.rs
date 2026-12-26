//! Модель карты мира: метки, связи между метками и рисунки.
//!
//! Хранится в проекте одной записью `map_workspace` (JSON), как у Python-версии.
//! Неизвестные поля не сохраняются: при записи пишутся только те ключи, что пишет Python.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Map, Value};

use crate::error::Result;
use crate::storage::ProjectDatabase;

pub const SETTING_KEY: &str = "map_workspace";
pub const MARKER_KINDS: [(&str, &str); 5] = [
    ("Место", "location"),
    ("Персонаж", "character"),
    ("Событие", "event"),
    ("Предмет", "item"),
    ("Организация", "organization"),
];
pub const DRAWING_COLOR: &str = "#E53935";
pub const DRAWING_WIDTH: f64 = 4.0;

/// Метка: круглый маркер на карте с названием.
#[derive(Debug, Clone, PartialEq)]
pub struct MapMarker {
    pub id: String,
    pub title: String,
    pub kind: String,
    /// Пустая строка — цвет по умолчанию для вида метки.
    pub color: String,
    pub image_path: String,
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MapData {
    pub background_asset: String,
    pub markers: Vec<MapMarker>,
    /// Связи храним как есть: поля id, source_id, target_id, title.
    pub connections: Vec<Value>,
    /// Рисунки храним как есть: points, color, width.
    pub drawings: Vec<Value>,
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Новый идентификатор (32 hex-символа, как uuid4().hex в Python).
pub fn new_id() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let counter = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{nanos:016x}{counter:016x}")
}

fn normalize_kind(kind: &str) -> String {
    if MARKER_KINDS.iter().any(|(_, value)| *value == kind) {
        kind.to_string()
    } else {
        "location".to_string()
    }
}

/// Цвет принимается только в виде #rrggbb; иначе — пустая строка (как в Python через QColor).
fn normalize_color(color: &str) -> String {
    let valid = color.len() == 7
        && color.starts_with('#')
        && color[1..].chars().all(|c| c.is_ascii_hexdigit());
    if valid { color.to_string() } else { String::new() }
}

fn text_field(object: &Map<String, Value>, key: &str) -> String {
    object.get(key).and_then(Value::as_str).unwrap_or("").to_string()
}

fn marker_from_value(value: &Value) -> Option<MapMarker> {
    let object = value.as_object()?;
    let id = match text_field(object, "id") {
        raw if raw.is_empty() => new_id(),
        raw => raw,
    };
    let title = match text_field(object, "title") {
        raw if raw.is_empty() => "Метка".to_string(),
        raw => raw,
    };
    let mut x = object.get("x").and_then(Value::as_f64).unwrap_or(0.0);
    let mut y = object.get("y").and_then(Value::as_f64).unwrap_or(0.0);
    // Старые версии хранили левый верхний угол карточки 178×38: сдвигаем к «кончику» метки.
    if object.get("coordinate_anchor").and_then(Value::as_str) != Some("tip") {
        x += 89.0;
        y += 19.0;
    }
    Some(MapMarker {
        id,
        title,
        kind: normalize_kind(&text_field(object, "kind")),
        color: normalize_color(&text_field(object, "color")),
        image_path: text_field(object, "image_path"),
        x,
        y,
    })
}

fn marker_to_value(marker: &MapMarker) -> Value {
    json!({
        "id": marker.id,
        "title": marker.title,
        "kind": marker.kind,
        "color": marker.color,
        "image_path": marker.image_path,
        "coordinate_anchor": "tip",
        "x": marker.x,
        "y": marker.y,
    })
}

impl MapData {
    /// Разбор записи проекта; при отсутствии или неверном типе — пустая карта.
    pub fn from_value(value: Option<Value>) -> MapData {
        let Some(Value::Object(object)) = value else {
            return MapData::default();
        };
        let array = |key: &str| object.get(key).and_then(Value::as_array).cloned().unwrap_or_default();
        MapData {
            background_asset: text_field(&object, "background_asset"),
            markers: array("markers").iter().filter_map(marker_from_value).collect(),
            connections: array("connections").into_iter().filter(Value::is_object).collect(),
            drawings: array("drawings").into_iter().filter(Value::is_object).collect(),
        }
    }

    pub fn to_value(&self) -> Value {
        json!({
            "background_asset": self.background_asset,
            "markers": self.markers.iter().map(marker_to_value).collect::<Vec<_>>(),
            "connections": self.connections,
            "drawings": self.drawings,
        })
    }

    pub fn load(db: &ProjectDatabase) -> Result<MapData> {
        Ok(MapData::from_value(db.get_project_setting(&format!("{SETTING_KEY}{}", db.map_suffix()))?))
    }

    pub fn save(&self, db: &ProjectDatabase) -> Result<()> {
        db.write_map_workspace_verified(None, self.to_value(), |value, _| Ok(value))
    }

    /// The editor's file identity and workspace setting are checked and written
    /// in the same SQLite transaction. A concurrent repoint/delete must not
    /// redirect a mutation into a stale workspace.
    pub fn save_for_file(&self, db: &ProjectDatabase, file_id: i64) -> Result<()> {
        db.write_map_workspace_verified(Some(file_id), self.to_value(), |value, _| Ok(value))
    }

    pub fn marker(&self, id: &str) -> Option<&MapMarker> {
        self.markers.iter().find(|m| m.id == id)
    }

    pub fn add_marker(&mut self, title: &str, kind: &str, x: f64, y: f64) -> String {
        let id = new_id();
        let title = title.trim();
        self.markers.push(MapMarker {
            id: id.clone(),
            title: if title.is_empty() { "Метка".to_string() } else { title.to_string() },
            kind: normalize_kind(kind),
            color: String::new(),
            image_path: String::new(),
            x,
            y,
        });
        id
    }

    /// Удаляет метку и все связи, которые к ней ведут.
    pub fn remove_marker(&mut self, id: &str) -> bool {
        let before = self.markers.len();
        self.markers.retain(|m| m.id != id);
        self.connections.retain(|c| {
            c.get("source_id").and_then(Value::as_str) != Some(id)
                && c.get("target_id").and_then(Value::as_str) != Some(id)
        });
        self.markers.len() != before
    }

    pub fn move_marker(&mut self, id: &str, x: f64, y: f64) -> bool {
        match self.markers.iter_mut().find(|m| m.id == id) {
            Some(marker) => {
                marker.x = x;
                marker.y = y;
                true
            }
            None => false,
        }
    }

    pub fn rename_marker(&mut self, id: &str, title: &str) -> bool {
        let title = title.trim();
        if title.is_empty() {
            return false;
        }
        match self.markers.iter_mut().find(|m| m.id == id) {
            Some(marker) => {
                marker.title = title.to_string();
                true
            }
            None => false,
        }
    }

    /// Меняет тип метки, сохраняя её идентификатор, координаты и связи.
    pub fn set_marker_kind(&mut self, id: &str, kind: &str) -> bool {
        let Some(marker) = self.markers.iter_mut().find(|m| m.id == id) else {
            return false;
        };
        marker.kind = normalize_kind(kind);
        true
    }

    /// Устанавливает пользовательский цвет (#rrggbb); пустое значение сбрасывает цвет по типу.
    pub fn set_marker_color(&mut self, id: &str, color: &str) -> bool {
        let Some(marker) = self.markers.iter_mut().find(|m| m.id == id) else {
            return false;
        };
        let normalized = normalize_color(color);
        if !color.trim().is_empty() && normalized.is_empty() {
            return false;
        }
        marker.color = normalized;
        true
    }

    /// Устанавливает путь к изображению проекта либо очищает его.
    pub fn set_marker_image(&mut self, id: &str, asset_path: &str) -> bool {
        let Some(marker) = self.markers.iter_mut().find(|m| m.id == id) else {
            return false;
        };
        marker.image_path = asset_path.trim().to_string();
        true
    }

    /// Обновляет путь фонового изображения карты; пустое значение отключает фон.
    pub fn set_background_asset(&mut self, asset_path: &str) {
        self.background_asset = asset_path.trim().to_string();
    }

    /// Связь между двумя разными существующими метками; `None`, если нельзя.
    /// Цвет по умолчанию совпадает с Python MapWorkspace.
    pub fn add_connection(&mut self, source: &str, target: &str, title: &str) -> Option<String> {
        self.add_connection_with_metadata(source, target, title, "#4C91C7", None)
    }

    /// Создаёт связь с цветом и необязательной привязкой к объекту мира.
    pub fn add_connection_with_metadata(
        &mut self, source: &str, target: &str, title: &str,
        color: &str, world_object_id: Option<i64>,
    ) -> Option<String> {
        if source == target || self.marker(source).is_none() || self.marker(target).is_none() {
            return None;
        }
        let color = normalize_color(color);
        let id = new_id();
        self.connections.push(json!({
            "id": id,
            "source_id": source,
            "target_id": target,
            "title": title.trim(),
            "color": if color.is_empty() { "#4C91C7" } else { color.as_str() },
            "world_object_id": world_object_id,
        }));
        Some(id)
    }

    /// Возвращает запись связи по идентификатору.
    pub fn connection(&self, id: &str) -> Option<&Value> {
        self.connections.iter().find(|c| c.get("id").and_then(Value::as_str) == Some(id))
    }

    /// Переименовывает связь; пустые подписи не принимаются.
    pub fn rename_connection(&mut self, id: &str, title: &str) -> bool {
        let title = title.trim();
        if title.is_empty() { return false; }
        let Some(connection) = self.connections.iter_mut().find(|c| c.get("id").and_then(Value::as_str) == Some(id)) else { return false; };
        if let Some(object) = connection.as_object_mut() {
            object.insert("title".to_string(), Value::String(title.to_string()));
            true
        } else { false }
    }

    /// Изменяет цвет связи, сохраняя остальные поля и неизвестные ключи.
    pub fn set_connection_color(&mut self, id: &str, color: &str) -> bool {
        let color = normalize_color(color);
        if color.is_empty() { return false; }
        let Some(connection) = self.connections.iter_mut().find(|c| c.get("id").and_then(Value::as_str) == Some(id)) else { return false; };
        if let Some(object) = connection.as_object_mut() {
            object.insert("color".to_string(), Value::String(color));
            true
        } else { false }
    }

    /// Привязывает связь к объекту мира либо снимает привязку.
    pub fn set_connection_world_object(&mut self, id: &str, world_object_id: Option<i64>) -> bool {
        let Some(connection) = self.connections.iter_mut().find(|c| c.get("id").and_then(Value::as_str) == Some(id)) else { return false; };
        if let Some(object) = connection.as_object_mut() {
            object.insert("world_object_id".to_string(), world_object_id.map(Value::from).unwrap_or(Value::Null));
            true
        } else { false }
    }

    /// Удаляет одну связь по её идентификатору.
    pub fn remove_connection(&mut self, id: &str) -> bool {
        let before = self.connections.len();
        self.connections.retain(|c| c.get("id").and_then(Value::as_str) != Some(id));
        self.connections.len() != before
    }

    /// Перенаправляет связь на другую существующую метку.
    pub fn retarget_connection(&mut self, id: &str, source: &str, target: &str) -> bool {
        if source == target || self.marker(source).is_none() || self.marker(target).is_none() { return false; }
        let Some(connection) = self.connections.iter_mut().find(|c| c.get("id").and_then(Value::as_str) == Some(id)) else { return false; };
        if let Some(object) = connection.as_object_mut() {
            object.insert("source_id".to_string(), Value::String(source.to_string()));
            object.insert("target_id".to_string(), Value::String(target.to_string()));
            true
        } else { false }
    }

    /// Возвращает все связи, в которых участвует указанная метка.
    pub fn connections_for_marker(&self, marker_id: &str) -> Vec<&Value> {
        self.connections.iter().filter(|c| {
            c.get("source_id").and_then(Value::as_str) == Some(marker_id)
                || c.get("target_id").and_then(Value::as_str) == Some(marker_id)
        }).collect()
    }

    /// Удаляет все связи, не затрагивая сами метки.
    pub fn clear_connections(&mut self) -> usize {
        let count = self.connections.len();
        self.connections.clear();
        count
    }

    pub fn add_drawing(&mut self, points: &[(f64, f64)]) {
        if points.is_empty() {
            return;
        }
        let points: Vec<[f64; 2]> = points.iter().map(|(x, y)| [*x, *y]).collect();
        self.drawings.push(json!({
            "points": points,
            "color": DRAWING_COLOR,
            "width": DRAWING_WIDTH,
        }));
    }

    /// Удаляет рисунок по индексу; возвращает false, если индекс вне диапазона.
    pub fn remove_drawing(&mut self, index: usize) -> bool {
        if index >= self.drawings.len() { return false; }
        self.drawings.remove(index);
        true
    }

    /// Заменяет коллекцию рисунков после проверки структуры точек.
    pub fn replace_drawings(&mut self, drawings: Vec<Value>) {
        self.drawings = drawings.into_iter().filter(|drawing| {
            drawing.get("points").and_then(Value::as_array).is_some_and(|points| !points.is_empty())
        }).collect();
    }

    /// Удаляет последний штрих; возвращает false, если рисунков нет.
    pub fn remove_last_drawing(&mut self) -> bool {
        self.drawings.pop().is_some()
    }

    pub fn clear_drawings(&mut self) {
        self.drawings.clear();
    }
}

/// Цвет штриха из сохранённой записи; некорректное значение заменяется на цвет Python по умолчанию.
pub fn drawing_color(drawing: &Value) -> String {
    drawing.get("color").and_then(Value::as_str)
        .filter(|value| value.len() == 7 && value.starts_with('#') && value[1..].chars().all(|c| c.is_ascii_hexdigit()))
        .unwrap_or(DRAWING_COLOR).to_string()
}

/// Толщина штриха из записи; защищает от NaN, бесконечности и непрактичных значений.
pub fn drawing_width(drawing: &Value) -> f64 {
    drawing.get("width").and_then(Value::as_f64)
        .filter(|width| width.is_finite() && *width > 0.0)
        .map(|width| width.clamp(0.5, 40.0))
        .unwrap_or(DRAWING_WIDTH)
}

/// Точки рисунка для отрисовки (битые точки пропускаются).
pub fn drawing_points(drawing: &Value) -> Vec<(f64, f64)> {
    drawing
        .get("points")
        .and_then(Value::as_array)
        .map(|points| {
            points
                .iter()
                .filter_map(|p| {
                    let a = p.as_array()?;
                    Some((a.first()?.as_f64()?, a.get(1)?.as_f64()?))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Идентификаторы меток, которые связывает связь.
pub fn connection_ends(connection: &Value) -> Option<(String, String)> {
    Some((
        connection.get("source_id")?.as_str()?.to_string(),
        connection.get("target_id")?.as_str()?.to_string(),
    ))
}
