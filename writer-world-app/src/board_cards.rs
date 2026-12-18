//! Card artwork is only a view of existing titles, fields and graph transitions.
use super::*;
use iced::advanced::graphics::text::Paragraph;
use iced::advanced::text::{LineHeight, Paragraph as _, Shaping, Text, Wrapping};
use writer_world_core::story_graph::normalize_choice_options;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CardKind { Scene, Choice, Ending, Speech, Logic, Note }

fn kind(card: &BoardCard) -> CardKind {
    match card.card_type.as_str() {
        "scene" => CardKind::Scene,
        "choice" => CardKind::Choice,
        "ending" => CardKind::Ending,
        "dialogue" | "line" => CardKind::Speech,
        "condition" | "instruction" | "jump" | "hub" => CardKind::Logic,
        _ => CardKind::Note,
    }
}

/// New cards only. Legacy geometry is still read through the unchanged card_size.
pub(super) fn new_story_dimensions(kind: &str) -> Option<(f64, f64)> {
    match kind {
        "scene" => Some((248., 164.)),
        "choice" => Some((256., 178.)),
        "ending" => Some((220., 140.)),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Answer { title: String, edge_id: Option<i64> }

impl Answer { fn linked(&self) -> bool { self.edge_id.is_some() } }

fn card_answers(
    card: &BoardCard, fields: &serde_json::Map<String, Value>,
    outgoing: &[&BoardConnection], cards: &HashMap<i64, &BoardCard>,
) -> Vec<Answer> {
    let mut labels: Vec<_> = outgoing.iter().filter_map(|edge| {
        let target = cards.get(&edge.target_card_id)?;
        if card.board_id != edge.board_id || card.board_id != target.board_id || story_node_type(&target.card_type).is_none() {
            return None;
        }
        let target_title = if target.title.trim().is_empty() { story_node_type(&target.card_type)?.title } else { target.title.trim() };
        let label = if !edge.label.trim().is_empty() { edge.label.trim().to_owned() } else {
            match edge.connection_type.as_str() {
                "true" => format!("Да: {target_title}"),
                "false" => format!("Нет: {target_title}"),
                _ => target_title.to_owned(),
            }
        };
        Some((label,edge.id,false))
    }).collect();
    let mut answers: Vec<_> = normalize_choice_options(fields.get("choice_options").unwrap_or(&Value::Null))
        .into_iter().map(|title| {
            let matching = labels.iter_mut().find(|(label,_,taken)| !*taken && label.to_lowercase() == title.to_lowercase());
            let edge_id = matching.map(|(_,id,taken)| { *taken=true; *id });
            Answer { title, edge_id }
        }).collect();
    answers.extend(labels.into_iter().filter(|(_,_,taken)| !taken).map(|(title,id,_)| Answer { title, edge_id: Some(id) }));
    answers
}

pub(super) const CHOICE_ROW_ANCHOR: &str = "choice-right";
const CHOICE_TITLE_BOTTOM: f32=67.;
const ROW_H: f32=22.;
const ROW_STEP: f32=25.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CardControl {
    SceneText,
    NoteText,
    EndingTest,
    Follow(i64),
    ChoiceCable(String),
}

struct ChoiceRows {
    rows: Vec<Answer>,
    hidden: usize,
}

fn choice_rows(card:&BoardCard,outgoing:&[&BoardConnection],cards:&HashMap<i64,&BoardCard>) -> ChoiceRows {
    let v=card_field_values(&card.extra_json);
    let mut rows=card_answers(card,&v,outgoing,cards);
    let capacity=((card_size(card).height-CHOICE_TITLE_BOTTOM-13.)/ROW_STEP).floor().max(1.) as usize;
    let trim = if rows.len()>capacity && capacity>=3 {capacity-1} else {capacity};
    let hidden=rows.len().saturating_sub(trim);
    rows.truncate(trim);
    ChoiceRows {rows,hidden}
}

fn local_at(card:&BoardCard,x:f32,y:f32) -> Point { Point::new(card.x as f32+x,card.y as f32+y) }
fn row_top(i: usize) -> f32 { CHOICE_TITLE_BOTTOM + ROW_STEP*i as f32 }
fn action_rect(card:&BoardCard) -> Rectangle {
    let w=card_size(card).width;
    Rectangle::new(local_at(card,12.,card_size(card).height-33.),Size::new((w-24.).min(156.),24.))
}

fn row_socket(card:&BoardCard,i:usize)->Point {
    local_at(card,card_size(card).width,row_top(i)+ROW_H*0.5)
}

/// The same fixed model rows back the drawing, pointer actions and wire starts.
pub(super) fn choice_wire_origin(card:&BoardCard,outgoing:&[&BoardConnection],cards:&HashMap<i64,&BoardCard>,
    label:Option<&str>,edge_id:Option<i64>) -> Option<Point> {
    if card.card_type!="choice" {return None;}
    let choices=choice_rows(card,outgoing,cards);
    let i=choices.rows.iter().position(|row| match edge_id {
        Some(id)=>row.edge_id==Some(id),
        None=>row.edge_id.is_none() && label.is_some_and(|s|s.trim().to_lowercase()==row.title.trim().to_lowercase()),
    })?;
    Some(row_socket(card,i))
}

fn row_has_physical_socket(row:&Answer,outgoing:&[&BoardConnection])->bool {
    row.edge_id.is_none_or(|id|outgoing.iter().any(|e|e.id==id && e.source_anchor==CHOICE_ROW_ANCHOR))
}

pub(super) fn row_socket_near(card:&BoardCard,outgoing:&[&BoardConnection],cards:&HashMap<i64,&BoardCard>,m:Point,z:f32)->bool {
    if card.card_type!="choice" || z<0.44 {return false;}
    choice_rows(card,outgoing,cards).rows.iter().enumerate().any(|(i,row)| {
        let p=row_socket(card,i);
        row_has_physical_socket(row,outgoing) && (p.x-m.x).hypot(p.y-m.y)*z<11.
    })
}

pub(super) fn control_at(card:&BoardCard,m:Point,z:f32,outgoing:&[&BoardConnection],cards:&HashMap<i64,&BoardCard>) -> Option<CardControl> {
    if z<0.44 { return None; }
    match card.card_type.as_str() {
        "scene" if z>=0.58 && action_rect(card).contains(m) => Some(CardControl::SceneText),
        "note" if z>=0.58 && action_rect(card).contains(m) => Some(CardControl::NoteText),
        "ending" if z>=0.58 && action_rect(card).contains(m) => Some(CardControl::EndingTest),
        "choice" => {
            let w=card_size(card).width;
            let x=m.x-card.x as f32;
            let y=m.y-card.y as f32;
            let choices=choice_rows(card,outgoing,cards);
            for (i,row) in choices.rows.iter().enumerate() {
                let top=row_top(i);
                let at_port=(x-w).abs()*z<=11. && (y-top-ROW_H*0.5).abs()<=ROW_H*0.48;
                if at_port && row_has_physical_socket(row,outgoing) {
                    return Some(if let Some(id)=row.edge_id {CardControl::Follow(id)} else {CardControl::ChoiceCable(row.title.clone())});
                }
                if z>=0.58 && x>=10. && x<=w-11. && y>=top && y<=top+ROW_H {
                    if let Some(id)=row.edge_id {return Some(CardControl::Follow(id));}
                    if x>=w-66. {return Some(CardControl::ChoiceCable(row.title.clone()));}
                }
            }
            None
        }
        _=>None,
    }
}

fn board_font(bold: bool) -> iced::Font {
    iced::Font { weight: if bold { iced::font::Weight::Bold } else { iced::font::Weight::Normal }, ..iced::Font::DEFAULT }
}

fn label_width(value: &str, size: f32, bold: bool) -> f32 {
    // Measured with the exact on-screen font. Cache repeats, e.g. every pan frame.
    type Widths = std::cell::RefCell<HashMap<(String,u32,bool),f32>>;
    thread_local! { static WIDTHS: Widths = Widths::default(); }
    let key = (value.to_owned(),size.to_bits(),bold);
    if let Some(width) = WIDTHS.with(|cache| cache.borrow().get(&key).copied()) { return width; }
    let width = Paragraph::with_text(Text {
        content: value, bounds: Size::INFINITY, size: iced::Pixels(size), line_height: LineHeight::Relative(1.2),
        font: board_font(bold), horizontal_alignment: iced::alignment::Horizontal::Left,
        vertical_alignment: iced::alignment::Vertical::Top, shaping: Shaping::Basic, wrapping: Wrapping::None,
    }).min_width();
    WIDTHS.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.len() >= 8192 { cache.clear(); }
        cache.insert(key,width);
    });
    width
}

