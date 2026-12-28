//! A small, safe expression language for conditions and variables.
//!
//! `age >= 18 and city == "Guwahati"`, `contains(lower(last), "ticket")`, `response.items[0].name`.
//! Text comparison ignores case and surrounding spaces; numbers written as text compare as numbers.

use crate::text::fold;
use serde_json::{Map, Number, Value};

const MAX_LEN: usize = 4000;
const MAX_DEPTH: u32 = 64;

/// The time as the host sees it: Unix seconds plus the local offset from UTC in minutes.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock {
    pub unix: i64,
    pub offset_min: i32,
}

/// What names mean while an expression runs. `extra` wins over `vars`.
pub struct Scope<'a> {
    pub vars: &'a Map<String, Value>,
    pub extra: Vec<(&'a str, Value)>,
    pub clock: Clock,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ExprError {
    pub pos: usize,
    pub msg: String,
}

impl std::fmt::Display for ExprError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} (at character {})", self.msg, self.pos + 1)
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Ident(String),
    Op(&'static str),
    End,
}

#[derive(Clone, Debug)]
pub enum Expr {
    Lit(Value),
    Var(String),
    List(Vec<Expr>),
    Get(Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Bin(&'static str, Box<Expr>, Box<Expr>),
    /// `{name: value, …}`. Entries without a name, written `...value`, bring all of theirs.
    Map(Vec<(Option<String>, Expr)>),
}

const OPS: [&str; 25] = ["==", "!=", ">=", "<=", "&&", "||", ">", "<", "=", "!", "+", "-", "*", "/", "%", "(", ")", "[", "]", ",", ".", "{", "}", ":", "?"];

/// Functions that work through a list with a rule for each entry.
pub const THROUGH: [&str; 7] = ["filter", "map", "find", "any", "all", "count", "sort_by"];

pub(crate) const FUNCTIONS: &[(&str, usize, usize)] = &[
    ("lower", 1, 1),
    ("upper", 1, 1),
    ("trim", 1, 1),
    ("len", 1, 1),
    ("number", 1, 1),
    ("text", 1, 1),
    ("round", 1, 2),
    ("floor", 1, 1),
    ("ceil", 1, 1),
    ("abs", 1, 1),
    ("min", 1, 16),
    ("max", 1, 16),
    ("contains", 2, 2),
    ("starts", 2, 2),
    ("ends", 2, 2),
    ("matches", 2, 2),
    ("empty", 1, 1),
    ("default", 2, 2),
    ("hour", 0, 0),
    ("weekday", 0, 0),
    ("today", 0, 0),
    ("if", 3, 3),
    ("cut", 2, 2),
    ("first", 2, 2),
    ("each", 2, 2),
    ("json", 1, 1),
    ("encode", 1, 1),
    ("item", 2, 2),
    ("join", 2, 2),
    ("split", 2, 2),
    ("replace", 3, 3),
    ("title", 1, 1),
    ("column", 2, 2),
    ("where", 3, 3),
    ("sort", 1, 2),
    ("reverse", 1, 1),
    ("unique", 1, 1),
    ("sum", 1, 2),
    ("now", 0, 0),
    ("add_days", 2, 2),
    ("days_until", 1, 1),
    ("weekday_of", 1, 1),
    ("keys", 1, 1),
    ("read_json", 1, 1),
    ("base64", 1, 1),
    ("flat", 1, 1),
    ("chunk", 2, 2),
];

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, ExprError> {
    let chars: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    'next: while i < chars.len() {
        let c = chars[i];
        let start = i;
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_digit() {
            while i < chars.len() && (chars[i].is_ascii_digit() || (chars[i] == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit))) {
                i += 1;
            }
            let text: String = chars[start..i].iter().collect();
            let n = text.parse().map_err(|_| ExprError { pos: start, msg: "bad number".into() })?;
            out.push((Tok::Num(n), start));
            continue;
        }
        if c == '"' || c == '\'' {
            let mut s = String::new();
            i += 1;
            loop {
                match chars.get(i) {
                    None => return Err(ExprError { pos: start, msg: "missing closing quote".into() }),
                    Some(&q) if q == c => break,
                    Some('\\') if i + 1 < chars.len() => {
                        i += 1;
                        match chars[i] {
                            'n' => s.push('\n'),
                            't' => s.push('\t'),
                            c @ ('\\' | '"' | '\'') => s.push(c),
                            // Patterns such as "\d+" mean what they say.
                            c => s.extend(['\\', c]),
                        }
                    }
                    Some(&other) => s.push(other),
                }
                i += 1;
            }
            i += 1;
            out.push((Tok::Str(s), start));
            continue;
        }
        if c.is_alphabetic() || c == '_' {
            // Vowel signs and other combining marks are part of names in Indic scripts.
            while i < chars.len() && is_name_char(chars[i]) {
                i += 1;
            }
            out.push((Tok::Ident(chars[start..i].iter().collect()), start));
            continue;
        }
        for op in OPS {
            if op.chars().enumerate().all(|(k, oc)| chars.get(i + k) == Some(&oc)) {
                out.push((Tok::Op(op), start));
                i += op.len();
                continue 'next;
            }
        }
        return Err(ExprError { pos: i, msg: format!("unexpected \"{c}\"") });
    }
    out.push((Tok::End, chars.len()));
    Ok(out)
}

