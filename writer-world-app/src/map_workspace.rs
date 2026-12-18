//! Interactive tools and inspector for the map. All tool/viewport state is transient:
//! opening a map or cancelling a gesture does not change the stored map.
use super::*;
use iced::widget::column;

#[derive(Default, Debug)]
pub(super) struct MapStudio {
    pub read_error: Option<String>,
    pub save_error: Option<String>,
    pub needs_file: bool,
    pub placing: bool,
    pub folded: bool,
    pub details: bool,
    pub viewport: std::cell::Cell<Option<Size>>,
    pub confirm: Option<MapRemoval>,
}

#[derive(Clone, Debug)]
pub(super) enum MapRemoval {
    Markers(Vec<String>),
    Route(String),
    Background,
    Drawings,
}

/// Preserve extension keys on the saved map and its markers (routes/brush strokes stay raw JSON).
/// Never resurrect a deliberately removed marker or old coordinate fields from a known key.
pub(super) fn keep_legacy_fields(mut current: Value, previous: Option<&Value>) -> Value {
    let Some((new, old)) = current.as_object_mut().zip(previous.and_then(Value::as_object)) else { return current; };
    let old_markers: HashMap<_,_> = old.get("markers").and_then(Value::as_array).into_iter().flatten()
        .filter_map(|m| Some((m.get("id")?.as_str()?,m.as_object()?))).collect();
    if let Some(markers) = new.get_mut("markers").and_then(Value::as_array_mut) {
        for marker in markers {
            let Some(fields) = marker.as_object_mut() else { continue; };
            let Some(old_fields) = fields.get("id").and_then(Value::as_str).and_then(|id|old_markers.get(id)) else { continue; };
            for (key,value) in *old_fields { if !fields.contains_key(key) { fields.insert(key.clone(),value.clone()); } }
        }
    }
    for (key,value) in old { if !new.contains_key(key) { new.insert(key.clone(),value.clone()); } }
    current
}

pub(super) fn readable(raw: Option<&Value>) -> bool {
    let Some(raw) = raw else { return true; };
    raw.is_object() && ["markers","connections","drawings"].iter().all(|key|
        raw.get(key).is_none_or(|v|v.as_array().is_some_and(|arr| arr.iter().all(Value::is_object))))
}

fn map_button<'a>(label: impl ToString, message: Message) -> button::Button<'a, Message> {
    button(text(label.to_string()).size(FONT_UI)).height(TOOL_BTN).padding([4,8]).style(ui_btn_style(false)).on_press(message)
}

fn chip<'a>(label: impl ToString, message: Message, active: bool) -> button::Button<'a, Message> {
    map_button(label, message).style(ui_btn_style(active))
}

fn hint<'a>(label: impl ToString) -> iced::widget::Text<'a> {
    text(label.to_string()).size(FONT_SMALL).color(pal_muted())
}

impl App {
    pub(super) fn cancel_map_tool(&mut self) {
        self.map_studio.placing = false;
        self.map_link_mode = false;
        self.map_link_from = None;
        self.map_drawing_mode = false;
        self.map_drawing_points.clear();
        self.map_drag = None;
        self.map_studio.confirm = None;
    }

    pub(super) fn start_map_route(&mut self, from: Option<String>) {
        self.cancel_map_tool();
        if self.map.markers.len() < 2 {
            self.status = "Для маршрута нужны хотя бы два места.".into();
            return;
        }
        self.map_link_mode = true;
        self.map_link_from = from.filter(|id| self.map.marker(id).is_some());
        self.status = self.map_tool_hint();
    }

    pub(super) fn select_map_route_end(&mut self, id: String) {
        if self.map.marker(&id).is_none() { return; }
        let Some(from) = self.map_link_from.clone() else {
            self.map_link_from = Some(id);
            self.status = self.map_tool_hint();
            return;
        };
        if from == id {
            self.status = "Это начало маршрута. Выберите другое место.".into();
            return;
        }
        if let Some(route) = self.map.add_connection(&from, &id, "") {
            self.map_context_select_connection(route);
            self.map_studio.folded = false;
            self.save_map();
        }
    }

