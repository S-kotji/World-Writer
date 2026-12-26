//! Интерактивная доска. Состояние предпросмотра живёт только в памяти окна.
use super::*;
use iced::widget::column;
use writer_world_core::story_graph::{infer_connection_type, normalize_choice_options};
use writer_world_core::story_play::{PlaySession, PlayStatus};

pub(super) enum BoardPreview {
    Choose(Vec<i64>),
    Reading { session: PlaySession, route: Vec<i64> },
}

const HANDLE_RADIUS_PX: f32 = 13.;
const SNAP_RADIUS_PX: f32 = 13.;
const BOARD_SIDES: [&str; 4] = ["right","left","top","bottom"];

fn nearest_card_port(card: &BoardCard, at: Point) -> (f32, &'static str) {
    BOARD_SIDES.into_iter().map(|anchor| {
        let p = graph_anchor_point(card,anchor);
        ((at.x-p.x).hypot(at.y-p.y),anchor)
    }).min_by(|a,b|a.0.total_cmp(&b.0)).expect("four anchors")
}

pub(super) fn nearest_card_side(card:&BoardCard,at:Point)->&'static str {nearest_card_port(card,at).1}
pub(super) fn near_card(card:&BoardCard,at:Point,zoom:f32)->bool {
    Rectangle::new(Point::new(card.x as f32,card.y as f32),card_size(card))
        .expand(20./zoom.max(0.01)).contains(at)
}

