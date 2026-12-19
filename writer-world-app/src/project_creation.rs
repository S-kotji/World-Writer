//! Native project creation transitions. A shell/storage stall cannot pin the UI reducer.
use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use iced::window::raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawWindowHandle, WindowHandle,
};
use iced::{window, Task};
use writer_world_core::{models::PageKind, storage::ProjectDatabase};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Phase {
    Choosing,
    Creating,
}

pub(super) struct Created {
    pub db: ProjectDatabase,
    pub page_id: i64,
}

// Iced's public Message enum is clonable; the SQLite connection itself is not.
// This transfers a single owning connection from the blocking worker to the UI.
#[derive(Clone)]
pub(super) struct Reply(Arc<Mutex<Option<Result<Created, String>>>>);

impl fmt::Debug for Reply {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        out.write_str("ProjectCreationReply")
    }
}

impl Reply {
    pub fn from_result(result: Result<Created, String>) -> Self {
        Self(Arc::new(Mutex::new(Some(result))))
    }

    pub fn take(self) -> Option<Result<Created, String>> {
        self.0.lock().ok()?.take()
    }
}

// rfd 0.15 wants both handle traits, while Iced 0.13 gives a borrowed native window handle.
struct WindowsOwner<'a>(WindowHandle<'a>);

impl HasWindowHandle for WindowsOwner<'_> {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        Ok(self.0)
    }
}

impl HasDisplayHandle for WindowsOwner<'_> {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        Ok(DisplayHandle::windows())
    }
}

fn save_dialog() -> rfd::AsyncFileDialog {
    rfd::AsyncFileDialog::new()
        .set_title("Создать новый проект Writer World")
        .add_filter("Проект Writer World", &["nw"])
        .set_file_name("Мой проект.nw")
}

fn pick_path(dialog: rfd::AsyncFileDialog) -> Task<Option<PathBuf>> {
    Task::perform(async move { dialog.save_file().await }, |file| {
        file.map(|file| file.path().to_path_buf())
    })
}

pub(super) fn pick_destination(owner: Option<window::Id>) -> Task<Option<PathBuf>> {
    if let Some(id) = owner {
        window::run_with_handle(id, |handle| {
            let dialog = save_dialog();
            if matches!(handle.as_raw(), RawWindowHandle::Win32(_)) {
                dialog.set_parent(&WindowsOwner(handle))
            } else {
                dialog
            }
        }).then(pick_path)
    } else {
        pick_path(save_dialog())
    }
}

pub(super) fn normalized_path(mut path: PathBuf) -> PathBuf {
    if path.extension().map_or(true, |ext| !ext.eq_ignore_ascii_case("nw")) {
        path.set_extension("nw");
    }
    path
}

fn existing_file(path: &Path) -> String {
    format!("Файл «{}» уже существует. Выберите другое имя или откройте существующий проект.", path.display())
}

pub(super) fn create_at(path: PathBuf) -> Result<Created, String> {
    let path = normalized_path(path);
    // symlink_metadata also treats a dangling symlink as an occupied filename.
    match std::fs::symlink_metadata(&path) {
        Ok(_) => return Err(existing_file(&path)),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(error) => return Err(format!("Не удалось проверить «{}»: {error}", path.display())),
    }

    // Create a complete database next to the destination and atomically install it
    // without replacing anything. Checking exists() alone does not close the race.
    let folder = path.parent().filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let working = tempfile::Builder::new().prefix(".writer-world-new-").suffix(".nw")
        .tempfile_in(folder)
        .map_err(|error| format!("Не удалось создать проект «{}»: {error}", path.display()))?
        .into_temp_path();
    let db = ProjectDatabase::open(&working)
        .map_err(|error| format!("Не удалось создать базу проекта «{}»: {error}", path.display()))?;
    let page_id = db.create_page("Новая страница", PageKind::Page, None)
        .map_err(|error| format!("Не удалось создать первую страницу: {error}"))?;
    db.close().map_err(|error| format!("Не удалось завершить создание базы: {error}"))?;

    working.persist_noclobber(&path).map_err(|error| {
        if error.error.kind() == ErrorKind::AlreadyExists {
            existing_file(&path)
        } else {
            format!("Не удалось сохранить новый проект «{}»: {}", path.display(), error.error)
        }
    })?;
    let db = ProjectDatabase::open(&path).map_err(|error|
        format!("Проект «{}» создан, но открыть его не удалось: {error}", path.display()))?;
    Ok(Created { db, page_id })
}

