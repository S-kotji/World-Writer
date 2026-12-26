//! Локальное хранилище одного проекта Writer World (SQLite).
//!
//! Схема таблиц и версия схемы совпадают с Python-версией, поэтому проекты
//! открываются и там, и там.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use rusqlite::types::Value;
use rusqlite::{params, params_from_iter, Connection, OptionalExtension, Row};
use sha1::{Digest, Sha1};

use crate::error::{Error, Result};
use crate::models::*;
use crate::story_graph::Utterance;

pub const DEFAULT_CATEGORIES: [&str; 5] = ["Персонажи", "Локации", "Предметы", "Организации", "Крафты"];

/// Ошибка имени категории должна быть понятна пользователю; прочие ошибки SQLite не скрываем.
fn category_write_error(error: rusqlite::Error) -> Error {
    match &error {
        rusqlite::Error::SqliteFailure(code, _) if code.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE => {
            Error::validation("Категория с таким названием уже существует")
        }
        _ => Error::Sqlite(error),
    }
}

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS project_meta (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS pages (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    parent_id INTEGER NULL REFERENCES pages(id) ON DELETE CASCADE,
    node_type TEXT NOT NULL CHECK(node_type IN ('page', 'folder')),
    title TEXT NOT NULL,
    content TEXT NOT NULL DEFAULT '',
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS world_categories (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    name TEXT NOT NULL UNIQUE,
    is_default INTEGER NOT NULL DEFAULT 0,
    sort_order INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE IF NOT EXISTS world_objects (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    category_id INTEGER NOT NULL REFERENCES world_categories(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    short_description TEXT NOT NULL DEFAULT '',
    description TEXT NOT NULL DEFAULT '',
    image_path TEXT NOT NULL DEFAULT '',
    extra_json TEXT NOT NULL DEFAULT '{}',
    sort_order INTEGER NOT NULL DEFAULT 0,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS boards (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    title TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE IF NOT EXISTS board_cards (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    board_id INTEGER NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    card_type TEXT NOT NULL DEFAULT 'note',
    title TEXT NOT NULL DEFAULT 'Новая карточка',
    content TEXT NOT NULL DEFAULT '',
    x REAL NOT NULL DEFAULT 0,
    y REAL NOT NULL DEFAULT 0,
    width REAL NOT NULL DEFAULT 240,
    height REAL NOT NULL DEFAULT 150,
    color TEXT NOT NULL DEFAULT '#E8EDF3',
    linked_object_type TEXT NOT NULL DEFAULT '',
    linked_object_id INTEGER NULL,
    extra_json TEXT NOT NULL DEFAULT '{}'
);

CREATE TABLE IF NOT EXISTS board_connections (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    board_id INTEGER NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    source_card_id INTEGER NOT NULL REFERENCES board_cards(id) ON DELETE CASCADE,
    target_card_id INTEGER NOT NULL REFERENCES board_cards(id) ON DELETE CASCADE,
    connection_type TEXT NOT NULL DEFAULT 'arrow',
    label TEXT NOT NULL DEFAULT '',
    source_anchor TEXT NOT NULL DEFAULT 'right',
    target_anchor TEXT NOT NULL DEFAULT 'left'
);

CREATE TABLE IF NOT EXISTS story_variables (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    board_id INTEGER NOT NULL REFERENCES boards(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    value_type TEXT NOT NULL DEFAULT 'boolean',
    initial_value TEXT NOT NULL DEFAULT 'false',
    description TEXT NOT NULL DEFAULT '',
    UNIQUE(board_id, name)
);
";

/// Накопитель `SET col = ?` для динамических UPDATE.
#[derive(Default)]
struct SetClause {
    sets: Vec<String>,
    vals: Vec<Value>,
}

impl SetClause {
    fn push(&mut self, column: &str, value: Value) {
        self.sets.push(format!("{column} = ?"));
        self.vals.push(value);
    }

    fn text(&mut self, column: &str, value: &Option<String>) {
        if let Some(v) = value {
            self.push(column, Value::Text(v.clone()));
        }
    }

    fn real(&mut self, column: &str, value: Option<f64>) {
        if let Some(v) = value {
            self.push(column, Value::Real(v));
        }
    }

    fn run(self, conn: &Connection, table: &str, id: i64, touch_updated_at: bool) -> Result<()> {
        if self.sets.is_empty() {
            return Ok(());
        }
        self.run_affected(conn, table, id, touch_updated_at).map(|_| ())
    }

    fn run_affected(mut self, conn: &Connection, table: &str, id: i64, touch_updated_at: bool) -> Result<usize> {
        if touch_updated_at {
            self.sets.push("updated_at = CURRENT_TIMESTAMP".to_string());
        }
        self.vals.push(Value::Integer(id));
        let sql = format!("UPDATE {table} SET {} WHERE id = ?", self.sets.join(", "));
        Ok(conn.execute(&sql, params_from_iter(self.vals.iter()))?)
    }
}

fn opt_int(value: Option<i64>) -> Value {
    value.map_or(Value::Null, Value::Integer)
}

fn absolute_path(path: &Path) -> Result<PathBuf> {
    Ok(std::path::absolute(path)?)
}

fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
    let names = stmt
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(names)
}

fn page_from_row(row: &Row<'_>) -> rusqlite::Result<Page> {
    Ok(Page {
        id: row.get("id")?,
        parent_id: row.get("parent_id")?,
        node_type: row.get("node_type")?,
        title: row.get("title")?,
        content: row.get("content")?,
        sort_order: row.get("sort_order")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

fn category_from_row(row: &Row<'_>) -> rusqlite::Result<Category> {
    Ok(Category {
        id: row.get("id")?,
        name: row.get("name")?,
        is_default: row.get::<_, i64>("is_default")? != 0,
        sort_order: row.get("sort_order")?,
    })
}

fn world_object_from_row(row: &Row<'_>) -> rusqlite::Result<WorldObject> {
    Ok(WorldObject {
        id: row.get("id")?,
        category_id: row.get("category_id")?,
        name: row.get("name")?,
        short_description: row.get("short_description")?,
        description: row.get("description")?,
        image_path: row.get("image_path")?,
        extra_json: row.get("extra_json")?,
        sort_order: row.get("sort_order")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

fn board_from_row(row: &Row<'_>) -> rusqlite::Result<Board> {
    Ok(Board {
        id: row.get("id")?,
        title: row.get("title")?,
        created_at: row.get("created_at")?,
    })
}

fn card_from_row(row: &Row<'_>) -> rusqlite::Result<BoardCard> {
    Ok(BoardCard {
        id: row.get("id")?,
        board_id: row.get("board_id")?,
        card_type: row.get("card_type")?,
        title: row.get("title")?,
        content: row.get("content")?,
        x: row.get("x")?,
        y: row.get("y")?,
        width: row.get("width")?,
        height: row.get("height")?,
        color: row.get("color")?,
        linked_object_type: row.get("linked_object_type")?,
        linked_object_id: row.get("linked_object_id")?,
        extra_json: row.get("extra_json")?,
    })
}

fn connection_from_row(row: &Row<'_>) -> rusqlite::Result<BoardConnection> {
    Ok(BoardConnection {
        id: row.get("id")?,
        board_id: row.get("board_id")?,
        source_card_id: row.get("source_card_id")?,
        target_card_id: row.get("target_card_id")?,
        connection_type: row.get("connection_type")?,
        label: row.get("label")?,
        source_anchor: row.get("source_anchor")?,
        target_anchor: row.get("target_anchor")?,
    })
}

fn variable_from_row(row: &Row<'_>) -> rusqlite::Result<StoryVariable> {
    Ok(StoryVariable {
        id: row.get("id")?,
        board_id: row.get("board_id")?,
        name: row.get("name")?,
        value_type: row.get("value_type")?,
        initial_value: row.get("initial_value")?,
        description: row.get("description")?,
    })
}

fn is_valid_value_type(value: &str) -> bool {
    matches!(value, "boolean" | "number" | "text")
}

#[derive(Debug)]
pub struct ProjectDatabase {
    path: PathBuf,
    conn: Connection,
    /// Открытое «Пространство» (доска); `None` — первая доска проекта.
    active_board: std::cell::Cell<Option<i64>>,
    /// Ключ настроек открытой карты; пусто — исходная карта проекта.
    active_map: std::cell::RefCell<String>,
}

impl ProjectDatabase {
    pub fn set_active_board(&self, id: i64) {
        self.active_board.set(Some(id));
    }

    pub fn set_active_map(&self, suffix: &str) {
        *self.active_map.borrow_mut() = suffix.to_string();
    }

    pub fn map_suffix(&self) -> String {
        self.active_map.borrow().clone()
    }

    pub fn create_board(&self, title: &str) -> Result<i64> {
        self.conn.execute("INSERT INTO boards(title) VALUES(?1)", params![title])?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Открывает проект (создаёт, если файла нет) и при необходимости мигрирует схему.
    /// Повреждённый файл не изменяется: при ошибке соединение просто закрывается.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = absolute_path(path.as_ref())?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let conn = Connection::open(&path)?;
        let db = ProjectDatabase { path, conn, active_board: Default::default(), active_map: Default::default() };
        db.conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL;")?;
        db.initialize()?;
        Ok(db)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Прямой доступ к соединению (для диагностики и тестов).
    pub fn connection(&self) -> &Connection {
        &self.conn
    }

    fn initialize(&self) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute_batch(SCHEMA)?;
        // Миграция проектов ранних прототипов: старые стрелки получают точки привязки.
        let columns = table_columns(&tx, "board_connections")?;
        if !columns.iter().any(|c| c == "source_anchor") {
            tx.execute_batch("ALTER TABLE board_connections ADD COLUMN source_anchor TEXT NOT NULL DEFAULT 'right'")?;
        }
        if !columns.iter().any(|c| c == "target_anchor") {
            tx.execute_batch("ALTER TABLE board_connections ADD COLUMN target_anchor TEXT NOT NULL DEFAULT 'left'")?;
        }
        tx.execute("INSERT OR REPLACE INTO project_meta(key, value) VALUES('schema_version', '2')", [])?;
        let categories: i64 = tx.query_row("SELECT COUNT(*) FROM world_categories", [], |r| r.get(0))?;
        if categories == 0 {
            for (index, name) in DEFAULT_CATEGORIES.iter().enumerate() {
                tx.execute(
                    "INSERT INTO world_categories(name, is_default, sort_order) VALUES(?1, 1, ?2)",
                    params![*name, index as i64],
                )?;
            }
        }
        let boards: i64 = tx.query_row("SELECT COUNT(*) FROM boards", [], |r| r.get(0))?;
        if boards == 0 {
            tx.execute("INSERT INTO boards(title) VALUES(?1)", params!["Основная доска"])?;
        }
        tx.commit()?;
        Ok(())
    }

    /// Закрывает проект, сообщая об ошибке закрытия.
    pub fn close(self) -> Result<()> {
        self.conn.close().map_err(|(_, e)| Error::Sqlite(e))
    }

    // ---- Страницы ----------------------------------------------------------------

    pub fn list_pages(&self) -> Result<Vec<Page>> {
        let mut stmt = self.conn.prepare(
            "SELECT * FROM pages ORDER BY COALESCE(parent_id, 0), sort_order, title COLLATE NOCASE",
        )?;
        let rows = stmt.query_map([], page_from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get_page(&self, page_id: i64) -> Result<Option<Page>> {
        Ok(self
            .conn
            .query_row("SELECT * FROM pages WHERE id = ?1", params![page_id], page_from_row)
            .optional()?)
    }

    pub fn create_page(&self, title: &str, kind: PageKind, parent_id: Option<i64>) -> Result<i64> {
        let next: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM pages WHERE parent_id IS ?1",
            params![parent_id],
            |r| r.get(0),
        )?;
        let title = title.trim();
        let title = if title.is_empty() { "Без названия" } else { title };
        self.conn.execute(
            "INSERT INTO pages(parent_id, node_type, title, sort_order) VALUES(?1, ?2, ?3, ?4)",
            params![parent_id, kind.as_str(), title, next],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Inserts the copy and its content atomically. Folders are copied without children.
    pub fn duplicate_page(&self, source_id: i64, title: &str) -> Result<i64> {
        let inserted = self.conn.execute(
            "INSERT INTO pages(parent_id, node_type, title, content, sort_order)
             SELECT source.parent_id, source.node_type, ?2,
                    CASE WHEN source.node_type = 'folder' THEN '' ELSE source.content END,
                    (SELECT COALESCE(MAX(sibling.sort_order), -1) + 1
                     FROM pages AS sibling WHERE sibling.parent_id IS source.parent_id)
             FROM pages AS source WHERE source.id = ?1",
            params![source_id, title],
        )?;
        if inserted == 0 {
            return Err(Error::validation("Страница для копирования больше не существует."));
        }
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update_page(&self, page_id: i64, patch: &PagePatch) -> Result<()> {
        let mut set = SetClause::default();
        set.text("title", &patch.title);
        set.text("content", &patch.content);
        if let Some(parent) = patch.parent_id {
            set.push("parent_id", opt_int(parent));
        }
        if let Some(order) = patch.sort_order {
            set.push("sort_order", Value::Integer(order));
        }
        if let Some(kind) = patch.node_type {
            set.push("node_type", Value::Text(kind.as_str().to_string()));
        }
        if set.sets.is_empty() {
            return Ok(());
        }
        if set.run_affected(&self.conn, "pages", page_id, true)? == 0 {
            return Err(Error::validation("Страница не обновлена: запись отсутствует или изменение отклонено"));
        }
        Ok(())
    }

    pub fn page_exists(&self, page_id: i64) -> Result<bool> {
        Ok(self.conn.query_row("SELECT EXISTS(SELECT 1 FROM pages WHERE id = ?1)", [page_id], |r| r.get(0))?)
    }

    /// Explicit recovery of the editor buffer after its original row disappeared.
    /// The missing-row check and exact-content insert share one transaction.
    pub fn recover_deleted_page(&self, missing_id: i64, title: &str, content: &str) -> Result<i64> {
        let tx = self.conn.unchecked_transaction()?;
        let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM pages WHERE id = ?1)", [missing_id], |r| r.get(0))?;
        if exists {
            return Err(Error::validation("Исходная страница существует. Сохраните её обычным способом."));
        }
        let next: i64 = tx.query_row("SELECT COALESCE(MAX(sort_order), -1) + 1 FROM pages WHERE parent_id IS NULL", [], |r| r.get(0))?;
        let title = title.trim();
        let title = if title.is_empty() { "Восстановленная страница" } else { title };
        let affected = tx.execute("INSERT INTO pages(parent_id, node_type, title, content, sort_order) VALUES(NULL, 'page', ?1, ?2, ?3)",
            params![title, content, next])?;
        if affected != 1 {
            return Err(Error::validation("Не удалось создать восстановленную страницу"));
        }
        let id = tx.last_insert_rowid();
        let actual: Option<Page> = tx.query_row("SELECT * FROM pages WHERE id = ?1", [id], page_from_row).optional()?;
        if id == missing_id || !actual.is_some_and(|p| p.content == content && p.node_type == "page" && p.title == title
            && p.parent_id.is_none() && p.sort_order == next) {
            return Err(Error::validation("Не удалось проверить содержимое восстановленной страницы"));
        }
        tx.commit()?;
        Ok(id)
    }

    /// User-requested tree deletion. Never delete the last ordinary text page,
    /// and never mistake an externally missing active row for a local deletion.
    /// Return the exact replacement only if this deletion removes the active page.
    pub fn delete_page_preserving_editor(&self, page_id: i64, active_id: i64) -> Result<Option<Page>> {
        let tx = self.conn.unchecked_transaction()?;
        let active_exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM pages WHERE id = ?1)", [active_id], |r| r.get(0))?;
        if !active_exists {
            return Err(Error::validation("Текущая страница отсутствует"));
        }
        let (active_removed, replacement): (bool, Option<i64>) = tx.query_row(
            "WITH RECURSIVE removed(id) AS (
                SELECT id FROM pages WHERE id = ?1
                UNION SELECT p.id FROM pages p JOIN removed r ON p.parent_id = r.id
             )
             SELECT EXISTS(SELECT 1 FROM removed WHERE id = ?2),
                (SELECT id FROM pages WHERE node_type = 'page' AND substr(content, 1, 3) <> 'ww:'
                 AND id NOT IN (SELECT id FROM removed)
                 ORDER BY COALESCE(parent_id, 0), sort_order, title COLLATE NOCASE LIMIT 1)",
            params![page_id, active_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let Some(replacement_id) = replacement else {
            return Err(Error::validation("Нельзя удалить последнюю текстовую страницу проекта"));
        };
        if tx.execute("DELETE FROM pages WHERE id = ?1", [page_id])? != 1 {
            return Err(Error::validation("Элемент не найден или удаление отклонено"));
        }
        let (target_exists, active_exists): (bool, bool) = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pages WHERE id = ?1), EXISTS(SELECT 1 FROM pages WHERE id = ?2)",
            params![page_id, active_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        if target_exists || active_exists == active_removed {
            return Err(Error::validation("Не удалось проверить удаление страницы"));
        }
        let replacement = if active_removed {
            Some(tx.query_row("SELECT * FROM pages WHERE id = ?1 AND node_type = 'page' AND substr(content, 1, 3) <> 'ww:'",
                [replacement_id], page_from_row).optional()?
                .ok_or_else(|| Error::validation("Не удалось проверить оставшуюся текстовую страницу"))?)
        } else {
            // Deleting another file must not load a potentially huge chapter body.
            let remains: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM pages WHERE id = ?1 AND node_type = 'page' AND substr(content, 1, 3) <> 'ww:')",
                [replacement_id], |r| r.get(0))?;
            if !remains { return Err(Error::validation("Не удалось проверить оставшуюся текстовую страницу")); }
            None
        };
        tx.commit()?;
        Ok(replacement)
    }

    fn sibling_ids(&self, parent: Option<i64>) -> Result<Vec<i64>> {
        let mut stmt = self.conn.prepare(
            "SELECT id FROM pages WHERE parent_id IS ?1 ORDER BY sort_order, title COLLATE NOCASE, id",
        )?;
        let ids = stmt
            .query_map(params![parent], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(ids)
    }

    /// Переносит страницу или папку в папку либо меняет порядок среди соседей.
    /// `index` — итоговая позиция в списке соседей (`None` — в конец). Циклы папок запрещены.
    pub fn move_page(&self, page_id: i64, parent_id: Option<i64>, index: Option<usize>) -> Result<()> {
        let source = self
            .get_page(page_id)?
            .ok_or_else(|| Error::validation("Элемент для перемещения не найден."))?;

        if let Some(destination) = parent_id {
            match self.get_page(destination)? {
                Some(folder) if folder.node_type == "folder" => {}
                _ => return Err(Error::validation("Перемещать элементы можно только внутрь существующей папки.")),
            }
            let mut seen: HashSet<i64> = HashSet::new();
            let mut ancestor = Some(destination);
            while let Some(ancestor_id) = ancestor {
                if ancestor_id == page_id {
                    return Err(Error::validation("Нельзя переместить папку внутрь самой себя или её потомка."));
                }
                if !seen.insert(ancestor_id) {
                    break; // защита от цикла в повреждённых данных
                }
                ancestor = self.get_page(ancestor_id)?.and_then(|a| a.parent_id);
            }
        }

        let old_parent_id = source.parent_id;
        let old_siblings = self.sibling_ids(old_parent_id)?;
        let mut new_siblings = if old_parent_id == parent_id {
            old_siblings.clone()
        } else {
            self.sibling_ids(parent_id)?
        };
        new_siblings.retain(|id| *id != page_id);
        let destination_index = index.map_or(new_siblings.len(), |i| i.min(new_siblings.len()));
        new_siblings.insert(destination_index, page_id);

        let tx = self.conn.unchecked_transaction()?;
        if old_parent_id != parent_id {
            tx.execute(
                "UPDATE pages SET parent_id = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                params![parent_id, page_id],
            )?;
            for (order, sibling_id) in old_siblings.iter().enumerate() {
                if *sibling_id != page_id {
                    tx.execute(
                        "UPDATE pages SET sort_order = ?1 WHERE id = ?2",
                        params![order as i64, sibling_id],
                    )?;
                }
            }
        }
        for (order, sibling_id) in new_siblings.iter().enumerate() {
            tx.execute(
                "UPDATE pages SET sort_order = ?1, updated_at = CURRENT_TIMESTAMP WHERE id = ?2",
                params![order as i64, sibling_id],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_page(&self, page_id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM pages WHERE id = ?1", params![page_id])?;
        Ok(())
    }

    pub fn page_has_children(&self, page_id: i64) -> Result<bool> {
        let found: Option<i64> = self
            .conn
            .query_row("SELECT 1 FROM pages WHERE parent_id = ?1 LIMIT 1", params![page_id], |r| r.get(0))
            .optional()?;
        Ok(found.is_some())
    }

    // ---- Категории мира ----------------------------------------------------------

    pub fn list_categories(&self) -> Result<Vec<Category>> {
        let mut stmt = self
            .conn
            .prepare("SELECT * FROM world_categories ORDER BY sort_order, name COLLATE NOCASE")?;
        let rows = stmt.query_map([], category_from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn create_category(&self, name: &str) -> Result<i64> {
        let clean = name.trim();
        if clean.is_empty() {
            return Err(Error::validation("Название категории не может быть пустым"));
        }
        let next: i64 = self
            .conn
            .query_row("SELECT COALESCE(MAX(sort_order), -1) + 1 FROM world_categories", [], |r| r.get(0))?;
        self.conn.execute(
            "INSERT INTO world_categories(name, is_default, sort_order) VALUES(?1, 0, ?2)",
            params![clean, next],
        ).map_err(category_write_error)?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Переименовывает только пользовательские (не встроенные) категории.
    pub fn rename_category(&self, category_id: i64, name: &str) -> Result<()> {
        let clean = name.trim();
        if clean.is_empty() {
            return Err(Error::validation("Название категории не может быть пустым"));
        }
        self.conn.execute(
            "UPDATE world_categories SET name = ?1 WHERE id = ?2 AND is_default = 0",
            params![clean, category_id],
        ).map_err(category_write_error)?;
        Ok(())
    }

    /// Возвращает `false`, если категории нет или она встроенная.
    pub fn delete_category(&self, category_id: i64) -> Result<bool> {
        let is_default: Option<i64> = self
            .conn
            .query_row("SELECT is_default FROM world_categories WHERE id = ?1", params![category_id], |r| r.get(0))
            .optional()?;
        match is_default {
            None | Some(1) => Ok(false),
            Some(v) if v != 0 => Ok(false),
            Some(_) => {
                self.conn.execute("DELETE FROM world_categories WHERE id = ?1", params![category_id])?;
                Ok(true)
            }
        }
    }

    // ---- Объекты мира ------------------------------------------------------------

    pub fn list_world_objects(&self, category_id: i64) -> Result<Vec<WorldObject>> {
        let mut stmt = self.conn.prepare(
            "SELECT * FROM world_objects WHERE category_id = ?1 ORDER BY sort_order, name COLLATE NOCASE",
        )?;
        let rows = stmt
            .query_map(params![category_id], world_object_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn get_world_object(&self, object_id: i64) -> Result<Option<WorldObject>> {
        Ok(self
            .conn
            .query_row("SELECT * FROM world_objects WHERE id = ?1", params![object_id], world_object_from_row)
            .optional()?)
    }

    pub fn create_world_object(&self, category_id: i64, name: &str) -> Result<i64> {
        let next: i64 = self.conn.query_row(
            "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM world_objects WHERE category_id = ?1",
            params![category_id],
            |r| r.get(0),
        )?;
        let name = name.trim();
        let name = if name.is_empty() { "Без названия" } else { name };
        self.conn.execute(
            "INSERT INTO world_objects(category_id, name, sort_order) VALUES(?1, ?2, ?3)",
            params![category_id, name, next],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update_world_object(&self, object_id: i64, patch: &WorldObjectPatch) -> Result<()> {
        let mut set = SetClause::default();
        set.text("name", &patch.name);
        set.text("short_description", &patch.short_description);
        set.text("description", &patch.description);
        set.text("image_path", &patch.image_path);
        set.text("extra_json", &patch.extra_json);
        set.run(&self.conn, "world_objects", object_id, true)
    }

    pub fn delete_world_object(&self, object_id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM world_objects WHERE id = ?1", params![object_id])?;
        Ok(())
    }

    // ---- Файлы -------------------------------------------------------------------

    /// Копирует изображение рядом с проектом и возвращает путь относительно проекта.
    /// Имя строится из SHA-1 содержимого (считается кусками, без чтения файла целиком в память).
    pub fn add_asset(&self, source_path: impl AsRef<Path>) -> Result<String> {
        let source = absolute_path(source_path.as_ref())?;
        if !source.is_file() {
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                source.display().to_string(),
            )));
        }
        let project_stem = self
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let asset_dir_name = format!("{project_stem}_assets");
        let parent = self.path.parent().unwrap_or_else(|| Path::new("."));
        let asset_dir = parent.join(&asset_dir_name);
        fs::create_dir_all(&asset_dir)?;

        let mut hasher = Sha1::new();
        let mut file = fs::File::open(&source)?;
        let mut buffer = [0u8; 64 * 1024];
        loop {
            let read = file.read(&mut buffer)?;
            if read == 0 {
                break;
            }
            hasher.update(&buffer[..read]);
        }
        let digest: String = hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect();
        let short = &digest[..10];

        let stem = source
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let extension = source
            .extension()
            .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
            .unwrap_or_default();
        let file_name = format!("{stem}_{short}{extension}");
        let destination = asset_dir.join(&file_name);
        if !destination.exists() {
            fs::copy(&source, &destination)?;
        }
        Ok(Path::new(&asset_dir_name).join(&file_name).to_string_lossy().into_owned())
    }

    pub fn resolve_asset_path(&self, stored_path: &str) -> PathBuf {
        let path = Path::new(stored_path);
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            self.path.parent().unwrap_or_else(|| Path::new(".")).join(path)
        }
    }

    // ---- Настройки проекта (JSON в project_meta) ----------------------------------

    pub fn get_project_setting(&self, key: &str) -> Result<Option<serde_json::Value>> {
        let raw: Option<String> = self
            .conn
            .query_row("SELECT value FROM project_meta WHERE key = ?1", params![key], |r| r.get(0))
            .optional()?;
        Ok(raw.map(|raw| match serde_json::from_str::<serde_json::Value>(&raw) {
            Ok(value) => value,
            Err(_) => serde_json::Value::String(raw),
        }))
    }

    /// Commit the map workspace and optional exact file binding atomically.
    /// The merge hook sees the previous raw JSON in the same transaction, so the
    /// Beta.8 editor can preserve unknown legacy fields without an external read
    /// race. Other project settings keep their existing API and semantics.
    pub fn write_map_workspace_verified(
        &self, file_id: Option<i64>, value: serde_json::Value,
        merge: impl FnOnce(serde_json::Value, Option<&serde_json::Value>) -> Result<serde_json::Value>,
    ) -> Result<()> {
        self.write_bound_map_workspace(file_id, false, value, merge)
    }

    /// The pre-file atlas is a real legacy workspace, not a blank lazy map.
    /// Refuse to overwrite a newly created map file or resurrect a removed atlas.
    pub fn write_legacy_map_workspace_verified(
        &self, value: serde_json::Value,
        merge: impl FnOnce(serde_json::Value, Option<&serde_json::Value>) -> Result<serde_json::Value>,
    ) -> Result<()> {
        self.write_bound_map_workspace(None, true, value, merge)
    }

    fn write_bound_map_workspace(
        &self, file_id: Option<i64>, legacy: bool, value: serde_json::Value,
        merge: impl FnOnce(serde_json::Value, Option<&serde_json::Value>) -> Result<serde_json::Value>,
    ) -> Result<()> {
        let suffix = self.map_suffix();
        let key = format!("{}{}", crate::map_model::SETTING_KEY, suffix);
        let tx = self.conn.unchecked_transaction()?;
        if legacy {
            let competing_file: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM pages WHERE node_type = 'page' AND substr(content, 1, 7) = 'ww:map:')",
                [], |r| r.get(0))?;
            let flag: Option<String> = tx.query_row("SELECT value FROM project_meta WHERE key = 'ww_first_map'", [], |r| r.get(0)).optional()?;
            let legacy_retired = match flag.as_deref() {
                None => false,
                Some(raw) => serde_json::from_str::<bool>(raw).map_err(|_| Error::validation("Неизвестный формат признака первой карты"))?,
            };
            if !suffix.is_empty() || competing_file || legacy_retired {
                return Err(Error::validation("Атлас изменился. Откройте карту снова."));
            }
        }
        if let Some(id) = file_id {
            let marker = format!("ww:map:{suffix}");
            let exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM pages WHERE id = ?1 AND node_type = 'page' AND content = ?2)",
                params![id, marker], |r| r.get(0))?;
            if !exists {
                return Err(Error::validation("Исходная карта удалена или переназначена"));
            }
        }
        let previous_raw: Option<String> = tx.query_row(
            "SELECT value FROM project_meta WHERE key = ?1", [&key], |r| r.get(0)).optional()?;
        if legacy && previous_raw.is_none() {
            return Err(Error::validation("Исходный атлас удалён. Откройте карту снова."));
        }
        let previous = previous_raw.map(|raw| serde_json::from_str(&raw).unwrap_or_else(|_| serde_json::Value::String(raw)));
        let encoded = serde_json::to_string(&merge(value, previous.as_ref())?)?;
        let before = tx.total_changes();
        let affected = tx.execute(
            "INSERT INTO project_meta(key, value) VALUES(?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![&key, &encoded],
        )?;
        let exact: Option<bool> = tx.query_row("SELECT value = ?2 FROM project_meta WHERE key = ?1",
            params![&key, &encoded], |r| r.get(0)).optional()?;
        if affected != 1 || exact != Some(true) || tx.total_changes().checked_sub(before) != Some(1) {
            return Err(Error::validation("Запись карты не сохранена: изменение отклонено"));
        }
        tx.commit()?;
        Ok(())
    }

    /// Create a map file and retirement flag atomically. An optional initial
    /// workspace is the first actual mutation of a blank atlas; its file,
    /// flag and content must either all be committed or all be rolled back.
    pub fn create_map_file_verified(&self, parent_id: Option<i64>, initial: Option<serde_json::Value>) -> Result<(i64, String)> {
        let tx = self.conn.unchecked_transaction()?;
        let existing: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM pages WHERE node_type = 'page' AND substr(content, 1, 7) = 'ww:map:')",
            [], |r| r.get(0))?;
        let flag: Option<String> = tx.query_row("SELECT value FROM project_meta WHERE key = 'ww_first_map'", [], |r| r.get(0)).optional()?;
        let retired = match flag.as_deref() {
            None => false,
            Some(raw) => serde_json::from_str::<bool>(raw).map_err(|_| Error::validation("Неизвестный формат признака первой карты"))?,
        };
        if initial.is_some() && existing {
            return Err(Error::validation("Файл карты уже появился. Откройте карту снова."));
        }
        let first = !retired && !existing;
        if initial.is_some() && first {
            let legacy_exists: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM project_meta WHERE key = ?1)",
                [crate::map_model::SETTING_KEY], |r| r.get(0))?;
            if legacy_exists {
                return Err(Error::validation("Атлас уже содержит данные. Откройте карту снова."));
            }
        }
        let sort_order: i64 = tx.query_row("SELECT COALESCE(MAX(sort_order), -1) + 1 FROM pages WHERE parent_id IS ?1",
            [parent_id], |r| r.get(0))?;
        let before = tx.total_changes();
        if tx.execute("INSERT INTO pages(parent_id, node_type, title, sort_order) VALUES(?1, 'page', 'Карта', ?2)",
            params![parent_id, sort_order])? != 1 {
            return Err(Error::validation("Файл карты не создан"));
        }
        let id = tx.last_insert_rowid();
        let suffix = if first { String::new() } else { format!(":{id}") };
        let marker = format!("ww:map:{suffix}");
        if tx.execute("UPDATE pages SET content = ?2 WHERE id = ?1", params![id, marker])? != 1
            || tx.execute("INSERT INTO project_meta(key, value) VALUES('ww_first_map', 'true') ON CONFLICT(key) DO UPDATE SET value = excluded.value", [])? != 1
        {
            return Err(Error::validation("Файл карты не сохранён"));
        }
        let mut expected_writes = 3;
        let mut expected_workspace = None;
        if let Some(value) = initial {
            let key = format!("{}{}", crate::map_model::SETTING_KEY, suffix);
            let encoded = serde_json::to_string(&value)?;
            // This must be a new workspace, not an upsert of somebody else's data.
            if tx.execute("INSERT INTO project_meta(key, value) VALUES(?1, ?2)", params![key, encoded])? != 1 {
                return Err(Error::validation("Данные новой карты не сохранены"));
            }
            expected_writes += 1;
            expected_workspace = Some((key, encoded));
        }
        let page = tx.query_row("SELECT * FROM pages WHERE id = ?1", [id], page_from_row).optional()?;
        let flag: Option<String> = tx.query_row("SELECT value FROM project_meta WHERE key = 'ww_first_map'", [], |r| r.get(0)).optional()?;
        let exact_workspace = match expected_workspace {
            Some((key, encoded)) => tx.query_row("SELECT value = ?2 FROM project_meta WHERE key = ?1", params![key, encoded], |r| r.get::<_, bool>(0)).optional()? == Some(true),
            None => true,
        };
        if !page.is_some_and(|p| p.node_type == "page" && p.title == "Карта" && p.parent_id == parent_id && p.sort_order == sort_order && p.content == marker)
            || flag.as_deref() != Some("true") || !exact_workspace
            || tx.total_changes().checked_sub(before) != Some(expected_writes)
        {
            return Err(Error::validation("Не удалось проверить создание файла карты"));
        }
        tx.commit()?;
        Ok((id, suffix))
    }

    pub fn set_project_setting(&self, key: &str, value: &serde_json::Value) -> Result<()> {
        let encoded = serde_json::to_string(value)?;
        self.conn.execute(
            "INSERT INTO project_meta(key, value) VALUES(?1, ?2) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, encoded],
        )?;
        Ok(())
    }

    // ---- Доски -------------------------------------------------------------------

    pub fn get_default_board(&self) -> Result<Option<Board>> {
        Ok(self
            .conn
            .query_row("SELECT * FROM boards ORDER BY (id = ?1) DESC, id LIMIT 1", params![self.active_board.get().unwrap_or(0)], board_from_row)
            .optional()?)
    }

    pub fn list_board_cards(&self, board_id: i64) -> Result<Vec<BoardCard>> {
        let mut stmt = self.conn.prepare("SELECT * FROM board_cards WHERE board_id = ?1 ORDER BY id")?;
        let rows = stmt.query_map(params![board_id], card_from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn create_board_card(&self, board_id: i64, title: &str, card_type: &str, x: f64, y: f64) -> Result<i64> {
        self.conn.execute(
            "INSERT INTO board_cards(board_id, card_type, title, x, y, width, height) \
             VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![board_id, card_type, title, x, y, 360.0_f64, 230.0_f64],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    /// Создаёт карточку диалога, карточки реплик и связи `next` одной транзакцией.
    /// Если любая вставка завершится ошибкой, SQLite откатит всю цепочку.
    pub fn create_dialogue_sequence(
        &self,
        board_id: i64,
        title: &str,
        purpose: &str,
        utterances: &[Utterance],
        start_x: f64,
        start_y: f64,
    ) -> Result<(i64, Vec<i64>)> {
        let title = title.trim();
        if title.is_empty() {
            return Err(Error::validation("Введите название диалога."));
        }
        if utterances.is_empty() {
            return Err(Error::validation("Добавьте хотя бы одну реплику."));
        }
        if !start_x.is_finite() || !start_y.is_finite() {
            return Err(Error::validation("Некорректное положение цепочки на доске."));
        }

        let dialogue_color = crate::story_graph::story_node_type("dialogue")
            .map(|info| info.color)
            .unwrap_or("#E2EAF4");
        let line_color = crate::story_graph::story_node_type("line")
            .map(|info| info.color)
            .unwrap_or("#E5EDF2");
        let dialogue_extra = serde_json::json!({
            "dialogue_purpose": purpose.trim(),
            "short_description": format!("Реплик в цепочке: {}", utterances.len()),
        });
        let dialogue_extra = serde_json::to_string(&dialogue_extra)?;

        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO board_cards(
                board_id, card_type, title, content, x, y, width, height, color,
                linked_object_type, linked_object_id, extra_json
             ) VALUES(?1, 'dialogue', ?2, '', ?3, ?4, 360, 230, ?5, '', NULL, ?6)",
            params![board_id, title, start_x, start_y, dialogue_color, dialogue_extra],
        )?;
        let dialogue_id = tx.last_insert_rowid();

        let mut line_ids = Vec::with_capacity(utterances.len());
        let mut previous_id = dialogue_id;
        // В приложении карточки имеют ширину 360 px; между карточками оставляем 110 px.
        let spacing_x = 470.0_f64;
        for (index, utterance) in utterances.iter().enumerate() {
            let line_title = format!("Реплика {}", index + 1);
            let extra = serde_json::json!({
                "speaker": utterance.speaker,
                "dialogue_text": utterance.dialogue_text,
                "stage_direction": utterance.stage_direction,
                "menu_text": "",
            });
            let extra = serde_json::to_string(&extra)?;
            let x = start_x + spacing_x * (index + 1) as f64;
            tx.execute(
                "INSERT INTO board_cards(
                    board_id, card_type, title, content, x, y, width, height, color,
                    linked_object_type, linked_object_id, extra_json
                 ) VALUES(?1, 'line', ?2, '', ?3, ?4, 360, 230, ?5, '', NULL, ?6)",
                params![board_id, line_title, x, start_y, line_color, extra],
            )?;
            let line_id = tx.last_insert_rowid();
            tx.execute(
                "INSERT INTO board_connections(
                    board_id, source_card_id, target_card_id, connection_type, label,
                    source_anchor, target_anchor
                 ) VALUES(?1, ?2, ?3, 'next', '', 'right', 'left')",
                params![board_id, previous_id, line_id],
            )?;
            line_ids.push(line_id);
            previous_id = line_id;
        }

        tx.commit()?;
        Ok((dialogue_id, line_ids))
    }

    pub fn update_board_card(&self, card_id: i64, patch: &BoardCardPatch) -> Result<()> {
        let mut set = SetClause::default();
        set.text("card_type", &patch.card_type);
        set.text("title", &patch.title);
        set.text("content", &patch.content);
        set.real("x", patch.x);
        set.real("y", patch.y);
        set.real("width", patch.width);
        set.real("height", patch.height);
        set.text("color", &patch.color);
        set.text("linked_object_type", &patch.linked_object_type);
        if let Some(linked) = patch.linked_object_id {
            set.push("linked_object_id", opt_int(linked));
        }
        set.text("extra_json", &patch.extra_json);
        set.run(&self.conn, "board_cards", card_id, false)
    }

    /// Сначала явно удаляет входящие и исходящие стрелки (это же чинит проекты ранних схем без каскадов).
    pub fn delete_board_card(&self, card_id: i64) -> Result<()> {
        let tx = self.conn.unchecked_transaction()?;
        tx.execute(
            "DELETE FROM board_connections WHERE source_card_id = ?1 OR target_card_id = ?1",
            params![card_id],
        )?;
        tx.execute("DELETE FROM board_cards WHERE id = ?1", params![card_id])?;
        tx.commit()?;
        Ok(())
    }

    pub fn list_board_connections(&self, board_id: i64) -> Result<Vec<BoardConnection>> {
        let mut stmt = self
            .conn
            .prepare("SELECT * FROM board_connections WHERE board_id = ?1 ORDER BY id")?;
        let rows = stmt
            .query_map(params![board_id], connection_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn create_board_connection(
        &self,
        board_id: i64,
        source_card_id: i64,
        target_card_id: i64,
        spec: &ConnectionSpec,
    ) -> Result<i64> {
        if source_card_id == target_card_id {
            return Err(Error::validation("Нельзя соединить карточку саму с собой"));
        }
        self.conn.execute(
            "INSERT INTO board_connections(\
             board_id, source_card_id, target_card_id, connection_type, label, source_anchor, target_anchor\
             ) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                board_id,
                source_card_id,
                target_card_id,
                spec.connection_type,
                spec.label,
                spec.source_anchor,
                spec.target_anchor
            ],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update_board_connection(&self, connection_id: i64, patch: &ConnectionPatch) -> Result<()> {
        let mut set = SetClause::default();
        set.text("connection_type", &patch.connection_type);
        set.text("label", &patch.label);
        set.text("source_anchor", &patch.source_anchor);
        set.text("target_anchor", &patch.target_anchor);
        set.run(&self.conn, "board_connections", connection_id, false)
    }

    pub fn delete_board_connection(&self, connection_id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM board_connections WHERE id = ?1", params![connection_id])?;
        Ok(())
    }

    // ---- Переменные сюжета ---------------------------------------------------------

    pub fn list_story_variables(&self, board_id: i64) -> Result<Vec<StoryVariable>> {
        let mut stmt = self.conn.prepare(
            "SELECT * FROM story_variables WHERE board_id = ?1 ORDER BY name COLLATE NOCASE, id",
        )?;
        let rows = stmt
            .query_map(params![board_id], variable_from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    pub fn create_story_variable(
        &self,
        board_id: i64,
        name: &str,
        value_type: &str,
        initial_value: &str,
        description: &str,
    ) -> Result<i64> {
        let clean_name = name.trim();
        let clean_type = value_type.trim().to_lowercase();
        if clean_name.is_empty() {
            return Err(Error::validation("Имя переменной не может быть пустым."));
        }
        if !is_valid_value_type(&clean_type) {
            return Err(Error::validation("Неизвестный тип переменной."));
        }
        self.conn.execute(
            "INSERT INTO story_variables(board_id, name, value_type, initial_value, description) \
             VALUES(?1, ?2, ?3, ?4, ?5)",
            params![board_id, clean_name, clean_type, initial_value, description],
        )?;
        Ok(self.conn.last_insert_rowid())
    }

    pub fn update_story_variable(&self, variable_id: i64, patch: &StoryVariablePatch) -> Result<()> {
        if let Some(name) = &patch.name {
            if name.trim().is_empty() {
                return Err(Error::validation("Имя переменной не может быть пустым."));
            }
        }
        if let Some(value_type) = &patch.value_type {
            if !is_valid_value_type(&value_type.to_lowercase()) {
                return Err(Error::validation("Неизвестный тип переменной."));
            }
        }
        let mut set = SetClause::default();
        set.text("name", &patch.name);
        set.text("value_type", &patch.value_type);
        set.text("initial_value", &patch.initial_value);
        set.text("description", &patch.description);
        set.run(&self.conn, "story_variables", variable_id, false)
    }

    pub fn delete_story_variable(&self, variable_id: i64) -> Result<()> {
        self.conn.execute("DELETE FROM story_variables WHERE id = ?1", params![variable_id])?;
        Ok(())
    }
}
