use sxd_document::XmlChar;

#[derive(Debug)]
pub(super) enum Expr {
    Number(f64),
    String(String),
    Call(String, Vec<Expr>),
    Neg(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    Logic(bool, Vec<Expr>),
    Filter(Box<Expr>, Vec<Expr>),
    Path {
        base: Option<Box<Expr>>,
        absolute: bool,
        steps: Vec<Step>,
    },
}

impl Expr {
    pub(super) fn require_nodes(&self) -> Result<(), String> {
        match self {
            Self::Path { .. } | Self::Filter(..) | Self::Binary(Op::Union, ..) => Ok(()),
            Self::Call(name, _) if name == "id" => Ok(()),
            _ => Err("expected a node set".into()),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Union,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Axis {
    Child,
    Descendant,
    Parent,
    Ancestor,
    FollowingSibling,
    PrecedingSibling,
    Following,
    Preceding,
    Attribute,
    Namespace,
    SelfNode,
    DescendantOrSelf,
    AncestorOrSelf,
}

#[derive(Debug)]
pub(super) struct Step {
    pub(super) axis: Axis,
    pub(super) test: Test,
    pub(super) predicates: Vec<Expr>,
}

#[derive(Debug)]
pub(super) enum Test {
    Any,
    Name(String),
    Node,
    Text,
    Comment,
    ProcessingInstruction(Option<String>),
}

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Name(String),
    Number(f64),
    String(String),
    Slash,
    SlashSlash,
    Dot,
    DotDot,
    At,
    ColonColon,
    LParen,
    RParen,
    LBracket,
    RBracket,
    Comma,
    Plus,
    Minus,
    Star,
    Pipe,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    End,
}

const MAX_TOKENS: usize = 65536;
const MAX_NESTING: usize = 256;

pub(super) fn parse(path: &str) -> Result<Expr, String> {
    let tokens = tokenize(path)?;
    let mut parser = Parser {
        tokens,
        at: 0,
        nesting: 0,
    };
    let result = parser.expr()?;
    if parser.peek() != &Token::End {
        return Err("unexpected trailing XPath token".into());
    }
    Ok(result)
}

fn tokenize(path: &str) -> Result<Vec<Token>, String> {
    let mut tokens = Vec::new();
    let mut pos = 0;
    while pos < path.len() {
        let s = &path[pos..];
        let c = s.chars().next().unwrap();
        if matches!(c, ' ' | '\t' | '\r' | '\n') {
            pos += c.len_utf8();
            continue;
        }
        if tokens.len() >= MAX_TOKENS {
            return Err("XPath token limit exceeded".into());
        }
        let (token, len) = if c == '\'' || c == '"' {
            let rest = &s[c.len_utf8()..];
            let end = rest.find(c).ok_or("unterminated XPath string")?;
            (
                Token::String(rest[..end].to_owned()),
                c.len_utf8() + end + c.len_utf8(),
            )
        } else if c.is_ascii_digit()
            || c == '.' && s.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
        {
            let mut len = 0;
            let mut dot = false;
            for b in s.bytes() {
                if b.is_ascii_digit() {
                    len += 1;
                } else if b == b'.' && !dot {
                    dot = true;
                    len += 1;
                } else {
                    break;
                }
            }
            (
                Token::Number(s[..len].parse().map_err(|_| "invalid XPath number")?),
                len,
            )
        } else if c.is_ncname_start_char() {
            let mut len = c.len_utf8();
            for ch in s[len..].chars() {
                if !ch.is_ncname_char() {
                    break;
                }
                len += ch.len_utf8();
            }
            if s[len..].starts_with(':') && !s[len..].starts_with("::") {
                return Err(format!("unbound XPath namespace prefix: {}", &s[..len]));
            }
            (Token::Name(s[..len].to_owned()), len)
        } else if s.starts_with("//") {
            (Token::SlashSlash, 2)
        } else if s.starts_with("..") {
            (Token::DotDot, 2)
        } else if s.starts_with("::") {
            (Token::ColonColon, 2)
        } else if s.starts_with("!=") {
            (Token::Ne, 2)
        } else if s.starts_with("<=") {
            (Token::Le, 2)
        } else if s.starts_with(">=") {
            (Token::Ge, 2)
        } else {
            (
                match c {
                    '/' => Token::Slash,
                    '.' => Token::Dot,
                    '@' => Token::At,
                    '(' => Token::LParen,
                    ')' => Token::RParen,
                    '[' => Token::LBracket,
                    ']' => Token::RBracket,
                    ',' => Token::Comma,
                    '+' => Token::Plus,
                    '-' => Token::Minus,
                    '*' => Token::Star,
                    '|' => Token::Pipe,
                    '=' => Token::Eq,
                    '<' => Token::Lt,
                    '>' => Token::Gt,
                    _ => return Err(format!("invalid XPath character {c:?}")),
                },
                c.len_utf8(),
            )
        };
        pos += len;
        tokens.push(token);
    }
    tokens.push(Token::End);
    Ok(tokens)
}

enum Infix {
    Logic(bool),
    Binary(Op),
}

struct Parser {
    tokens: Vec<Token>,
    at: usize,
    nesting: usize,
}

impl Parser {
    fn peek(&self) -> &Token {
        &self.tokens[self.at]
    }

    fn next(&mut self) -> Token {
        let token = self.tokens[self.at].clone();
        if token != Token::End {
            self.at += 1;
        }
        token
    }

    fn eat(&mut self, expected: &Token) -> bool {
        if self.peek() == expected {
            self.at += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, expected: Token) -> Result<(), String> {
        if self.eat(&expected) {
            Ok(())
        } else {
            Err(format!("expected {expected:?}"))
        }
    }

    fn nested<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, String>) -> Result<T, String> {
        if self.nesting >= MAX_NESTING {
            return Err("XPath nesting limit exceeded".into());
        }
        self.nesting += 1;
        let result = f(self);
        self.nesting -= 1;
        result
    }

    fn expr(&mut self) -> Result<Expr, String> {
        self.precedence(1)
    }

    fn precedence(&mut self, minimum: u8) -> Result<Expr, String> {
        let mut negations = 0;
        while self.eat(&Token::Minus) {
            negations += 1;
            if self.nesting + negations > MAX_NESTING {
                return Err("XPath nesting limit exceeded".into());
            }
        }
        self.nesting += negations;
        let result = self.path();
        self.nesting -= negations;
        let mut left = result?;
        let mut unions = 0;
        while self.eat(&Token::Pipe) {
            unions += 1;
            if self.nesting + negations + unions > MAX_NESTING {
                return Err("XPath operator limit exceeded".into());
            }
            let right = self.path()?;
            left.require_nodes()?;
            right.require_nodes()?;
            left = Expr::Binary(Op::Union, Box::new(left), Box::new(right));
        }
        for _ in 0..negations {
            left = Expr::Neg(Box::new(left));
        }

        let mut count = negations;
        while let Some((priority, operator)) = self.operator() {
            if priority < minimum {
                break;
            }
            self.next();
            if matches!(operator, Infix::Binary(_)) {
                count += 1;
                if self.nesting + count > MAX_NESTING {
                    return Err("XPath operator limit exceeded".into());
                }
            }
            let right = self.precedence(priority + 1)?;
            left = match operator {
                Infix::Logic(or) => match left {
                    Expr::Logic(previous, mut operands) if previous == or => {
                        operands.push(right);
                        Expr::Logic(or, operands)
                    }
                    _ => Expr::Logic(or, vec![left, right]),
                },
                Infix::Binary(op) => Expr::Binary(op, Box::new(left), Box::new(right)),
            };
        }
        check_depth(&left)?;
        Ok(left)
    }

    fn operator(&self) -> Option<(u8, Infix)> {
        Some(match self.peek() {
            Token::Name(name) if name == "or" => (1, Infix::Logic(true)),
            Token::Name(name) if name == "and" => (2, Infix::Logic(false)),
            Token::Eq => (3, Infix::Binary(Op::Eq)),
            Token::Ne => (3, Infix::Binary(Op::Ne)),
            Token::Lt => (4, Infix::Binary(Op::Lt)),
            Token::Le => (4, Infix::Binary(Op::Le)),
            Token::Gt => (4, Infix::Binary(Op::Gt)),
            Token::Ge => (4, Infix::Binary(Op::Ge)),
            Token::Plus => (5, Infix::Binary(Op::Add)),
            Token::Minus => (5, Infix::Binary(Op::Sub)),
            Token::Star => (6, Infix::Binary(Op::Mul)),
            Token::Name(name) if name == "div" => (6, Infix::Binary(Op::Div)),
            Token::Name(name) if name == "mod" => (6, Infix::Binary(Op::Mod)),
            _ => return None,
        })
    }

    fn path(&mut self) -> Result<Expr, String> {
        if self.eat(&Token::Slash) {
            let steps = if self.starts_step() {
                self.relative_steps(false)?
            } else {
                Vec::new()
            };
            return Ok(Expr::Path {
                base: None,
                absolute: true,
                steps,
            });
        }
        if self.eat(&Token::SlashSlash) {
            let steps = self.relative_steps(true)?;
            return Ok(Expr::Path {
                base: None,
                absolute: true,
                steps,
            });
        }
        if self.starts_step() {
            return Ok(Expr::Path {
                base: None,
                absolute: false,
                steps: self.relative_steps(false)?,
            });
        }
        let base = self.primary()?;
        let predicates = self.predicates()?;
        let base = if predicates.is_empty() {
            base
        } else {
            Expr::Filter(Box::new(base), predicates)
        };
        let descend = self.eat(&Token::SlashSlash);
        if !descend && !self.eat(&Token::Slash) {
            return Ok(base);
        }
        let steps = self.relative_steps(descend)?;
        Ok(Expr::Path {
            base: Some(Box::new(base)),
            absolute: false,
            steps,
        })
    }

    fn starts_step(&self) -> bool {
        match self.peek() {
            Token::Dot | Token::DotDot | Token::At | Token::Star => true,
            Token::Name(name) if self.tokens.get(self.at + 1) == Some(&Token::LParen) => matches!(
                name.as_str(),
                "node" | "text" | "comment" | "processing-instruction"
            ),
            Token::Name(_) => true,
            _ => false,
        }
    }

    fn relative_steps(&mut self, mut descend: bool) -> Result<Vec<Step>, String> {
        let mut result = Vec::new();
        loop {
            let mut step = self.step()?;
            if descend {
                // A predicate on //item[1] applies to each parent's children separately.
                if step.axis == Axis::Child && step.predicates.is_empty() {
                    step.axis = Axis::Descendant;
                } else {
                    result.push(descendant_or_self());
                }
            }
            if result.len() >= MAX_NESTING {
                return Err("XPath path limit exceeded".into());
            }
            result.push(step);
            descend = self.eat(&Token::SlashSlash);
            if !descend && !self.eat(&Token::Slash) {
                break;
            }
        }
        Ok(result)
    }

    fn step(&mut self) -> Result<Step, String> {
        if self.eat(&Token::Dot) {
            return Ok(Step {
                axis: Axis::SelfNode,
                test: Test::Node,
                predicates: vec![],
            });
        }
        if self.eat(&Token::DotDot) {
            return Ok(Step {
                axis: Axis::Parent,
                test: Test::Node,
                predicates: vec![],
            });
        }
        let axis = if self.eat(&Token::At) {
            Axis::Attribute
        } else if matches!(self.peek(), Token::Name(_))
            && self.tokens.get(self.at + 1) == Some(&Token::ColonColon)
        {
            let Token::Name(name) = self.next() else {
                unreachable!()
            };
            self.next();
            match name.as_str() {
                "child" => Axis::Child,
                "descendant" => Axis::Descendant,
                "parent" => Axis::Parent,
                "ancestor" => Axis::Ancestor,
                "following-sibling" => Axis::FollowingSibling,
                "preceding-sibling" => Axis::PrecedingSibling,
                "following" => Axis::Following,
                "preceding" => Axis::Preceding,
                "attribute" => Axis::Attribute,
                "namespace" => Axis::Namespace,
                "self" => Axis::SelfNode,
                "descendant-or-self" => Axis::DescendantOrSelf,
                "ancestor-or-self" => Axis::AncestorOrSelf,
                _ => return Err(format!("unknown XPath axis {name}")),
            }
        } else {
            Axis::Child
        };
        let test = match self.next() {
            Token::Star => Test::Any,
            Token::Name(name) if self.eat(&Token::LParen) => {
                let test = match name.as_str() {
                    "node" => Test::Node,
                    "text" => Test::Text,
                    "comment" => Test::Comment,
                    "processing-instruction" => {
                        let target = match self.peek() {
                            Token::String(_) => {
                                let Token::String(value) = self.next() else {
                                    unreachable!()
                                };
                                Some(value)
                            }
                            _ => None,
                        };
                        Test::ProcessingInstruction(target)
                    }
                    _ => return Err(format!("unknown XPath node test {name}")),
                };
                self.expect(Token::RParen)?;
                test
            }
            Token::Name(name) => Test::Name(name),
            _ => return Err("expected XPath node test".into()),
        };
        Ok(Step {
            axis,
            test,
            predicates: self.predicates()?,
        })
    }

    fn predicates(&mut self) -> Result<Vec<Expr>, String> {
        let mut result = Vec::new();
        while self.eat(&Token::LBracket) {
            if result.len() >= MAX_NESTING {
                return Err("XPath predicate limit exceeded".into());
            }
            result.push(self.nested(Self::expr)?);
            self.expect(Token::RBracket)?;
        }
        Ok(result)
    }

    fn primary(&mut self) -> Result<Expr, String> {
        match self.next() {
            Token::Number(value) => Ok(Expr::Number(value)),
            Token::String(value) => Ok(Expr::String(value)),
            Token::LParen => {
                let expr = self.nested(Self::expr)?;
                self.expect(Token::RParen)?;
                Ok(expr)
            }
            Token::Name(name) => {
                self.expect(Token::LParen)?;
                let mut args = Vec::new();
                if !self.eat(&Token::RParen) {
                    loop {
                        if args.len() >= MAX_NESTING {
                            return Err("XPath argument limit exceeded".into());
                        }
                        args.push(self.nested(Self::expr)?);
                        if !self.eat(&Token::Comma) {
                            break;
                        }
                    }
                    self.expect(Token::RParen)?;
                }
                super::functions::validate(&name, &args)?;
                Ok(Expr::Call(name, args))
            }
            _ => Err("expected XPath expression".into()),
        }
    }
}

fn descendant_or_self() -> Step {
    Step {
        axis: Axis::DescendantOrSelf,
        test: Test::Node,
        predicates: Vec::new(),
    }
}

fn check_depth(expr: &Expr) -> Result<(), String> {
    let mut pending = vec![(expr, 0)];
    while let Some((expr, depth)) = pending.pop() {
        if depth > MAX_NESTING {
            return Err("XPath expression limit exceeded".into());
        }
        let depth = depth + 1;
        match expr {
            Expr::Neg(child) => pending.push((child, depth)),
            Expr::Binary(_, left, right) => {
                pending.push((left, depth));
                pending.push((right, depth));
            }
            Expr::Logic(_, children) | Expr::Call(_, children) => {
                pending.extend(children.iter().map(|child| (child, depth)));
            }
            Expr::Filter(base, predicates) => {
                pending.push((base, depth));
                pending.extend(predicates.iter().map(|child| (child, depth)));
            }
            Expr::Path { base, steps, .. } => {
                if let Some(base) = base {
                    pending.push((base, depth));
                }
                pending.extend(
                    steps
                        .iter()
                        .flat_map(|step| step.predicates.iter().map(|child| (child, depth))),
                );
            }
            Expr::Number(_) | Expr::String(_) => {}
        }
    }
    Ok(())
}
