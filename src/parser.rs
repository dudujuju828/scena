//! Scena's grammar, the same shape as Sculta's and BoneDry's:
//!
//!     name = thing(args) | step(args) | step(args)
//!
//! Values are numbers, "strings", true/false, (tuples), [lists] and the names of earlier lines.

#[derive(Clone, Debug)]
pub enum Expr {
    Num(f64),
    Str(String),
    Bool(bool),
    Ident(String, usize),
    Tuple(Vec<Expr>),
    List(Vec<Expr>),
    Call(Call),
}

#[derive(Clone, Debug)]
pub struct Call {
    pub name: String,
    pub pos: Vec<Expr>,
    pub kw: Vec<(String, Expr)>,
    pub line: usize,
}

#[derive(Clone, Debug)]
pub struct Stmt {
    pub name: String,
    pub head: Expr,
    pub steps: Vec<Call>,
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Ident(String),
    Num(f64),
    Str(String),
    Sym(char),
    End,
}

fn show(t: &Tok) -> String {
    match t {
        Tok::Ident(s) => format!("'{s}'"),
        Tok::Num(n) => format!("{n}"),
        Tok::Str(s) => format!("\"{s}\""),
        Tok::Sym(c) => format!("'{c}'"),
        Tok::End => "the end of the script".into(),
    }
}

fn lex(src: &str) -> Result<Vec<(Tok, usize)>, String> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let (mut i, mut line) = (0usize, 1usize);
    while i < b.len() {
        let c = b[i];
        if c == '\n' {
            line += 1;
            i += 1;
        } else if c.is_whitespace() {
            i += 1;
        } else if c == '#' || (c == '/' && b.get(i + 1) == Some(&'/')) {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '"' || c == '\'' {
            let mut s = String::new();
            i += 1;
            loop {
                match b.get(i) {
                    None | Some('\n') => return Err(format!("line {line}: a string is not closed (missing {c})")),
                    Some(&x) if x == c => break,
                    Some(&x) => s.push(x),
                }
                i += 1;
            }
            i += 1;
            out.push((Tok::Str(s), line));
        } else if c.is_ascii_digit() || (c == '.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            let start = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == '.') {
                i += 1;
            }
            if i < b.len() && (b[i] == 'e' || b[i] == 'E') {
                let save = i;
                i += 1;
                if i < b.len() && (b[i] == '-' || b[i] == '+') {
                    i += 1;
                }
                if i < b.len() && b[i].is_ascii_digit() {
                    while i < b.len() && b[i].is_ascii_digit() {
                        i += 1;
                    }
                } else {
                    i = save;
                }
            }
            let text: String = b[start..i].iter().collect();
            let n = text.parse::<f64>().map_err(|_| format!("line {line}: '{text}' is not a number"))?;
            out.push((Tok::Num(n), line));
        } else if c.is_alphabetic() || c == '_' {
            let start = i;
            while i < b.len() && (b[i].is_alphanumeric() || b[i] == '_') {
                i += 1;
            }
            out.push((Tok::Ident(b[start..i].iter().collect()), line));
        } else if "=|()[],-:".contains(c) {
            out.push((Tok::Sym(c), line));
            i += 1;
        } else {
            return Err(format!("line {line}: unexpected character '{c}'"));
        }
    }
    out.push((Tok::End, line));
    Ok(out)
}

struct P {
    t: Vec<(Tok, usize)>,
    i: usize,
}

impl P {
    fn peek(&self) -> &Tok {
        &self.t[self.i].0
    }
    fn peek2(&self) -> &Tok {
        &self.t[(self.i + 1).min(self.t.len() - 1)].0
    }
    fn line(&self) -> usize {
        self.t[self.i].1
    }
    fn next(&mut self) -> Tok {
        let t = self.t[self.i].0.clone();
        if self.i + 1 < self.t.len() {
            self.i += 1;
        }
        t
    }
    fn expect(&mut self, c: char, what: &str) -> Result<(), String> {
        if *self.peek() == Tok::Sym(c) {
            self.next();
            Ok(())
        } else {
            Err(format!("line {}: expected '{c}' {what}, found {}", self.line(), show(self.peek())))
        }
    }

