//! The story-first authoring controls: append a real transition and name it in place.
use super::*;
use iced::widget::column;
use writer_world_core::story_graph::{infer_connection_type, normalize_choice_options};

const TITLE_INPUT: &str = "board-story-title";
const ANSWER_INPUT: &str = "board-story-answer";

#[derive(Default)]
pub(super) struct BoardAuthor {
    pub more: bool,
    quick: Option<QuickEdit>,
}

#[derive(Clone, Default)]
struct QuickEdit {
    title: Option<(i64, String)>,
    answer: Option<(i64, String)>,
}

pub(super) fn focus_quick_title() -> Task<Message> {
    text_input::focus(TITLE_INPUT).chain(text_input::select_all(TITLE_INPUT))
}

fn focus_quick_answer() -> Task<Message> {
    text_input::focus(ANSWER_INPUT).chain(text_input::select_all(ANSWER_INPUT))
}

pub(super) fn quick_tab(backward: bool) -> Task<Message> {
    let move_focus = if backward { iced::widget::focus_previous() } else { iced::widget::focus_next() };
    move_focus.chain(text_input::select_all(TITLE_INPUT)).chain(text_input::select_all(ANSWER_INPUT))
}

pub(super) fn leaves_inline_edit(message: &Message) -> bool {
    matches!(message,
        Message::GraphPress { .. } | Message::GraphBandStart { .. } | Message::GraphPortPress { .. }
        | Message::EdgePress { .. } | Message::GraphTerminalPort(_) | Message::CtxOpen(_) | Message::OpenCardEdit
        | Message::BoardAddCard(_) | Message::BoardPlayOpen | Message::BoardEdgeLabelOpen(_)
        | Message::Tool(Tool::FlowValidate | Tool::Graph | Tool::MapView)
        | Message::MenuItem(Tool::FlowValidate | Tool::Graph | Tool::MapView)
    )
}

fn answer_text<'a>(edge: &'a BoardConnection, target: Option<&'a BoardCard>) -> &'a str {
    if !edge.label.trim().is_empty() { return edge.label.trim(); }
    target.map_or("Ответ без подписи", |c| c.title.as_str())
}

fn story_btn(label: impl ToString, message: Message, primary: bool) -> button::Button<'static, Message> {
    text_btn(label, message).style(ui_btn_style(primary))
}

fn story_hint<'a>(hint: impl ToString) -> iced::widget::Text<'a> {
    text(hint.to_string()).size(FONT_SMALL).color(pal_muted())
}

fn same_answer(x: &str, y: &str) -> bool {
    x.trim().to_lowercase() == y.trim().to_lowercase()
}

/// Preserve other JSON keys and the old choice-options representation. A declared
/// option is only touched when we append a new label or rename its bound edge.
fn revise_declared_answer(values: &mut serde_json::Map<String, Value>, old: Option<&str>, new: &str) -> bool {
    match values.get_mut("choice_options") {
        Some(Value::Array(options)) => {
            if let Some(old) = old {
                let mut changed = false;
                for item in options {
                    if item.as_str().is_some_and(|s| same_answer(s, old)) {
                        *item = Value::String(new.to_owned());
                        changed = true;
                    }
                }
                changed
            } else {
                options.push(Value::String(new.to_owned()));
                true
            }
        }
        Some(Value::String(list)) => {
            if let Some(old) = old {
                if !list.lines().any(|s| same_answer(s, old)) { return false; }
                let mut updated = String::new();
                // Keep untouched lines and their newline/CRLF style verbatim.
                for part in list.split_inclusive('\n') {
                    if same_answer(part, old) {
                        updated.push_str(new);
                        updated.push_str(if part.ends_with("\r\n") { "\r\n" } else if part.ends_with('\n') { "\n" } else { "" });
                    } else { updated.push_str(part); }
                }
                *list = updated;
            } else {
                if !list.is_empty() && !list.ends_with('\n') { list.push('\n'); }
                list.push_str(new);
            }
            true
        }
        _ => false,
    }
}

impl App {
    pub(super) fn quick_edit_open(&self) -> bool { self.board_author.quick.is_some() }

    pub(super) fn cancel_board_quick(&mut self) {
        self.board_author.quick = None;
        self.status = "Ввод отменён. Карточка и связи сохранены.".into();
    }