fn clipped_label(value: &str, available: f32, size: f32, bold: bool) -> String {
    if label_width(value,size,bold) <= available { return value.to_owned(); }
    if label_width("…",size,bold) > available { return String::new(); }
    let ends: Vec<_> = value.char_indices().map(|(offset,_)|offset).chain([value.len()]).collect();
    let (mut lo,mut hi)=(0,ends.len()-1);
    while lo < hi {
        let probe=(lo+hi+1)/2;
        if label_width(&format!("{}…",value[..ends[probe]].trim_end()),size,bold) <= available { lo=probe; }
        else { hi=probe-1; }
    }
    format!("{}…",value[..ends[lo]].trim_end())
}

fn pixel_lines(value: &str, available: f32, size: f32, bold: bool, max_lines: usize) -> Vec<String> {
    let source: String = value.chars().take(360).collect();
    let words: Vec<_> = source.split_whitespace().collect();
    let mut lines=Vec::new();
    let mut rest=words.as_slice();
    while !rest.is_empty() && lines.len()<max_lines {
        if lines.len()+1==max_lines {
            lines.push(clipped_label(&rest.join(" "),available,size,bold));
            break;
        }
        let mut count=1;
        while count<rest.len() && label_width(&rest[..=count].join(" "),size,bold)<=available { count+=1; }
        lines.push(clipped_label(&rest[..count].join(" "),available,size,bold));
        rest=&rest[count..];
    }
    lines
}