/// Letters, digits, `_`, and the combining marks Indic scripts write vowels with.
pub fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || ('\u{0900}'..='\u{0DFF}').contains(&c) && c != '।' && c != '॥'
}

struct Parser {
    toks: Vec<(Tok, usize)>,
    at: usize,
    depth: u32,
}

impl Parser {
    fn peek(&self) -> &Tok {
        &self.toks[self.at].0
    }
    fn err<T>(&self, msg: impl Into<String>) -> Result<T, ExprError> {
        Err(ExprError { pos: self.toks[self.at].1, msg: msg.into() })
    }
    fn take(&mut self) -> Tok {
        let t = self.toks[self.at].0.clone();
        if self.at + 1 < self.toks.len() {
            self.at += 1;
        }
        t
    }
    fn op(&mut self, op: &str) -> bool {
        let hit = matches!(self.peek(), Tok::Op(o) if *o == op);
        if hit {
            self.take();
        }
        hit
    }
    fn word(&mut self, word: &str) -> bool {
        let hit = matches!(self.peek(), Tok::Ident(w) if w.eq_ignore_ascii_case(word));
        if hit {
            self.take();
        }
        hit
    }
    fn expect(&mut self, op: &str) -> Result<(), ExprError> {
        if self.op(op) {
            Ok(())
        } else {
            self.err(format!("expected \"{op}\""))
        }
    }