pub(super) async fn create_on_worker(path: PathBuf) -> Reply {
    let (send, receive) = iced::futures::channel::oneshot::channel();
    let worker = std::thread::Builder::new().name("ww-create-project".into()).spawn(move || {
        let _ = send.send(create_at(path));
    });
    let result = match worker {
        Ok(_) => receive.await.unwrap_or_else(|_| Err("Создание проекта прервалось. Попробуйте ещё раз.".into())),
        Err(error) => Err(format!("Не удалось запустить создание проекта: {error}")),
    };
    Reply::from_result(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn creates_and_reopens_a_new_cyrillic_filename_in_each_supported_form() {
        let dir = tempfile::tempdir().unwrap();
        for (requested, expected) in [
            ("Мой проект.nv", "Мой проект.nw"),
            ("Без расширения", "Без расширения.nw"),
            ("Верхний.NW", "Верхний.NW"),
            ("Обычный.nw", "Обычный.nw"),
            // Windows native dialogue may already append the selected suffix.
            ("Имя.nv.nw", "Имя.nv.nw"),
        ] {
            let created = create_at(dir.path().join(requested)).unwrap();
            let dest = dir.path().join(expected);
            assert_eq!(created.db.path(), dest);
            let page = created.db.get_page(created.page_id).unwrap().unwrap();
            assert_eq!(page.title, "Новая страница");
            created.db.close().unwrap();
            let reopened = ProjectDatabase::open(&dest).unwrap();
            assert_eq!(reopened.list_pages().unwrap().len(), 1);
            assert_eq!(reopened.connection().query_row("PRAGMA integrity_check", [], |row| row.get::<_, String>(0)).unwrap(), "ok");
        }
        assert!(!dir.path().join("Мой проект.nv").exists());
    }

    #[test]
    fn direct_and_normalized_collisions_do_not_change_any_existing_bytes_or_pages() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("Проект.nw");
        let project = create_at(existing.clone()).unwrap();
        project.db.create_page("Существующий текст", PageKind::Page, None).unwrap();
        project.db.close().unwrap();
        let before = fs::read(&existing).unwrap();
        for requested in [existing.clone(), dir.path().join("Проект.nv")] {
            let Err(error) = create_at(requested) else { panic!("opened existing project as new") };
            assert!(error.contains("уже существует"), "{error}");
        }
        assert_eq!(fs::read(&existing).unwrap(), before);
        assert_eq!(ProjectDatabase::open(&existing).unwrap().list_pages().unwrap().len(), 2);
    }

    #[test]
    fn concurrent_creates_publish_only_one_valid_project() {
        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("Одно имя.nw");
        let gate = Arc::new(std::sync::Barrier::new(4));
        let workers = (0..4).map(|_| {
            let (gate, name) = (gate.clone(), dest.clone());
            std::thread::spawn(move || { gate.wait(); create_at(name).is_ok() })
        }).collect::<Vec<_>>();
        let count = workers.into_iter().map(|worker| worker.join().unwrap()).filter(|ok| *ok).count();
        assert_eq!(count, 1);
        assert_eq!(ProjectDatabase::open(dest).unwrap().list_pages().unwrap().len(), 1);
        assert_eq!(fs::read_dir(dir.path()).unwrap().filter_map(Result::ok)
            .filter(|f| f.file_name().to_string_lossy().starts_with(".writer-world-new-")).count(), 0);
    }

    #[test]
    fn invalid_destination_is_visible_and_leaves_no_fake_project() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("Несуществующая папка");
        let dest = parent.join("Проект.nw");
        let Err(error) = create_at(dest.clone()) else { panic!("created in missing folder") };
        assert!(error.contains("Не удалось"), "{error}");
        assert!(!dest.exists() && !parent.exists());
    }
}