struct CardPaint {
    origin: Point,
    size: Size, // shared model geometry, not an independent visual size
    zoom: f32,
    paper: Color,
    neutral: Color,
    line: Color,
    ink: Color,
    muted: Color,
    head: Color,
    head_ink: Color,
}

impl CardPaint {
    fn new(card: &BoardCard, z: f32) -> Self {
        let dark = is_dark();
        Self {
            origin: Point::new(card.x as f32 * z, card.y as f32 * z), size: card_size(card), zoom: z,
            paper: if dark { hex(0x2C3138) } else { hex(0xFFFEFB) },
            neutral: if dark { hex(0x353B44) } else { hex(0xECEEEA) },
            line: if dark { hex(0x56606A) } else { hex(0xCFD2CC) },
            ink: pal_text(), muted: pal_muted(),
            head: if dark { hex(0x414951) } else { hex(0x343936) },
            head_ink: hex(0xF5F5EF),
        }
    }

    fn point(&self, x: f32, y: f32) -> Point {
        Point::new(self.origin.x + x*self.zoom, self.origin.y + y*self.zoom)
    }

    fn scale(&self, w: f32, h: f32) -> Size { Size::new(w*self.zoom,h*self.zoom) }

    fn rect(&self, frame: &mut Frame, x: f32, y: f32, w: f32, h: f32, fill: Color) {
        frame.fill_rectangle(self.point(x,y),self.scale(w,h),fill);
    }

    fn round(&self, frame: &mut Frame, x: f32, y: f32, w: f32, h: f32, r: f32, fill: Color) {
        frame.fill(&rounded_rect(self.point(x,y),self.scale(w,h),r*self.zoom),fill);
    }

    fn font_px(&self, font: f32, floor: f32) -> f32 { (font * self.zoom).max(floor) }

    fn text(&self, frame: &mut Frame, value: &str, x: f32, y: f32, width: f32, font: f32, floor: f32, color: Color, bold: bool) {
        let px = self.font_px(font,floor);
        let source: String = value.chars().take(360).collect();
        let value = clipped_label(&source.split_whitespace().collect::<Vec<_>>().join(" "),width*self.zoom,px,bold);
        if value.is_empty() { return; }
        frame.fill_text(canvas::Text {
            content: value, position: self.point(x,y), color, size: iced::Pixels(px),
            font: board_font(bold), shaping: Shaping::Basic, ..canvas::Text::default()
        });
    }

