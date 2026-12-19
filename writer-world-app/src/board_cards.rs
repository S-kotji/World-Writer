//! Card artwork is only a view of existing titles, fields and graph transitions.
use super::*;
use iced::advanced::graphics::text::Paragraph;
use iced::advanced::text::{LineHeight, Paragraph as _, Shaping, Text, Wrapping};
use writer_world_core::story_graph::normalize_choice_options;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CardKind { Scene, Choice, Ending, Speech, Logic, Note }

fn kind(card: &BoardCard) -> CardKind {
    if is_answer_card(card) {return CardKind::Choice;}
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
        if (card.card_type=="jump" && !matches!(edge.connection_type.as_str(),"jump"|"choice")) || card.board_id != edge.board_id || card.board_id != target.board_id || story_node_type(&target.card_type).is_none() {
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
    let appended=normalize_choice_options(fields.get(writer_world_core::story_graph::ANSWER_TAIL_KEY).unwrap_or(&Value::Null));
    if !appended.is_empty() {
        let rank:HashMap<_,_>=appended.into_iter().enumerate().map(|(i,s)|(s.to_lowercase(),i+1)).collect();
        answers.sort_by_key(|row|rank.get(&row.title.to_lowercase()).copied().unwrap_or(0));
    }
    answers
}

pub(super) fn answer_entries(card:&BoardCard,cards:&[BoardCard],edges:&[BoardConnection])->Vec<(String,Option<i64>)>{
    let out=edges.iter().filter(|e|e.source_card_id==card.id).collect::<Vec<_>>();
    let by_id=cards.iter().map(|c|(c.id,c)).collect();
    card_answers(card,&card_field_values(&card.extra_json),&out,&by_id).into_iter().map(|a|(a.title,a.edge_id)).collect()
}
pub(super) fn answer_panel_height(rows:usize)->f64 {
    (CARD_H+ROW_STEP*rows.saturating_sub(1) as f32) as f64
}

pub(super) const CHOICE_ROW_ANCHOR: &str = "choice-right";
const CHOICE_TITLE_BOTTOM: f32=67.;
const ROW_H: f32=22.;
const ROW_STEP: f32=25.;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum CardControl {
    AddOption,
    EditOption(String),
    EditBound(i64),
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
    if !is_answer_card(card) {return None;}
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

pub(super) fn control_at(card:&BoardCard,m:Point,z:f32,outgoing:&[&BoardConnection],cards:&HashMap<i64,&BoardCard>) -> Option<CardControl> {
    if z<0.44 { return None; }
    match card.card_type.as_str() {
        "jump" if !is_answer_card(card) && z>=0.58 && action_rect(card).contains(m) => Some(CardControl::AddOption),
        "scene" if z>=0.58 && action_rect(card).contains(m) => Some(CardControl::SceneText),
        "note" if z>=0.58 && action_rect(card).contains(m) => Some(CardControl::NoteText),
        "ending" if z>=0.58 && action_rect(card).contains(m) => Some(CardControl::EndingTest),
        _ if is_answer_card(card) => {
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
                    if let Some(id)=row.edge_id {return Some(if x<35. { CardControl::EditBound(id) } else { CardControl::Follow(id) });}
                    if x>=w-66. {return Some(CardControl::ChoiceCable(row.title.clone()));}
                    return Some(CardControl::EditOption(row.title.clone()));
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
    surface: Color,
    quiet: Color,
    row: Color,
    hover: Color,
    line: Color,
    ink: Color,
    muted: Color,
}

pub(super) fn board_ink() -> Color { board_tone(0x171C26, 0xEEF1F7) }
pub(super) fn board_soft_ink() -> Color { board_tone(0x536074, 0xA8B3C4) }
pub(super) fn board_line() -> Color { board_tone(0xC5CCD8, 0x424B5B) }
pub(super) fn board_accent() -> Color { board_tone(0x285AC6, 0x90AEFD) }
pub(super) fn board_tone(light: u32, dark: u32) -> Color {
    hex(if is_dark() { dark } else { light })
}

impl CardPaint {
    fn new(card: &BoardCard, z: f32) -> Self {
        Self {
            origin: Point::new(card.x as f32 * z, card.y as f32 * z), size: card_size(card), zoom: z,
            surface: board_tone(0xFFFFFF, 0x232933),
            quiet: board_tone(0xE9EDF3, 0x202630),
            row: board_tone(0xEDF1F6, 0x303846),
            hover: board_tone(0xDEE7F5, 0x39475C),
            line: board_line(),
            ink: board_ink(),
            muted: board_soft_ink(),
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

    fn shape(&self, kind: CardKind) -> canvas::Path {
        let (w,h) = (self.size.width,self.size.height);
        let radius = match kind {
            CardKind::Logic => return canvas::Path::new(|b| {
                b.move_to(self.point(11.,0.));b.line_to(self.point(w-15.,0.));
                b.line_to(self.point(w,15.));b.line_to(self.point(w,h-11.));b.line_to(self.point(w-11.,h));
                b.line_to(self.point(0.,h));b.line_to(self.point(0.,11.));b.close();
            }),
            CardKind::Scene => 11.,
            CardKind::Choice => 8.,
            CardKind::Note => 3.,
            CardKind::Speech => return canvas::Path::new(|b| {
                b.move_to(self.point(11.,0.));b.line_to(self.point(w-11.,0.));b.quadratic_curve_to(self.point(w,0.),self.point(w,11.));
                b.line_to(self.point(w,h-19.));b.quadratic_curve_to(self.point(w,h-8.),self.point(w-11.,h-8.));
                b.line_to(self.point(35.,h-8.));b.line_to(self.point(23.,h));b.line_to(self.point(23.,h-8.));b.line_to(self.point(11.,h-8.));
                b.quadratic_curve_to(self.point(0.,h-8.),self.point(0.,h-19.));b.line_to(self.point(0.,11.));b.quadratic_curve_to(self.point(0.,0.),self.point(11.,0.));b.close();
            }),
            CardKind::Ending => {
                // A flat entry edge and a quiet rounded close, without a second frame.
                let l=10.; let r=(h*0.43).min(w*0.30).min(70.);
                return canvas::Path::new(|b| {
                    b.move_to(self.point(l,0.));
                    b.line_to(self.point(w-r,0.));
                    b.quadratic_curve_to(self.point(w,0.),self.point(w,r));
                    b.line_to(self.point(w,h-r));
                    b.quadratic_curve_to(self.point(w,h),self.point(w-r,h));
                    b.line_to(self.point(l,h));
                    b.quadratic_curve_to(self.point(0.,h),self.point(0.,h-l));
                    b.line_to(self.point(0.,l));
                    b.quadratic_curve_to(self.point(0.,0.),self.point(l,0.));
                    b.close();
                });
            }
        };
        rounded_rect(self.origin,self.scale(w,h),radius*self.zoom)
    }

    fn circle(&self, frame: &mut Frame, x: f32, y: f32, r: f32, color: Color) {
        frame.fill(&canvas::Path::circle(self.point(x,y),r*self.zoom),color);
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

/// Cards that do not overlap can share a renderer layer. Keep the existing
/// painter/hit order by flushing before a new card covers any in the batch.
#[derive(Default)]
pub(super) struct CardPaintBatch(Vec<Rectangle>);

impl CardPaintBatch {
    pub(super) fn start_card(&mut self, bounds: Rectangle) -> bool {
        let needs_layer = self.0.iter().any(|other| other.intersects(&bounds));
        if needs_layer { self.0.clear(); }
        self.0.push(bounds);
        needs_layer
    }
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
    let values=card_field_values(&card.extra_json);
    let field=|k|values.get(k).and_then(Value::as_str).unwrap_or("").trim();
    let content=card.content.trim();
    let caption=story_node_type(&card.card_type).map_or(match card.card_type.as_str() {
        "character"=>"ПЕРСОНАЖ", "location"=>"ЛОКАЦИЯ", "event"=>"СОБЫТИЕ", "item"=>"ПРЕДМЕТ",
        "organization"=>"ОРГАНИЗАЦИЯ", "craft"=>"КРАФТ", _=>"ЗАМЕТКА",
    },|typ|typ.badge);
    let surface=if k==CardKind::Note {p.quiet} else {p.surface};
    let body=p.shape(k);
    let emphasized=outline!=p.line;
    let hover=hover.filter(|at|board_workspace::near_card(card,*at,z));
    let show_choice_shape = hover.is_some() || active_answer.is_some();
    if k!=CardKind::Choice || emphasized || show_choice_shape { frame.fill(&body,if k==CardKind::Choice {p.quiet} else {surface}); }
    let hovered=|r:Rectangle| hover.is_some_and(|at|r.contains(at));
    let local_action=|frame:&mut Frame,label:&str| {
        if !detailed {return;}
        let zone=action_rect(card);
        let x=zone.x-card.x as f32;
        let y=zone.y-card.y as f32;
        let hot=hovered(zone);
        // Keep the entire visibly drawn button active, including label and arrow.
        p.round(frame,x,y,zone.width,zone.height,6.,if hot {p.hover} else {p.row});
        p.text(frame,label,x+9.,y+4.,zone.width-28.,12.,9.,if hot{p.ink}else{p.muted},true);
        let cx=x+zone.width-13.; let cy=y+12.;
        p.stripe(frame,&[(cx-2.,cy-3.),(cx+2.,cy),(cx-2.,cy+3.)],p.muted);
    };
    match k {
        CardKind::Scene => {
            let x=14.;
            p.text(frame,"СЦЕНА",x,11.,w-2.*x,10.,8.,p.muted,true);
            let extra=p.heading(frame,title(card,"Новая сцена"),x,31.,w-2.*x,19.,if detailed {2} else {1},p.ink);
            let preview=if !field("scene_summary").is_empty() {field("scene_summary")}
                else if !content.is_empty(){content}else{field("scene_goal")};
            let y=61.+extra;
            let reserved=if detailed {42.} else {12.};
            let n=(((h-reserved-y)/18.).floor() as usize).min(if detailed {3} else {1});
            if n>0 {
                let mut start=x;
                if detailed {
                    if let Some((image,(iw,ih)))=thumbnail {
                        if h-reserved-y>30. {
                            let fit=aspect_fit(31.,*iw,*ih);
                            frame.draw_image(Rectangle::new(p.point(x,y+3.),p.scale(fit.width,fit.height)),image);
                            start+=40.;
                        }
                    }
                }
                p.passage(frame,preview,start,y,w-start-x,n);
            }
            if detailed {
                p.rect(frame,x,h-40.,w-2.*x,1./z.max(0.58),p.row);
                local_action(frame,"Текст сцены");
            }
        }
        CardKind::Choice => {
            // Real disconnected surfaces in idle. The full hitbox becomes visible
            // only on selection or snap/rejection so the gesture can be confirmed.
            p.round(frame,0.,0.,w,64.,8.,p.surface);
            if !emphasized {
                frame.stroke(&rounded_rect(p.origin,p.scale(w,64.),8.*z),
                    canvas::Stroke::default().with_color(p.line).with_width(outline_width));
            }
            let icon=&[(14.,16.),(22.,16.),(29.,10.)];
            p.stripe(frame,icon,p.muted);
            p.stripe(frame,&[(22.,16.),(29.,22.)],p.muted);
            p.text(frame,if card.card_type=="jump" {"ПЕРЕХОД / ВЫБОР"} else {"РАЗВИЛКА"},37.,8.,w-51.,10.,8.,p.muted,true);
            let name=title(card,"Что выбрать?");
            let prompt=field("choice_prompt");
            let second=detailed&&!prompt.is_empty()&&prompt!=name;
            let _=p.heading(frame,name,13.,26.,w-26.,17.,if detailed&&!second {2} else {1},p.ink);
            if second {p.text(frame,prompt,13.,48.,w-26.,11.,9.,p.muted,false);}
            let list=choice_rows(card,outgoing,cards);
            for (i,row) in list.rows.iter().enumerate() {
                let top=row_top(i);
                let socket=row_socket(card,i);
                let hot=hover.is_some_and(|m| (m.y-socket.y).abs()<=ROW_H*0.5 &&
                    m.x>=card.x as f32+8. && m.x<=card.x as f32+w+11./z);
                let armed=active_answer.is_some_and(|label|label.trim()==row.title.trim());
                let bed=if hot||armed {p.hover} else if emphasized {p.row} else {p.surface};
                let row_path=rounded_rect(p.point(8.,top),p.scale(w-13.,ROW_H),5.*z);
                frame.fill(&row_path,bed);
                if !emphasized {
                    frame.stroke(&row_path,canvas::Stroke::default().with_color(p.line).with_width(outline_width));
                }
                if z>=0.44 {
                    // Center text independently of zoom; the port geometry stays in model units.
                    let y=top+(ROW_H-p.font_px(12.,9.)/z)*0.45;
                    if detailed {
                        p.round(frame,12.,top+3.,20.,16.,4.,p.row);
                        let editing=hover.is_some_and(|m|hot && m.x-(card.x as f32)<35.);
                        if editing {
                            p.stripe(frame,&[(17.,top+15.),(18.,top+11.),(25.,top+5.),(28.,top+8.),(21.,top+14.),(17.,top+15.)],p.ink);
                        } else { p.text(frame,&format!("{}",i+1),15.,y,16.,10.,8.,p.muted,true); }
                    }
                    p.text(frame,&row.title,if detailed{38.}else{16.},y,w-if row.linked(){if detailed{63.}else{41.}}else if detailed{110.}else{33.},12.,9.,p.ink,false);
                    if row.linked() && !row_has_physical_socket(row,outgoing) {
                        p.stripe(frame,&[(w-22.,top+7.),(w-18.,top+11.),(w-22.,top+15.)],p.muted);
                    }
                } else {
                    p.rect(frame,16.,top+10.,(w-36.)*0.68,1.4/z.max(0.25),p.line);
                }
                if z>=0.44 && (active_answer.is_some() || hover.is_some_and(|m|board_workspace::near_card(card,m,z))) && row_has_physical_socket(row,outgoing) {
                    let center=p.point(w,top+ROW_H*0.5);
                    let radius=if hot||armed {6.2} else {4.0};
                    let stroke=if hot||armed {board_accent()} else {p.muted};
                    let port=if row.linked() {
                        rounded_rect(Point::new(center.x-radius,center.y-radius),Size::new(2.*radius,2.*radius),2.)
                    } else {canvas::Path::circle(center,radius)};
                    frame.fill(&port,if armed||hot {board_accent()} else if row.linked(){p.muted}else{surface});
                    frame.stroke(&port,canvas::Stroke::default().with_color(stroke).with_width(1.3));
                }
                if !row.linked() && detailed {
                    let tone=if hot{board_accent()}else{p.muted};
                    p.rect(frame,w-61.,top+10.5,6.,1./z,tone);
                    p.rect(frame,w-58.5,top+8.,1./z,6.,tone);
                    p.text(frame,"Цель",w-50.,top+4.,39.,10.,8.,tone,true);
                }
            }
            if list.rows.is_empty() {
                p.round(frame,8.,CHOICE_TITLE_BOTTOM,w-13.,ROW_H,5.,p.row);
                if detailed {p.text(frame,"ПКМ → Добавить выбор",16.,CHOICE_TITLE_BOTTOM+4.,w-32.,11.,9.,p.muted,false);}
            } else if list.hidden>0 && detailed {
                let y=row_top(list.rows.len()).min(h-20.);
                p.round(frame,8.,y,(w-16.).min(66.),17.,5.,p.row);
                p.text(frame,&format!("Ещё {}",list.hidden),16.,y+2.,50.,10.,8.,p.muted,true);
            }
        }
        CardKind::Ending => {
            // The check is content, never a button or a misleading output port.
            let (cx,cy)=(28.,34.);
            p.circle(frame,cx,cy,14.,p.row);
            p.stripe(frame,&[(cx-5.,cy),(cx-1.6,cy+3.3),(cx+5.4,cy-4.)],p.ink);
            let x=49.;
            p.text(frame,"ФИНАЛ",x,12.,w-x-16.,10.,8.,p.muted,true);
            let extra=p.heading(frame,title(card,"Финал"),x,29.,w-x-16.,18.,if detailed{2}else{1},p.ink);
            let result=if field("ending_result").is_empty(){content}else{field("ending_result")};
            let y=58.+extra;
            let n=(((h-37.-y)/18.).floor() as usize).min(2);
            if detailed && !result.is_empty() && n>0 {p.passage(frame,result,x,y,w-x-16.,n);}
            local_action(frame,"Смотреть финал");
        }
        CardKind::Note => {
            // A square-cornered annotation with a quiet chat cue; it isn't a manuscript page.
            let icon=canvas::Path::new(|b| {
                b.move_to(p.point(14.,10.));b.line_to(p.point(27.,10.));b.line_to(p.point(27.,19.));
                b.line_to(p.point(20.,19.));b.line_to(p.point(16.,22.));b.line_to(p.point(16.,19.));
                b.line_to(p.point(14.,19.));b.close();
            });
            frame.stroke(&icon,canvas::Stroke::default().with_color(p.muted).with_width(z.max(1.)));
            p.text(frame,caption,35.,9.,w-50.,10.,8.,p.muted,true);
            let x0=14.;
            let extra=p.heading(frame,title(card,"Заметка"),x0,31.,w-2.*x0,17.,if detailed{2}else{1},p.ink);
            if detailed {
                let y=56.+extra;
                let x=if let Some((image,(iw,ih)))=thumbnail {
                    let fit=aspect_fit(47.,*iw,*ih);
                    frame.draw_image(Rectangle::new(p.point(x0,y+3.),p.scale(fit.width,fit.height)),image);
                    x0+54.
                } else {x0};
                let note=card.card_type=="note";
                let reserved=if note {39.} else {11.};
                let max=(((h-y-reserved)/18.).floor() as usize).min(4);
                if max>0 {p.passage(frame,content,x,y,w-x-14.,max);}
                if note {local_action(frame,"Править заметку");}
            }
        }
        CardKind::Speech|CardKind::Logic => {
            if k==CardKind::Speech {
                p.stripe(frame,&[(15.,17.),(19.,11.),(19.,17.)],p.muted);
                p.stripe(frame,&[(22.,17.),(26.,11.),(26.,17.)],p.muted);
            } else {
                match card.card_type.as_str() {
                    "jump" => {p.stripe(frame,&[(14.,20.),(18.,20.),(18.,12.),(28.,12.)],p.ink);p.stripe(frame,&[(24.,8.),(28.,12.),(24.,16.)],p.ink);}
                    "instruction" => {for (n,l) in [13.,8.,11.].into_iter().enumerate(){let y=10.+5.*n as f32;p.stripe(frame,&[(14.,y),(14.+l,y)],p.ink);}}
                    "hub" => {for y in [8.,15.,22.] {p.stripe(frame,&[(14.,15.),(21.,15.),(27.,y)],p.ink);}}
                    _ => {p.stripe(frame,&[(14.,15.),(21.,8.),(28.,15.),(21.,22.),(14.,15.)],p.ink);}
                }
            }
            p.text(frame,caption,35.,9.,w-48.,10.,8.,p.muted,true);
            let x=14.;
            let extra=p.heading(frame,title(card,caption),x,31.,w-x-12.,18.,if detailed{2}else{1},p.ink);
            if detailed {
                let fields=visible_card_fields(card);
                let preview=fields.iter().find(|(key,_)|key!="Говорящий").map_or(content,|(_,v)|v.as_str());
                let speaker=field("speaker");
                let y=61.+extra;
                if !speaker.is_empty(){
                    p.text(frame,speaker,x,y,w-x-12.,11.,9.,p.muted,true);
                    p.passage(frame,preview,x,y+18.,w-x-14.,2);
                } else {p.passage(frame,preview,x,y,w-x-14.,if card.card_type=="jump"{2}else{3});}
                if card.card_type=="jump" {local_action(frame,"Добавить выбор");}
            }
        }
    }
    if k==CardKind::Note && !emphasized {
        // Unclosed corner brackets distinguish annotations in grayscale too.
        for (x,y,dx,dy) in [(0.,0.,1.,1.),(w,0.,-1.,1.),(0.,h,1.,-1.),(w,h,-1.,-1.)] {
            p.stripe(frame,&[(x+dx*11.,y),(x,y),(x,y+dy*11.)],p.muted);
        }
    } else if k!=CardKind::Choice || emphasized || show_choice_shape {
        frame.stroke(&body,canvas::Stroke::default().with_color(outline).with_width(outline_width));
    }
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
    fn overlap_flushes_a_paint_batch_without_layering_disjoint_cards() {
        let rect = |x, y| Rectangle::new(Point::new(x, y), Size::new(120., 60.));
        let mut batch = CardPaintBatch::default();
        assert!(!batch.start_card(rect(0., 0.)));
        assert!(!batch.start_card(rect(300., 0.)));
        assert!(batch.start_card(rect(95., 36.)));
        // The old batch is behind the new one; meeting an old card alone
        // does not prevent batching with the current one.
        assert!(!batch.start_card(rect(300., 2.)));
        assert!(batch.start_card(rect(304., 30.)));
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