    fn stmt(&mut self) -> Result<Stmt, String> {
        let line = self.line();
        let name = match self.next() {
            Tok::Ident(s) => s,
            t => return Err(format!("line {line}: a line starts with a name, as in `film = ...`; found {}", show(&t))),
        };
        if *self.peek() != Tok::Sym('=') {
            return Err(format!("line {line}: expected '=' after '{name}' (every line is `name = ...`), found {}", show(self.peek())));
        }
        self.next();
        let head = match (self.peek().clone(), self.peek2().clone()) {
            (Tok::Ident(_), Tok::Sym('(')) => Expr::Call(self.call()?),
            (Tok::Ident(s), _) => {
                let l = self.line();
                self.next();
                Expr::Ident(s, l)
            }
            (t, _) => return Err(format!("line {}: expected a step such as scene(...) or the name of an earlier line, found {}", self.line(), show(&t))),
        };
        let mut steps = Vec::new();
        while *self.peek() == Tok::Sym('|') {
            self.next();
            match (self.peek().clone(), self.peek2().clone()) {
                (Tok::Ident(_), Tok::Sym('(')) => steps.push(self.call()?),
                (t, _) => return Err(format!("line {}: after '|' comes a step such as add(...), found {}", self.line(), show(&t))),
            }
        }
        Ok(Stmt { name, head, steps, line })
    }

    fn call(&mut self) -> Result<Call, String> {
        let line = self.line();
        let name = match self.next() {
            Tok::Ident(s) => s,
            t => return Err(format!("line {line}: expected a step name, found {}", show(&t))),
        };
        self.expect('(', &format!("after '{name}'"))?;
        let (mut pos, mut kw) = (Vec::new(), Vec::new());
        loop {
            if *self.peek() == Tok::Sym(')') {
                self.next();
                break;
            }
            if let (Tok::Ident(k), Tok::Sym('=')) = (self.peek().clone(), self.peek2().clone()) {
                self.next();
                self.next();
                if kw.iter().any(|(n, _): &(String, Expr)| *n == k) {
                    return Err(format!("line {line}: {name}() is given '{k}' twice"));
                }
                kw.push((k, self.value()?));
            } else {
                if !kw.is_empty() {
                    return Err(format!("line {}: in {name}(), plain values come before named ones", self.line()));
                }
                pos.push(self.value()?);
            }
            match self.peek() {
                Tok::Sym(',') => {
                    self.next();
                }
                Tok::Sym(')') => {}
                t => return Err(format!("line {}: expected ',' or ')' in {name}(), found {}", self.line(), show(t))),
            }
        }
        Ok(Call { name, pos, kw, line })
    }

    fn list(&mut self, close: char) -> Result<Vec<Expr>, String> {
        let mut v = Vec::new();
        loop {
            if *self.peek() == Tok::Sym(close) {
                self.next();
                return Ok(v);
            }
            v.push(self.value()?);
            match self.peek() {
                Tok::Sym(',') => {
                    self.next();
                }
                Tok::Sym(c) if *c == close => {}
                t => return Err(format!("line {}: expected ',' or '{close}', found {}", self.line(), show(t))),
            }
        }
    }

    fn value(&mut self) -> Result<Expr, String> {
        let line = self.line();
        match self.peek().clone() {
            Tok::Num(n) => {
                self.next();
                Ok(Expr::Num(n))
            }
            Tok::Sym('-') => {
                self.next();
                match self.next() {
                    Tok::Num(n) => Ok(Expr::Num(-n)),
                    t => Err(format!("line {line}: expected a number after '-', found {}", show(&t))),
                }
            }
            Tok::Str(s) => {
                self.next();
                Ok(Expr::Str(s))
            }
            Tok::Ident(s) => {
                if *self.peek2() == Tok::Sym('(') {
                    return Ok(Expr::Call(self.call()?));
                }
                self.next();
                Ok(match s.as_str() {
                    "true" => Expr::Bool(true),
                    "false" => Expr::Bool(false),
                    _ => Expr::Ident(s, line),
                })
            }
            Tok::Sym('(') => {
                self.next();
                Ok(Expr::Tuple(self.list(')')?))
            }
            Tok::Sym('[') => {
                self.next();
                Ok(Expr::List(self.list(']')?))
            }
            t => Err(format!("line {line}: expected a value, found {}", show(&t))),
        }
    }
}

pub fn parse(src: &str) -> Result<Vec<Stmt>, String> {
    let mut p = P { t: lex(src)?, i: 0 };
    let mut out = Vec::new();
    while *p.peek() != Tok::End {
        out.push(p.stmt()?);
    }
    if out.is_empty() {
        return Err("the script is empty: it needs at least `set = scene() | add(\"name\", \"Model\")`".into());
    }
    Ok(out)
}