    fn passage(&self, frame: &mut Frame, value: &str, x: f32, y: f32, width: f32, max_lines: usize) {
        for (i,line) in pixel_lines(value,width*self.zoom,self.font_px(13.,9.),false,max_lines).iter().enumerate() {
            self.text(frame,line,x,y+18.*i as f32,width,13.,9.,self.muted,false);
        }
    }

    fn heading(&self, frame: &mut Frame, value: &str, x: f32, y: f32, width: f32,
        font: f32, max_lines: usize, color: Color) -> f32 {
        let rows=pixel_lines(value,width*self.zoom,self.font_px(font,11.),true,max_lines);
        for (i,line) in rows.iter().enumerate() {
            self.text(frame,line,x,y+(font+1.)*i as f32,width,font,11.,color,true);
        }
        rows.len().saturating_sub(1) as f32*(font+1.)
    }

    fn shape(&self, kind: CardKind, dy: f32) -> canvas::Path {
        let (w,h) = (self.size.width,self.size.height);
        match kind {
            CardKind::Note => {
                let fold = 14.;
                canvas::Path::new(|b| {
                    b.move_to(self.point(0.,dy));
                    b.line_to(self.point(w-fold,dy));
                    b.line_to(self.point(w,dy+fold));
                    b.line_to(self.point(w,dy+h));
                    b.line_to(self.point(0.,dy+h));
                    b.close();
                })
            }
            CardKind::Scene => rounded_rect(self.point(0.,dy),self.scale(w,h),7.*self.zoom),
            CardKind::Ending => rounded_rect(self.point(0.,dy),self.scale(w,h),16.*self.zoom),
            CardKind::Choice => rounded_rect(self.point(0.,dy),self.scale(w,h),5.*self.zoom),
            _ => rounded_rect(self.point(0.,dy),self.scale(w,h),5.*self.zoom),
        }
    }

    fn stripe(&self, frame: &mut Frame, points: &[(f32,f32)], color: Color) {
        let path = canvas::Path::new(|b| {
            let Some((x,y)) = points.first() else { return; };
            b.move_to(self.point(*x,*y));
            for (x,y) in &points[1..] { b.line_to(self.point(*x,*y)); }
        });
        frame.stroke(&path,canvas::Stroke::default().with_color(color).with_width((1.6*self.zoom).max(0.9)));
    }
}

fn title<'a>(card: &'a BoardCard, fallback: &'a str) -> &'a str {
    if card.title.trim().is_empty() { fallback } else { &card.title }
}

fn aspect_fit(container: f32, w: u32, h: u32) -> Size {
    let scale = (container/w.max(1) as f32).min(container/h.max(1) as f32);
    Size::new(w as f32 * scale,h as f32 * scale)
}