    pub(super) fn change_quick_title(&mut self, value: String) {
        if let Some((_, title)) = self.board_author.quick.as_mut().and_then(|q| q.title.as_mut()) { *title = value; }
    }

    pub(super) fn change_quick_answer(&mut self, value: String) {
        if let Some((_, answer)) = self.board_author.quick.as_mut().and_then(|q| q.answer.as_mut()) { *answer = value; }
    }

    pub(super) fn finish_story_title(&mut self) -> Task<Message> {
        if self.board_author.quick.as_ref().and_then(|q|q.title.as_ref()).is_some_and(|(_,v)|v.trim().is_empty()) {
            self.status = "Введите название карточки".into();
            Task::none()
        } else if self.board_author.quick.as_ref().is_some_and(|q|q.answer.is_some()) {
            focus_quick_answer()
        } else {
            let _ = self.persist_board_quick();
            Task::none()
        }
    }

    pub(super) fn select_story_card(&mut self, id: i64, reveal: bool) {
        self.selected = Some(id);
        self.selected_edge = None;
        self.board_multi.clear();
        self.board_multi.insert(id);
        if reveal { self.reveal_story_card(id, None); }
    }

    pub(super) fn edit_story_title(&mut self, id: i64) -> Task<Message> {
        if !self.persist_board_quick() { return Task::none(); }
        if let Some(c) = self.graph_cards.iter().find(|c| c.id == id) {
            self.board_author.quick = Some(QuickEdit { title: Some((id, c.title.clone())), answer: None });
            return focus_quick_title();
        }
        Task::none()
    }

    pub(super) fn edit_story_answer(&mut self, id: i64) -> Task<Message> {
        if !self.persist_board_quick() { return Task::none(); }
        if let Some(e) = self.graph_edges.iter().find(|e| e.id == id && self.is_choice_edge(e)) {
            let target = self.graph_cards.iter().find(|c| c.id == e.target_card_id);
            self.board_author.quick = Some(QuickEdit { title: None, answer: Some((id, answer_text(e, target).to_string())) });
            return focus_quick_answer();
        }
        Task::none()
    }

    pub(super) fn create_story_step(&mut self, from: Option<i64>, kind: &'static str) -> Task<Message> {
        self.create_story_step_with_drop(from,kind,None)
    }

