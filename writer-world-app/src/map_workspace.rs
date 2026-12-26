//! Interactive tools and inspector for the map. All tool/viewport state is transient:
//! opening a map or cancelling a gesture does not change the stored map.
use super::*;
use iced::advanced::widget::{tree, Tree};
use iced::advanced::{layout, renderer, Clipboard, Layout, Shell, Widget};
use iced::widget::{column, TextInput};

const ICON_MAP_INSPECTOR: &[u8] = include_bytes!("../assets/icons/map-inspector.svg");
const ICON_MAP_FIT: &[u8] = include_bytes!("../assets/icons/map-fit.svg");


// Background must be drawn as a separate widget layer, not a second geometry in
// one Canvas: iced_wgpu batches the meshes of a layer before all its images.
struct MapBackground<'a> {
    zoom: f32,
    offset: (f32, f32),
    image: Option<(&'a ImageHandle, (u32, u32))>,
}

impl canvas::Program<Message> for MapBackground<'_> {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut frame = clipped_frame(renderer, bounds);
        frame.fill_rectangle(Point::ORIGIN, bounds.size(), if is_dark() { Color::from_rgb8(0x20,0x24,0x2A) } else { Color::from_rgb8(0xF7,0xF8,0xFA) });
        frame.translate(iced::Vector::new(self.offset.0, self.offset.1));
        let step = 40. * self.zoom.max(0.5);
        let color = if is_dark() { Color::from_rgb8(0x30,0x36,0x3E) } else { Color::from_rgb8(0xE7,0xEA,0xEE) };
        let (x0,y0) = (-self.offset.0,-self.offset.1);
        let mut x = graph_grid_origin(self.offset.0,step);
        while x < x0 + bounds.width { frame.fill_rectangle(Point::new(x,y0),Size::new(1.,bounds.height),color); x += step; }
        let mut y = graph_grid_origin(self.offset.1,step);
        while y < y0 + bounds.height { frame.fill_rectangle(Point::new(x0,y),Size::new(bounds.width,1.),color); y += step; }
        if let Some((handle,(width,height))) = self.image {
            let scale = (2400. / width.max(1) as f32).min(1600. / height.max(1) as f32).min(1.) * self.zoom;
            let size = Size::new(width as f32 * scale,height as f32 * scale);
            frame.draw_image(Rectangle::new(Point::ORIGIN,size),canvas::Image::new(handle.clone()).filter_method(iced::widget::image::FilterMethod::Linear));
        }
        vec![frame.into_geometry()]
    }
}

pub(super) struct RoutePath<'a> {
    pub data: &'a Value,
    pub points: Vec<Point>,
}

impl RoutePath<'_> {
    pub fn midpoint(&self) -> Point {
        if self.points.len() == 2 {
            Point::new((self.points[0].x + self.points[1].x) * 0.5, (self.points[0].y + self.points[1].y) * 0.5)
        } else {
            self.points[self.points.len() / 2]
        }
    }
}

fn route_endpoints(route: &Value) -> Option<(&str,&str)> {
    Some((route.get("source_id")?.as_str()?, route.get("target_id")?.as_str()?))
}

fn route_problem(route: &Value, ids: &HashSet<&str>) -> Option<&'static str> {
    if !route.get("id").and_then(Value::as_str).is_some_and(|id|!id.is_empty()) {
        return Some("нет идентификатора");
    }
    let source = route.get("source_id").and_then(Value::as_str).is_some_and(|id|ids.contains(id));
    let target = route.get("target_id").and_then(Value::as_str).is_some_and(|id|ids.contains(id));
    match (source,target) {
        (false,false) => Some("нет обеих меток"),
        (false,true) => Some("нет первой метки"),
        (true,false) => Some("нет второй метки"),
        (true,true) => None,
    }
}

/// Keep old route records intact. Lay out both A→B and B→A on separate screen-space
/// lanes from one canonical pair so a reversed route cannot pick the same curve.
pub(super) fn route_paths(map: &MapData, zoom: f32) -> Vec<RoutePath<'_>> {
    let markers: HashMap<_,_> = map.markers.iter().map(|m|(m.id.as_str(),m)).collect();
    let mut groups: HashMap<(&str,&str),Vec<usize>> = HashMap::new();
    let mut ready = Vec::new();
    for route in &map.connections {
        if !route.get("id").and_then(Value::as_str).is_some_and(|id|!id.is_empty()) { continue; }
        let Some((source,target)) = route_endpoints(route) else { continue; };
        let key = if source <= target {(source,target)} else {(target,source)};
        let (Some(a),Some(b)) = (markers.get(key.0),markers.get(key.1)) else { continue; };
        groups.entry(key).or_default().push(ready.len());
        ready.push((route, Point::new(a.x as f32 * zoom,a.y as f32 * zoom), Point::new(b.x as f32 * zoom,b.y as f32 * zoom)));
    }
    let mut lanes = vec![0.;ready.len()];
    for group in groups.values() {
        let center = (group.len() - 1) as f32 * 0.5;
        for (i,&j) in group.iter().enumerate() { lanes[j] = (i as f32 - center) * 24.; }
    }
    ready.into_iter().zip(lanes).map(|((data,a,b),lane)|RoutePath {data,points:route_curve(a,b,lane)}).collect()
}