fn visible_gap_port(cards: &[BoardCard], at: Point, radius: f32) -> Option<(i64,&'static str)> {
    let mut best = None::<(f32,i64,&'static str)>;
    for (index,card) in cards.iter().enumerate().rev() {
        let (distance,anchor) = nearest_card_port(card,at);
        if distance > radius || best.is_some_and(|(d,_,_)|distance>=d) { continue; }
        let p = graph_anchor_point(card,anchor);
        // Prefer the closest port. On a tie keep the topmost card, not the last scanned.
        if cards[index+1..].iter().any(|above|node_contains(above,p)) { continue; }
        best=Some((distance,card.id,anchor));
    }
    best.map(|(_,id,anchor)|(id,anchor))
}

pub(super) fn board_port_at(cards: &[BoardCard], at: Point, zoom: f32) -> Option<(i64, &'static str)> {
    let radius=HANDLE_RADIUS_PX/zoom.max(0.01);
    if let Some(card)=cards.iter().rev().find(|c|node_contains(c,at)) {
        let (dist,anchor)=nearest_card_port(card,at);
        return (dist<=radius).then_some((card.id,anchor));
    }
    visible_gap_port(cards,at,radius)
}

pub(super) fn board_target_at(cards: &[BoardCard], at: Point, zoom: f32, src: i64) -> Option<(i64,&'static str)> {
    let radius=SNAP_RADIUS_PX/zoom.max(0.01);
    if let Some(target)=cards.iter().rev().find(|c|node_contains(c,at)) {
        let (dist,anchor)=nearest_card_port(target,at);
        let source=cards.iter().find(|c|c.id==src)?;
        // A body always belongs to its topmost card, even when a neighbor's port is closer.
        return Some((target.id,if dist<=radius {anchor} else {graph_anchor_pair(source,target).1}));
    }
    visible_gap_port(cards,at,radius)
}

pub(super) struct CableTarget {
    pub id: i64,
    pub anchor: &'static str,
    pub error: Option<String>,
}

pub(super) fn cable_target(cards: &[BoardCard], edges: &[BoardConnection], point: Point, z: f32, src: i64) -> Option<CableTarget> {
    let (id,anchor)=board_target_at(cards,point,z,src)?;
    Some(CableTarget {id,anchor,error:link_candidate(cards,edges,src,id).err()})
}

#[derive(Clone, Copy, Debug)]
pub(super) struct BoardCableMenu {
    pub from: i64,
    pub board_id: i64,
    pub source_anchor: &'static str,
    pub target_anchor: &'static str,
    pub drop: Point,
}

pub(super) fn cable_spawn_position(cards: &[BoardCard], menu: BoardCableMenu, kind: &str) -> Option<(f64,f64)> {
    let (w,h) = new_story_dimensions(kind)?;
    let (dx,dy) = match menu.target_anchor {
        "left" => (0.,h/2.),
        "right" => (w,h/2.),
        "top" => (w/2.,0.),
        "bottom" => (w/2.,h),
        _ => return None,
    };
    let (x,y)=(menu.drop.x as f64-dx,menu.drop.y as f64-dy);
    if !x.is_finite() || !y.is_finite() { return None; }
    let covered = cards.iter().any(|c| {
        let size=card_size(c);
        x<c.x+size.width as f64+5. && x+w+5.>c.x &&
            y<c.y+size.height as f64+5. && y+h+5.>c.y
    });
    (!covered).then_some((x,y))
}

pub(super) fn cable_spawn_menu(cards: &[BoardCard], edges: &[BoardConnection], from: i64, anchor: &'static str, drop: Point, z: f32) -> Option<BoardCableMenu> {
    let source=cards.iter().find(|c|c.id==from)?;
    if story_node_type(&source.card_type).is_none() || source.card_type=="ending" { return None; }
    if source.card_type=="condition" && infer_connection_type(source,edges)=="next" { return None; }
    let active=graph_anchor_point(source,anchor);
    if (drop.x-active.x).hypot(drop.y-active.y)*z < 15. { return None; }
    // Keep the drop point anchored. Try the facing side first; only flip to a
    // different side when fitting a new rectangle would cover an existing card.
    let preferred=opposite_graph_anchor(anchor);
    std::iter::once(preferred).chain(BOARD_SIDES.into_iter().filter(|s|*s!=preferred))
        .map(|target_anchor|BoardCableMenu {from,board_id:source.board_id,source_anchor:anchor,target_anchor,drop})
        .max_by_key(|menu| {
            let room=["scene","choice","ending"].into_iter().filter(|kind|cable_spawn_position(cards,*menu,kind).is_some()).count();
            (room,menu.target_anchor==preferred,std::cmp::Reverse(BOARD_SIDES.iter().position(|a|*a==menu.target_anchor)))
        }).filter(|menu|["scene","choice","ending"].into_iter().any(|kind|cable_spawn_position(cards,*menu,kind).is_some()))
}

// Legacy files can contain several meaningful links to the same destination; only
// block an identical transition, not just a pair of endpoints.
pub(super) fn link_candidate(cards: &[BoardCard], edges: &[BoardConnection], src: i64, dst: i64) -> Result<(&'static str,String),String> {
    if src == dst { return Err("Карточку нельзя соединить с собой".into()); }
    let source = cards.iter().find(|c| c.id == src).ok_or("Исходная карточка не найдена")?;
    let target = cards.iter().find(|c| c.id == dst).ok_or("Целевая карточка не найдена")?;
    if source.board_id != target.board_id { return Err("Карточки находятся на разных досках".into()); }
    let kind = infer_connection_type(source, edges);
    if source.card_type == "ending" { return Err("Из финала не должно быть переходов".into()); }
    if source.card_type == "condition" && kind == "next" { return Err("У условия уже есть ветки «Да» и «Нет»".into()); }
    let label = if kind == "choice" {
        if board_options::can_grow(source,cards,edges).is_err() &&
            board_options::unbound_count(source,cards,edges)==0 {
            return Err("У карточки уже десять вариантов".into());
        }
        let values = card_field_values(&source.extra_json);
        let options = normalize_choice_options(values.get("choice_options").unwrap_or(&Value::Null));
        let next = options.iter().find(|o| !edges.iter().any(|e| {
            if e.source_card_id != src || e.board_id != source.board_id { return false; }
            let Some(destination)=cards.iter().find(|c|c.id==e.target_card_id && c.board_id==source.board_id && story_node_type(&c.card_type).is_some()) else { return false; };
            effective_choice_label(e,destination).trim().to_lowercase()==o.to_lowercase()
        }));
        if !options.is_empty() && next.is_none() { return Err("Все ответы уже соединены. Добавьте вариант в карточке выбора".into()); }
        next.cloned().unwrap_or_else(|| {
            let fields = card_field_values(&target.extra_json);
            fields.get("menu_text").and_then(Value::as_str).filter(|s|!s.trim().is_empty())
                .map(str::to_owned).unwrap_or_else(|| target.title.trim().to_string())
        })
    } else { String::new() };
    if edges.iter().any(|e| e.source_card_id == src && e.target_card_id == dst && e.board_id == source.board_id &&
        if kind=="choice" {
            effective_choice_label(e,target).trim().to_lowercase()==label.trim().to_lowercase()
        } else {
            e.connection_type == kind || (kind == "next" && matches!(e.connection_type.as_str(),"arrow"|""))
        }) {
        return Err("Эта связь уже есть".into());
    }
    Ok((kind,label))
}

pub(super) fn effective_choice_label(edge:&BoardConnection,target:&BoardCard)->String {
    if !edge.label.trim().is_empty() { return edge.label.trim().into(); }
    let title=target.title.trim();
    let title=if title.is_empty() {story_node_type(&target.card_type).map_or("Карточка",|t|t.title)} else {title};
    match edge.connection_type.as_str() {
        "true" => format!("Да: {title}"),
        "false" => format!("Нет: {title}"),
        _ => title.into(),
    }
}

pub(super) fn is_edit(m:&Message)->bool {
    use Message::*;
    matches!(m, GraphPress{..}|GraphPortPress{..}|BoardChoicePortPress{..}|BoardCardAction{..}|BoardNoteEdit(_)|GraphCableLeave|GraphCableSpawn(_)|GraphCableCancel|GraphRelease|GraphDrop{..}|GraphMove{..}|GraphBandStart{..}|
        BoardAddOption(_)|BoardEditOption(_,_)|DeleteSelectedEdge|OpenCardEdit|CardEditSave|CardEditCancel|BoardSetCardType{..}|BoardSetEdgeType{..}|
        BoardSetEdgeAnchors{..}|BoardEdgeLabelOpen(_)|EdgeLabelSave|BoardAddCard(_)|DialogueImportCreate|VarAdd|VarSave|VarDelete(_)|
        BoardQuickAdd{..}|BoardQuickRename(_)|BoardQuickEditAnswer(_)|BoardQuickTitle(_)|BoardQuickTitleDone|BoardQuickAnswer(_)|BoardQuickSave|BoardQuickCancel|
        CtxAction(super::CtxAction::ObjAddToBoard|super::CtxAction::BoardDelete|super::CtxAction::BoardLinkSelectedWorld|super::CtxAction::BoardUnlinkWorld,_)|
        Tool(super::Tool::Link|super::Tool::AddNode|super::Tool::DeleteNode|super::Tool::FlowLayout|super::Tool::ChoiceBranches)|
        MenuItem(super::Tool::Link|super::Tool::AddNode|super::Tool::DeleteNode|super::Tool::FlowLayout|super::Tool::ChoiceBranches))
}

impl App {
    pub(super) fn cancel_board_link(&mut self) {
        self.link_mode = false; self.link_from = None;
        self.port_from = None; self.port_pointer = None; self.board_port_anchor = None; self.board_cable_menu = None; self.choice_cable_label=None;
    }

    pub(super) fn connect_board_cards(&mut self, src:i64, dst:i64, sa:Option<&'static str>, ta:Option<&'static str>) {
        let (kind,label) = match link_candidate(&self.graph_cards,&self.graph_edges,src,dst) {
            Ok(x)=>x,
            Err(e)=>{ self.status=e; if self.link_mode { self.link_from=Some(src); } return; }
        };
        let Some(p) = &self.project else { return };
        let a = self.graph_cards.iter().find(|c|c.id==src).unwrap();
        let b = self.graph_cards.iter().find(|c|c.id==dst).unwrap();
        let (auto_s,auto_t)=graph_anchor_pair(a,b);
        let message = format!("{} → {}{}", a.title, b.title, if !label.is_empty() {format!(" · {label}")} else { String::new() });
        let spec=ConnectionSpec {connection_type:kind.into(),label,source_anchor:sa.unwrap_or(auto_s).into(),target_anchor:ta.unwrap_or(auto_t).into()};
        match p.db.create_board_connection(a.board_id,src,dst,&spec) {
            Ok(id)=>{ self.cancel_board_link(); self.board_multi.clear(); self.selected=None; self.selected_edge=Some(id); self.load_graph(); self.status=message; }
            Err(e)=>{self.status=format!("Не удалось сохранить связь: {e}"); if self.link_mode {self.link_from=Some(src);} }
        }
    }

    pub(super) fn board_view_origin(&self)->(f64,f64) {
        let p=graph_screen_to_model(Point::new(30.,28.),self.board_zoom,self.graph_offset);
        (p.x as f64,p.y as f64)
    }
    pub(super) fn board_free_position(&self,(mut x,y):(f64,f64))->(f64,f64) {
        // Find an unoccupied slot even when existing cards have custom dimensions.
        loop {
            let right=self.graph_cards.iter().filter(|c| {
                let s=card_size(c); x<c.x+s.width as f64+30. && x+390.>c.x && y<c.y+s.height as f64+26. && y+256.>c.y
            }).map(|c|c.x+card_size(c).width as f64+42.).fold(x,f64::max);
            if right<=x { return (x,y); } x=right;
        }
    }
    pub(super) fn fit_board(&mut self) {
        if self.graph_cards.is_empty() {return;}
        let (mut l,mut t,mut r,mut b)=(f32::INFINITY,f32::INFINITY,f32::NEG_INFINITY,f32::NEG_INFINITY);
        for c in &self.graph_cards {
            let (x,y)=(c.x as f32,c.y as f32); let size=card_size(c);
            if !x.is_finite() || !y.is_finite() {continue;}
            l=l.min(x);t=t.min(y);r=r.max(x+size.width);b=b.max(y+size.height);
        }
        if !l.is_finite() {return;}
        let viewport = self.board_viewport.get().unwrap_or_else(|| Size::new(
            self.pane_width(PaneKind::Editor).unwrap_or_else(|| self.editor_width()),
            self.window_h - 200.,
        ));
        let (w,h) = (viewport.width.max(48.),viewport.height.max(48.));
        let zoom=((w-40.)/(r-l).max(1.)).min((h-40.)/(b-t).max(1.)).clamp(0.12,1.25);
        self.board_zoom=zoom; self.graph_offset=((w-(r-l)*zoom)*0.5-l*zoom,(h-(b-t)*zoom)*0.5-t*zoom);
    }
    pub(super) fn focus_board_card(&mut self,id:i64) {
        if self.graph_cards.len()<=5 {self.fit_board(); return;}
        if let Some(c)=self.graph_cards.iter().find(|c|c.id==id) {
            self.graph_offset=(30.-c.x as f32*self.board_zoom,28.-c.y as f32*self.board_zoom);
        }
    }

    pub(super) fn open_board_preview(&mut self) {
        if !self.graph_view || self.project.is_none() || self.graph_cards.is_empty() {
            self.status="Добавьте первую сцену, чтобы начать прохождение".into(); return;
        }
        if self.card_edit.is_some() || self.edge_edit.is_some() || self.dialogue_import_open || self.vars_open {
            self.status="Сначала завершите редактирование в открытой панели".into(); return;
        }
        self.cancel_board_link(); self.flow_report=None; self.ctx=None;
        self.drag=None; self.graph_pan_last=None; self.board_band=None;
        let roots=PlaySession::starts(&self.graph_cards,&self.graph_edges);
        match roots.as_slice() {
            [id]=>{let id=*id;self.start_board_preview(id);}
            []=>self.status="На доске нет сюжетных узлов для прохождения".into(),
            _=>{self.board_preview=Some(BoardPreview::Choose(roots)); self.status="Выберите начальную сцену".into();}
        }
    }

    pub(super) fn start_board_preview(&mut self,id:i64) {
        if self.project.is_none() || !self.graph_view {return;}
        match PlaySession::new(&self.graph_cards,&self.graph_edges,&self.variables,id) {
            Ok(session)=>{self.board_preview=Some(BoardPreview::Reading{session,route:vec![id]}); self.status="Прохождение · проект не изменяется".into();}
            Err(e)=>self.status=e,
        }
    }
    pub(super) fn board_preview_step(&mut self,id:i64) {
        if let Some(BoardPreview::Reading{session,route})=&mut self.board_preview {
            match session.advance(id) { Ok(())=>route.push(session.frame().card_id), Err(e)=>self.status=e }
        }
    }
    pub(super) fn board_preview_back(&mut self) {
        if let Some(BoardPreview::Reading{session,route})=&mut self.board_preview {
            if session.back() {route.pop();}
        }
    }
    pub(super) fn board_preview_restart(&mut self) {
        if let Some(BoardPreview::Reading{session,route})=&mut self.board_preview {
            session.restart(); route.truncate(1);
        }
    }

    pub(super) fn board_tools(&self) -> Element<'_,Message> {
        if self.board_preview.is_some() {
            return row![text("Прохождение").size(FONT_UI),horizontal_space(),text_btn("Выйти",Message::BoardPlayExit)]
                .align_y(iced::alignment::Vertical::Center).spacing(8).into();
        }
        if self.graph_cards.is_empty() { return Row::new().into(); }
        let ib = |bytes,hint,message,active| outlined_icon_button(bytes,hint,message,active,TOOL_BTN,TOOL_BTN);
        let mut bar = row![
            ib(include_bytes!("../assets/icons/board-play.svg"),"Пройти историю",Message::BoardPlayOpen,false),
            ib(include_bytes!("../assets/icons/072-plot-check.svg"),"Проверить связи",Message::Tool(Tool::FlowValidate),false),
            ib(ICON_LINK_CARDS,"Связать существующие карточки",Message::Tool(Tool::Link),self.link_mode),
            ib(ICON_VIEW_GRID,"Показать всю доску",Message::BoardFit,false),
            ib(include_bytes!("../assets/icons/074-plot-auto-layout.svg"),"Расставить узлы",Message::Tool(Tool::FlowLayout),false),
            board_tool_button(Tool::BoardZoomOut,false),
            tip(text_btn(format!("{}%",(self.board_zoom*100.).round() as i32),Message::Tool(Tool::BoardZoomReset)), "Сбросить масштаб",tooltip::Position::Bottom),
            board_tool_button(Tool::BoardZoomIn,false),
            ib(ICON_CARD_NEW,"Добавить отдельную карточку",Message::BoardMore,self.board_author.more)
        ].spacing(5).align_y(iced::alignment::Vertical::Center);
        if self.board_author.more {
            bar=bar.push(pick_list(STORY_NODE_TYPES.iter().map(|i|i.title).collect::<Vec<_>>(),None::<&str>,|label|{
                let k=STORY_NODE_TYPES.iter().find(|i|i.title==label).map_or("scene",|i|i.key);
                Message::BoardAddCard(k.into())
            }).placeholder("Тип карточки…").padding([5,8]).style(combo_style).menu_style(combo_menu_style));
        }
        bar.wrap().into()
    }
    fn board_cable_popup<'a>(&self, graph: Element<'a,Message>, menu: BoardCableMenu) -> Element<'a,Message> {
        use iced::widget::vertical_space;
        let view=self.board_viewport.get().unwrap_or(Size::new(self.editor_width(),(self.window_h-200.).max(150.)));
        let point=graph_model_to_screen(menu.drop,self.board_zoom,self.graph_offset);
        const W:f32=155.;
        const H:f32=151.;
        let x=(if point.x+W+14.<=view.width {point.x+10.} else {point.x-W-10.}).clamp(0.,(view.width-W).max(0.));
        let y=(point.y-12.).clamp(0.,(view.height-H).max(0.));
        let mut choices=Column::new().spacing(3).push(text("Добавить и связать").size(FONT_SMALL).color(pal_muted()));
        for (kind,title) in [("scene","Сцена"),("choice","Выбор"),("ending","Финал")] {
            choices=choices.push(button(text(title).size(FONT_UI)).width(Length::Fill).padding([4,8]).style(ui_btn_style(false))
                .on_press_maybe(cable_spawn_position(&self.graph_cards,menu,kind).is_some().then_some(Message::GraphCableSpawn(kind))));
        }
        choices=choices.push(text_btn("Отмена",Message::GraphCableCancel).width(Length::Fill));
        let popup=mouse_area(container(choices).width(Length::Fixed(W)).padding(8).style(popup_box_style)).on_press(Message::Noop);
        let backdrop=mouse_area(container(horizontal_space()).width(Length::Fill).height(Length::Fill))
            .on_press(Message::GraphCableCancel).on_right_press(Message::GraphCableCancel);
        Stack::new().push(graph).push(backdrop).push(column![
            vertical_space().height(Length::Fixed(y)),
            row![horizontal_space().width(Length::Fixed(x)),popup],
        ]).width(Length::Fill).height(Length::Fill).into()
    }

    pub(super) fn board_body(&self) -> Element<'_,Message> {
        if let Some(preview) = &self.board_preview { return self.board_reader(preview); }
        if self.graph_cards.is_empty() {
            return mouse_area(container(column![
                text("Начните историю").size(26),
                text("Создайте сцену, а потом продолжите её или добавьте выбор.").size(FONT_UI).color(pal_muted()),
                text_btn("Создать первую сцену",Message::BoardQuickAdd { from: None, kind: "scene" }).style(ui_btn_style(true)),
            ].spacing(12).align_x(iced::alignment::Horizontal::Center))
                .padding(12).center_x(Length::Fill).center_y(Length::Fill))
                .on_right_press(Message::CtxOpen(CtxMenu::BoardEmpty)).into();
        }
        let graph = crate::clipped_canvas::ordered_clipped_canvas_with_viewport(GraphCanvas {
            viewport: &self.board_viewport,
            cards:&self.graph_cards, edges:&self.graph_edges, selected:self.selected, zoom:self.board_zoom,offset:self.graph_offset,
            pan_active:self.graph_pan_last.is_some(),drag_active:self.drag.is_some() || self.port_from.is_some() || self.board_band.is_some(), image_handles:&self.graph_image_handles,
            port_from:self.port_from.or(self.link_from).or(self.board_cable_menu.map(|m|m.from)),
            port_pointer:self.port_pointer.or(self.board_cable_menu.map(|m|(m.drop.x,m.drop.y))),
            port_anchor:self.board_port_anchor.or(self.board_cable_menu.map(|m|m.source_anchor)),
            choice_label:self.choice_cable_label.as_deref(),
            pending_target_anchor:self.board_cable_menu.map(|m|m.target_anchor), link_mode:self.link_mode,
            selected_edge:self.selected_edge, multi:&self.board_multi, band:self.board_band,
        }, GraphCanvas::draw_clipped);
        let graph=if let Some(menu)=self.board_cable_menu { self.board_cable_popup(graph,menu) } else { graph };
        column![graph,hline(),self.board_context_actions()].height(Length::Fill).into()
    }

    fn board_reader<'a>(&'a self,preview:&'a BoardPreview)->Element<'a,Message> {
        let mut body=Column::new().spacing(12).width(Length::Fill);
        match preview {
            BoardPreview::Choose(ids)=>{
                body=body.push(text("С какой сцены начать?").size(24)).push(text("Есть несколько входов или замкнутый маршрут. Выберите точку входа.").size(FONT_UI).color(pal_muted()));
                for id in ids {
                    if let Some(c)=self.graph_cards.iter().find(|c|c.id==*id) {
                        body=body.push(text_btn(format!("{} · №{}", c.title,id),Message::BoardPlayStart(*id)));
                    }
                }
            }
            BoardPreview::Reading{session,route}=>{
                let f=session.frame();
                let recent=route.iter().rev().skip(1).take(3).collect::<Vec<_>>();
                let history=recent.into_iter().rev().filter_map(|id|self.graph_cards.iter().find(|c|c.id==*id)).map(|c|clip_chars(&c.title,24)).collect::<Vec<_>>().join(" / ");
                body=body.push(text(format!("ШАГ {:02}   ·   №{}",route.len(),f.card_id)).size(FONT_SMALL).color(pal_muted()));
                if !history.is_empty() {body=body.push(text(format!("Пройдено: {history}")).size(FONT_SMALL).color(pal_muted()));}
                body=body.push(text(f.title).size(24)).push(hline());
                if !f.body.trim().is_empty() {body=body.push(text(f.body).size(16));}
                for w in f.warnings {body=body.push(text(format!("• {w}")).size(FONT_UI));}
                let hint=match f.status { PlayStatus::Ending=>"Финал достигнут",PlayStatus::DeadEnd=>"Тупик · продолжение не задано",PlayStatus::Blocked=>"Переход заблокирован",PlayStatus::Limit=>"Достигнут предел шагов",PlayStatus::Playing=>if f.choices.len()>1 {"Выберите ответ или направление"} else {"Дальше по сюжету"} };
                body=body.push(text(hint).size(FONT_UI).color(pal_muted()));
                for option in f.choices {
                    body=body.push(button(text(option.label).size(FONT_UI)).padding([8,12])
                        .width(Length::Fill).style(ui_btn_style(false)).on_press(Message::BoardPlayChoice(option.edge_id)));
                }
                body=body.push(hline()).push(row![
                    button(text("Назад").size(FONT_UI)).padding([5,10]).style(ui_btn_style(false)).on_press_maybe(session.can_back().then_some(Message::BoardPlayBack)),
                    text_btn("Сначала",Message::BoardPlayRestart),text_btn("К доске",Message::BoardPlayExit)].spacing(6).wrap());
            }
        }
        scrollable(container(container(body).max_width(640).width(Length::Fill).padding(18).style(popup_box_style)).padding(12).center_x(Length::Fill))
            .height(Length::Fill).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app() -> (tempfile::TempDir,App,i64) {
        let dir=tempfile::tempdir().unwrap();
        let db=ProjectDatabase::open(dir.path().join("Доска.nw")).unwrap();
        let board=db.get_default_board().unwrap().unwrap().id;
        let page_id=db.create_page("Глава",PageKind::Page,None).unwrap();
        let (mut a,_)=App::new(); a.project=Some(OpenProject{db,page_id});
        a.show_tab(TabKind::Board);
        (dir,a,board)
    }
    fn changes(a:&App)->i64 { a.project.as_ref().unwrap().db.connection().query_row("select total_changes()",[],|r|r.get(0)).unwrap() }
    fn run(a:&mut App,m:Message) {let _=a.update(m);}
    #[test]
    fn context_edge_delete_keeps_the_unrelated_selected_card_in_a_legacy_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Старая доска.nw");
        let (board, page, from, to, unrelated, edge) = {
            let db = ProjectDatabase::open(&path).unwrap();
            let board = db.get_default_board().unwrap().unwrap().id;
            let page = db.create_page("Рукопись", PageKind::Page, None).unwrap();
            let from = db.create_board_card(board, "Вход", "scene", 0., 0.).unwrap();
            let to = db.create_board_card(board, "Финал", "ending", 480., 0.).unwrap();
            let unrelated = db.create_board_card(board, "Несвязанная заметка", "note", 0., 300.).unwrap();
            let edge = db.create_board_connection(board, from, to, &ConnectionSpec {
                connection_type: "arrow".into(), label: "Дальше".into(), ..Default::default()
            }).unwrap();
            db.connection().execute_batch("ALTER TABLE board_connections DROP COLUMN source_anchor;
                                            ALTER TABLE board_connections DROP COLUMN target_anchor;
                                            UPDATE project_meta SET value='1' WHERE key='schema_version';").unwrap();
            (board, page, from, to, unrelated, edge)
        };
        let db = ProjectDatabase::open(&path).unwrap();
        let (mut a, _) = App::new();
        a.project = Some(OpenProject { db, page_id: page });
        a.refresh_pages();
        a.show_tab(TabKind::Board);
        assert_eq!(a.graph_edges[0].source_anchor, "right");
        a.graph_press(unrelated, 15., 15.);
        run(&mut a, Message::GraphRelease);
        run(&mut a, Message::CtxOpen(CtxMenu::BoardEdge(edge)));
        let delete = a.context_entries().unwrap().into_iter()
            .find(|(label, _)| label == "Удалить связь").unwrap().1;
        run(&mut a, delete);
        assert!(a.graph_edges.is_empty());
        assert!(a.ctx.is_none());
        assert_eq!(a.status, "Связь удалена");
        drop(a);
        let db = ProjectDatabase::open(&path).unwrap();
        assert_eq!(db.list_board_cards(board).unwrap().iter().map(|c| c.id).collect::<Vec<_>>(), [from, to, unrelated]);
        assert!(db.list_board_connections(board).unwrap().is_empty());
    }

    #[test]
    fn card_context_preserves_an_explicit_group_and_replaces_it_outside() {
        let (_dir, mut a, board) = app();
        let db = &a.project.as_ref().unwrap().db;
        let left = db.create_board_card(board, "Первая", "scene", 0., 0.).unwrap();
        let middle = db.create_board_card(board, "Вторая", "scene", 420., 0.).unwrap();
        let right = db.create_board_card(board, "Третья", "scene", 840., 0.).unwrap();
        let edge = db.create_board_connection(board, left, middle, &ConnectionSpec::default()).unwrap();
        a.load_graph();
        a.graph_press(left, 15., 15.);
        run(&mut a, Message::GraphRelease);
        a.modifiers = Modifiers::CTRL;
        a.graph_press(middle, 15., 15.);
        a.modifiers = Modifiers::empty();
        run(&mut a, Message::CtxOpen(CtxMenu::BoardCard(middle)));
        assert_eq!(a.board_multi, HashSet::from([left, middle]));
        run(&mut a, Message::CtxOpen(CtxMenu::BoardCard(right)));
        assert_eq!(a.board_multi, HashSet::from([right]));
        run(&mut a, Message::CtxClose);
        a.on_key(Key::Named(Named::Delete), Modifiers::empty(), None);
        assert_eq!(a.graph_cards.iter().map(|c| c.id).collect::<Vec<_>>(), [left, middle]);
        assert_eq!(a.graph_edges[0].id, edge);

        a.graph_press(left, 15., 15.);
        run(&mut a, Message::GraphRelease);
        a.modifiers = Modifiers::CTRL;
        a.graph_press(middle, 15., 15.);
        a.modifiers = Modifiers::empty();
        a.on_key(Key::Named(Named::Delete), Modifiers::empty(), None);
        assert!(a.graph_cards.is_empty());
        assert!(a.graph_edges.is_empty());
    }

    #[test]
    fn drag_preserves_grabbed_side_and_snaps_outside_target_at_scaled_zoom() {
        let (_d,mut a,b)=app();
        let db=&a.project.as_ref().unwrap().db;
        let src=db.create_board_card(b,"А","scene",0.,0.).unwrap();
        let dst=db.create_board_card(b,"Б","ending",500.,0.).unwrap();
        a.load_graph(); a.board_zoom=2.; a.graph_offset=(-80.,31.);
        run(&mut a,Message::GraphPortPress{id:src,anchor:"bottom"});
        run(&mut a,Message::GraphMove{x:680.,y:-4.});
        run(&mut a,Message::GraphDrop{x:680.,y:-4.});
        assert_eq!(a.graph_edges.len(),1);
        let e=&a.graph_edges[0]; assert_eq!((e.source_card_id,e.target_card_id,e.source_anchor.as_str(),e.target_anchor.as_str()),(src,dst,"bottom","top"));
        a.connect_board_cards(src,dst,None,None);
        assert!(a.status.contains("уже есть")); assert_eq!(a.graph_edges.len(),1);
        run(&mut a,Message::Tool(Tool::Link)); a.graph_press(src,0.,0.); a.graph_press(src,0.,0.);
        assert_eq!(a.link_from,Some(src)); assert!(a.status.contains("собой"));
        a.on_key(Key::Named(Named::Escape),Modifiers::empty(),None);
        assert!(!a.link_mode && a.link_from.is_none());
    }
    #[test]
    fn nearby_ports_do_not_let_reverse_z_order_steal_the_nearer_socket() {
        let (_d,mut a,b)=app();
        let db=&a.project.as_ref().unwrap().db;
        let left=db.create_board_card(b,"Слева","scene",0.,0.).unwrap();
        let right=db.create_board_card(b,"Справа","scene",386.,0.).unwrap();
        let from=db.create_board_card(b,"Источник","scene",460.,-520.).unwrap();
        a.load_graph();
        let gap=Point::new(366.,115.);
        assert_eq!(board_port_at(&a.graph_cards,gap,0.46),Some((left,"right")));
        assert_eq!(board_target_at(&a.graph_cards,gap,0.46,from),Some((left,"right")));
        // At x=387 the right body owns the pointer, despite overlapping magnetic zones.
        assert_eq!(board_target_at(&a.graph_cards,Point::new(387.,115.),0.46,from),Some((right,"left")));
        a.graph_cards[1].x=359.;
        assert_eq!(board_target_at(&a.graph_cards,Point::new(359.5,118.),0.46,from),Some((right,"left")));
    }

    #[test]
    fn cable_popup_keeps_board_shortcuts_from_changing_selection_or_project() {
        let (_dir, mut a, board) = app();
        let db = &a.project.as_ref().unwrap().db;
        let src = db.create_board_card(board, "Начало", "scene", 0., 0.).unwrap();
        let other = db.create_board_card(board, "Другая сцена", "scene", 400., 0.).unwrap();
        let edge = db.create_board_connection(board, other, src, &ConnectionSpec::default()).unwrap();
        a.load_graph();
        let window = iced::window::Id::unique();
        a.main_window_id = Some(window);
        let before = changes(&a);

        for finish in [Message::Key(window, Key::Named(Named::Escape), Modifiers::empty(), None),
            Message::GraphCableSpawn("ending")]
        {
            run(&mut a, Message::GraphPortPress { id: src, anchor: "right" });
            run(&mut a, Message::GraphMove { x: 710., y: 360. });
            run(&mut a, Message::GraphDrop { x: 710., y: 360. });
            assert!(a.board_cable_menu.is_some());
            for (key, modifiers) in [
                (Key::Named(Named::Delete), Modifiers::empty()),
                (Key::Named(Named::Backspace), Modifiers::empty()),
                (Key::Character("a".into()), Modifiers::CTRL),
                (Key::Named(Named::Delete), Modifiers::CTRL),
            ] {
                run(&mut a, Message::Key(window, key, modifiers, None));
                assert!(a.board_cable_menu.is_some());
                assert_eq!(a.board_multi, HashSet::from([src]));
                assert_eq!(changes(&a), before);
            }
            run(&mut a, finish);
            assert!(a.board_cable_menu.is_none());
            assert!(a.graph_cards.iter().any(|card| card.id == src));
            assert!(a.graph_cards.iter().any(|card| card.id == other));
            assert!(a.graph_edges.iter().any(|link| link.id == edge));
        }
        assert_eq!(a.graph_cards.len(), 3);
        assert_eq!(a.graph_edges.len(), 2);
    }

    #[test]
    fn dropping_on_blank_only_prepares_intent_then_creates_atomically_without_moving_camera() {
        let (d,mut a,b)=app();
        let db=&a.project.as_ref().unwrap().db;
        let src=db.create_board_card(b,"Начало","scene",0.,0.).unwrap();
        a.load_graph(); a.board_zoom=0.46; a.graph_offset=(-75.,97.);
        let at=Point::new(710.,360.);
        let before=changes(&a);
        let window = iced::window::Id::unique();
        a.main_window_id = Some(window);
        for _ in 0..2 {
            run(&mut a,Message::GraphPortPress{id:src,anchor:"right"});
            run(&mut a,Message::GraphMove{x:at.x,y:at.y});
            run(&mut a,Message::GraphDrop{x:at.x,y:at.y});
            assert!(a.board_cable_menu.is_some());
            assert_eq!(changes(&a),before);
            if a.status.contains("Выберите") && a.graph_cards.len()==1 {
                run(&mut a, Message::Key(window, Key::Named(Named::Escape), Modifiers::empty(), None));
                assert!(a.board_cable_menu.is_none()); assert_eq!(changes(&a),before);
            }
        }
        run(&mut a,Message::GraphPortPress{id:src,anchor:"right"});
        run(&mut a,Message::GraphMove{x:at.x,y:at.y});
        run(&mut a,Message::GraphDrop{x:at.x,y:at.y});
        let menu=a.board_cable_menu.unwrap();
        run(&mut a,Message::GraphCableSpawn("choice"));
        assert!(a.board_cable_menu.is_none() && a.quick_edit_open());
        assert_eq!((a.board_zoom,a.graph_offset),(0.46,(-75.,97.)));
        let reopened=ProjectDatabase::open(d.path().join("Доска.nw")).unwrap();
        let cards=reopened.list_board_cards(b).unwrap();
        let edges=reopened.list_board_connections(b).unwrap();
        assert_eq!((cards.len(),edges.len()),(2,1));
        assert_eq!(edges[0].source_anchor,"right");
        assert_eq!(edges[0].target_anchor,menu.target_anchor);
        assert_eq!(graph_anchor_point(&cards[1], &edges[0].target_anchor),at);
    }

    #[test]
    fn rejected_atomic_spawn_keeps_intent_and_no_orphan() {
        let (_d,mut a,b)=app();
        let db=&a.project.as_ref().unwrap().db;
        let src=db.create_board_card(b,"Начало","scene",0.,0.).unwrap();
        db.connection().execute_batch("CREATE TRIGGER reject_spawn BEFORE INSERT ON board_connections BEGIN SELECT RAISE(ABORT,'rollback test'); END;").unwrap();
        a.load_graph();
        run(&mut a,Message::GraphPortPress{id:src,anchor:"right"});
        run(&mut a,Message::GraphMove{x:700.,y:390.});
        run(&mut a,Message::GraphDrop{x:700.,y:390.});
        run(&mut a,Message::GraphCableSpawn("ending"));
        assert!(a.status.contains("rollback test"));
        assert!(a.board_cable_menu.is_some() && !a.quick_edit_open());
        let db=&a.project.as_ref().unwrap().db;
        assert_eq!(db.list_board_cards(b).unwrap().len(),1);
        assert!(db.list_board_connections(b).unwrap().is_empty());
    }

    #[test]
    fn atlas_and_unlabelled_legacy_connections_are_compared_like_story_answers() {
        let (_d,mut a,b)=app();
        let db=&a.project.as_ref().unwrap().db;
        let c=db.create_board_card(b,"Выбор","choice",0.,0.).unwrap();
        let e=db.create_board_card(b,"Мост","ending",600.,0.).unwrap();
        let n=db.create_board_card(b,"Атлас","note",600.,300.).unwrap();
        db.update_board_card(c,&BoardCardPatch{extra_json:Some(json!({"choice_options":["Мост"]}).to_string()),..Default::default()}).unwrap();
        db.create_board_connection(b,c,n,&ConnectionSpec{label:"Мост".into(),..Default::default()}).unwrap();
        a.load_graph();
        assert_eq!(link_candidate(&a.graph_cards,&a.graph_edges,c,e),Ok(("choice","Мост".into())));
        let db=&a.project.as_ref().unwrap().db;
        db.create_board_connection(b,c,e,&Default::default()).unwrap();
        a.load_graph();
        assert!(link_candidate(&a.graph_cards,&a.graph_edges,c,e).is_err());
    }

    #[test]
    fn dropping_from_legacy_choice_does_not_reuse_an_answer_named_by_its_destination() {
        let (_d,mut a,b)=app();
        let db=&a.project.as_ref().unwrap().db;
        let c=db.create_board_card(b,"Выбор","choice",0.,0.).unwrap();
        let e=db.create_board_card(b,"Мост","ending",600.,0.).unwrap();
        db.update_board_card(c,&BoardCardPatch{extra_json:Some(json!({"choice_options":["Мост"],"старое":true}).to_string()),..Default::default()}).unwrap();
        let old=db.create_board_connection(b,c,e,&Default::default()).unwrap();
        a.load_graph();
        run(&mut a,Message::GraphPortPress{id:c,anchor:"bottom"});
        run(&mut a,Message::GraphMove{x:170.,y:390.});
        run(&mut a,Message::GraphDrop{x:170.,y:390.});
        run(&mut a,Message::GraphCableSpawn("ending"));
        assert_eq!(a.graph_edges.len(),2);
        let edge=a.graph_edges.iter().find(|x|x.id!=old).unwrap();
        assert_eq!(edge.label,"Ответ 1");
        assert!(a.graph_edges.iter().find(|x|x.id==old).unwrap().label.is_empty());
        let meta=card_field_values(&a.graph_cards[0].extra_json);
        assert_eq!(meta.get("choice_options"),Some(&json!(["Мост","Ответ 1"])));
        assert_eq!(meta.get("старое"),Some(&json!(true)));
    }

    #[test]
    fn labelled_legacy_arrow_is_one_transition_but_distinct_choices_may_share_their_target() {
        let (_d,mut a,b)=app();
        let db=&a.project.as_ref().unwrap().db;
        let s=db.create_board_card(b,"Сцена","scene",0.,0.).unwrap();
        let c=db.create_board_card(b,"Выбор","choice",480.,0.).unwrap();
        let cond=db.create_board_card(b,"Условие","condition",480.,280.).unwrap();
        let e=db.create_board_card(b,"Выход","ending",960.,0.).unwrap();
        db.update_board_card(c,&BoardCardPatch{extra_json:Some(json!({"choice_options":["Быстро","Медленно"]}).to_string()),..Default::default()}).unwrap();
        db.create_board_connection(b,s,c,&ConnectionSpec{label:"Дальше".into(),..Default::default()}).unwrap();
        a.load_graph();
        a.connect_board_cards(s,c,None,None); assert!(a.status.contains("уже есть")); assert_eq!(a.graph_edges.len(),1);
        a.connect_board_cards(c,e,None,None); a.connect_board_cards(c,e,None,None);
        a.connect_board_cards(cond,e,None,None); a.connect_board_cards(cond,e,None,None);
        assert_eq!(a.graph_edges.iter().map(|edge|(edge.connection_type.as_str(),edge.label.as_str())).collect::<Vec<_>>(),
                   [("arrow","Дальше"),("choice","Быстро"),("choice","Медленно"),("true",""),("false","")]);
    }
    #[test]
    fn branch_builder_preserves_legacy_fields_and_rolls_back_the_whole_failed_batch() {
        let (_d,mut a,b)=app();
        let db=&a.project.as_ref().unwrap().db;
        let id=db.create_board_card(b,"Дверь","choice",10.,20.).unwrap();
        let meta=json!({"choice_options":["Войти","Уйти"],"board_custom":{"v":123}});
        db.update_board_card(id,&BoardCardPatch{extra_json:Some(meta.to_string()),..Default::default()}).unwrap();
        a.load_graph(); a.selected=Some(id); a.open_card_edit();
        let lines=a.card_edit.as_ref().unwrap().choice_lines.as_ref().unwrap().text();
        assert_eq!(lines.trim_end(),"Войти\nУйти");
        run(&mut a,Message::CardEditTitle("Решение".into())); a.save_card_edit();
        assert_eq!(serde_json::from_str::<Value>(&a.graph_cards[0].extra_json).unwrap(),meta);
        a.project.as_ref().unwrap().db.connection().execute_batch("CREATE TRIGGER reject_second BEFORE INSERT ON board_connections WHEN NEW.label='Уйти' BEGIN SELECT RAISE(ABORT,'no'); END;").unwrap();
        a.choice_branches(); assert!(a.status.starts_with("Ветки не созданы"));
        let db=&a.project.as_ref().unwrap().db; assert_eq!(db.list_board_cards(b).unwrap().len(),1); assert!(db.list_board_connections(b).unwrap().is_empty());
        db.connection().execute_batch("DROP TRIGGER reject_second").unwrap();
        a.choice_branches(); assert_eq!(a.graph_edges.len(),2); assert_eq!(a.graph_cards.len(),3);
        assert!(a.graph_cards[1].y+card_size(&a.graph_cards[1]).height as f64<=a.graph_cards[2].y);
        a.choice_branches(); assert_eq!(a.graph_edges.len(),2);
    }
    #[test]
    fn validation_report_captures_delete_and_closes_with_escape() {
        let (_d,mut a,b)=app();
        let db=&a.project.as_ref().unwrap().db;
        let id=db.create_board_card(b,"Сцена","scene",0.,0.).unwrap();
        a.load_graph(); a.selected=Some(id); a.board_multi.insert(id);
        run(&mut a,Message::Tool(Tool::FlowValidate));
        assert!(a.flow_report.is_some());
        a.on_key(Key::Named(Named::Delete),Modifiers::empty(),None);
        assert!(a.graph_cards.iter().any(|c|c.id==id));
        a.on_key(Key::Named(Named::Escape),Modifiers::empty(),None);
        assert!(a.flow_report.is_none());
    }
    #[test]
    fn preview_switches_named_branches_without_modifying_even_one_row() {
        let (d,mut a,b)=app();
        let db=&a.project.as_ref().unwrap().db;
        let start=db.create_board_card(b,"Перекрёсток","choice",0.,0.).unwrap();
        let end=db.create_board_card(b,"Дом","ending",500.,0.).unwrap();
        let stop=db.create_board_card(b,"Пустырь","scene",500.,300.).unwrap();
        let to_end=db.create_board_connection(b,start,end,&ConnectionSpec{connection_type:"choice".into(),label:"Домой".into(),..Default::default()}).unwrap();
        let to_stop=db.create_board_connection(b,start,stop,&ConnectionSpec{connection_type:"choice".into(),label:"В поле".into(),..Default::default()}).unwrap();
        a.load_graph(); let count=changes(&a);
        run(&mut a,Message::BoardPlayOpen); let frame=|a:&App| match a.board_preview.as_ref().unwrap(){
            BoardPreview::Reading{session,..}=>session.frame(), _=>panic!("expected reader")};
        assert_eq!(frame(&a).choices.iter().map(|x|x.label.as_str()).collect::<Vec<_>>(),["Домой","В поле"]);
        run(&mut a,Message::BoardPlayChoice(to_end)); assert_eq!(frame(&a).status,PlayStatus::Ending);
        run(&mut a,Message::BoardAddCard("scene".into())); run(&mut a,Message::DeleteSelectedEdge);
        a.on_key(Key::Named(Named::Delete),Modifiers::empty(),None);
        run(&mut a,Message::BoardPlayBack); run(&mut a,Message::BoardPlayChoice(to_stop)); assert_eq!(frame(&a).status,PlayStatus::DeadEnd);
        run(&mut a,Message::BoardPlayRestart); assert_eq!(frame(&a).card_id,start);
        run(&mut a,Message::BoardPlayExit); assert!(a.board_preview.is_none());
        assert_eq!(changes(&a),count);
        let reopened=ProjectDatabase::open(d.path().join("Доска.nw")).unwrap(); assert_eq!(reopened.list_board_connections(b).unwrap().len(),2);
    }
}