    fn or(&mut self) -> Result<Expr, ExprError> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return self.err("too deeply nested");
        }
        let mut left = self.and()?;
        while self.word("or") || self.op("||") {
            left = Expr::Bin("or", Box::new(left), Box::new(self.and()?));
        }
        if self.op("?") {
            let yes = self.or()?;
            self.expect(":")?;
            left = Expr::Call("if".into(), vec![left, yes, self.or()?]);
        }
        self.depth -= 1;
        Ok(left)
    }
    fn and(&mut self) -> Result<Expr, ExprError> {
        let mut left = self.not()?;
        while self.word("and") || self.op("&&") {
            left = Expr::Bin("and", Box::new(left), Box::new(self.not()?));
        }
        Ok(left)
    }
    fn not(&mut self) -> Result<Expr, ExprError> {
        let mut flips = 0;
        while self.word("not") || self.op("!") {
            flips += 1;
        }
        let inner = self.compare()?;
        Ok((0..flips).fold(inner, |e, _| Expr::Not(Box::new(e))))
    }
    fn compare(&mut self) -> Result<Expr, ExprError> {
        let left = self.sum()?;
        for op in ["==", "!=", ">=", "<=", ">", "<", "="] {
            if self.op(op) {
                let op = if op == "=" { "==" } else { op };
                return Ok(Expr::Bin(op, Box::new(left), Box::new(self.sum()?)));
            }
        }
        for op in ["contains", "in", "matches"] {
            if self.word(op) {
                return Ok(Expr::Bin(op, Box::new(left), Box::new(self.sum()?)));
            }
        }
        Ok(left)
    }
    fn sum(&mut self) -> Result<Expr, ExprError> {
        let mut left = self.product()?;
        loop {
            let op = if self.op("+") {
                "+"
            } else if self.op("-") {
                "-"
            } else {
                return Ok(left);
            };
            left = Expr::Bin(op, Box::new(left), Box::new(self.product()?));
        }
    }
    fn product(&mut self) -> Result<Expr, ExprError> {
        let mut left = self.unary()?;
        loop {
            let op = if self.op("*") {
                "*"
            } else if self.op("/") {
                "/"
            } else if self.op("%") {
                "%"
            } else {
                return Ok(left);
            };
            left = Expr::Bin(op, Box::new(left), Box::new(self.unary()?));
        }
    }
    fn unary(&mut self) -> Result<Expr, ExprError> {
        let mut minus = false;
        while self.op("-") {
            minus = !minus;
        }
        let e = self.postfix()?;
        Ok(if minus { Expr::Neg(Box::new(e)) } else { e })
    }
    fn postfix(&mut self) -> Result<Expr, ExprError> {
        let mut e = self.primary()?;
        loop {
            if self.op(".") {
                match self.take() {
                    Tok::Ident(name) => e = Expr::Get(Box::new(e), Box::new(Expr::Lit(name.into()))),
                    _ => return self.err("expected a name after \".\""),
                }
            } else if self.op("[") {
                let index = self.or()?;
                self.expect("]")?;
                e = Expr::Get(Box::new(e), Box::new(index));
            } else {
                return Ok(e);
            }
        }
    }
    fn primary(&mut self) -> Result<Expr, ExprError> {
        let at = self.at;
        match self.take() {
            Tok::Num(n) => Ok(Expr::Lit(num(n))),
            Tok::Str(s) => Ok(Expr::Lit(s.into())),
            Tok::Op("(") => {
                let e = self.or()?;
                self.expect(")")?;
                Ok(e)
            }
            Tok::Op("{") => {
                let mut entries = Vec::new();
                while !self.op("}") {
                    if self.op(".") {
                        self.expect(".")?;
                        self.expect(".")?;
                        entries.push((None, self.or()?));
                    } else {
                        let name = match self.take() {
                            Tok::Ident(n) | Tok::Str(n) => n,
                            Tok::Num(n) => to_text(&num(n)),
                            _ => return self.err("expected a name"),
                        };
                        // `{name}` is short for `{name: name}`.
                        let v = if self.op(":") { self.or()? } else { Expr::Var(name.clone()) };
                        entries.push((Some(name), v));
                    }
                    if !self.op(",") {
                        self.expect("}")?;
                        break;
                    }
                }
                Ok(Expr::Map(entries))
            }
            Tok::Op("[") => {
                let mut items = Vec::new();
                while !self.op("]") {
                    items.push(self.or()?);
                    if !self.op(",") {
                        self.expect("]")?;
                        break;
                    }
                }
                Ok(Expr::List(items))
            }
            Tok::Ident(name) => match name.as_str() {
                "true" => Ok(Expr::Lit(true.into())),
                "false" => Ok(Expr::Lit(false.into())),
                "null" => Ok(Expr::Lit(Value::Null)),
                _ if self.op("(") => {
                    let mut args = Vec::new();
                    while !self.op(")") {
                        args.push(self.or()?);
                        if !self.op(",") {
                            self.expect(")")?;
                            break;
                        }
                    }
                    let fail = |msg: String| Err(ExprError { pos: self.toks[at].1, msg });
                    match FUNCTIONS.iter().chain(crate::funcs::MORE).find(|f| f.0 == name) {
                        None => fail(format!("there is no function \"{name}\"")),
                        Some(&(_, lo, hi)) if args.len() < lo || args.len() > hi => fail(format!("{name}() needs {lo}{} value(s)", if hi > lo { "+" } else { "" })),
                        Some(_) => Ok(Expr::Call(name, args)),
                    }
                }
                _ => Ok(Expr::Var(name)),
            },
            _ => {
                self.at = at;
                self.err("expected a value")
            }
        }
    }
}

pub fn parse(src: &str) -> Result<Expr, ExprError> {
    if src.len() > MAX_LEN {
        return Err(ExprError { pos: 0, msg: "this expression is too long".into() });
    }
    let mut p = Parser { toks: lex(src)?, at: 0, depth: 0 };
    if *p.peek() == Tok::End {
        return p.err("nothing to evaluate");
    }
    let e = p.or()?;
    if *p.peek() != Tok::End {
        return p.err("unexpected text after the expression");
    }
    Ok(e)
}