fn route_curve(a: Point, b: Point, mut lane: f32) -> Vec<Point> {
    let (dx,dy) = (b.x-a.x,b.y-a.y);
    let distance = dx.hypot(dy);
    if lane == 0. && distance >= 25. { return vec![a,b]; }
    if distance < 25. { lane += if lane < 0. {-24.} else {24.}; }
    let (tx,ty) = if distance > 0.001 {(dx/distance,dy/distance)} else {(1.,0.)};
    let arm = (distance/3.).max(17.);
    let bend = lane * (4./3.);
    let c1 = Point::new(a.x + tx*arm - ty*bend, a.y + ty*arm + tx*bend);
    let c2 = Point::new(b.x - tx*arm - ty*bend, b.y - ty*arm + tx*bend);
    (0..=20).map(|i| {
        let t=i as f32/20.; let u=1.-t;
        let (a0,a1,a2,a3)=(u*u*u,3.*u*u*t,3.*u*t*t,t*t*t);
        Point::new(a0*a.x+a1*c1.x+a2*c2.x+a3*b.x,a0*a.y+a1*c1.y+a2*c2.y+a3*b.y)
    }).collect()
}

pub(super) fn nearest_route<'a>(paths: &[RoutePath<'a>], at: Point) -> Option<&'a Value> {
    paths.iter().rev().filter(|r| r.data.get("id").and_then(Value::as_str).is_some_and(|id|!id.is_empty()))
        .map(|r| {
            let distance = r.points.windows(2).map(|p|point_segment_distance(at,p[0],p[1])).fold(f32::INFINITY,f32::min);
            (distance,r.data)
        }).filter(|(distance,_)|*distance<=8.)
        .min_by(|(a,_),(b,_)|a.total_cmp(b)).map(|(_,data)|data)
}


#[derive(Default, Debug)]
pub(super) struct MapStudio {
    pub read_error: Option<String>,
    pub save_error: Option<String>,
    pub needs_file: bool,
    pub placing: bool,
    pub renaming: Option<String>,
    rename_error: Option<String>,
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
    PendingStroke,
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

/// Accept a click away without intercepting the target's action.
struct MarkerNameField<'a> {
    input: TextInput<'a, Message>,
    id: String,
}

impl Widget<Message, Theme, Renderer> for MarkerNameField<'_> {
    fn size(&self) -> Size<Length> { Widget::size(&self.input) }
    fn tag(&self) -> tree::Tag { self.input.tag() }
    fn state(&self) -> tree::State { self.input.state() }
    fn diff(&self, tree: &mut Tree) { self.input.diff(tree); }
    fn layout(&self, tree: &mut Tree, renderer: &Renderer, limits: &layout::Limits) -> layout::Node {
        Widget::layout(&self.input, tree, renderer, limits)
    }
    fn operate(&self, tree: &mut Tree, layout: Layout<'_>, renderer: &Renderer, op: &mut dyn iced::advanced::widget::Operation) {
        self.input.operate(tree, layout, renderer, op);
    }
    fn draw(&self, tree: &Tree, renderer: &mut Renderer, theme: &Theme, style: &renderer::Style,
            layout: Layout<'_>, cursor: mouse::Cursor, viewport: &Rectangle) {
        Widget::draw(&self.input, tree, renderer, theme, style, layout, cursor, viewport);
    }
    fn on_event(&mut self, tree: &mut Tree, event: Event, layout: Layout<'_>, cursor: mouse::Cursor,
                renderer: &Renderer, clipboard: &mut dyn Clipboard, shell: &mut Shell<'_, Message>,
                viewport: &Rectangle) -> event::Status {
        if matches!(&event, Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Left | mouse::Button::Right))
            | Event::Touch(iced::touch::Event::FingerPressed { .. }))
        {
            if !cursor.is_over(layout.bounds()) {
                shell.publish(Message::MapFinishRename { id: self.id.clone(), blur: true });
            } else if matches!(&event, Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right))) {
                return event::Status::Captured;
            }
        }
        if matches!(&event, Event::Window(iced::window::Event::Unfocused)) {
            shell.publish(Message::MapFinishRename { id: self.id.clone(), blur: true });
        }
        self.input.on_event(tree, event, layout, cursor, renderer, clipboard, shell, viewport)
    }
    fn mouse_interaction(&self, tree: &Tree, layout: Layout<'_>, cursor: mouse::Cursor,
                         viewport: &Rectangle, renderer: &Renderer) -> mouse::Interaction {
        self.input.mouse_interaction(tree, layout, cursor, viewport, renderer)
    }
}

