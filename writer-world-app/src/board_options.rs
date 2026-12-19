//! Explicit authoring of answer rows. Old boards are never rewritten on load.
use super::*;


#[derive(Clone, Debug)]
pub(super) struct OptionDraft { id:i64, original:String, pub value:String }

pub(super) fn can_grow(card:&BoardCard,cards:&[BoardCard],edges:&[BoardConnection])->Result<(),String> {
    (board_cards::answer_entries(card,cards,edges).len() < MAX_AUTHORED_ANSWERS)
        .then_some(()).ok_or_else(||"У карточки уже десять вариантов".into())
}
pub(super) fn unbound_count(card:&BoardCard,cards:&[BoardCard],edges:&[BoardConnection])->usize {
    board_cards::answer_entries(card,cards,edges).iter().filter(|(_,id)|id.is_none()).count()
}

impl App {
    pub(super) fn start_board_option(&mut self,id:i64,existing:Option<String>)->Task<Message>{
        if !self.graph_view || self.board_preview.is_some() || !self.persist_board_quick() ||
            !self.finish_board_inline_text_edit() { return Task::none(); }
        let Some(project)=&self.project else {return Task::none();};
        let result=(||->Result<String,String>{
            let tx=project.db.connection().unchecked_transaction().map_err(|e|e.to_string())?;
            let board=project.db.get_default_board().map_err(|e|e.to_string())?.ok_or("Доска не найдена")?;
            let cards=project.db.list_board_cards(board.id).map_err(|e|e.to_string())?;
            let edges=project.db.list_board_connections(board.id).map_err(|e|e.to_string())?;
            let card=cards.iter().find(|c|c.id==id && matches!(c.card_type.as_str(),"jump"|"choice")).ok_or("Карточка не поддерживает выбор")?;
            let entries=board_cards::answer_entries(card,&cards,&edges);
            if let Some(old)=existing {
                if entries.iter().any(|(s,edge)|*s==old && edge.is_none()) {return Ok(old);}
                return Err("Этот ответ уже изменился".into());
            }
            can_grow(card,&cards,&edges)?;
            let label=(1..).map(|i|format!("Ответ {i}")).find(|name|!entries.iter().any(|(s,_)|s.eq_ignore_ascii_case(name) || s.to_lowercase()==name.to_lowercase())).unwrap();
            let mut fields=card_field_values(&card.extra_json);
            if card.card_type=="jump" {fields.insert("choice_jump".into(),Value::Bool(true));}
            fields.entry("choice_options").or_insert_with(||json!([]));
            if !board_journey::revise_declared_answer(&mut fields,None,&label) {return Err("Неизвестный формат списка ответов. Карточка не изменена.".into());}
            let tail=fields.entry(writer_world_core::story_graph::ANSWER_TAIL_KEY).or_insert_with(||json!([]));
            let tail=tail.as_array_mut().ok_or("Неизвестный формат порядка вариантов. Карточка не изменена.")?;
            tail.push(json!(&label));
            let height=board_cards::answer_panel_height(entries.len()+1);
            project.db.update_board_card(id,&BoardCardPatch{width:Some(card.width.max(256.)),height:Some(height),
                extra_json:Some(Value::Object(fields).to_string()),..Default::default()}).map_err(|e|e.to_string())?;
            tx.commit().map_err(|e|e.to_string())?;
            Ok(label)
        })();
        match result {
            Ok(label)=>{
                self.load_graph();self.select_story_card(id,false);
                self.board_author.option=Some(OptionDraft{id,original:label.clone(),value:label});
                self.status="Введите текст варианта. Потяните его выход к следующей карточке.".into();
                board_journey::focus_quick_answer()
            }
            Err(e)=>{self.status=e;Task::none()}
        }
    }

    pub(super) fn save_board_option(&mut self)->bool{
        let Some(draft)=self.board_author.option.clone() else{return true;};
        let value=draft.value.trim();
        if value.is_empty(){self.status="Введите текст варианта или нажмите «Отмена»".into();return false;}
        if value==draft.original {self.board_author.option=None;return true;}
        let Some(project)=&self.project else{return false;};
        let result=(||->Result<(),String>{
            let tx=project.db.connection().unchecked_transaction().map_err(|e|e.to_string())?;
            let board=project.db.get_default_board().map_err(|e|e.to_string())?.ok_or("Доска не найдена")?;
            let cards=project.db.list_board_cards(board.id).map_err(|e|e.to_string())?;
            let edges=project.db.list_board_connections(board.id).map_err(|e|e.to_string())?;
            let card=cards.iter().find(|c|c.id==draft.id && is_answer_card(c)).ok_or("Карточка не найдена")?;
            let entries=board_cards::answer_entries(card,&cards,&edges);
            if entries.iter().any(|(s,_)|s!=&draft.original && s.to_lowercase()==value.to_lowercase()) {return Err("Такой ответ уже существует".into());}
            if !entries.iter().any(|(s,id)|s==&draft.original && id.is_none()){return Err("Вариант уже изменён. Отмените ввод.".into());}
            let mut fields=card_field_values(&card.extra_json);
            if !board_journey::revise_declared_answer(&mut fields,Some(&draft.original),value){return Err("Ответ отсутствует".into());}
            project.db.update_board_card(card.id,&BoardCardPatch{extra_json:Some(Value::Object(fields).to_string()),..Default::default()}).map_err(|e|e.to_string())?;
            tx.commit().map_err(|e|e.to_string())
        })();
        match result{Ok(())=>{self.board_author.option=None;self.load_graph();true},Err(e)=>{self.status=e;false}}
    }
}