/// Names an expression reads, for "unknown variable" hints.
pub fn names(e: &Expr, out: &mut Vec<String>) {
    match e {
        Expr::Lit(_) => {}
        Expr::Var(n) => out.push(n.clone()),
        Expr::Call(f, args) if THROUGH.contains(&f.as_str()) => {
            args.iter().take(1).for_each(|a| names(a, out));
            let mut inside = Vec::new();
            args.iter().skip(1).for_each(|a| names(a, &mut inside));
            out.extend(inside.into_iter().filter(|n| n != "it" && n != "i"));
        }
        Expr::List(items) | Expr::Call(_, items) => items.iter().for_each(|i| names(i, out)),
        Expr::Map(entries) => entries.iter().for_each(|(_, v)| names(v, out)),
        Expr::Get(a, b) | Expr::Bin(_, a, b) => {
            names(a, out);
            names(b, out);
        }
        Expr::Not(a) | Expr::Neg(a) => names(a, out),
    }
}

pub fn eval_str(src: &str, scope: &Scope) -> Result<Value, String> {
    eval(&parse(src).map_err(|e| e.to_string())?, scope)
}

pub fn eval(e: &Expr, scope: &Scope) -> Result<Value, String> {
    Ok(match e {
        Expr::Lit(v) => v.clone(),
        Expr::Var(name) => scope.extra.iter().find(|(k, _)| k == name).map(|(_, v)| v).or_else(|| scope.vars.get(name)).cloned().unwrap_or(Value::Null),
        Expr::List(items) => Value::Array(items.iter().map(|i| eval(i, scope)).collect::<Result<_, _>>()?),
        Expr::Get(base, key) => {
            let (base, key) = (eval(base, scope)?, eval(key, scope)?);
            match (&base, &key) {
                (Value::Object(m), k) => m.get(&to_text(k)).cloned().unwrap_or(Value::Null),
                (Value::Array(a), k) => to_num(k).map(|n| if n < 0.0 { a.len() as f64 + n } else { n }).and_then(|n| a.get(n as usize)).cloned().unwrap_or(Value::Null),
                _ => Value::Null,
            }
        }
        Expr::Not(a) => (!truthy(&eval(a, scope)?)).into(),
        Expr::Neg(a) => num(-need_num(&eval(a, scope)?)?),
        Expr::Bin("and", a, b) => {
            let a = eval(a, scope)?;
            if truthy(&a) {
                eval(b, scope)?
            } else {
                a
            }
        }
        Expr::Bin("or", a, b) => {
            let a = eval(a, scope)?;
            if truthy(&a) {
                a
            } else {
                eval(b, scope)?
            }
        }
        Expr::Bin(op, a, b) => binary(op, &eval(a, scope)?, &eval(b, scope)?)?,
        Expr::Map(entries) => {
            let mut out = Map::new();
            for (name, v) in entries {
                match (name, eval(v, scope)?) {
                    (Some(name), v) => _ = out.insert(name.clone(), v),
                    (None, Value::Object(m)) => out.extend(m),
                    (None, _) => {}
                }
            }
            out.into()
        }
        // The other side isn't looked at, so it may well not work.
        Expr::Call(name, args) if name == "if" => eval(&args[if truthy(&eval(&args[0], scope)?) { 1 } else { 2 }], scope)?,
        Expr::Call(name, args) => {
            if let Some(v) = crate::funcs::through(name, args, scope) {
                return v;
            }
            let args = args.iter().map(|a| eval(a, scope)).collect::<Result<Vec<_>, _>>()?;
            call(name, &args, scope.clock)?
        }
    })
}

fn binary(op: &str, a: &Value, b: &Value) -> Result<Value, String> {
    Ok(match op {
        "==" => same(a, b).into(),
        "!=" => (!same(a, b)).into(),
        ">" | "<" | ">=" | "<=" => {
            let order = match (to_num(a), to_num(b)) {
                (Some(x), Some(y)) => x.partial_cmp(&y),
                // Comparing something missing is false, not an error.
                _ if a.is_null() || b.is_null() => None,
                _ => Some(fold(&to_text(a)).cmp(&fold(&to_text(b)))),
            };
            order
                .is_some_and(|o| match op {
                    ">" => o.is_gt(),
                    "<" => o.is_lt(),
                    ">=" => o.is_ge(),
                    _ => o.is_le(),
                })
                .into()
        }
        "contains" => has(a, b).into(),
        "in" => has(b, a).into(),
        "matches" => matches_re(a, b)?,
        "+" => match (to_num(a), to_num(b)) {
            (Some(x), Some(y)) if !(a.is_string() && b.is_string()) => num(x + y),
            _ => (to_text(a) + &to_text(b)).into(),
        },
        "-" => num(need_num(a)? - need_num(b)?),
        "*" => num(need_num(a)? * need_num(b)?),
        "/" | "%" => {
            let d = need_num(b)?;
            if d == 0.0 {
                return Err("division by zero".into());
            }
            num(if op == "/" { need_num(a)? / d } else { need_num(a)?.rem_euclid(d) })
        }
        _ => return Err(format!("unknown operator {op}")),
    })
}