fn name_input_id(id: &str) -> text_input::Id {
    text_input::Id::new(format!("map-marker-name-{id}"))
}

fn marker_name_bounds(anchor: Point, canvas: Size) -> Rectangle {
    let edge = 5.0_f32.min(canvas.width.min(canvas.height) * 0.25);
    let width = 204.0_f32.min((canvas.width - 2. * edge).max(0.));
    let height = 34.0_f32.min((canvas.height - 2. * edge).max(0.));
    let above = anchor.y - height - 19.;
    let y = if above >= edge { above } else { anchor.y + 19. };
    Rectangle::new(
        Point::new(
            (anchor.x - width * 0.5).clamp(edge, (canvas.width - width - edge).max(edge)),
            y.clamp(edge, (canvas.height - height - edge).max(edge)),
        ),
        Size::new(width, height),
    )
}

pub(super) fn leaves_name_edit(message: &Message) -> bool {
    matches!(message,
        Message::MapAddMarkerAt { .. } | Message::MapContextAt { .. } | Message::MapBeginRename(_) |
        Message::MapPress { .. } | Message::MapClusterPress { .. } | Message::MarkerPick(_) |
        Message::MapContextSelect(_) | Message::MapContextSelectConnection(_) |
        Message::MapContextStartLink(_) | Message::MapContextSelectAndImage(_) |
        Message::MapContextSelectAndClearImage(_) | Message::MapContextSetKind { .. } |
        Message::MapContextDeleteMarker(_) | Message::MapContextDeleteConnection(_) |
        Message::MapDeleteGroup(_) | Message::MapOpenWorldObject(_) |
        Message::MarkerBrowserToggle | Message::MapReload | Message::MapRemovalConfirm |
        Message::Tool(Tool::MapView | Tool::MapSelect | Tool::AddMarker | Tool::MapLink | Tool::MapDraw |
            Tool::CloseProject | Tool::Open | Tool::New | Tool::Quit) |
        Message::TreeAction(_) | Message::WindowCloseRequested(_) |
        Message::Tab(_) | Message::SelectTab(_) | Message::CloseTab(_) | Message::TreeSelect(_) |
        Message::CtxOpen(CtxMenu::MapMarker(_) | CtxMenu::MapEmpty { .. } | CtxMenu::MapConnection(_) | CtxMenu::MapCluster(_))
    )
}

impl App {
    pub(super) fn begin_marker_rename(&mut self, id: String) -> Task<Message> {
        if self.map_studio.read_error.is_some() { return Task::none(); }
        let Some(marker) = self.map.marker(&id) else { return Task::none(); };
        self.map_rename_text = marker.title.clone();
        self.map_studio.renaming = Some(id.clone());
        self.map_studio.rename_error = None;
        let size = self.map_viewport_size();
        let screen = Point::new(
            marker.x as f32 * self.map_zoom + self.map_offset.0,
            marker.y as f32 * self.map_zoom + self.map_offset.1,
        );
        if screen.x < 0. || screen.x > size.width || screen.y < 0. || screen.y > size.height {
            self.recenter_selected_map_marker();
        }
        text_input::focus(name_input_id(&id)).chain(text_input::select_all(name_input_id(&id)))
    }

    pub(super) fn update_marker_name(&mut self, id: &str, value: String) {
        if self.map_studio.renaming.as_deref() == Some(id) {
            self.map_rename_text = value;
            self.map_studio.rename_error = None;
        }
    }

    fn marker_name_preview(&self) -> Option<(&str, &str)> {
        let id = self.map_studio.renaming.as_deref()?;
        let draft = self.map_rename_text.trim();
        (!draft.is_empty()).then_some((id, draft))
    }

    pub(super) fn cancel_marker_rename(&mut self) {
        if self.map_studio.renaming.take().is_some() {
            self.map_rename_text.clear();
            self.map_studio.rename_error = None;
            self.status = "Название не изменено.".into();
        }
    }