    pub(super) fn create_story_step_with_drop(&mut self, from:Option<i64>,kind:&'static str, drop:Option<BoardCableMenu>) -> Task<Message> {
        if !self.graph_view || self.board_preview.is_some() || !self.persist_board_quick() { return Task::none(); }
        if self.card_edit.is_some() && !self.persist_card_edit(true) { return Task::none(); }
        let Some(info) = story_node_type(kind) else { return Task::none(); };
        let Some((card_w,card_h)) = new_story_dimensions(kind) else { return Task::none(); };
        if !matches!(kind, "scene" | "choice" | "ending") || (from.is_none() && !self.graph_cards.is_empty()) { return Task::none(); }
        let Some(project) = &self.project else { return Task::none(); };
        let Ok(Some(board)) = project.db.get_default_board() else { return Task::none(); };
        let dropped = if let Some(menu)=drop {
            if menu.board_id!=board.id || Some(menu.from)!=from { self.board_cable_menu=None; return Task::none(); }
            let Some(pos)=board_workspace::cable_spawn_position(&self.graph_cards,menu,kind) else {
                self.status="В этом месте не помещается карточка".into(); return Task::none();
            };
            Some((menu,pos))
        } else { None };
        let title = match (from, kind) {
            (None, _) => "Первая сцена",
            (_, "scene") => "Новая сцена",
            (_, "choice") => "Новый выбор",
            _ => "Новый финал",
        };
        let mut transition = None;
        let mut prompt_for_answer = false;
        let mut source_patch = None;
        let pos = if let Some(id) = from {
            let Some(card) = self.graph_cards.iter().find(|c| c.id == id && c.board_id == board.id) else { return Task::none(); };
            let outgoing: Vec<_> = self.story_outgoing(id).cloned().collect();
            let kind = infer_connection_type(card, &outgoing);
            let allowed = if dropped.is_some() {
                story_node_type(&card.card_type).is_some() && card.card_type != "ending"
            } else { can_append(card,outgoing.len()) };
            if !allowed || (card.card_type == "condition" && kind == "next") {
                self.status = "У карточки уже задано продолжение".into();
                return Task::none();
            }
            let mut label = String::new();
            if kind == "choice" {
                let mut values = card_field_values(&card.extra_json);
                let options = normalize_choice_options(values.get("choice_options").unwrap_or(&Value::Null));
                let answer_taken = |name: &str| outgoing.iter().any(|e| {
                    let target = self.graph_cards.iter().find(|c| c.id == e.target_card_id);
                    target.map_or_else(||same_answer(&e.label,name),
                        |destination|same_answer(&board_workspace::effective_choice_label(e,destination),name))
                });
                if let Some(option) = options.iter().find(|o| !answer_taken(o)) {
                    label = option.clone();
                } else {
                    label = (1..).map(|i| format!("Ответ {i}")).find(|name| {
                        !answer_taken(name) && !options.iter().any(|o| same_answer(o,name))
                    }).unwrap_or_else(|| "Ответ".into());
                    // Do not impose a list on edge-only projects. If the author was already
                    // using a list, add the new named choice to the same list atomically.
                    if !options.is_empty() && revise_declared_answer(&mut values, None, &label) {
                        source_patch = Some((id, Value::Object(values).to_string()));
                    }
                    prompt_for_answer = true;
                }
            }
            let mut spec=ConnectionSpec {connection_type:kind.into(),label,..Default::default()};
            if let Some((menu,_))=dropped {
                spec.source_anchor=menu.source_anchor.into();
                spec.target_anchor=menu.target_anchor.into();
            }
            transition=Some((id,spec));
            if let Some((_,pos))=dropped { pos } else {
                let slot = card.y + if kind == "choice" { 208. * outgoing.len() as f64 } else { 0. };
                self.free_story_slot(card.x + card_size(card).width as f64 + 68., slot, card_w, card_h)
            }
        } else {
            self.board_view_origin()
        };
        let result = (|| -> Result<(i64, Option<i64>), String> {
            let tx = project.db.connection().unchecked_transaction().map_err(|e| e.to_string())?;
            let id = project.db.create_board_card(board.id, title, kind, pos.0, pos.1).map_err(|e| e.to_string())?;
            project.db.update_board_card(id, &BoardCardPatch { width: Some(card_w), height: Some(card_h), color: Some(info.color.into()), ..Default::default() }).map_err(|e| e.to_string())?;
            let edge = if let Some((source, spec)) = &transition {
                Some(project.db.create_board_connection(board.id, *source, id, spec).map_err(|e| e.to_string())?)
            } else { None };
            if let Some((source, raw)) = source_patch {
                project.db.update_board_card(source, &BoardCardPatch { extra_json: Some(raw), ..Default::default() }).map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())?;
            Ok((id, edge))
        })();
        let (id, edge) = match result {
            Ok(value) => value,
            Err(error) => { self.status = format!("Не удалось добавить продолжение: {error}"); return Task::none(); }
        };
        self.cancel_board_link();
        self.load_graph();
        self.select_story_card(id, false);
        if dropped.is_none() { self.reveal_story_card(id, from); }
        self.board_author.quick = Some(QuickEdit {
            title: Some((id, title.into())),
            answer: edge.filter(|_| prompt_for_answer).zip(transition.map(|(_, spec)| spec.label)),
        });
        self.status = if from.is_none() { "Первая сцена создана".into() } else { "Карточка добавлена и соединена с предыдущей".into() };
        focus_quick_title()
    }

    fn free_story_slot(&self, mut x: f64, y: f64, card_w: f64, card_h: f64) -> (f64,f64) {
        loop {
            let right = self.graph_cards.iter().filter(|c| {
                let s = card_size(c);
                x < c.x + s.width as f64 + 24. && x + card_w + 24. > c.x &&
                    y < c.y + s.height as f64 + 20. && y + card_h + 20. > c.y
            }).map(|c|c.x + card_size(c).width as f64 + 42.).fold(x,f64::max);
            if right <= x { return (x,y); }
            x = right;
        }
    }