fn call(name: &str, args: &[Value], clock: Clock) -> Result<Value, String> {
    let t = |i: usize| to_text(&args[i]);
    let n = |i: usize| need_num(&args[i]);
    let local = clock.unix + i64::from(clock.offset_min) * 60;
    Ok(match name {
        "lower" => t(0).to_lowercase().into(),
        "upper" => t(0).to_uppercase().into(),
        "trim" => t(0).trim().into(),
        "len" => match &args[0] {
            Value::Array(a) => a.len().into(),
            Value::Object(m) => m.len().into(),
            Value::Null => 0.into(),
            v => to_text(v).chars().count().into(),
        },
        "number" => to_num(&args[0]).map_or(Value::Null, num),
        "text" => t(0).into(),
        "round" => {
            let scale = 10f64.powi(if args.len() > 1 { n(1)?.clamp(0.0, 9.0) as i32 } else { 0 });
            num((n(0)? * scale).round() / scale)
        }
        "floor" => num(n(0)?.floor()),
        "ceil" => num(n(0)?.ceil()),
        "abs" => num(n(0)?.abs()),
        "min" | "max" => {
            let values = args.iter().map(need_num).collect::<Result<Vec<_>, _>>()?;
            let pick = if name == "min" { f64::min } else { f64::max };
            num(values.into_iter().reduce(pick).unwrap_or(0.0))
        }
        "contains" => has(&args[0], &args[1]).into(),
        "starts" => fold(&t(0)).starts_with(&fold(&t(1))).into(),
        "ends" => fold(&t(0)).ends_with(&fold(&t(1))).into(),
        "matches" => matches_re(&args[0], &args[1])?,
        "empty" => is_empty(&args[0]).into(),
        // Where there is nothing else either, a mere space or line break is still something.
        "default" => {
            if is_empty(&args[0]) && !args[1].is_null() {
                args[1].clone()
            } else {
                args[0].clone()
            }
        }
        "hour" => (local.rem_euclid(86400) / 3600).into(),
        // 1 = Monday … 7 = Sunday. 1 January 1970 was a Thursday.
        "weekday" => ((local.div_euclid(86400) + 3).rem_euclid(7) + 1).into(),
        "today" => crate::values::iso(civil(local.div_euclid(86400))).into(),
        "cut" => crate::engine::clip(&t(0), (n(1)?.max(1.0) as usize).min(100_000)).into(),
        "first" => match &args[0] {
            Value::Array(a) => a.iter().take(n(1)?.max(0.0) as usize).cloned().collect(),
            v => v.clone(),
        },
        "each" => {
            let mut found = vec![args[0].clone()];
            for part in t(1).split('.') {
                found = found
                    .into_iter()
                    .flat_map(|v| match (v, part) {
                        (Value::Array(a), "*") => a,
                        (Value::Object(mut m), key) => m.remove(key).into_iter().collect(),
                        (Value::Array(mut a), i) => match i.parse::<usize>() {
                            Ok(i) if i < a.len() => vec![a.swap_remove(i)],
                            _ => vec![],
                        },
                        _ => vec![],
                    })
                    .collect();
            }
            Value::Array(found)
        }
        "json" => args[0].to_string().into(),
        "encode" => crate::template::url_escape(t(0)).into(),
        "item" => match (&args[0], n(1)?) {
            (Value::Array(a), i) if i >= 1.0 => a.get(i as usize - 1).cloned().unwrap_or(Value::Null),
            (Value::Array(a), i) if i < 0.0 => a.len().checked_sub(-i as usize).and_then(|i| a.get(i)).cloned().unwrap_or(Value::Null),
            _ => Value::Null,
        },
        "join" => list(&args[0]).iter().map(to_text).collect::<Vec<_>>().join(&t(1)).into(),
        "split" => t(0).split(&t(1)).map(|p| Value::from(p.trim())).filter(|p| !is_empty(p)).collect(),
        "replace" => t(0).replace(&t(1), &t(2)).into(),
        "title" => {
            let mut chars = t(0).chars().collect::<Vec<_>>();
            for i in 0..chars.len() {
                if i == 0 || chars[i - 1].is_whitespace() {
                    chars.splice(i..=i, chars[i].to_uppercase().collect::<Vec<_>>().into_iter().take(1));
                }
            }
            chars.into_iter().collect::<String>().into()
        }
        "column" => list(&args[0]).iter().map(|r| r[t(1)].clone()).collect(),
        "where" => list(&args[0]).into_iter().filter(|r| same(&r[t(1)], &args[2])).collect(),
        "sort" => {
            let by = if args.len() > 1 { Some(t(1)) } else { None };
            sorted(list(&args[0]), false, |v| by.as_ref().map_or_else(|| v.clone(), |by| v[by].clone())).into()
        }
        "reverse" => list(&args[0]).into_iter().rev().collect(),
        "unique" => {
            let mut out: Vec<Value> = Vec::new();
            for v in list(&args[0]) {
                if !out.iter().any(|o| same(o, &v)) {
                    out.push(v);
                }
            }
            Value::Array(out)
        }
        "sum" => num(list(&args[0]).iter().filter_map(|v| to_num(if args.len() > 1 { &v[t(1)] } else { v })).sum()),
        "now" => format!("{:02}:{:02}", local.rem_euclid(86400) / 3600, local.rem_euclid(3600) / 60).into(),
        "add_days" => crate::values::iso(civil(days_from_civil(need_day(&args[0])?) + n(1)? as i64)).into(),
        "days_until" => (days_from_civil(need_day(&args[0])?) - local.div_euclid(86400)).into(),
        "weekday_of" => ((days_from_civil(need_day(&args[0])?) + 3).rem_euclid(7) + 1).into(),
        "keys" => args[0].as_object().map(|m| m.keys().cloned().map(Value::from).collect()).unwrap_or(Value::Array(vec![])),
        "read_json" => serde_json::from_str(&t(0)).unwrap_or(Value::Null),
        "base64" => base64(t(0).as_bytes()).into(),
        "flat" => list(&args[0]).iter().flat_map(list).collect(),
        "chunk" => list(&args[0]).chunks((n(1)? as usize).max(1)).map(Value::from).collect(),
        _ => return crate::funcs::call(name, args, clock),
    })
}