    pub(super) fn map_viewport_size(&self) -> Size {
        self.map_studio.viewport.get().unwrap_or_else(|| Size::new(self.editor_width(), (self.window_h - 175.).max(120.)))
    }

    fn map_tool_hint(&self) -> String {
        if self.map_studio.placing { return "Новое место: щёлкните там, где оно должно появиться.".into(); }
        if self.map_drawing_mode { return "Кисть: рисуйте левой кнопкой. Штрих не соединяет места.".into(); }
        if self.map_link_mode {
            return match self.map_link_from.as_deref().and_then(|id| self.map.marker(id)) {
                Some(m) => format!("Маршрут · 2 из 2: от «{}» к какой метке?", m.title),
                None => "Маршрут · 1 из 2: укажите первую метку.".into()
            };
        }
        "Тяните пустое поле, чтобы сдвинуть карту. Колесо меняет масштаб.".into()
    }

    pub(super) fn propose_map_removal(&mut self, removal: MapRemoval) {
        self.cancel_map_tool();
        self.ctx = None;
        self.map_studio.confirm = Some(removal);
    }

    pub(super) fn apply_map_removal(&mut self) {
        match self.map_studio.confirm.take() {
            Some(MapRemoval::Markers(ids)) => {
                self.map_selected = None;
                self.map_multi = ids.into_iter().collect();
                self.delete_map_selection();
            }
            Some(MapRemoval::Route(id)) => {
                self.map_context_select_connection(id);
                self.delete_selected_map_connection();
            }
            Some(MapRemoval::Background) => self.clear_map_background(),
            Some(MapRemoval::Drawings) => {
                self.map.clear_drawings();
                self.map_drawing_points.clear();
                self.save_map();
            }
            None => (),
        }
    }