    fn reveal_story_card(&mut self, id: i64, previous: Option<i64>) {
        let Some(card) = self.graph_cards.iter().find(|c| c.id == id) else { return; };
        let view = self.board_viewport.get().unwrap_or_else(|| Size::new(self.editor_width(), (self.window_h - 250.).max(150.)));
        let z = self.board_zoom;
        let size = card_size(card);
        let mut x = card.x as f32 * z;
        let mut y = card.y as f32 * z;
        let mut width = size.width * z;
        let mut height = size.height * z;
        let available_h = (view.height - 46.).max(100.);
        if let Some(previous) = previous.and_then(|id|self.graph_cards.iter().find(|c|c.id==id)) {
            let previous_size=card_size(previous);
            let px=previous.x as f32*z; let py=previous.y as f32*z;
            let left=x.min(px); let top=y.min(py);
            let span_x=(x+width).max(px+previous_size.width*z)-left;
            let span_y=(y+height).max(py+previous_size.height*z)-top;
            if span_x + 52. <= view.width { x=left; width=span_x; }
            if span_y + 52. <= available_h { y=top; height=span_y; }
        }
        let keep_visible = |near: f32, extent: f32, viewport: f32| {
            const MARGIN: f32 = 26.;
            if extent + MARGIN * 2. > viewport || near < MARGIN {
                MARGIN - near
            } else if near + extent > viewport - MARGIN {
                viewport - MARGIN - near - extent
            } else { 0. }
        };
        self.graph_offset.0 += keep_visible(x + self.graph_offset.0,width,view.width);
        self.graph_offset.1 += keep_visible(y + self.graph_offset.1,height,available_h);
    }

    fn unique_choice_parent(&self, id: i64) -> Option<i64> {
        let mut parents = self.graph_edges.iter()
            .filter(|edge| edge.target_card_id == id && self.is_choice_edge(edge))
            .map(|edge| edge.source_card_id);
        let first = parents.next()?;
        parents.all(|id|id==first).then_some(first)
    }

    pub(super) fn story_outgoing(&self, id: i64) -> impl Iterator<Item = &BoardConnection> {
        self.graph_edges.iter().filter(move |e| e.source_card_id == id &&
            self.graph_cards.iter().any(|c| c.id == e.target_card_id && c.board_id == e.board_id && story_node_type(&c.card_type).is_some()))
    }

    fn is_choice_edge(&self, edge: &BoardConnection) -> bool {
        self.graph_cards.iter().any(|c| c.id == edge.source_card_id && c.card_type == "choice") &&
            self.story_outgoing(edge.source_card_id).any(|e| e.id == edge.id)
    }

    pub(super) fn persist_board_quick(&mut self) -> bool {
        let Some(draft) = self.board_author.quick.as_ref() else { return true; };
        let Some(project) = &self.project else { return false; };
        if draft.title.as_ref().is_some_and(|(_,s)|s.trim().is_empty()) {
            self.status = "Введите название карточки или нажмите «Оставить как есть»".into();
            return false;
        }
        if draft.answer.as_ref().is_some_and(|(_,s)|s.trim().is_empty()) {
            self.status = "Введите текст ответа или нажмите «Оставить как есть»".into();
            return false;
        }
        let title = draft.title.as_ref().and_then(|(id, title)| {
            let card = self.graph_cards.iter().find(|c| c.id == *id)?;
            let title = title.trim();
            (!title.is_empty() && title != card.title).then(|| (*id, title.to_string()))
        });
        let answer = draft.answer.as_ref().and_then(|(id, answer)| {
            let row = self.graph_edges.iter().find(|e| e.id == *id)?;
            let answer = answer.trim();
            (!answer.is_empty() && answer != row.label).then(|| (row, answer.to_string()))
        });
        if title.is_none() && answer.is_none() {
            self.board_author.quick = None;
            return true;
        }
        let result = (|| -> Result<(), String> {
            let tx = project.db.connection().unchecked_transaction().map_err(|e| e.to_string())?;
            if let Some((id, title)) = title {
                project.db.update_board_card(id, &BoardCardPatch { title: Some(title), ..Default::default() }).map_err(|e| e.to_string())?;
            }
            if let Some((edge, answer)) = answer {
                if self.story_outgoing(edge.source_card_id).any(|e| {
                    let target = self.graph_cards.iter().find(|c| c.id == e.target_card_id);
                    e.id != edge.id && same_answer(answer_text(e,target), &answer)
                }) {
                    return Err("Такой ответ уже есть у этого выбора".into());
                }
                if let Some(card) = self.graph_cards.iter().find(|c| c.id == edge.source_card_id) {
                    let mut values = card_field_values(&card.extra_json);
                    if !same_answer(&edge.label,&answer) && normalize_choice_options(values.get("choice_options").unwrap_or(&Value::Null)).iter().any(|s| same_answer(s,&answer)) {
                        return Err("Такой ответ уже указан в вариантах этого выбора".into());
                    }
                    if !edge.label.trim().is_empty() && revise_declared_answer(&mut values, Some(&edge.label), &answer) {
                        project.db.update_board_card(card.id, &BoardCardPatch { extra_json: Some(Value::Object(values).to_string()), ..Default::default() }).map_err(|e| e.to_string())?;
                    }
                }
                project.db.update_board_connection(edge.id, &ConnectionPatch { label: Some(answer), ..Default::default() }).map_err(|e| e.to_string())?;
            }
            tx.commit().map_err(|e| e.to_string())
        })();
        match result {
            Ok(()) => { self.board_author.quick = None; self.load_graph(); self.status = "Изменения сохранены".into(); true }
            Err(error) => { self.status = format!("Не удалось сохранить: {error}"); false }
        }
    }