pub fn base64(bytes: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len() * 4 / 3 + 4);
    for c in bytes.chunks(3) {
        let n = u32::from(c[0]) << 16 | u32::from(*c.get(1).unwrap_or(&0)) << 8 | u32::from(*c.get(2).unwrap_or(&0));
        for i in 0..4 {
            out.push(if i <= c.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

/// A value as a list: nothing is an empty one, and a single value a list of one.
pub fn list(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        v if is_empty(v) => vec![],
        v => vec![v.clone()],
    }
}

/// Numbers by size, everything else as text, whatever the case.
pub fn order(a: &Value, b: &Value) -> std::cmp::Ordering {
    match (to_num(a), to_num(b)) {
        (Some(x), Some(y)) => x.total_cmp(&y),
        _ => fold(&to_text(a)).cmp(&fold(&to_text(b))),
    }
}

/// Puts a list in order by a value of each entry: numbers by size, then texts by their letters, and at the
/// end the entries that have none. `order` can't do that for a mixed list, where it goes round in circles:
/// 20 < 100, but "100" < "1a" < "20".
pub fn sorted<T>(list: Vec<T>, descending: bool, value: impl Fn(&T) -> Value) -> Vec<T> {
    let (mut filled, mut empty) = (Vec::with_capacity(list.len()), Vec::new());
    for entry in list {
        let v = value(&entry);
        match to_num(&v) {
            _ if is_empty(&v) => empty.push(entry),
            Some(n) => filled.push((n, String::new(), entry)),
            None => filled.push((f64::INFINITY, fold(&to_text(&v)), entry)),
        }
    }
    filled.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    if descending {
        filled.reverse();
    }
    filled.into_iter().map(|(_, _, entry)| entry).chain(empty).collect()
}

fn need_day(v: &Value) -> Result<crate::values::Day, String> {
    crate::values::parse_iso(&to_text(v)).ok_or_else(|| format!("\"{}\" is not a date", to_text(v)))
}

/// Days since 1970-01-01 to a calendar date, and back (Howard Hinnant's algorithms).
pub fn civil(days: i64) -> crate::values::Day {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (yoe + era * 400 + i64::from(m <= 2), m as u32, (doy - (153 * mp + 2) / 5 + 1) as u32)
}

pub fn days_from_civil((y, m, d): crate::values::Day) -> i64 {
    let (m, d) = (i64::from(m), i64::from(d));
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn matches_re(a: &Value, pattern: &Value) -> Result<Value, String> {
    let re = regex(&to_text(pattern))?;
    Ok(re.is_match(&to_text(a)).into())
}

pub fn regex(pattern: &str) -> Result<regex_lite::Regex, String> {
    regex_lite::RegexBuilder::new(pattern).case_insensitive(true).size_limit(1 << 20).build().map_err(|e| format!("bad pattern: {e}"))
}

fn has(hay: &Value, needle: &Value) -> bool {
    match hay {
        Value::Array(a) => a.iter().any(|v| same(v, needle)),
        Value::Object(m) => m.contains_key(&to_text(needle)),
        Value::Null => false,
        _ => fold(&to_text(hay)).contains(&fold(&to_text(needle))),
    }
}

pub fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, other) | (other, Value::Null) => is_empty(other),
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::String(x), Value::String(y)) if x == y => true,
        (Value::Array(_), _) | (Value::Object(_), _) | (_, Value::Array(_)) | (_, Value::Object(_)) => a == b,
        _ => match (to_num(a), to_num(b)) {
            (Some(x), Some(y)) => x == y,
            _ => fold(&to_text(a)) == fold(&to_text(b)),
        },
    }
}