    pub(super) fn finish_marker_rename(&mut self, blur: bool) -> bool {
        let Some(id) = self.map_studio.renaming.clone() else { return true; };
        if self.map_studio.read_error.is_some() || (blur && self.map_studio.rename_error.is_some()) {
            return false;
        }
        let Some(old_title) = self.map.marker(&id).map(|marker| marker.title.clone()) else {
            self.cancel_marker_rename();
            return true;
        };
        let title = self.map_rename_text.trim();
        if title.is_empty() {
            if blur { self.cancel_marker_rename(); return true; }
            self.status = "Название места не может быть пустым.".into();
            return false;
        }
        if title != old_title {
            self.map.rename_marker(&id, title);
            let earlier_save_error = self.map_studio.save_error.clone();
            if !self.save_map() {
                let error = self.map_studio.save_error.take().unwrap_or_else(|| self.status.clone());
                if let Some(marker) = self.map.markers.iter_mut().find(|marker| marker.id == id) {
                    marker.title = old_title;
                }
                self.map_studio.save_error = earlier_save_error;
                self.map_studio.rename_error = Some(format!("Имя не сохранено: {error}"));
                return false;
            }
            self.status = "Название места сохранено.".into();
        }
        self.map_studio.renaming = None;
        self.map_studio.rename_error = None;
        self.map_rename_text.clear();
        true
    }

    pub(super) fn cancel_map_tool(&mut self) {
        self.map_studio.placing = false;
        self.map_link_mode = false;
        self.map_link_from = None;
        self.map_drawing_mode = false;
        if self.pending_map_stroke.is_none() { self.map_drawing_points.clear(); }
        self.cancel_map_drag();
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
        if !self.map_mutation_allowed() { return; }
        let before = self.map.connections.len();
        if let Some(route) = self.map.add_connection(&from, &id, "") {
            if self.save_map() {
                self.map_context_select_connection(route);
                self.map_studio.folded = false;
            } else { self.map.connections.truncate(before); }
        }
    }

    pub(super) fn map_viewport_size(&self) -> Size {
        self.map_studio.viewport.get().unwrap_or_else(|| Size::new(self.editor_width(), (self.window_h - 175.).max(120.)))
    }

    fn map_tool_hint(&self) -> String {
        if self.map_studio.renaming.is_some() {
            return "Введите имя. Enter или щелчок вне поля сохраняет, Esc отменяет.".into();
        }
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
        if matches!(removal, MapRemoval::PendingStroke) && self.pending_map_stroke.is_none() { return; }
        if self.pending_map_stroke.is_some() && !matches!(removal, MapRemoval::PendingStroke) {
            self.status = "Сначала сохраните или отмените несохранённый штрих".into();
            return;
        }
        self.cancel_map_tool();
        self.ctx = None;
        self.map_studio.confirm = Some(removal);
    }

    pub(super) fn apply_map_removal(&mut self) {
        let Some(removal) = self.map_studio.confirm.take() else { return; };
        let success = match &removal {
            MapRemoval::Markers(ids) => self.delete_map_ids(ids.iter().cloned().collect()),
            MapRemoval::Route(id) => self.delete_map_connection_id(id),
            MapRemoval::Background => self.clear_map_background(),
            MapRemoval::Drawings => {
                if !self.map_mutation_allowed() { false }
                else {
                    let drawings = std::mem::take(&mut self.map.drawings);
                    if self.save_map() {
                        self.map_drawing_points.clear();
                        self.status = "Штрихи удалены".into();
                        true
                    } else { self.map.drawings = drawings; false }
                }
            }
            MapRemoval::PendingStroke => {
                self.pending_map_stroke = None;
                self.map_drawing_points.clear();
                self.map_studio.save_error = None;
                self.status = "Несохранённый штрих отменён".into();
                true
            }
        };
        if !success { self.map_studio.confirm = Some(removal); }
    }

