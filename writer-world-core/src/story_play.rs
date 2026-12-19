//! Interactive, read-only rehearsal of a snapshot of one board. No database or I/O.
//! An instruction is applied **once on entry**. Back undoes precisely that visit;
//! branching after Back drops the abandoned path. User expressions are data, never scripts.
mod expr;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::models::{BoardCard, BoardConnection, StoryVariable};
use crate::story_graph::{is_story_node_type, normalize_choice_options, story_node_type};
use expr::{Scalar, Vars};
use serde_json::Value;

pub const MAX_TRANSITIONS: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlayStatus {
    Playing,
    Ending,
    DeadEnd,
    Blocked,
    Limit,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayChoice {
    pub edge_id: i64,
    pub target_id: i64,
    pub label: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayFrame {
    pub card_id: i64,
    pub title: String,
    pub body: String,
    pub choices: Vec<PlayChoice>,
    pub status: PlayStatus,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug)]
struct Exit {
    kind: String,
    choice: PlayChoice,
}
#[derive(Clone, Debug)]
struct Node {
    kind: String,
    title: String,
    body: String,
    expression: String,
    options: Vec<String>,
    appended: Vec<String>,
    exits: Vec<Exit>,
    warnings: Vec<String>,
}
impl Node {
    fn from_card(c: &BoardCard) -> Self {
        let mut warnings = Vec::new();
        let data = match c.extra_json.trim() {
            "" => Value::Null,
            raw => match serde_json::from_str::<Value>(raw) {
                Ok(obj @ Value::Object(_)) => obj,
                _ => {
                    warnings.push("Дополнительные поля карточки не удалось прочитать.".into());
                    Value::Null
                }
            },
        };
        let field = |k: &str| data.get(k).and_then(Value::as_str).unwrap_or("").trim();
        let title = if c.title.trim().is_empty() {
            story_node_type(&c.card_type).map_or("Узел", |t| t.title)
        } else {
            c.title.trim()
        }
        .to_owned();
        let mut lines = vec![];
        let mut add = |s: &str| {
            let s = s.trim();
            if !s.is_empty() && !lines.iter().any(|old: &String| old == s) {
                lines.push(s.to_owned());
            }
        };
        let mut expression = String::new();
        match c.card_type.as_str() {
            "line" => {
                add(field("speaker"));
                add(field("dialogue_text"));
                add(field("stage_direction"));
            }
            "scene" => {
                add(field("scene_summary"));
                add(field("scene_goal"));
            }
            "dialogue" => {
                add(field("short_description"));
                add(field("dialogue_purpose"));
            }
            "choice" => add(field("choice_prompt")),
            "condition" => {
                expression = field("condition_expression").into();
                add(&expression);
                add(field("condition_note"));
            }
            "instruction" => {
                expression = field("instruction_expression").into();
                add(&expression);
                add(field("instruction_note"));
            }
            "ending" => add(field("ending_result")),
            "hub" => add(field("hub_description")),
            "jump" => add(field("jump_note")),
            _ => (),
        }
        // Some earlier snapshots only store the narration in content.
        add(&c.content);
        Self {
            kind: if super::story_graph::is_answer_card(c) && c.card_type == "jump" { "jump-with-choices".into() } else { c.card_type.clone() },
            title,
            body: lines.join("\n"),
            expression,
            appended: normalize_choice_options(data.get(crate::story_graph::ANSWER_TAIL_KEY).unwrap_or(&Value::Null)),
            options: normalize_choice_options(data.get("choice_options").unwrap_or(&Value::Null)),
            exits: vec![],
            warnings,
        }
    }
}
#[derive(Clone, Debug)]
struct Visit {
    id: i64,
    previous_value: Option<(String, Scalar)>,
    blocked: Option<String>,
    /// Freeze the evaluated result for this visit; Back restores the same visible branch.
    condition: Option<bool>,
}
#[derive(Debug, Clone)]
pub struct PlaySession {
    nodes: Arc<BTreeMap<i64, Node>>,
    variables: Vars,
    path: Vec<Visit>,
    initial_warnings: Arc<Vec<String>>,
}
impl PlaySession {
    /// Suggested roots in stable id order. Cycles without a root can be started explicitly.
    pub fn starts(cards: &[BoardCard], edges: &[BoardConnection]) -> Vec<i64> {
        let ids: BTreeMap<i64, i64> = cards
            .iter()
            .filter(|c| is_story_node_type(&c.card_type))
            .map(|c| (c.id, c.board_id))
            .collect();
        let incoming: BTreeSet<i64> = edges
            .iter()
            .filter(|e| {
                ids.get(&e.target_card_id) == Some(&e.board_id)
                    && ids.get(&e.source_card_id) == Some(&e.board_id)
            })
            .map(|e| e.target_card_id)
            .collect();
        let roots: Vec<_> = ids
            .keys()
            .filter(|id| !incoming.contains(id))
            .copied()
            .collect();
        if roots.is_empty() {
            ids.keys().copied().collect()
        } else {
            roots
        }
    }

    /// The caller can start at any story card (including inside a disconnected cycle).
    pub fn new(
        cards: &[BoardCard],
        edges: &[BoardConnection],
        vars: &[StoryVariable],
        start_id: i64,
    ) -> Result<Self, String> {
        let board = cards
            .iter()
            .find(|c| c.id == start_id && is_story_node_type(&c.card_type))
            .ok_or("Выберите сюжетный узел для начала")?
            .board_id;
        let mut nodes = BTreeMap::new();
        for c in cards
            .iter()
            .filter(|c| c.board_id == board && is_story_node_type(&c.card_type))
        {
            if nodes.insert(c.id, Node::from_card(c)).is_some() {
                return Err(format!("Повторяется номер узла #{}", c.id));
            }
        }
        let atlas: BTreeSet<_> = cards
            .iter()
            .filter(|c| c.board_id == board && !is_story_node_type(&c.card_type))
            .map(|c| c.id)
            .collect();
        let mut edge_ids = BTreeSet::new();
        for e in edges.iter().filter(|e| e.board_id == board) {
            if !nodes.contains_key(&e.source_card_id) {
                continue;
            }
            let target = nodes.get(&e.target_card_id).map(|n| n.title.clone());
            let src = nodes.get_mut(&e.source_card_id).unwrap();
            let Some(title) = target else {
                if atlas.contains(&e.target_card_id) {
                    continue;
                }
                src.warnings.push(format!(
                    "Связь #{} не ведёт к сюжетному узлу этой доски.",
                    e.id
                ));
                continue;
            };
            if !edge_ids.insert(e.id) {
                return Err(format!("Повторяется номер связи #{}", e.id));
            }
            let label = if !e.label.trim().is_empty() {
                e.label.trim().to_owned()
            } else {
                match e.connection_type.as_str() {
                    "true" => format!("Да: {title}"),
                    "false" => format!("Нет: {title}"),
                    _ => title,
                }
            };
            src.exits.push(Exit {
                kind: e.connection_type.clone(),
                choice: PlayChoice {
                    edge_id: e.id,
                    target_id: e.target_card_id,
                    label,
                },
            });
        }
        for n in nodes.values_mut() {
            if matches!(n.kind.as_str(), "choice" | "jump-with-choices") {
                let rank: BTreeMap<_, _> = n
                    .options
                    .iter()
                    .enumerate()
                    .map(|(i, s)| (s.to_lowercase(), i))
                    .collect();
                let appended: BTreeMap<_,_> = n.appended.iter().enumerate()
                    .map(|(i,s)|(s.to_lowercase(), i+1)).collect();
                n.exits.sort_by_key(|e| {
                    (
                        appended.get(&e.choice.label.to_lowercase()).copied().unwrap_or(0),
                        rank.get(&e.choice.label.to_lowercase())
                            .copied()
                            .unwrap_or(usize::MAX),
                        e.choice.edge_id,
                    )
                });
                let labels: BTreeSet<_> = n
                    .exits
                    .iter()
                    .map(|e| e.choice.label.to_lowercase())
                    .collect();
                for opt in &n.options {
                    if !labels.contains(&opt.to_lowercase()) {
                        n.warnings
                            .push(format!("Для варианта «{opt}» нет перехода."));
                    }
                }
            } else {
                n.exits.sort_by_key(|e| e.choice.edge_id);
            }
            if n.kind == "ending" && !n.exits.is_empty() {
                n.warnings.push(
                    "Финал завершает прохождение; его исходящие связи не используются.".into(),
                );
            }
        }
        let mut variables = Vars::new();
        let mut initial_warnings = Vec::new();
        let mut seen = BTreeSet::new();
        for v in vars.iter().filter(|v| v.board_id == board) {
            let name = v.name.trim().to_lowercase();
            if !seen.insert(name.clone()) {
                variables.remove(&name);
                initial_warnings.push(format!(
                    "Имя «{}» неоднозначно; переменная недоступна.",
                    v.name
                ));
                continue;
            }
            if !expr::valid_name(&name) {
                initial_warnings.push(format!("Имя «{}» недоступно в выражениях.", v.name));
                continue;
            }
            match Scalar::initial(&v.value_type, &v.initial_value) {
                Ok(s) => {
                    variables.insert(name, s);
                }
                Err(e) => initial_warnings.push(format!("{}: {e}.", v.name)),
            }
        }
        let mut s = Self {
            nodes: Arc::new(nodes),
            variables,
            path: vec![],
            initial_warnings: Arc::new(initial_warnings),
        };
        s.enter(start_id);
        Ok(s)
    }
    fn enter(&mut self, id: i64) {
        let n = &self.nodes[&id];
        let mut v = Visit {
            id,
            previous_value: None,
            blocked: None,
            condition: None,
        };
        if n.kind == "instruction" {
            if n.expression.trim().is_empty() {
                v.blocked = Some("Действие не задано. Введите, например: has_key = true.".into());
            } else {
                match expr::change(&n.expression, &self.variables) {
                    Ok((key, value)) => {
                        v.previous_value = self
                            .variables
                            .insert(key.clone(), value)
                            .map(|old| (key, old));
                    }
                    Err(e) => {
                        v.blocked = Some(format!("Действие не выполнено: {e}."));
                    }
                }
            }
        } else if n.kind == "condition" {
            match expr::condition(&n.expression, &self.variables) {
                Ok(b) => v.condition = Some(b),
                Err(e) => v.blocked = Some(format!("Условие не вычислено: {e}.")),
            }
        }
        self.path.push(v);
    }

    pub fn frame(&self) -> PlayFrame {
        let v = self.path.last().expect("nonempty path");
        let n = &self.nodes[&v.id];
        let mut f = PlayFrame {
            card_id: v.id,
            title: n.title.clone(),
            body: n.body.clone(),
            choices: vec![],
            status: PlayStatus::Playing,
            warnings: n.warnings.clone(),
        };
        if self.path.len() == 1 {
            f.warnings.extend(self.initial_warnings.iter().cloned());
        }
        if let Some(reason) = &v.blocked {
            f.status = PlayStatus::Blocked;
            f.warnings.push(reason.clone());
            return f;
        }
        if n.kind == "ending" {
            f.status = PlayStatus::Ending;
            return f;
        }
        let kind = if let Some(b) = v.condition {
            Some(if b { "true" } else { "false" })
        } else if n.kind == "jump" {
            Some("jump")
        } else {
            None
        };
        for exit in &n.exits {
            if kind.is_some_and(|k| k != exit.kind) || (n.kind=="jump-with-choices" && !matches!(exit.kind.as_str(),"jump"|"choice")) {
                continue;
            }
            f.choices.push(exit.choice.clone());
        }
        if v.condition.is_some() && f.choices.len() > 1 {
            f.status = PlayStatus::Blocked;
            f.choices.clear();
            f.warnings.push(
                "У результата условия несколько исходов. Оставьте для него одну связь.".into(),
            );
        } else if f.choices.is_empty() {
            f.status = PlayStatus::DeadEnd;
            let msg = match kind {
                Some("true") => "Нет ветки «Да» для результата условия.",
                Some("false") => "Нет ветки «Нет» для результата условия.",
                Some("jump") => "Не назначен переход: нужна связь типа «Переход».",
                _ => {
                    "Нет продолжения. Соедините карточку со следующей или используйте узел «Финал»."
                }
            };
            f.warnings.push(msg.into());
        } else if self.path.len() > self.transition_limit() {
            f.choices.clear();
            f.status = PlayStatus::Limit;
            f.warnings.push(format!(
                "Достигнут предел проверки: {} переходов. Вернитесь назад или начните заново.",
                self.transition_limit()
            ));
        }
        f
    }
    fn transition_limit(&self) -> usize {
        MAX_TRANSITIONS.max(self.nodes.len())
    }
    pub fn advance(&mut self, edge_id: i64) -> Result<(), String> {
        let frame = self.frame();
        let e = frame
            .choices
            .iter()
            .find(|c| c.edge_id == edge_id)
            .ok_or("Эта ветка недоступна на текущем шаге")?;
        self.enter(e.target_id);
        Ok(())
    }
    pub fn can_back(&self) -> bool {
        self.path.len() > 1
    }
    pub fn back(&mut self) -> bool {
        if !self.can_back() {
            return false;
        }
        if let Some((key, value)) = self.path.pop().unwrap().previous_value {
            self.variables.insert(key, value);
        }
        true
    }
    pub fn restart(&mut self) {
        while self.back() {}
    }
}