    pub(super) fn board_context_actions(&self) -> Element<'_, Message> {
        let mut content = Column::new().spacing(5).width(Length::Fill);
        if let Some(draft) = &self.board_author.quick {
            let mut inputs = Row::new().spacing(6);
            if let Some((_, value)) = &draft.title {
                inputs = inputs.push(column![story_hint("Название карточки"),
                    text_input("Напишите название", value).id(TITLE_INPUT).on_input(Message::BoardQuickTitle)
                        .on_submit(Message::BoardQuickTitleDone).style(input_style).padding([5,8]).width(Length::Fill)].spacing(2));
            }
            if let Some((_, value)) = &draft.answer {
                inputs = inputs.push(column![story_hint("Что выберет игрок"),
                    text_input("Напишите ответ", value).id(ANSWER_INPUT).on_input(Message::BoardQuickAnswer)
                        .on_submit(Message::BoardQuickSave).style(input_style).padding([5,8]).width(Length::Fill)].spacing(2));
            }
            content = content.push(inputs).push(row![
                story_btn("Готово", Message::BoardQuickSave, true),
                story_btn("Оставить как есть", Message::BoardQuickCancel, false),
            ].spacing(6).wrap());
        } else if self.link_mode || self.port_from.is_some() || self.board_cable_menu.is_some() {
            let hint = if self.board_cable_menu.is_some() { "Выберите, какую карточку создать." }
                else if self.port_from.is_some() { "Отпустите на карточке или создайте новую в пустом месте." }
                else if self.link_from.is_some() { "Укажите карточку, к которой ведёт переход." }
                else { "Укажите, откуда начинается переход." };
            content = content.push(row![story_hint(hint),story_btn("Отменить связь",Message::GraphCableCancel,false)].spacing(8).wrap());
        } else if let Some(card) = self.selected.and_then(|id| self.graph_cards.iter().find(|c| c.id == id)) {
            let label = story_node_type(&card.card_type).map_or("Карточка", |typ| typ.title);
            let outgoing: Vec<_> = self.story_outgoing(card.id).collect();
            let parent = self.unique_choice_parent(card.id);
            let mut heading = row![
                text(format!("{} · {}", label, clip_chars(&card.title,32))).size(15).color(pal_text()),
                story_btn("Переименовать",Message::BoardQuickRename(card.id),false),
                story_btn("Текст и свойства",Message::OpenCardEdit,false),
            ].spacing(8).align_y(iced::alignment::Vertical::Center);
            if let Some(parent) = parent {
                heading = heading.push(story_btn("К выбору",Message::BoardQuickSelect(parent),false));
            }
            content = content.push(heading.wrap());
            let next = |kind| Message::BoardQuickAdd { from: Some(card.id), kind };
            if card.card_type == "choice" {
                if !outgoing.is_empty() {
                    let mut answers = Row::new().spacing(5).push(story_hint("Ответы:").width(Length::Shrink));
                    for e in outgoing.iter().take(6) {
                        let target = self.graph_cards.iter().find(|c| c.id == e.target_card_id);
                        let label = clip_chars(answer_text(e,target),22);
                        let msg = if self.is_choice_edge(e) { Message::BoardQuickEditAnswer(e.id) } else { Message::BoardEdgeLabelOpen(e.id) };
                        answers = answers.push(tip(story_btn(label,msg,false),"Изменить подпись перехода",tooltip::Position::Top));
                    }
                    if outgoing.len() > 6 { answers = answers.push(story_hint("Остальные подписи можно открыть на стрелках")); }
                    content = content.push(answers.align_y(iced::alignment::Vertical::Center).wrap());
                }
                content = content.push(row![
                    story_btn("+ Ответ со сценой", next("scene"), true),
                    story_btn("+ Ответ с финалом", next("ending"), false),
                ].spacing(6).wrap());
            } else if can_append(card, outgoing.len()) {
                content = content.push(row![
                    story_btn("Следующая сцена", next("scene"), true),
                    story_btn("Добавить выбор", next("choice"), false),
                    story_btn("Добавить финал", next("ending"), false),
                ].spacing(6).wrap());
            } else if card.card_type == "ending" {
                content = content.push(story_hint(if parent.is_some() {
                    "Этот ответ заканчивает историю. Чтобы добавить ещё ответ, вернитесь к выбору."
                } else {
                    "Здесь история заканчивается."
                }));
            } else if !outgoing.is_empty() {
                let mut next = Row::new().spacing(5).push(story_hint("Дальше:"));
                for e in outgoing.iter().take(3) {
                    if let Some(to) = self.graph_cards.iter().find(|c|c.id == e.target_card_id) {
                        next = next.push(story_btn(clip_chars(&to.title,24),Message::BoardQuickSelect(to.id),false));
                    }
                }
                content = content.push(next.align_y(iced::alignment::Vertical::Center).wrap());
            }
        } else if let Some(edge) = self.selected_edge.and_then(|id|self.graph_edges.iter().find(|e| e.id == id)) {
            let label = answer_text(edge,self.graph_cards.iter().find(|c|c.id==edge.target_card_id));
            let edit = if self.is_choice_edge(edge) { Message::BoardQuickEditAnswer(edge.id) } else { Message::BoardEdgeLabelOpen(edge.id) };
            content = content.push(row![
                story_hint(format!("Переход · {}",clip_chars(label,30))),
                story_btn("Изменить подпись",edit,false),
                story_btn("Удалить связь",Message::DeleteSelectedEdge,false),
            ].spacing(8).wrap());
        } else {
            content = content.push(story_hint("Щёлкните карточку, чтобы продолжить историю от неё."));
        }
        container(content).width(Length::Fill).padding([8,10]).style(|_| container::Style {
            background: Some(Background::Color(pal_panel())),
            ..Default::default()
        }).into()
    }
}