    pub(super) fn map_tools(&self) -> Element<'_, Message> {
        if let Some(error) = &self.map_studio.read_error {
            return row![hint(format!("Карта не прочитана: {error}")), map_button("Повторить", Message::MapReload)].spacing(8).into();
        }
        let active = self.map_studio.placing || self.map_drawing_mode || self.map_link_mode;
        let tools = row![
            chip("Обзор", Message::Tool(Tool::MapSelect), !active),
            chip("+ Место", Message::Tool(Tool::AddMarker), self.map_studio.placing),
            chip("Маршрут", Message::Tool(Tool::MapLink), self.map_link_mode),
            chip("Кисть", Message::Tool(Tool::MapDraw), self.map_drawing_mode),
            chip("Поиск", Message::MarkerBrowserToggle, self.browser_open),
            chip("Подписи", Message::ToggleMapLabels, self.map_labels_visible),
            chip("Свойства", Message::MapFoldInspector, !self.map_studio.folded),
        ].spacing(3).wrap();
        let zoom = row![
            map_button("-", Message::Tool(Tool::MapZoomOut)),
            map_button(format!("{}%",(self.map_zoom * 100.).round()), Message::Tool(Tool::MapZoomReset)),
            map_button("+", Message::Tool(Tool::MapZoomIn)), map_button("Вписать", Message::MapFitAll)
        ].spacing(3);
        let mut info = Row::new().spacing(6).align_y(iced::Alignment::Center);
        if let Some(pending) = &self.map_studio.confirm {
            let question = match pending {
                MapRemoval::Markers(ids) => format!("Удалить метки ({}) и их маршруты?", ids.len()),
                MapRemoval::Route(_) => "Удалить выбранный маршрут?".into(),
                MapRemoval::Background => "Убрать фон с карты?".into(),
                MapRemoval::Drawings => format!("Удалить все штрихи ({})?", self.map.drawings.len()),
            };
            info = info.push(text(question).size(FONT_UI)).push(map_button("Удалить", Message::MapRemovalConfirm))
                .push(map_button("Отмена", Message::Tool(Tool::MapSelect)));
        } else {
            info = info.push(zoom).push(hint(self.map_tool_hint()).width(Length::Fill));
            if active { info = info.push(map_button("Отмена", Message::Tool(Tool::MapSelect))); }
        }
        let mut bar = column![tools, info].spacing(4);
        if let Some(error) = &self.map_studio.save_error {
            bar = bar.push(row![hint(format!("Карта не сохранена: {error}")), map_button("Повторить", Message::MapTrySave)].spacing(6));
        }
        bar.into()
    }

    pub(super) fn map_workspace(&self) -> Element<'_, Message> {
        if self.map_studio.read_error.is_some() {
            return container(text("Карта недоступна для редактирования. Данные не изменены.")).center(Length::Fill).into();
        }
        iced::widget::responsive(move |size| self.map_panes(size)).into()
    }

    fn map_panes(&self, size: Size) -> Element<'_, Message> {
        let canvas = clipped_canvas(MapCanvas {
            map: &self.map, offset: self.map_offset, selected: self.map_selected.as_deref(),
            multi: &self.map_multi, zoom: self.map_zoom, show_labels: self.map_labels_visible,
            drawing_mode: self.map_drawing_mode, drawing_preview: &self.map_drawing_points,
            placing: self.map_studio.placing, linking: self.map_link_mode, link_from: self.map_link_from.as_deref(),
            selected_route: self.map_connection_selected.as_deref(), viewport: &self.map_studio.viewport,
            image_handles: &self.map_image_handles, image_sizes: &self.map_image_sizes,
            world_object_names: &self.map_world_object_names,
        });
        if self.map_studio.folded { return canvas; }
        let mut fields = Column::new().spacing(8).width(Length::Fill).padding(10);
        if self.browser_open {
            fields = fields.push(self.marker_browser_panel());
        } else if self.map_link_mode {
            fields = fields.push(hint("НОВЫЙ МАРШРУТ")).push(text("Соединить места").size(18))
                .push(hint(self.map_tool_hint()))
                .push(hint("Можно выбрать место щелчком по карте или найти его по имени."))
                .push(map_button("Найти место", Message::MarkerBrowserToggle))
                .push(map_button("Отмена", Message::Tool(Tool::MapSelect)));
        } else if let Some(m) = self.map_selected.as_deref().and_then(|id| self.map.marker(id)) {
            fields = fields.push(hint("ВЫБРАННАЯ МЕТКА")).push(text(&m.title).size(18))
                .push(text_input("Название места", &self.map_rename_text).on_input(Message::MapRenameInput)
                    .on_submit(Message::MapRenameSelected).padding(6).style(input_style))
                .push(row![map_button("Сохранить имя", Message::MapRenameSelected)].wrap())
                .push(map_button("Соединить с…",Message::MapContextStartLink(m.id.clone())).width(Length::Fill))
                .push(hint("Тип метки"))
                .push(Row::with_children(writer_world_core::map_model::MARKER_KINDS.iter().map(|(name, key)| {
                    chip(name, Message::MapSetKind(key.to_string()), m.kind == *key).into()
                })).spacing(3).wrap());
            fields = fields.push(chip("Оформление", Message::MapToggleDetails, self.map_studio.details));
            if self.map_studio.details {
                fields = fields.push(hint(map_marker_image_label(m)))
                    .push(map_button("Выбрать картинку…", Message::MapChooseMarkerImage));
                if !m.image_path.is_empty() { fields = fields.push(map_button("Убрать картинку", Message::MapClearMarkerImage)); }
                fields = fields.push(hint("Цвет метки"))
                    .push(text_input("#RRGGBB", &self.map_marker_color_input).on_input(Message::MapMarkerColorInput)
                        .on_submit(Message::MapMarkerColorApply).padding(6).style(input_style))
                    .push(row![map_button("Применить",Message::MapMarkerColorApply), map_button("По типу",Message::MapMarkerColorReset)].spacing(3).wrap())
                    .push(self.map_swatches(true));
            }
            fields = fields.push(map_button("Удалить метку…", Message::MapContextDeleteMarker(m.id.clone())));
        } else if let Some(route) = self.map_connection_selected.as_deref().and_then(|id| self.map.connection(id)) {
            fields = fields.push(hint("ВЫБРАННЫЙ МАРШРУТ")).push(text("Свойства пути").size(18))
                .push(text_input("Название маршрута", &self.map_connection_title).on_input(Message::MapConnectionTitleInput)
                    .on_submit(Message::MapConnectionRename).padding(6).style(input_style))
                .push(map_button("Сохранить имя", Message::MapConnectionRename))
                .push(hint("Первая метка"))
                .push(pick_list(self.map_marker_options(), Some(self.map_connection_source.clone()), Message::MapConnectionSource)
                    .width(Length::Fill).style(combo_style).menu_style(combo_menu_style))
                .push(hint("Вторая метка"))
                .push(pick_list(self.map_marker_options(), Some(self.map_connection_target.clone()), Message::MapConnectionTarget)
                    .width(Length::Fill).style(combo_style).menu_style(combo_menu_style))
                .push(hint("Объект мира"))
                .push(pick_list(self.map_connection_world_object_options(), Some(self.map_connection_world_object.clone()), Message::MapConnectionWorldObject)
                    .width(Length::Fill).style(combo_style).menu_style(combo_menu_style));
            if let Some(id) = route.get("world_object_id").and_then(Value::as_i64) {
                fields = fields.push(map_button("Открыть объект", Message::MapOpenWorldObject(id)));
            }
            fields = fields.push(chip("Цвет маршрута", Message::MapToggleDetails, self.map_studio.details));
            if self.map_studio.details {
                fields = fields.push(text_input("#RRGGBB", &self.map_connection_color_input).on_input(Message::MapConnectionColorInput)
                    .on_submit(Message::MapConnectionColorApply).padding(6).style(input_style))
                    .push(row![map_button("Применить",Message::MapConnectionColorApply), map_button("Сбросить",Message::MapConnectionColorReset)].spacing(3).wrap())
                    .push(self.map_swatches(false));
            }
            fields = fields.push(map_button("Удалить маршрут…", Message::MapConnectionDelete));
        } else {
            fields = fields.push(hint("КАРТА МИРА")).push(text("Атлас истории").size(20))
                .push(hint(format!("Меток: {}   ·   Маршрутов: {}", self.map.markers.len(), self.map.connections.len())))
                .push(text(if self.map.markers.is_empty() {"Начните с двух мест"} else {"Как работать с картой"}).size(15))
                .push(hint("1. Нажмите «+ Место» и укажите точку на карте."))
                .push(hint("2. Дайте ей название в свойствах."))
                .push(hint("3. Для маршрута выберите две метки. Маршрут можно открыть щелчком по линии."));
        }
        fields = fields.push(iced::widget::horizontal_rule(1)).push(hint("ФОН И ЗАМЕТКИ"))
            .push(map_button(if self.map.background_asset.is_empty() {"Добавить фон…"} else {"Заменить фон…"}, Message::MapChooseBackground));
        if !self.map.background_asset.is_empty() { fields = fields.push(map_button("Убрать фон…", Message::MapClearBackground)); }
        if !self.map.drawings.is_empty() {
            fields = fields.push(hint(format!("Штрихов: {}", self.map.drawings.len())))
                .push(map_button("Отменить штрих", Message::Tool(Tool::MapUndoDrawing)))
                .push(map_button("Очистить штрихи…", Message::Tool(Tool::MapClearDrawings)));
        }
        let panel = container(scrollable(fields)).style(|_| container::Style {
            background: Some(Background::Color(pal_panel())),
            border: Border {color: pal_border(), width: 1., ..Default::default()}, ..Default::default()
        });
        if size.width >= 460. { row![canvas, panel.height(Length::Fill).width(205)].into() }
        else { column![canvas, panel.width(Length::Fill).height((size.height * 0.4).min(205.))].into() }
    }

    fn map_swatches(&self, marker: bool) -> Element<'_, Message> {
        let colors: &[(&str, &str)] = if marker {
            &[("Бирюза","#2FAFA3"),("Охра","#D98A4E"),("Фиолетовый","#9876BD"),("Синий","#568FC5")]
        } else {
            &[("Синий","#4C91C7"),("Зелёный","#4E9A72"),("Красный","#D65A5A"),("Фиолетовый","#9670C2"),("Охра","#D98A4E"),("Бирюза","#2FAFA3")]
        };
        Row::with_children(colors.iter().map(|(name,col)| {
            let msg = if marker { Message::MapMarkerColorPreset(col.to_string()) } else { Message::MapConnectionColorPreset(col.to_string()) };
            tip(button(text("●").color(parse_color(col))).style(ui_btn_style(false)).padding([2,4]).on_press(msg), name, tooltip::Position::Top).into()
        })).spacing(2).wrap().into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn project() -> (tempfile::TempDir,App) {
        let dir = tempfile::tempdir().unwrap();
        let db = ProjectDatabase::open(dir.path().join("Атлас.nw")).unwrap();
        let id = db.create_page("Текст",PageKind::Page,None).unwrap();
        let (mut app,_) = App::new(); app.project=Some(OpenProject{db, page_id:id});
        app.map_view=true;
        (dir,app)
    }

    #[test]
    fn place_connect_rename_move_then_reopen_preserves_old_map_and_metadata() {
        let (_dir,mut app)=project();
        let db = &app.project.as_ref().unwrap().db;
        let old = json!({"future":{"weather":"rain"},"markers":[{
            "id":"a","title":"Башня","kind":"location","x":10.,"y":12.,"coordinate_anchor":"tip","image_path":"portrait.png","oldKey":17
        }],"connections":[],"drawings":[{"points":[[12.,10.]],"color":"#010203"}],"background_asset":"фон.png"});
        let key = format!("{}{}",writer_world_core::map_model::SETTING_KEY,db.map_suffix());
        db.set_project_setting(&key,&old).unwrap();
        app.map=MapData::load(db).unwrap();
        app.apply_tool(Tool::AddMarker);
        assert!(app.map_studio.placing); assert_eq!(app.map.markers.len(),1);
        let _=app.update(Message::MapAddMarkerAt{x:90.,y:100.});
        let new=app.map_selected.clone().unwrap();
        assert!(!app.map_studio.placing);
        app.map_rename_text="Архив".into(); app.rename_selected_marker();
        app.apply_tool(Tool::MapLink); app.map_press("a".into(),0.,0.); app.map_press("a".into(),0.,0.);
        assert!(app.map.connections.is_empty()); assert_eq!(app.map_link_from.as_deref(),Some("a"));
        app.map_press(new.clone(),0.,0.); let route=app.map_connection_selected.clone().unwrap();
        assert!(!app.map_link_mode); assert_eq!(app.map.connections.len(),1);
        app.map_connection_title="Восточная тропа".into(); app.rename_selected_map_connection();
        app.map_press(new.clone(),4.,6.); app.map_move(104.,209.); app.map_release();
        let db=&app.project.as_ref().unwrap().db;
        let saved=MapData::load(db).unwrap();
        assert_eq!(saved.drawings,old["drawings"].as_array().unwrap().clone());
        assert_eq!(saved.background_asset,"фон.png");
        let here=saved.marker(&new).unwrap(); assert_eq!((&here.title[..],here.x,here.y),("Архив",100.,203.));
        assert_eq!(saved.marker("a").unwrap().image_path,"portrait.png");
        assert_eq!(saved.connection(&route).unwrap()["title"],"Восточная тропа");
        let raw=db.get_project_setting(&key).unwrap().unwrap();
        assert_eq!(raw["future"],old["future"]); assert_eq!(raw["markers"][0]["oldKey"],17);
    }

    #[test]
    fn cancelling_every_tool_and_destructive_prompt_is_read_only() {
        let (_dir,mut app)=project();
        let a=app.map.add_marker("А","location",0.,0.); app.map.add_marker("Б","event",120.,50.);
        app.map.add_drawing(&[(0.,0.),(10.,10.)]); app.map.set_background_asset("фон");
        let before=app.map.to_value();
        for (tool, status) in [
            (Tool::AddMarker,"Добавление места отменено"),
            (Tool::MapLink,"Создание маршрута отменено"),
            (Tool::MapDraw,"Рисование выключено"),
        ] {
            app.apply_tool(tool);
            if app.map_link_mode { app.map_press(a.clone(),0.,0.); }
            if app.map_drawing_mode { let _=app.update(Message::MapDrawStart{x:0.,y:0.}); }
            app.on_key(Key::Named(Named::Escape),Modifiers::empty(),None);
            assert_eq!(app.status, status);
            assert!(!app.map_studio.placing && !app.map_link_mode && !app.map_drawing_mode);
            assert!(app.map_link_from.is_none() && app.map_drawing_points.is_empty());
            assert_eq!(app.map.to_value(),before);
        }
        for remove in [MapRemoval::Markers(vec![a]), MapRemoval::Drawings, MapRemoval::Background] {
            app.propose_map_removal(remove); app.cancel_map_tool();
            app.apply_map_removal(); assert_eq!(app.map.to_value(),before);
        }
    }

    #[test]
    fn fit_uses_actual_canvas_and_includes_drawings_without_moving_records() {
        let (_dir,mut app)=project();
        app.map.add_marker("Запад","location",100.,260.);
        app.map.add_drawing(&[(550.,-100.),(15000.,300.)]);
        let before=app.map.to_value();
        app.map_studio.viewport.set(Some(Size::new(490.,330.))); app.fit_map_content();
        for (x,y) in [(100.,260.),(550.,-100.),(15000.,300.)] {
            let (px,py)=(x*app.map_zoom+app.map_offset.0,y*app.map_zoom+app.map_offset.1);
            assert!((0. ..=490.).contains(&px) && (0. ..=330.).contains(&py));
        }
        assert_eq!(app.map.to_value(),before);
    }

    #[test]
    fn inspector_can_address_two_places_with_the_same_title() {
        let (_dir,mut app)=project();
        let a=app.map.add_marker("Склад","location",50.,50.);
        let b=app.map.add_marker("Склад","location",150.,50.);
        let labels=app.map_marker_options();
        assert_ne!(labels[0],labels[1]);
        assert_eq!(app.map_marker_id_from_label(&labels[0]),Some(a));
        assert_eq!(app.map_marker_id_from_label(&labels[1]),Some(b));
    }

    #[test]
    fn switching_away_from_brush_cancels_the_unfinished_stroke() {
        let (_dir,mut app)=project();
        app.apply_tool(Tool::MapDraw);
        let _=app.update(Message::MapDrawStart{x:100.,y:100.});
        let _=app.update(Message::MapDrawMove{x:140.,y:140.});
        app.apply_tool(Tool::MapSelect);
        let _=app.update(Message::MapDrawFinish);
        assert!(app.map.drawings.is_empty());
    }

    #[test]
    fn opening_an_empty_atlas_is_read_only_until_first_edit() {
        let (_dir,mut app)=project();
        app.refresh_pages(); let pages=app.pages.len(); app.load_map();
        assert_eq!(app.pages.len(),pages);
        assert!(app.active_map_file.is_none() && app.map_studio.needs_file);
        app.apply_tool(Tool::AddMarker); app.cancel_map_tool();
        assert_eq!(app.pages.len(),pages);
        app.add_marker_at(70.,80.);
        assert!(app.active_map_file.is_some()); assert_eq!(app.pages.len(),pages+1);
        assert_eq!(app.project.as_ref().map(|p| MapData::load(&p.db).unwrap().markers.len()), Some(1));
    }

    #[test]
    fn unsupported_map_records_are_not_overwritten() {
        let (_dir,mut app)=project(); app.refresh_pages(); app.load_map();
        let db=&app.project.as_ref().unwrap().db;
        let key=format!("{}{}",writer_world_core::map_model::SETTING_KEY,db.map_suffix());
        let invalid=json!({"markers":"not an array","special":42});db.set_project_setting(&key,&invalid).unwrap();
        app.load_map(); assert!(app.map_studio.read_error.is_some()); app.save_map();
        assert_eq!(app.project.as_ref().unwrap().db.get_project_setting(&key).unwrap(),Some(invalid));
    }
}

#[cfg(test)]
#[path = "map_viewport_tests.rs"]
mod viewport_tests;