/// Outgoing transitions are already indexed per card, not scanned for every card.
pub(super) fn draw_card(
    frame:&mut Frame, card:&BoardCard, z:f32, outline:Color, outline_width:f32,
    outgoing:&[&BoardConnection], cards:&HashMap<i64,&BoardCard>,
    thumbnail:Option<&(ImageHandle,(u32,u32))>, hover:Option<Point>, active_answer:Option<&str>,
) -> Color {
    let p=CardPaint::new(card,z);
    let k=kind(card);
    let (w,h)=(p.size.width,p.size.height);
    let detailed=z>=0.58;
    let dark=is_dark();
    let film=if dark {hex(0x161C23)} else {hex(0x272D2A)};
    let warm=if dark {hex(0x333632)} else {hex(0xF5F1DF)};
    let studio=if dark {hex(0x293337)} else {hex(0xEDF1EC)};
    let field_bed=if dark {hex(0x353F46)} else {hex(0xE2E9E1)};
    let bright=if dark {hex(0xF5F4ED)} else {hex(0xFDFBF0)};
    let values=card_field_values(&card.extra_json);
    let field=|k|values.get(k).and_then(Value::as_str).unwrap_or("").trim();
    let content=card.content.trim();
    let caption=story_node_type(&card.card_type).map_or(match card.card_type.as_str() {
        "character"=>"ПЕРСОНАЖ", "location"=>"ЛОКАЦИЯ", "event"=>"СОБЫТИЕ", "item"=>"ПРЕДМЕТ",
        "organization"=>"ОРГАНИЗАЦИЯ", "craft"=>"КРАФТ", _=>"ЗАМЕТКА",
    },|typ|typ.badge);
    let surface=match k {CardKind::Scene=>film,CardKind::Choice=>studio,CardKind::Ending=>warm,CardKind::Note=>warm,_=>p.paper};
    let body=p.shape(k,0.);
    frame.fill(&p.shape(k,3.),Color::from_rgba(0.,0.,0.,0.15));
    frame.fill(&body,surface);
    let hover=hover.filter(|at|node_contains(card,*at) || (at.x-card.x as f32-w).abs()*z<=11.);
    let hovered=|r:Rectangle| hover.is_some_and(|at|r.contains(at));
    let local_action=|frame:&mut Frame,label:&str,button_ink:Color,base:Color,over:Color| {
        if !detailed {return;}
        let zone=action_rect(card);
        let x=zone.x-card.x as f32;
        let y=zone.y-card.y as f32;
        p.round(frame,x,y,zone.width,zone.height,4.,if hovered(zone) {over} else {base});
        p.text(frame,label,x+9.,y+4.,zone.width-28.,12.,9.,button_ink,true);
        let cx=x+zone.width-15.; let cy=y+12.;
        p.stripe(frame,&[(cx-2.,cy-3.),(cx+2.,cy),(cx-2.,cy+3.)],button_ink);
    };
    match k {
        CardKind::Scene => {
            // Film slate: matte border, frame counter, separate manuscript area.
            p.text(frame,"СЦЕНА",14.,7.,w-82.,10.,8.,bright,true);
            let take=format!("{:02}",card.id);
            p.text(frame,&take,w-42.,7.,31.,10.,8.,bright,true);
            let sheet_h=if detailed {h-65.} else {h-37.};
            p.round(frame,9.,28.,w-18.,sheet_h.max(58.),3.,p.paper);
            let preview_y=50.+p.heading(frame,title(card,"Новая сцена"),17.,35.,w-34.,18.,if detailed {2} else {1},p.ink);
            let preview=if !field("scene_summary").is_empty() {field("scene_summary")}
                else if !content.is_empty(){content}else{field("scene_goal")};
            if detailed {
                let start=preview_y+11.;
                let n=(((h-39.-start)/18.).floor() as usize).min(3);
                let mut x=18.;
                if let Some((image,(iw,ih)))=thumbnail {
                    if h-37.-start>34. {
                        let fit=aspect_fit(31.,*iw,*ih);
                        frame.draw_image(Rectangle::new(p.point(17.,start+2.),p.scale(fit.width,fit.height)),image);
                        x=53.;
                    }
                }
                if n>0 && !preview.is_empty(){p.passage(frame,preview,x,start,w-x-15.,n);}
                else if h-44.>start {p.rect(frame,x,start+8.,(w-x-22.)*0.64,1.,p.line);}
            } else {
                p.rect(frame,17.,65.,(w-34.)*0.74,1.3,p.line);
                p.rect(frame,17.,75.,(w-34.)*0.53,1.3,p.line);
            }
            local_action(frame,"Текст сцены",bright,if dark{hex(0x333D45)}else{hex(0x3D4740)},hex(0x536758));
        }
        CardKind::Choice => {
            // The fan structure is made by three offset paper tabs, not by color badges.
            p.rect(frame,0.,0.,w,5.,p.head);
            p.stripe(frame,&[(13.,17.),(20.,17.),(27.,11.)],p.muted);
            p.stripe(frame,&[(20.,17.),(27.,23.)],p.muted);
            p.text(frame,"РАЗВИЛКА",36.,9.,w-50.,10.,8.,p.muted,true);
            let name=title(card,"Что выбрать?");
            let prompt=field("choice_prompt");
            let second=detailed&&!prompt.is_empty()&&prompt!=name;
            let _=p.heading(frame,name,12.,26.,w-24.,17.,if detailed&&!second {2} else {1},p.ink);
            if second {p.text(frame,prompt,12.,47.,w-24.,11.,9.,p.muted,false);}
            let list=choice_rows(card,outgoing,cards);
            for (i,row) in list.rows.iter().enumerate() {
                let top=row_top(i);
                let indent=8.+(i as f32*2.).min(7.);
                let socket=row_socket(card,i);
                let hot=hover.is_some_and(|m| (m.y-socket.y).abs()<=ROW_H*0.5 &&
                    m.x>=card.x as f32+indent && m.x<=card.x as f32+w+11./z);
                let armed=active_answer.is_some_and(|label|label.trim()==row.title.trim());
                let bed=if hot||armed {if dark {hex(0x4F6159)} else {hex(0xCFDDD1)}} else {field_bed};
                p.round(frame,indent,top,w-indent-8.,ROW_H,3.,bed);
                p.round(frame,indent+5.,top+4.,14.,14.,3.,p.head);
                if detailed {
                    p.text(frame,&(i+1).to_string(),indent+9.,top+4.4,11.,9.,7.,bright,true);
                    p.text(frame,&row.title,indent+25.,top+3.,w-indent-if row.linked(){45.}else{94.},12.,9.,p.ink,true);
                    if row.linked() {
                        p.stripe(frame,&[(w-17.,top+7.),(w-13.,top+11.),(w-17.,top+15.)],p.muted);
                    }
                } else {
                    p.rect(frame,indent+26.,top+8.,(w-indent-46.)*(0.62-0.09*(i.min(4) as f32)),2.,p.muted);
                }
                if z>=0.44 && row_has_physical_socket(row,outgoing) {
                    let center=p.point(w,top+ROW_H*0.5);
                    let radius=if hot||armed {6.2} else {4.0};
                    let stroke=if hot {pal_accent()} else {p.muted};
                    let port=if row.linked() {
                        rounded_rect(Point::new(center.x-radius,center.y-radius),Size::new(2.*radius,2.*radius),1.5)
                    } else {canvas::Path::circle(center,radius)};
                    frame.fill(&port,if armed||hot {pal_accent()} else if row.linked(){p.muted}else{surface});
                    frame.stroke(&port,canvas::Stroke::default().with_color(stroke).with_width(1.3));
                }
                if !row.linked() && detailed && !hot {
                    p.text(frame,"связать",w-64.,top+6.,48.,9.,8.,p.muted,false);
                }
            }
            if list.rows.is_empty() {
                p.round(frame,9.,CHOICE_TITLE_BOTTOM,w-18.,ROW_H,3.,field_bed);
                if detailed {p.text(frame,"Добавьте варианты в свойствах",17.,CHOICE_TITLE_BOTTOM+4.,w-34.,11.,9.,p.muted,false);}
            } else if list.hidden>0 && detailed {
                let y=(row_top(list.rows.len())+1.).min(h-17.);
                p.text(frame,&format!("Ещё {}",list.hidden),15.,y,w-34.,10.,8.,p.muted,true);
            }
        }
        CardKind::Ending => {
            // Terminal silhouette: a closed final seal and no forward action.
            p.round(frame,w-28.,12.,17.,h-24.,8.,film);
            p.round(frame,w-24.,21.,9.,9.,3.,warm);
            p.text(frame,"ФИНАЛ",15.,11.,w-56.,10.,8.,p.muted,true);
            let extra=p.heading(frame,title(card,"Финал"),15.,30.,w-52.,20.,if detailed{2}else{1},p.ink);
            let result=if field("ending_result").is_empty(){content}else{field("ending_result")};
            let y=59.+extra;
            let n=(((h-37.-y)/18.).floor() as usize).min(2);
            if detailed && !result.is_empty() && n>0 {p.passage(frame,result,15.,y,w-55.,n);}
            local_action(frame,"Смотреть финал",p.ink,field_bed,if dark{hex(0x49584E)}else{hex(0xD4DDD0)});
        }
        CardKind::Note => {
            let triangle=canvas::Path::new(|b| {
                b.move_to(p.point(w-14.,0.));b.line_to(p.point(w,14.));b.line_to(p.point(w-14.,14.));b.close();
            });
            frame.fill(&triangle,if dark{hex(0x55584C)}else{hex(0xE0D9BE)});
            let rule=if dark {hex(0x656757)} else {hex(0xC6BC9C)};
            p.rect(frame,12.,6.,2.,h-16.,rule);
            p.text(frame,caption,22.,10.,w-47.,10.,8.,p.muted,true);
            let x0=22.;
            let extra=p.heading(frame,title(card,"Заметка"),x0,29.,w-41.,16.,if detailed{2}else{1},p.ink);
            if detailed {
                let y=55.+extra;
                let x=if let Some((image,(iw,ih)))=thumbnail {
                    let fit=aspect_fit(47.,*iw,*ih);
                    frame.draw_image(Rectangle::new(p.point(x0,y+3.),p.scale(fit.width,fit.height)),image);
                    x0+54.
                } else {x0};
                let note=card.card_type=="note";
                let reserved=if note {39.} else {11.};
                let max=(((h-y-reserved)/18.).floor() as usize).min(4);
                if max>0 {p.passage(frame,content,x,y,w-x-14.,max);}
                if note {local_action(frame,"Править заметку",p.ink,field_bed,if dark{hex(0x49584E)}else{hex(0xD4DDD0)});}
            }
        }
        CardKind::Speech|CardKind::Logic => {
            if k==CardKind::Speech {
                p.round(frame,9.,10.,3.,h-20.,1.5,p.muted);
                p.stripe(frame,&[(22.,18.),(27.,10.),(27.,17.)],p.muted);
            } else {
                let diamond=canvas::Path::new(|b| {
                    b.move_to(p.point(21.,8.));b.line_to(p.point(28.,15.));b.line_to(p.point(21.,22.));b.line_to(p.point(14.,15.));b.close();
                });
                frame.fill(&diamond,p.head);
            }
            p.text(frame,caption,35.,9.,w-48.,10.,8.,p.muted,true);
            let x=if k==CardKind::Speech{20.}else{13.};
            let extra=p.heading(frame,title(card,caption),x,31.,w-x-12.,18.,if detailed{2}else{1},p.ink);
            if detailed {
                let fields=visible_card_fields(card);
                let preview=fields.iter().find(|(key,_)|key!="Говорящий").map_or(content,|(_,v)|v.as_str());
                let speaker=field("speaker");
                let y=61.+extra;
                if !speaker.is_empty(){
                    p.text(frame,speaker,x,y,w-x-12.,11.,9.,p.muted,true);
                    p.passage(frame,preview,x,y+18.,w-x-14.,2);
                } else {p.passage(frame,preview,x,y,w-x-14.,3);}
            }
        }
    }
    frame.stroke(&body,canvas::Stroke::default().with_color(outline).with_width(outline_width));
    surface
}