fn can_append(card: &BoardCard, outgoing: usize) -> bool {
    story_node_type(&card.card_type).is_some() && match card.card_type.as_str() {
        "ending" => false, "choice" => true, "condition" => outgoing < 2, _ => outgoing == 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use writer_world_core::story_play::{PlaySession, PlayStatus};

    fn fixture() -> (tempfile::TempDir, App, i64) {
        let dir = tempfile::tempdir().unwrap();
        let db = ProjectDatabase::open(dir.path().join("История.nw")).unwrap();
        let page_id = db.create_page("Рукопись",PageKind::Page,None).unwrap();
        let board = db.get_default_board().unwrap().unwrap().id;
        let (mut app,_) = App::new();
        app.project = Some(OpenProject {db,page_id});
        app.show_tab(TabKind::Board);
        (dir,app,board)
    }

    fn send(app: &mut App,message: Message) { let _ = app.update(message); }

    fn add(app: &mut App, from: Option<i64>, kind: &'static str) -> i64 {
        send(app,Message::BoardQuickAdd{from,kind});
        assert!(app.quick_edit_open());
        app.selected.unwrap()
    }

    fn name(app:&mut App,title:&str,answer:Option<&str>) {
        send(app,Message::BoardQuickTitle(title.into()));
        if let Some(answer)=answer { send(app,Message::BoardQuickAnswer(answer.into())); }
        send(app,Message::BoardQuickSave);
        assert!(!app.quick_edit_open());
    }

    #[test]
    fn empty_board_to_two_direct_endings_without_ports_or_zoom_change() {
        let (dir,mut app,b)=fixture();
        app.board_zoom = 0.9;
        let first = add(&mut app,None,"scene"); name(&mut app,"Ночь",None);
        let choice = add(&mut app,Some(first),"choice"); name(&mut app,"Где искать?",None);
        let archive = add(&mut app,Some(choice),"ending"); name(&mut app,"Архив",Some("Открыть архив"));
        send(&mut app,Message::BoardQuickSelect(choice));
        let exit = add(&mut app,Some(choice),"ending"); name(&mut app,"Выход",Some("Уйти"));
        assert_eq!(app.unique_choice_parent(archive),Some(choice));
        assert_eq!(app.unique_choice_parent(exit),Some(choice));
        send(&mut app,Message::BoardQuickSelect(choice));
        assert_eq!(app.selected,Some(choice));
        assert_eq!(app.board_zoom,0.9);
        let db=ProjectDatabase::open(dir.path().join("История.nw")).unwrap();
        let cards=db.list_board_cards(b).unwrap(); let edges=db.list_board_connections(b).unwrap();
        assert_eq!((cards.len(),edges.len()),(4,3));
        let mut play=PlaySession::new(&cards,&edges,&[],first).unwrap();
        play.advance(play.frame().choices[0].edge_id).unwrap();
        for (label,end) in [("Открыть архив",archive),("Уйти",exit)] {
            let id=play.frame().choices.into_iter().find(|c|c.label==label).unwrap().edge_id;
            play.advance(id).unwrap();
            assert_eq!(play.frame().card_id,end);
            assert_eq!(play.frame().status,PlayStatus::Ending);
            assert!(play.back());
        }
    }

    #[test]
    fn injected_link_failure_never_inserts_an_orphan() {
        let (_,mut app,b)=fixture();
        let first=add(&mut app,None,"scene"); name(&mut app,"Старт",None);
        app.project.as_ref().unwrap().db.connection().execute_batch("CREATE TRIGGER reject_link BEFORE INSERT ON board_connections BEGIN SELECT RAISE(ABORT,'no'); END;").unwrap();
        send(&mut app,Message::BoardQuickAdd{from:Some(first),kind:"choice"});
        assert!(app.status.contains("Не удалось добавить"));
        let db=&app.project.as_ref().unwrap().db;
        assert_eq!(db.list_board_cards(b).unwrap().len(),1);
        assert!(db.list_board_connections(b).unwrap().is_empty());
        assert_eq!(app.selected,Some(first));
        db.connection().execute_batch("DROP TRIGGER reject_link").unwrap();
        let _=add(&mut app,Some(first),"choice");
    }

    #[test]
    fn quick_rename_preserves_legacy_declared_options_and_rejects_duplicate() {
        let (_,mut app,b)=fixture();
        let db=&app.project.as_ref().unwrap().db;
        let c=db.create_board_card(b,"Выбор","choice",0.,0.).unwrap();
        let a=db.create_board_card(b,"Архив","ending",316.,0.).unwrap();
        let e=db.create_board_card(b,"Дом","ending",316.,193.).unwrap();
        db.update_board_card(c,&BoardCardPatch{extra_json:Some(json!({"choice_options":"Открыть\r\nДомой","unknown":{"v":2}}).to_string()),..Default::default()}).unwrap();
        let edge=db.create_board_connection(b,c,a,&ConnectionSpec{label:"Открыть".into(),..Default::default()}).unwrap();
        db.create_board_connection(b,c,e,&ConnectionSpec{label:"Домой".into(),..Default::default()}).unwrap();
        app.load_graph();
        send(&mut app,Message::BoardQuickEditAnswer(edge));
        send(&mut app,Message::BoardQuickAnswer("Домой".into()));
        send(&mut app,Message::BoardQuickSave);
        assert!(app.quick_edit_open()); assert!(app.status.contains("уже есть"));
        send(&mut app,Message::BoardQuickAnswer("В архив".into()));
        send(&mut app,Message::BoardQuickSave);
        assert!(!app.quick_edit_open());
        let meta=card_field_values(&app.graph_cards[0].extra_json);
        assert_eq!(meta.get("choice_options").and_then(Value::as_str),Some("В архив\r\nДомой"));
        assert_eq!(meta.get("unknown"),Some(&json!({"v":2})));
    }
}