    pub(super) fn map_tools(&self) -> Element<'_, Message> {
        if let Some(error) = &self.map_studio.read_error {
            return row![hint(format!("Карта не прочитана: {error}")), map_button("Повторить", Message::MapReload)].spacing(8).into();
        }
        let active = self.map_studio.placing || self.map_drawing_mode || self.map_link_mode;
        let icon = |bytes, label, action, selected| outlined_icon_button(bytes, label, action, selected, TOOL_BTN, TOOL_BTN);
        let tools = row![
            icon(ICON_SELECT, "Обзор: выбирать и двигать метки", Message::Tool(Tool::MapSelect), !active),
            icon(ICON_MARKER_NEW, "Добавить место", Message::Tool(Tool::AddMarker), self.map_studio.placing),
            icon(ICON_MARKER_LINK, "Соединить места маршрутом", Message::Tool(Tool::MapLink), self.map_link_mode),
            icon(ICON_MAP_DRAW, "Кисть: рисовать на карте", Message::Tool(Tool::MapDraw), self.map_drawing_mode),
            icon(ICON_SEARCH, "Поиск мест (Ctrl+F)", Message::MarkerBrowserToggle, self.browser_open),
            icon(if self.map_labels_visible { ICON_LABELS_ON } else { ICON_LABELS_OFF },
                if self.map_labels_visible { "Скрыть подписи" } else { "Показать подписи" },
                Message::ToggleMapLabels, self.map_labels_visible),
            icon(ICON_MAP_INSPECTOR, if self.map_studio.folded { "Показать свойства" } else { "Скрыть свойства" },
                Message::MapFoldInspector, !self.map_studio.folded),
        ].spacing(3).wrap();
        let zoom = row![
            icon(ICON_ZOOM_OUT, "Отдалить", Message::Tool(Tool::MapZoomOut), false),
            tip(map_button(format!("{}%",(self.map_zoom * 100.).round()), Message::Tool(Tool::MapZoomReset)),
                "Сбросить масштаб до 100%", tooltip::Position::Bottom),
            icon(ICON_ZOOM_IN, "Приблизить", Message::Tool(Tool::MapZoomIn), false),
            icon(ICON_MAP_FIT, "Показать всю карту", Message::MapFitAll, false),
        ].spacing(3);
        let mut info = Row::new().spacing(6).align_y(iced::Alignment::Center);
        if let Some(pending) = &self.map_studio.confirm {
            let question = match pending {
                MapRemoval::Markers(ids) => format!("Удалить метки ({}) и их маршруты?", ids.len()),
                MapRemoval::Route(_) => "Удалить выбранный маршрут?".into(),
                MapRemoval::Background => "Убрать фон с карты?".into(),
                MapRemoval::Drawings => format!("Удалить все штрихи ({})?", self.map.drawings.len()),
                MapRemoval::PendingStroke => "Отменить несохранённый штрих?".into(),
            };
            info = info.push(text(question).size(FONT_UI)).push(map_button("Удалить", Message::MapRemovalConfirm))
                .push(map_button("Отмена", Message::Tool(Tool::MapSelect)));
        } else {
            info = info.push(zoom).push(hint(self.map_tool_hint()).width(Length::Fill));
            if active { info = info.push(map_button("Отмена", Message::Tool(Tool::MapSelect))); }
        }
        let mut bar = column![tools, info].spacing(4);
        if let Some(error) = &self.map_studio.rename_error {
            bar = bar.push(row![hint(error), map_button("Повторить", Message::MapTrySave)].spacing(6));
        }
        if self.pending_map_stroke.is_some() {
            let error = self.map_studio.save_error.as_deref().unwrap_or("Исходная карта недоступна");
            bar = bar.push(row![hint(format!("Штрих не сохранён: {error}")),
                map_button("Повторить", Message::MapTrySave), map_button("Отменить штрих", Message::MapDiscardStroke)].spacing(6));
        } else if let Some(error) = &self.map_studio.save_error {
            bar = bar.push(hint(format!("Изменение не сохранено: {error}. Повторите действие.")));
        }
        bar.into()
    }

    pub(super) fn map_workspace(&self) -> Element<'_, Message> {
        if self.map_studio.read_error.is_some() {
            return container(text("Карта недоступна для редактирования. Данные не изменены.")).center(Length::Fill).into();
        }
        iced::widget::responsive(move |size| self.map_panes(size)).into()
    }

    fn map_canvas(&self, size: Size) -> Element<'_, Message> {
        let canvas = clipped_canvas(MapCanvas {
            map: &self.map, offset: self.map_offset, selected: self.map_selected.as_deref(),
            multi: &self.map_multi, zoom: self.map_zoom, show_labels: self.map_labels_visible,
            name_preview: self.marker_name_preview(),
            drawing_mode: self.map_drawing_mode, drawing_preview: &self.map_drawing_points,
            placing: self.map_studio.placing, linking: self.map_link_mode, link_from: self.map_link_from.as_deref(),
            selected_route: self.map_connection_selected.as_deref(), viewport: &self.map_studio.viewport,
            image_handles: &self.map_image_handles,
            world_object_names: &self.map_world_object_names,
        });
        let background = clipped_canvas(MapBackground {
            zoom: self.map_zoom, offset: self.map_offset,
            image: self.map_image_handles.get(&self.map.background_asset)
                .zip(self.map_image_sizes.get(&self.map.background_asset).copied()),
        });
        let mut layers = vec![background, canvas];
        if let Some(marker) = self.map_studio.renaming.as_deref().and_then(|id| self.map.marker(id)) {
            let bounds = marker_name_bounds(Point::new(
                marker.x as f32 * self.map_zoom + self.map_offset.0,
                marker.y as f32 * self.map_zoom + self.map_offset.1,
            ), size);
            let id = marker.id.clone();
            let input = text_input("Название места", &self.map_rename_text)
                .id(name_input_id(&id))
                .on_input(move |value| Message::MapRenameInput { id: id.clone(), value })
                .on_submit(Message::MapFinishRename { id: marker.id.clone(), blur: false })
                .width(Length::Fixed(bounds.width))
                .size(FONT_UI)
                .padding([6, 8])
                .style(input_style);
            let field = Element::new(MarkerNameField { input, id: marker.id.clone() });
            layers.push(container(field)
                .width(Length::Fill)
                .height(Length::Fill)
                .padding(iced::Padding { top: bounds.y, left: bounds.x, right: 0., bottom: 0. })
                .clip(true).into());
        }
        iced::widget::stack(layers).into()
    }

    fn map_panes(&self, size: Size) -> Element<'_, Message> {
        let canvas: Element<'_, Message> = iced::widget::responsive(move |canvas_size| self.map_canvas(canvas_size)).into();
        if self.map_studio.folded { return canvas; }
        let mut fields = Column::new().spacing(8).width(Length::Fill).padding(10);
        let marker_ids: HashSet<_> = self.map.markers.iter().map(|m|m.id.as_str()).collect();
        if self.browser_open {
            fields = fields.push(self.marker_browser_panel());
        } else if self.map_link_mode {
            fields = fields.push(hint("НОВЫЙ МАРШРУТ")).push(text("Соединить места").size(18))
                .push(hint(self.map_tool_hint()))
                .push(hint("Можно выбрать место щелчком по карте или найти его по имени."))
                .push(map_button("Найти место", Message::MarkerBrowserToggle))
                .push(map_button("Отмена", Message::Tool(Tool::MapSelect)));
        } else if let Some(m) = self.map_selected.as_deref().and_then(|id| self.map.marker(id)) {
            let title = self.marker_name_preview().filter(|(id, _)| *id == m.id)
                .map_or(m.title.as_str(), |(_, draft)| draft);
            fields = fields.push(hint("ВЫБРАННАЯ МЕТКА")).push(text(title).size(18))
                .push(map_button("Переименовать…", Message::MapBeginRename(m.id.clone())).width(Length::Fill))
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
            fields = fields.push(hint("ВЫБРАННЫЙ МАРШРУТ")).push(text("Свойства пути").size(18));
            if let Some(problem) = route_problem(route,&marker_ids) {
                let hint_text = if problem == "нет обеих меток" {
                    "Обе метки отсутствуют. Можно удалить этот маршрут и создать новый."
                } else { "Назначьте недостающую метку или удалите маршрут." };
                fields = fields.push(text(format!("Маршрут скрыт: {problem}.")).size(FONT_SMALL))
                    .push(hint(hint_text));
            }
            fields = fields.push(text_input("Название маршрута", &self.map_connection_title).on_input(Message::MapConnectionTitleInput)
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
            let broken = self.map.connections.iter().filter(|r|route_problem(r,&marker_ids).is_some()).count();
            fields = fields.push(hint("КАРТА МИРА")).push(text("Атлас истории").size(20))
                .push(hint(format!("Меток: {}   ·   Маршрутов: {}", self.map.markers.len(), self.map.connections.len()-broken)))
                .push(text(if self.map.markers.is_empty() {"Начните с двух мест"} else {"Как работать с картой"}).size(15))
                .push(hint("1. Выберите значок «Добавить место» и укажите точку."))
                .push(hint("2. Напечатайте имя рядом с новой меткой."))
                .push(hint("3. Для маршрута выберите две метки. Маршрут можно открыть щелчком по линии."));
        }
        if !self.browser_open && !self.map_link_mode {
            let problems: Vec<_> = self.map.connections.iter()
                .filter_map(|route|route_problem(route,&marker_ids).map(|problem|(route,problem)))
                .collect();
            if !problems.is_empty() {
                fields = fields.push(iced::widget::horizontal_rule(1))
                    .push(text(format!("Требуют проверки: {}", problems.len())).size(FONT_UI))
                    .push(hint("Эти маршруты не показаны на карте, но их данные сохранены."));
                for (route,problem) in problems {
                    let title = route.get("title").and_then(Value::as_str).filter(|title|!title.trim().is_empty()).unwrap_or("Маршрут без имени");
                    let label = format!("{title} · {problem}");
                    if let Some(id) = route.get("id").and_then(Value::as_str).filter(|id|!id.is_empty()) {
                        fields = fields.push(button(text(label).size(FONT_SMALL))
                            .width(Length::Fill).padding(6).style(ui_btn_style(false))
                            .on_press(Message::MapContextSelectConnection(id.to_owned())));
                    } else { fields = fields.push(hint(label)); }
                }
            }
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
        let path = db.path().to_path_buf();
        drop(db);
        let (mut app,_) = App::new();
        app.open_path(path);
        assert_eq!(app.project.as_ref().unwrap().page_id,id);
        app.show_tab(TabKind::Map);
        (dir,app)
    }

    #[test]
    fn ctrl_deselection_does_not_remove_that_marker_or_its_route() {
        let (_dir, mut app) = project();
        let a = app.map.add_marker("А", "location", 40., 70.);
        let b = app.map.add_marker("Б", "location", 400., 70.);
        let c = app.map.add_marker("В", "location", 700., 70.);
        let keep = app.map.add_connection(&b, &c, "Оставить").unwrap();
        app.map_press(a.clone(), 0., 0.);
        app.map_release();
        app.modifiers = Modifiers::CTRL;
        app.map_press(b.clone(), 0., 0.);
        app.map_press(b.clone(), 0., 0.);
        assert_eq!(app.map_selected.as_deref(), Some(a.as_str()));
        assert_eq!(app.map_multi, HashSet::from([a.clone()]));

        app.on_key(Key::Named(Named::Delete), Modifiers::empty(), None);
        assert!(matches!(&app.map_studio.confirm, Some(MapRemoval::Markers(ids)) if ids == &[a.clone()]));
        app.apply_map_removal();
        let saved = MapData::load(&app.project.as_ref().unwrap().db).unwrap();
        assert!(saved.marker(&a).is_none());
        assert!(saved.marker(&b).is_some());
        assert!(saved.connection(&keep).is_some());

        app.map_press(b.clone(), 0., 0.);
        app.map_press(b.clone(), 0., 0.);
        app.on_key(Key::Named(Named::Delete), Modifiers::empty(), None);
        assert!(app.map_studio.confirm.is_none(), "deselecting the last marker must clear primary");
    }

    #[test]
    fn map_popup_preserves_a_manual_group_and_actions_use_the_clicked_target() {
        let (_dir, mut app) = project();
        let a = app.map.add_marker("А", "location", 45., 100.);
        let b = app.map.add_marker("Б", "location", 440., 120.);
        let c = app.map.add_marker("В", "location", 750., 160.);
        let route = app.map.add_connection(&b, &c, "Выбранный маршрут").unwrap();
        let other_route = app.map.add_connection(&a, &c, "Оставить").unwrap();
        app.map_press(a.clone(), 0., 0.);
        app.map_release();
        app.modifiers = Modifiers::CTRL;
        app.map_press(b.clone(), 0., 0.);
        app.map_studio.folded = true;
        let screen = Point::new(560., 250.);

        let _ = app.update(Message::MapContextAt { menu: CtxMenu::MapMarker(a.clone()), screen });
        assert_eq!(app.map_selected.as_deref(), Some(a.as_str()));
        assert_eq!(app.map_multi, HashSet::from([a.clone(), b.clone()]));
        assert!(app.context_entries().unwrap().iter().any(|(_, msg)| matches!(msg,
            Message::MapDeleteGroup(ids) if ids.len() == 2 && ids.contains(&a) && ids.contains(&b))));

        let _ = app.update(Message::MapContextAt { menu: CtxMenu::MapMarker(c.clone()), screen });
        assert!(!app.context_entries().unwrap().iter().any(|(_, msg)| matches!(msg, Message::MapDeleteGroup(_))));
        assert_eq!(app.map_multi, HashSet::from([c.clone()]));
        assert_eq!(app.map_selected.as_deref(), Some(c.as_str()));

        let _ = app.update(Message::MapContextAt { menu: CtxMenu::MapConnection(route.clone()), screen });
        assert_eq!(app.map_connection_selected.as_deref(), Some(route.as_str()));
        let action = app.context_entries().unwrap().into_iter()
            .find_map(|(_, msg)| match &msg { Message::MapContextDeleteConnection(id) if *id == route => Some(msg), _ => None })
            .unwrap();
        let _ = app.update(action);
        assert!(matches!(&app.map_studio.confirm, Some(MapRemoval::Route(id)) if *id == route));
        app.apply_map_removal();
        assert!(app.map.connection(&route).is_none());
        assert!(app.map.connection(&other_route).is_some());
        assert!(app.map.marker(&b).is_some());
    }

    #[test]
    fn map_popup_closes_on_escape_outside_or_drawing() {
        let (_dir, mut app) = project();
        let a = app.map.add_marker("А", "location", 50., 85.);
        app.map_press(a.clone(), 0., 0.);
        app.map_release();
        let screen = Point::new(650., 420.);
        let popup = Message::MapContextAt { menu: CtxMenu::MapEmpty { x: 400., y: 200. }, screen };

        let _ = app.update(popup.clone());
        app.on_key(Key::Named(Named::Escape), Modifiers::empty(), None);
        assert!(app.ctx.is_none());
        assert!(app.map.marker(&a).is_some());

        let _ = app.update(popup.clone());
        let _ = app.update(Message::CtxClose);
        assert!(app.ctx.is_none());
        let _ = app.update(popup.clone());
        let _ = app.update(Message::Tool(Tool::MapDraw));
        assert!(app.map_drawing_mode);
        assert!(app.ctx.is_none(), "first canvas click should draw, not dismiss the old popup");
        assert!(app.map.marker(&a).is_some());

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
        app.load_map();
        app.apply_tool(Tool::AddMarker);
        assert!(app.map_studio.placing); assert_eq!(app.map.markers.len(),1);
        let _=app.update(Message::MapAddMarkerAt{x:90.,y:100.});
        let new=app.map_selected.clone().unwrap();
        assert!(!app.map_studio.placing);
        let _ = app.update(Message::MapRenameInput { id: new.clone(), value: "Архив".into() });
        let _ = app.update(Message::MapFinishRename { id: new.clone(), blur: false });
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
    fn parallel_reversed_routes_remain_separately_selectable_at_every_zoom() {
        let mut map=MapData::default();
        let a=map.add_marker("Высота","location",130.,40.);
        let b=map.add_marker("Долина","location",145.,420.);
        let red=map.add_connection(&a,&b,"Красная").unwrap();
        let blue=map.add_connection(&b,&a,"Синяя").unwrap();
        let before=map.to_value();
        for zoom in [0.3,1.,3.] {
            let paths=route_paths(&map,zoom);
            assert_eq!(paths.len(),2);
            for (p,id) in paths.iter().zip([&red,&blue]) {
                assert_eq!(nearest_route(&paths,p.midpoint()).and_then(|r|r.get("id")?.as_str()),Some(id.as_str()));
            }
            assert!(paths[0].midpoint().distance(paths[1].midpoint()) > 22.);
        }
        assert_eq!(map.to_value(),before);
    }

    #[test]
    fn coincident_markers_still_offer_distinct_selectable_paths() {
        let mut map=MapData::default();
        let a=map.add_marker("Та же точка","location",35.,35.);
        let b=map.add_marker("Другое место","event",35.,35.);
        let red=map.add_connection(&a,&b,"Красная").unwrap();
        let blue=map.add_connection(&a,&b,"Синяя").unwrap();
        let paths=route_paths(&map,1.);
        for (p,id) in paths.iter().zip([red,blue]) {
            assert_eq!(nearest_route(&paths,p.midpoint()).and_then(|r|r.get("id")?.as_str()),Some(id.as_str()));
            assert!(p.midpoint().distance(Point::new(35.,35.))>32.);
        }
    }

    #[test]
    fn orphan_diagnostic_preserves_record_and_can_restore_an_endpoint() {
        let (_dir,mut app)=project();
        let a=app.map.add_marker("Восстановленное место","location",50.,50.);
        let b=app.map.add_marker("Склад","location",150.,55.);
        app.map.connections.push(json!({"id":"old","target_id":b,"title":"Старая тропа","legacy":17}));
        let markers: HashSet<_>=app.map.markers.iter().map(|m|m.id.as_str()).collect();
        assert_eq!(route_problem(&app.map.connections[0],&markers),Some("нет первой метки"));
        assert!(route_paths(&app.map,1.).is_empty());
        app.map_context_select_connection("old".into());
        assert_eq!(app.map_connection_source,"Метка не найдена");
        assert_eq!(app.map_connection_target,"Склад");
        app.set_map_connection_endpoint(true,"Восстановленное место");
        let routes=route_paths(&app.map,1.);
        assert_eq!(routes.len(),1);
        assert_eq!(routes[0].data["source_id"],a);
        assert_eq!(routes[0].data["legacy"],17);
        let reopened=MapData::load(&app.project.as_ref().unwrap().db).unwrap();
        assert_eq!(reopened.connections,app.map.connections);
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
        let _ = app.add_marker_at(70.,80.);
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
