//! Closed, bounded grammar; no scripts, calls, interpolation, I/O or implicit casts.
//! condition = or(and(not(comparison))); atoms are typed literals, variables, (condition).
//! action = declared_name ("=" | "+=" | "-=") expression; arithmetic updates are numeric.
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Scalar {
    Bool(bool),
    Num(f64),
    Text(String),
}
pub(super) type Vars = BTreeMap<String, Scalar>;
type R<T> = Result<T, String>;

fn finite(n: f64) -> R<f64> {
    if n.is_finite() {
        Ok(n)
    } else {
        Err("Число вне допустимого диапазона".into())
    }
}
fn number(s: &str) -> R<f64> {
    finite(
        s.replace(',', ".")
            .parse()
            .map_err(|_| format!("Некорректное число: {s}"))?,
    )
}
fn boolean(s: &str) -> Option<bool> {
    match s {
        "true" | "да" | "истина" => Some(true),
        "false" | "нет" | "ложь" => Some(false),
        _ => None,
    }
}
impl Scalar {
    pub(super) fn initial(kind: &str, raw: &str) -> R<Self> {
        match kind {
            "boolean" => match raw.trim().to_lowercase().as_str() {
                "1" => Ok(Self::Bool(true)),
                "0" => Ok(Self::Bool(false)),
                s => boolean(s)
                    .map(Self::Bool)
                    .ok_or("Ожидалось логическое значение".into()),
            },
            "number" => number(raw.trim()).map(Self::Num),
            "text" => Ok(Self::Text(raw.to_owned())),
            _ => Err(format!("Неизвестный тип переменной: {kind}")),
        }
    }
    fn bool(&self) -> R<bool> {
        if let Self::Bool(b) = self {
            Ok(*b)
        } else {
            Err("Ожидалось логическое значение".into())
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
enum T {
    Val(Scalar),
    Name(String),
    L,
    R,
    Not,
    And,
    Or,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Set,
    Add,
    Sub,
}
fn ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}
fn word(s: &str) -> T {
    let n = s.to_lowercase();
    if let Some(b) = boolean(&n) {
        return T::Val(Scalar::Bool(b));
    }
    match n.as_str() {
        "and" | "и" => T::And,
        "or" | "или" => T::Or,
        "not" | "не" => T::Not,
        "равно" => T::Eq,
        "больше" => T::Gt,
        "меньше" => T::Lt,
        _ => T::Name(n),
    }
}
pub(super) fn valid_name(s: &str) -> bool {
    let mut chars = s.chars();
    chars.next().is_some_and(ident_start)
        && chars.all(|c| c == '_' || c.is_alphanumeric())
        && matches!(word(s), T::Name(_))
}
fn tokens(expr: &str) -> R<Vec<T>> {
    if expr.len() > 4096 {
        return Err("Выражение длиннее 4096 байт".into());
    }
    let mut chars = expr.chars().peekable();
    let mut out = vec![];
    while let Some(c) = chars.next() {
        if c.is_whitespace() {
            continue;
        }
        if out.len() >= 128 {
            return Err("Слишком сложное выражение (более 128 элементов)".into());
        }
        out.push(match c {
            '(' => T::L,
            ')' => T::R,
            '!' if chars.next_if_eq(&'=').is_some() => T::Ne,
            '!' => T::Not,
            '=' if chars.next_if_eq(&'=').is_some() => T::Eq,
            '=' => T::Set,
            '<' if chars.next_if_eq(&'=').is_some() => T::Le,
            '<' => T::Lt,
            '>' if chars.next_if_eq(&'=').is_some() => T::Ge,
            '>' => T::Gt,
            '+' if chars.next_if_eq(&'=').is_some() => T::Add,
            '-' if chars.next_if_eq(&'=').is_some() => T::Sub,
            '&' if chars.next_if_eq(&'&').is_some() => T::And,
            '|' if chars.next_if_eq(&'|').is_some() => T::Or,
            '"' | '\'' => {
                let mut s = String::new();
                loop {
                    match chars.next() {
                        Some(ch) if ch == c => break,
                        Some('\\') => match chars.next() {
                            Some(ch) if ch == '\\' || ch == c => s.push(ch),
                            Some('n') => s.push('\n'),
                            Some('t') => s.push('\t'),
                            _ => {
                                return Err("Неизвестная escape-последовательность в строке".into())
                            }
                        },
                        Some(ch) => s.push(ch),
                        None => return Err("Не закрыты кавычки".into()),
                    }
                }
                T::Val(Scalar::Text(s))
            }
            ch if ch.is_ascii_digit()
                || (ch == '-' && chars.peek().is_some_and(char::is_ascii_digit)) =>
            {
                let mut s = String::from(ch);
                while let Some(ch) = chars.next_if(|v| v.is_ascii_digit() || *v == '.' || *v == ',')
                {
                    s.push(ch);
                }
                if let Some(e) = chars.next_if(|v| *v == 'e' || *v == 'E') {
                    s.push(e);
                    if let Some(sign) = chars.next_if(|v| *v == '+' || *v == '-') {
                        s.push(sign);
                    }
                    while let Some(d) = chars.next_if(char::is_ascii_digit) {
                        s.push(d);
                    }
                }
                T::Val(Scalar::Num(number(&s)?))
            }
            ch if ident_start(ch) => {
                let mut s = String::from(ch);
                while let Some(c) = chars.next_if(|v| *v == '_' || v.is_alphanumeric()) {
                    s.push(c);
                }
                word(&s)
            }
            other => return Err(format!("Неподдерживаемый символ «{other}»")),
        });
    }
    Ok(out)
}

struct Parser<'a> {
    rem: &'a [T],
    vars: &'a Vars,
}
impl Parser<'_> {
    fn take(&mut self, t: &T) -> bool {
        if self.rem.first() == Some(t) {
            self.rem = &self.rem[1..];
            true
        } else {
            false
        }
    }
    fn any(&mut self) -> R<Scalar> {
        let mut v = self.all()?;
        while self.take(&T::Or) {
            let r = self.all()?.bool()?;
            v = Scalar::Bool(v.bool()? || r);
        }
        Ok(v)
    }
    fn all(&mut self) -> R<Scalar> {
        let mut v = self.not()?;
        while self.take(&T::And) {
            let r = self.not()?.bool()?;
            v = Scalar::Bool(v.bool()? && r);
        }
        Ok(v)
    }
    fn not(&mut self) -> R<Scalar> {
        if self.take(&T::Not) {
            return Ok(Scalar::Bool(!self.not()?.bool()?));
        }
        let a = self.atom()?;
        let Some((op, rest)) = self.rem.split_first() else {
            return Ok(a);
        };
        if !matches!(op, T::Eq | T::Ne | T::Lt | T::Le | T::Gt | T::Ge) {
            return Ok(a);
        }
        self.rem = rest;
        let b = self.atom()?;
        if std::mem::discriminant(&a) != std::mem::discriminant(&b) {
            return Err("Типы сравниваемых значений различаются".into());
        }
        let yes = match op {
            T::Eq => a == b,
            T::Ne => a != b,
            _ => {
                if let (Scalar::Num(x), Scalar::Num(y)) = (a, b) {
                    match op {
                        T::Lt => x < y,
                        T::Le => x <= y,
                        T::Gt => x > y,
                        T::Ge => x >= y,
                        _ => unreachable!(),
                    }
                } else {
                    return Err("Сравнение по величине доступно только для чисел".into());
                }
            }
        };
        Ok(Scalar::Bool(yes))
    }
    fn atom(&mut self) -> R<Scalar> {
        if self.take(&T::L) {
            let v = self.any()?;
            if self.take(&T::R) {
                return Ok(v);
            }
            return Err("Ожидалась закрывающая скобка".into());
        }
        let (token, rest) = self.rem.split_first().ok_or("Ожидалось значение")?;
        self.rem = rest;
        match token {
            T::Val(v) => Ok(v.clone()),
            T::Name(n) => self
                .vars
                .get(n)
                .cloned()
                .ok_or_else(|| format!("Неизвестная или некорректная переменная «{n}»")),
            _ => Err("Ожидались переменная, значение или скобки".into()),
        }
    }
}
fn evaluate(seq: &[T], vars: &Vars) -> R<Scalar> {
    // Limit parentheses separately before recursively descending the boolean grammar.
    let mut depth = 0u32;
    for t in seq {
        match t {
            T::L => {
                depth += 1;
                if depth > 16 {
                    return Err("Вложенность скобок превышает 16".into());
                }
            }
            T::R => {
                depth = depth.checked_sub(1).ok_or("Лишняя закрывающая скобка")?;
            }
            _ => (),
        }
    }
    let mut p = Parser { rem: seq, vars };
    let v = p.any()?;
    if !p.rem.is_empty() {
        return Err("Неподдерживаемое выражение после значения".into());
    }
    Ok(v)
}
pub(super) fn condition(s: &str, vars: &Vars) -> R<bool> {
    evaluate(&tokens(s)?, vars)?.bool()
}

/// Returns a single validated change; on any error the caller's state is untouched.
pub(super) fn change(s: &str, vars: &Vars) -> R<(String, Scalar)> {
    let ts = tokens(s)?;
    let [T::Name(name), op, rest @ ..] = ts.as_slice() else {
        return Err("Ожидалось присваивание: имя = значение".into());
    };
    let old = vars
        .get(name)
        .ok_or_else(|| format!("Неизвестная или некорректная переменная «{name}»"))?;
    let new = evaluate(rest, vars)?;
    let val = match op {
        T::Set if std::mem::discriminant(old) == std::mem::discriminant(&new) => new,
        T::Set => return Err("Присваивание изменило бы тип переменной".into()),
        T::Add | T::Sub => {
            if let (Scalar::Num(a), Scalar::Num(b)) = (old, new) {
                Scalar::Num(finite(if *op == T::Add { a + b } else { a - b })?)
            } else {
                return Err("Операции += и -= доступны только для чисел".into());
            }
        }
        _ => return Err("Для действия используйте =, += или -=".into()),
    };
    Ok((name.clone(), val))
}
