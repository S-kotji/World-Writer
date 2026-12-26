//! Измерение текста по настоящим шрифтам Windows (из C:\Windows\Fonts).
//!
//! Ширина считается по сумме ширин символов без кернинга. Если шрифт не найден,
//! используется приблизительная ширина, как в `FixedMeasurer`.

use std::path::PathBuf;
use std::sync::OnceLock;

use fontdue::{Font, FontSettings};

use crate::document::{CharStyle, DEFAULT_FONT_FAMILY, DEFAULT_FONT_SIZE_PT};
use crate::layout::TextMeasurer;

/// Семейство и файлы: обычный, полужирный, курсив, полужирный курсив.
const FAMILIES: [(&str, [&str; 4]); 7] = [
    ("Arial", ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"]),
    ("Times New Roman", ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"]),
    ("Calibri", ["calibri.ttf", "calibrib.ttf", "calibrii.ttf", "calibriz.ttf"]),
    ("Segoe UI", ["segoeui.ttf", "segoeuib.ttf", "segoeuii.ttf", "segoeuiz.ttf"]),
    ("Courier New", ["cour.ttf", "courbd.ttf", "couri.ttf", "courbi.ttf"]),
    ("Georgia", ["georgia.ttf", "georgiab.ttf", "georgiai.ttf", "georgiaz.ttf"]),
    ("Verdana", ["verdana.ttf", "verdanab.ttf", "verdanai.ttf", "verdanaz.ttf"]),
];

/// Одна известная гарнитура; сам файл читается и разбирается только при первом запросе.
struct FontSlot {
    path: PathBuf,
    loaded: OnceLock<Option<Font>>,
}

impl FontSlot {
    fn new(path: PathBuf) -> Self { Self { path, loaded: OnceLock::new() } }

    fn get(&self) -> Option<&Font> {
        // Missing or invalid faces are cached too. The same file is never retried during layout.
        self.loaded.get_or_init(|| {
            let bytes = std::fs::read(&self.path).ok()?;
            Font::from_bytes(bytes, FontSettings::default()).ok()
        }).as_ref()
    }
}

struct FontFamily {
    name: &'static str,
    faces: [FontSlot; 4],
}

/// Реестр поддерживаемых семейств и начертаний. Не разбирает файлы при создании.
pub struct FontSet {
    families: Vec<FontFamily>,
}

impl FontSet {
    /// Подготавливает пути к системным шрифтам без чтения файлов.
    pub fn load() -> FontSet {
        Self::from_directory(PathBuf::from(r"C:\Windows\Fonts"))
    }

    fn from_directory(dir: PathBuf) -> FontSet {
        let families = FAMILIES.iter().map(|(family, files)| FontFamily {
            name: family,
            faces: std::array::from_fn(|index| FontSlot::new(dir.join(files[index]))),
        }).collect();
        FontSet { families }
    }

    fn slot(&self, family: &str, bold: bool, italic: bool) -> Option<&FontSlot> {
        let index = usize::from(bold) + 2 * usize::from(italic);
        self.families.iter().find(|f| f.name == family).map(|f| &f.faces[index])
    }

    /// Шрифт для стиля; если нужного начертания нет — обычный того же семейства, затем Arial.
    fn get(&self, family: &str, bold: bool, italic: bool) -> Option<&Font> {
        let candidates = [(family, bold, italic), (family, false, false), (DEFAULT_FONT_FAMILY, false, false)];
        candidates.into_iter().find_map(|(name, b, i)| self.slot(name, b, i)?.get())
    }
}

/// Измеритель для раскладки: держит ссылку на загруженные шрифты.
pub struct FontMeasurer {
    fonts: std::sync::Arc<FontSet>,
}

impl FontMeasurer {
    pub fn new(fonts: std::sync::Arc<FontSet>) -> FontMeasurer {
        FontMeasurer { fonts }
    }

    fn px(style: &CharStyle) -> f32 {
        style.font_size_pt.unwrap_or(DEFAULT_FONT_SIZE_PT) * 4.0 / 3.0
    }
}

impl TextMeasurer for FontMeasurer {
    fn text_width(&self, text: &str, style: &CharStyle) -> f32 {
        let px = Self::px(style);
        let family = style.font_family.as_deref().unwrap_or(DEFAULT_FONT_FAMILY);
        match self.fonts.get(family, style.bold, style.italic) {
            Some(font) => text.chars().map(|c| font.metrics(c, px).advance_width).sum(),
            None => text.chars().count() as f32 * px * 0.5,
        }
    }

    fn line_height(&self, style: &CharStyle) -> f32 {
        let px = Self::px(style);
        let family = style.font_family.as_deref().unwrap_or(DEFAULT_FONT_FAMILY);
        match self.fonts.get(family, style.bold, style.italic) {
            Some(font) => font
                .horizontal_line_metrics(px)
                .map(|metrics| metrics.new_line_size)
                .unwrap_or(px * 1.2),
            None => px * 1.2,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::Path, sync::Arc};

    fn attempted(set: &FontSet) -> usize {
        set.families.iter().flat_map(|f| f.faces.iter()).filter(|slot| slot.loaded.get().is_some()).count()
    }

    #[test]
    fn font_registry_is_lazy_and_caches_missing_and_invalid_fallbacks() {
        let dir = tempfile::tempdir().unwrap();
        let set = Arc::new(FontSet::from_directory(dir.path().to_path_buf()));
        assert_eq!(attempted(&set), 0);
        // Write invalid font *after* initial construction: only the requested slots are inspected.
        std::fs::write(dir.path().join("timesbd.ttf"), b"not a font").unwrap();
        let m = FontMeasurer::new(set.clone());
        let style = CharStyle { font_family: Some("Times New Roman".into()), bold: true, ..Default::default() };
        assert_eq!(m.text_width("АБВ", &style), 24.0);
        assert_eq!(attempted(&set), 3); // Times bold, Times regular, Arial regular.
        for (family, bold, italic) in [("Times New Roman", true, false), ("Times New Roman", false, false), ("Arial", false, false)] {
            assert!(matches!(set.slot(family, bold, italic).unwrap().loaded.get(), Some(None)));
        }
        assert!(set.slot("Verdana", true, true).unwrap().loaded.get().is_none());
        let _ = m.line_height(&style);
        let _ = m.text_width("again", &style);
        assert_eq!(attempted(&set), 3);
        let unknown = CharStyle { font_family: Some("Unknown font".into()), italic: true, ..Default::default() };
        assert_eq!(m.text_width("abc", &unknown), 24.0);
        assert_eq!(attempted(&set), 3); // unknown family resolves only to the same cached Arial fallback
    }

    fn local_test_faces() -> Option<(PathBuf, PathBuf, PathBuf)> {
        let candidates = [
            (r"C:\Windows\Fonts\arial.ttf", r"C:\Windows\Fonts\arialbd.ttf", r"C:\Windows\Fonts\ariali.ttf"),
            ("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf", "/usr/share/fonts/truetype/dejavu/DejaVuSans-Oblique.ttf"),
        ];
        candidates.into_iter().find(|(regular, bold, italic)| [regular, bold, italic].iter().all(|path| Path::new(path).is_file()))
            .map(|(r,b,i)| (r.into(),b.into(),i.into()))
    }

    #[test]
    fn lazy_font_metrics_equal_direct_eager_reference_and_face_fallback_order() {
        let Some((regular, bold, italic)) = local_test_faces() else {
            eprintln!("No local test font files; missing-font fallback is covered separately");
            return;
        };
        let dir = tempfile::tempdir().unwrap();
        let set = Arc::new(FontSet::from_directory(dir.path().to_path_buf()));
        // Distinct regular and styled faces verify slot index mapping and fallback order.
        for (source, name) in [(&regular,"arial.ttf"),(&bold,"arialbd.ttf"),(&italic,"times.ttf")] {
            std::fs::copy(source, dir.path().join(name)).unwrap();
        }
        std::fs::write(dir.path().join("timesbi.ttf"), b"invalid").unwrap();
        assert_eq!(attempted(&set), 0);
        let m = FontMeasurer::new(set.clone());
        let eager = |path: &Path| Font::from_bytes(std::fs::read(path).unwrap(), FontSettings::default()).unwrap();
        let arial = eager(&regular);
        let arial_bold = eager(&bold);
        let times = eager(&italic);
        let text = "Проверка 123 — Text";
        for (style, reference) in [
            (CharStyle::default(), &arial),
            (CharStyle { bold: true, ..Default::default() }, &arial_bold),
            (CharStyle { italic: true, ..Default::default() }, &arial),
            (CharStyle { font_family: Some("Times New Roman".into()), bold: true, italic: true, font_size_pt: Some(19.0), ..Default::default() }, &times),
            (CharStyle { font_family: Some("Missing Family".into()), bold: true, ..Default::default() }, &arial),
        ] {
            let px = FontMeasurer::px(&style);
            let expected: f32 = text.chars().map(|c| reference.metrics(c, px).advance_width).sum();
            assert_eq!(m.text_width(text, &style), expected);
            let expected_height = reference.horizontal_line_metrics(px).map(|metrics| metrics.new_line_size).unwrap_or(px * 1.2);
            assert_eq!(m.line_height(&style), expected_height);
        }
        assert_eq!(attempted(&set), 5); // Arial regular/bold/italic (missing), Times regular/bold-italic (invalid)
        assert!(set.slot("Georgia", false, false).unwrap().loaded.get().is_none());
        // Missing/invalid slots remain cached, even if a file appears later during this process.
        std::fs::copy(&bold, dir.path().join("ariali.ttf")).unwrap();
        std::fs::copy(&bold, dir.path().join("timesbi.ttf")).unwrap();
        assert!(set.slot("Arial", false, true).unwrap().get().is_none());
        assert!(set.slot("Times New Roman", true, true).unwrap().get().is_none());
        eprintln!("Compared exact widths and line heights against eager faces from {:?}", regular);
    }

    #[test]
    fn concurrent_measurements_initialize_only_the_requested_face() {
        let dir = tempfile::tempdir().unwrap();
        let set = Arc::new(FontSet::from_directory(dir.path().to_path_buf()));
        std::thread::scope(|scope| {
            for _ in 0..8 {
                let m = FontMeasurer::new(set.clone());
                scope.spawn(move || assert_eq!(m.text_width("abc", &CharStyle::default()), 24.0));
            }
        });
        assert_eq!(attempted(&set), 1);
        assert!(matches!(set.slot("Arial", false, false).unwrap().loaded.get(), Some(None)));
    }
}
