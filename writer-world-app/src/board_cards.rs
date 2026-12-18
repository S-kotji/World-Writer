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
struct Answer { title: String, has_path: bool }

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
        Some((label,false))
    }).collect();
    let mut answers: Vec<_> = normalize_choice_options(fields.get("choice_options").unwrap_or(&Value::Null))
        .into_iter().map(|title| {
            let matching = labels.iter_mut().find(|(label,taken)| !*taken && label.to_lowercase() == title.to_lowercase());
            let has_path = matching.is_some();
            if let Some((_,taken)) = matching { *taken=true; }
            Answer { title, has_path }
        }).collect();
    answers.extend(labels.into_iter().filter(|(_,taken)| !taken).map(|(title,_)| Answer { title, has_path: true }));
    answers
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
            CardKind::Scene => canvas::Path::rectangle(self.point(0.,dy),self.scale(w,h)),
            CardKind::Ending => rounded_rect(self.point(0.,dy),self.scale(w,h),16.*self.zoom),
            CardKind::Choice => rounded_rect(self.point(0.,dy),self.scale(w,h),8.*self.zoom),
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
    frame: &mut Frame, card: &BoardCard, z: f32, outline: Color, outline_width: f32,
    outgoing: &[&BoardConnection], cards: &HashMap<i64, &BoardCard>,
    thumbnail: Option<&(ImageHandle, (u32, u32))>,
) -> Color {
    let p = CardPaint::new(card,z);
    let kind = kind(card);
    let (w,h) = (p.size.width,p.size.height);
    let detailed = z >= 0.53;
    let fields = card_field_values(&card.extra_json);
    let field = |key| fields.get(key).and_then(Value::as_str).unwrap_or("").trim();
    let content = card.content.trim();
    let caption = story_node_type(&card.card_type).map_or(match card.card_type.as_str() {
        "character"=>"ПЕРСОНАЖ", "location"=>"ЛОКАЦИЯ", "event"=>"СОБЫТИЕ", "item"=>"ПРЕДМЕТ",
        "organization"=>"ОРГАНИЗАЦИЯ", "craft"=>"КРАФТ", _=>"ЗАМЕТКА",
    }, |typ| typ.badge);
    let paper = if kind == CardKind::Ending { p.neutral } else { p.paper };
    let body = p.shape(kind,0.);
    frame.fill(&p.shape(kind,3.),Color::from_rgba(0.,0.,0.,0.12));
    frame.fill(&body,paper);

    match kind {
        CardKind::Scene | CardKind::Note => {
            let is_scene = kind == CardKind::Scene;
            let x0 = if is_scene { 20. } else { 12. };
            if is_scene {
                // Dark film/page register stays distinguishable from a folded note in grayscale.
                p.rect(frame,0.,0.,9.,h,p.head);
                let mut y=12.;
                while y+5. < h-7. { p.rect(frame,3.,y,3.,5.,p.paper); y+=17.; }
            } else {
                let triangle = canvas::Path::new(|b| {
                    b.move_to(p.point(w-14.,0.)); b.line_to(p.point(w,14.)); b.line_to(p.point(w-14.,14.)); b.close();
                });
                frame.fill(&triangle,p.neutral);
            }
            let accent = Color { a: 0.72, ..card_accent(card) };
            p.rect(frame,x0,12.,14.,3.,accent);
            p.text(frame,caption,x0+20.,8.,w-x0-34.,10.,8.,p.muted,true);
            let extra = p.heading(frame,title(card,if is_scene {"Сцена"} else {"Заметка"}),x0,27.,w-x0-12.,20.,
                if detailed {2} else {1},p.ink);
            p.rect(frame,x0,56.+extra,w-x0-12.,1.,p.line);
            if detailed {
                let body_y=67.+extra;
                let mut x = x0;
                if let Some((image,(iw,ih))) = thumbnail {
                    let fit = aspect_fit(52.,*iw,*ih);
                    p.round(frame,x0,body_y,52.,52.,4.,p.neutral);
                    frame.draw_image(Rectangle::new(p.point(x0+(52.-fit.width)*0.5,body_y+(52.-fit.height)*0.5),p.scale(fit.width,fit.height)),image);
                    x += 61.;
                }
                let preview = if !field("scene_summary").is_empty() { field("scene_summary") }
                    else if !content.is_empty() { content }
                    else if !field("scene_goal").is_empty() { field("scene_goal") }
                    else { "" };
                if !preview.is_empty() {
                    let count = (((h-body_y-8.)/18.).floor() as usize).clamp(1,4);
                    p.passage(frame,preview,x,body_y,w-x-13.,count);
                } else if is_scene {
                    p.rect(frame,x,body_y+14.,(w-x-18.)*0.84,1.,p.line);
                    p.rect(frame,x,body_y+33.,(w-x-18.)*0.58,1.,p.line);
                }
                if card.linked_object_type == "world" && card.linked_object_id.is_some() {
                    p.text(frame,"МИР",w-41.,h-19.,33.,9.,8.,p.muted,true);
                }
            }
        }
        CardKind::Choice => {
            let prompt = field("choice_prompt");
            let title = title(card,"Выбор");
            let extra_prompt = detailed && !prompt.is_empty() && prompt != title;
            let title_font = 18.;
            let title_max = if detailed && (!extra_prompt || h >= 170.) {2} else {1};
            let title_rows = pixel_lines(title,(w-24.)*z,p.font_px(title_font,11.),true,title_max);
            let title_extra = title_rows.len().saturating_sub(1) as f32 * 19.;
            let header = (if extra_prompt { 71. } else {54.}) + title_extra;
            frame.fill(&top_rounded_rect(p.origin,w*z,header*z,8.*z),p.head);
            // Branch icon (three real strokes). Menu rows are not drag ports.
            p.stripe(frame,&[(13.,17.),(20.,17.),(27.,11.)],p.head_ink);
            p.stripe(frame,&[(20.,17.),(27.,23.)],p.head_ink);
            p.text(frame,"ВЫБОР",36.,9.,w-53.,10.,8.,p.head_ink,true);
            for (i,line) in title_rows.iter().enumerate() {
                p.text(frame,line,12.,27.+i as f32*19.,w-24.,title_font,11.,p.head_ink,true);
            }
            if extra_prompt { p.text(frame,prompt,12.,51.+title_extra,w-24.,12.,9.,p.head_ink,false); }
            let answers = card_answers(card,&fields,outgoing,cards);
            if detailed {
                let top = header+6.;
                let capacity = (((h-top-8.)/23.).floor().max(1.)) as usize;
                let visible = if answers.len() > capacity && capacity >= 3 { capacity-1 } else { capacity };
                for (i,answer) in answers.iter().take(visible).enumerate() {
                    let y = top + i as f32 * 23.;
                    p.round(frame,9.,y,w-18.,20.,4.,p.neutral);
                    if answer.has_path {
                        p.round(frame,14.,y+4.,12.,12.,3.,p.head);
                        p.text(frame,&(i+1).to_string(),16.6,y+4.4,16.,8.,7.,p.head_ink,true);
                    } else {
                        let mark=rounded_rect(p.point(14.,y+4.),p.scale(12.,12.),3.*z);
                        frame.stroke(&mark,canvas::Stroke::default().with_color(p.muted).with_width((1.2*z).max(0.8)));
                    }
                    let right = if answer.has_path { 15. } else { 81. };
                    p.text(frame,&answer.title,34.,y+2.,w-34.-right,13.,9.,p.ink,answer.has_path);
                    if !answer.has_path { p.text(frame,"без связи",w-72.,y+3.,62.,10.,8.,p.muted,false); }
                }
                if answers.is_empty() {
                    p.rect(frame,12.,top+7.,10.,10.,p.line);
                    p.text(frame,"Добавьте первый ответ",32.,top+4.,w-46.,12.,9.,p.muted,false);
                } else if answers.len() > visible && capacity >= 3 {
                    p.text(frame,&format!("Ещё {}",answers.len()-visible),34.,top+visible as f32*23.+1.,w-50.,12.,9.,p.muted,true);
                }
            } else if !answers.is_empty() {
                // In overview the menu structure is readable without tiny labels.
                let top = header+12.;
                for (i, answer) in answers.iter().take(3).enumerate() {
                    let y = top+i as f32*14.;
                    p.rect(frame,13.,y,7.,7.,if answer.has_path {p.head} else {p.line});
                    p.rect(frame,27.,y+3.,(w-44.) * (0.72 - 0.12*i as f32),2.,p.line);
                }
            }
        }
        CardKind::Ending => {
            p.rect(frame,w-18.,17.,3.,h-34.,p.head);
            p.rect(frame,w-11.,23.,1.,h-46.,p.muted);
            p.round(frame,12.,10.,15.,15.,3.,p.head);
            p.rect(frame,17.,15.,5.,5.,p.head_ink);
            p.text(frame,"ФИНАЛ",35.,10.,w-61.,10.,8.,p.muted,true);
            let extra = p.heading(frame,title(card,"Финал"),13.,34.,w-38.,19.,
                if detailed {2} else {1},p.ink);
            if detailed {
                let outcome = if field("ending_result").is_empty() {content} else {field("ending_result")};
                if !outcome.is_empty() { p.passage(frame,outcome,14.,64.+extra,w-43.,(((h-74.-extra)/18.).floor() as usize).clamp(1,3)); }
            }
        }
        CardKind::Speech | CardKind::Logic => {
            if kind == CardKind::Speech {
                p.round(frame,8.,9.,3.,h-18.,1.5,p.muted);
                p.stripe(frame,&[(21.,18.),(26.,10.),(26.,17.)],p.muted);
            } else {
                let diamond = canvas::Path::new(|b| {
                    b.move_to(p.point(21.,8.)); b.line_to(p.point(28.,15.)); b.line_to(p.point(21.,22.)); b.line_to(p.point(14.,15.)); b.close();
                });
                frame.fill(&diamond,p.head);
            }
            p.text(frame,caption,35.,9.,w-48.,10.,8.,p.muted,true);
            let x = if kind == CardKind::Speech { 20. } else { 13. };
            p.text(frame,title(card,caption),x,31.,w-x-12.,18.,11.,p.ink,true);
            if detailed {
                let fields = visible_card_fields(card);
                let preview = fields.iter().find(|(k,_)| k != "Говорящий").map_or(content,|(_,v)|v.as_str());
                if card.card_type == "line" && !field("speaker").is_empty() {
                    p.text(frame,field("speaker"),x,62.,w-x-12.,11.,9.,p.muted,true);
                    p.passage(frame,preview,x,81.,w-x-14.,2);
                } else { p.passage(frame,preview,x,64.,w-x-14.,3); }
            }
        }
    }
    frame.stroke(&body,canvas::Stroke::default().with_color(outline).with_width(outline_width));
    paper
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
            Answer{title:"В архив".into(),has_path:false},
            Answer{title:"ДОМой".into(),has_path:true},
            Answer{title:"Позвать помощь".into(),has_path:true},
        ]);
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