pub fn is_empty(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(m) => m.is_empty(),
        _ => false,
    }
}

pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        _ => !is_empty(v),
    }
}

/// Reads a number from a value, accepting digits of any Indic script and thousands separators.
pub fn to_num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            // Most texts can be told from a number by their first letter.
            let first = s.trim_start().chars().next()?;
            if first.is_ascii() && !(first.is_ascii_digit() || ",.-+".contains(first)) {
                return None;
            }
            let plain = fold(s).replace(',', "");
            let ok = !plain.is_empty() && plain.chars().all(|c| c.is_ascii_digit() || ".-+".contains(c));
            ok.then(|| plain.parse().ok()).flatten()
        }
        _ => None,
    }
}

fn need_num(v: &Value) -> Result<f64, String> {
    to_num(v).ok_or_else(|| if v.is_null() { "a value is missing".into() } else { format!("\"{}\" is not a number", to_text(v)) })
}

pub fn num(n: f64) -> Value {
    if n.fract() == 0.0 && n.abs() < 9e15 {
        Value::Number((n as i64).into())
    } else {
        Number::from_f64(n).map_or(Value::Null, Value::Number)
    }
}

pub fn to_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(to_text).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn run(src: &str) -> Value {
        let vars = json!({
            "age": "21", "city": " Guwahati ", "tags": ["a", "B"], "n": 0,
            "response": {"items": [{"name": "Dome"}, {"name": "Crane"}]}, "नाम": "Asha"
        });
        let scope = Scope {
            vars: vars.as_object().unwrap(),
            extra: vec![("last", json!("Two TICKETS please"))],
            // Tuesday 2026-12-22 22:30 in India
            clock: Clock { unix: 1_797_958_800, offset_min: 330 },
        };
        eval_str(src, &scope).unwrap_or_else(|e| json!({ "error": e }))
    }

    #[test]
    fn compares_loosely() {
        assert_eq!(run(r#"age >= 18 and city == "guwahati""#), json!(true));
        assert_eq!(run("age + 1"), json!(22));
        assert_eq!(run(r#""b" in tags"#), json!(true));
        assert_eq!(run(r#"last contains "ticket""#), json!(true));
        assert_eq!(run("missing > 3"), json!(false));
        assert_eq!(run("missing == null and empty(missing)"), json!(true));
        assert_eq!(run("number(\"೧೨\") == 12"), json!(true));
        assert_eq!(run("नाम"), json!("Asha"));
    }

    #[test]
    fn precedence_and_access() {
        assert_eq!(run("1 + 2 * 3 - 4 / 2"), json!(5));
        assert_eq!(run("-(2 + 1) * 2"), json!(-6));
        assert_eq!(run("not n or false"), json!(true));
        assert_eq!(run("response.items[1].name"), json!("Crane"));
        assert_eq!(run("response.items[-1].name"), json!("Crane"));
        assert_eq!(run("response.items[9].name.x"), json!(null));
        assert_eq!(run("round(10 / 3, 2)"), json!(3.33));
        assert_eq!(run("0.1 + 0.2 < 0.31"), json!(true));
        assert_eq!(run("each(response, \"items.*.name\")"), json!(["Dome", "Crane"]));
        assert_eq!(run("each(missing, \"a.*.b\")"), json!([]));
        assert_eq!(run("if(n, 1, cut(\"abcdef\", 4))"), json!("abc…"));
        assert_eq!(run("first(response.items, 1)[0].name"), json!("Dome"));
    }

    #[test]
    fn clock_functions() {
        assert_eq!(run("today()"), json!("2026-12-22"));
        assert_eq!(run("hour()"), json!(22));
        assert_eq!(run("weekday()"), json!(2));
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(-1), (1969, 12, 31));
    }

    #[test]
    fn reports_errors_with_a_position() {
        assert_eq!(parse("age >").unwrap_err().pos, 5);
        assert_eq!(parse("a b").unwrap_err().pos, 2);
        assert_eq!(parse("nope(1)").unwrap_err().pos, 0);
        assert!(parse("len()").unwrap_err().msg.contains("needs 1"));
        assert!(parse("\"abc").unwrap_err().msg.contains("quote"));
        assert!(parse("").is_err());
        assert!(parse(&"(".repeat(500)).is_err());
        assert_eq!(run("1 / 0"), json!({"error": "division by zero"}));
    }

    #[test]
    fn objects_and_conditions() {
        let vars = json!({ "a": 2, "row": { "n": "Asha", "x": [1, 2, 3] }, "rows": [{ "p": 3, "q": 2, "t": "A" }, { "p": 5, "q": 1, "t": "b" }], "rule": "it.p > 3", "name": "Hampi" });
        let s = Scope { vars: vars.as_object().unwrap(), extra: vec![], clock: Clock::default() };
        let e = |src: &str| eval_str(src, &s).unwrap_or_else(|e| panic!("{src}: {e}"));
        assert_eq!(e("{name, \"two words\": a + 1, 7: true,}"), json!({ "name": "Hampi", "two words": 3, "7": true }));
        assert_eq!(e("{...row, n: upper(row.n)}.n"), "ASHA");
        assert_eq!(e("{}"), json!({}));
        assert_eq!(e("a > 1 ? \"many\" : \"one\""), "many");
        assert_eq!(e("a == 1 ? 1 / 0 : a == 2 ? \"two\" : \"more\""), "two");
        assert_eq!(e("if(true, 1, 1 / 0)"), 1);
        // A rule may be written out, or come as text.
        assert_eq!(e("map(rows, it.p * it.q)"), json!([6, 5]));
        assert_eq!(e("map(rows, {t: lower(it.t), nr: i})"), json!([{ "t": "a", "nr": 1 }, { "t": "b", "nr": 2 }]));
        assert_eq!(e("filter(rows, rule)"), e("filter(rows, it.p > 3)"));
        assert_eq!(e("filter(rows, \"it.p > 3\")"), json!([{ "p": 5, "q": 1, "t": "b" }]));
        assert_eq!(e("map(rows, {all: map([1, 2], it * 10), own: it.p})")[1], json!({ "all": [10, 20], "own": 5 }));
        assert!(parse("{a: }").is_err() && parse("{a").is_err() && parse("a ? 1").is_err() && parse("{..a}").is_err());
        let mut used = Vec::new();
        names(&parse("map(rows, {x: it.p, y: name, z: i})").unwrap(), &mut used);
        assert_eq!(used, ["rows", "name"]);
        assert_eq!(crate::template::render("{{ {a: {b: \"}}\"}} }}! {{name}} {{it's}} {{a}}", &s), "{\"a\":{\"b\":\"}}\"}}! Hampi  2");
    }
}