pub(super) fn terminal_port(frame: &mut Frame, point: Point, radius: f32, stroke: Color, fill: Color) {
    let bounds=Size::new(radius*2.,radius*2.);
    let port=rounded_rect(Point::new(point.x-radius,point.y-radius),bounds,1.5);
    frame.fill(&port,fill);
    frame.stroke(&port,canvas::Stroke::default().with_color(stroke).with_width(1.3));
}

#[cfg(test)]
mod tests {
    use super::*;
    fn card(id:i64,kind:&str,title:&str)->BoardCard {
        BoardCard {
            id,board_id:1,card_type:kind.into(),title:title.into(),content:String::new(),
            x:0.,y:0.,width:248.,height:150.,color:String::new(),
            linked_object_type:String::new(),linked_object_id:None,extra_json:"{}".into(),
        }
    }

    fn edge(id:i64,to:i64,label:&str)->BoardConnection {
        BoardConnection {id,board_id:1,source_card_id:1,target_card_id:to,connection_type:"choice".into(),
            label:label.into(),source_anchor:"right".into(),target_anchor:"left".into()}
    }

    #[test]
    fn choice_previews_include_unbound_options_and_labelled_edges_but_not_atlas_connections() {
        let c=card(1,"choice","Что делать?");
        let a=card(2,"ending","Дома");
        let b=card(3,"scene","Позвать помощь");
        let n=card(4,"note","Авторская заметка");
        let cards=[&c,&a,&b,&n].into_iter().map(|card|(card.id,card)).collect();
        let es=[edge(1,2,"Домой"),edge(2,3,""),edge(3,4,"В архив")];
        let fields=card_field_values(r#"{"choice_options":["В архив","ДОМой"],"custom":14}"#);
        let rows=card_answers(&c,&fields,&es.iter().collect::<Vec<_>>(),&cards);
        assert_eq!(rows,[
            Answer{title:"В архив".into(),edge_id:None},
            Answer{title:"ДОМой".into(),edge_id:Some(1)},
            Answer{title:"Позвать помощь".into(),edge_id:Some(2)},
        ]);
    }

    #[test]
    fn new_choice_row_hit_and_saved_wire_share_one_model_origin_legacy_stays_put() {
        let mut c=card(1,"choice","Что делать?");
        c.x=80.;c.y=60.;c.height=190.;
        c.extra_json=json!({"choice_options":["Старый ответ","Точный ответ","Запасной"]}).to_string();
        let a=card(2,"ending","Дом");
        let cards=[&c,&a].into_iter().map(|card|(card.id,card)).collect();
        let old=edge(1,2,"Старый ответ");
        let mut fresh=edge(2,2,"Точный ответ");
        fresh.source_anchor=CHOICE_ROW_ANCHOR.into();
        let r=[&old,&fresh];
        let exact=row_socket(&c,1);
        assert_eq!(choice_wire_origin(&c,&r,&cards,None,Some(fresh.id)),Some(exact));
        for z in [1.0,0.71,0.46] {
            assert_eq!(control_at(&c,exact,z,&r,&cards),Some(CardControl::Follow(fresh.id)));
            let free=row_socket(&c,2);
            assert_eq!(control_at(&c,free,z,&r,&cards),Some(CardControl::ChoiceCable("Запасной".into())));
        }
        assert_eq!(board_edge_origin(&c,&old,0.71,&r,&cards),graph_anchor_point(&c,"right"));
        assert_eq!(board_edge_origin(&c,&fresh,0.3,&r,&cards),graph_anchor_point(&c,"right"));
        assert_eq!(normalize_graph_anchor(CHOICE_ROW_ANCHOR),"right");
    }

    #[test]
    fn hidden_or_removed_row_does_not_remove_the_saved_wire() {
        let mut c=card(1,"choice","Вход");
        c.extra_json=json!({"choice_options":["А","Б","В","Г"]}).to_string();
        let a=card(2,"ending","Дом");
        let cards=[&c,&a].into_iter().map(|card|(card.id,card)).collect();
        let mut e=edge(2,2,"Убрали из списка, но связь оставили");
        e.source_anchor=CHOICE_ROW_ANCHOR.into();
        assert_eq!(choice_wire_origin(&c,&[&e],&cards,None,Some(e.id)),None);
        assert_eq!(board_edge_origin(&c,&e,1.,&[&e],&cards),graph_anchor_point(&c,"right"));
    }

    #[test]
    fn titles_fit_measured_screen_width_and_wrap_only_when_needed() {
        let short="Сирена над рекой";
        let normal_width=202.*0.71;
        assert_eq!(pixel_lines(short,normal_width,20.*0.71,true,2),[short]);
        let long="Кого предупредить, если переправа уже закрыта?";
        let full=pixel_lines(long,215.,18.,true,2);
        assert_eq!(full.len(),2);
        assert!(full.iter().all(|s|label_width(s,18.,true)<=215.));
        let compact=pixel_lines(long,220.*0.46,11.,true,1);
        assert_eq!(compact.len(),1);
        assert!(label_width(&compact[0],11.,true)<=220.*0.46);
        assert!(compact[0].ends_with('…'));
    }

    #[test]
    fn new_card_extents_match_hit_geometry_and_legacy_size_is_not_rewritten() {
        for kind in ["scene","choice","ending"] {
            let mut n=card(1,kind,"Карточка");
            (n.width,n.height)=new_story_dimensions(kind).unwrap();
            assert_eq!(card_size(&n),Size::new(n.width as f32,n.height as f32));
            let right=graph_anchor_point(&n,"right");
            assert!(node_contains(&n,right));
            assert!(!node_contains(&n,Point::new(right.x+0.5,right.y)));
        }
        let mut old=card(2,"ending","Старый финал");
        old.width=340.;old.height=217.;
        assert_eq!(card_size(&old),Size::new(340.,217.));
    }
}
