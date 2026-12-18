#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Token {
    Int(i64),
    InvalidNumber(String),
    InvalidString(String),
    InvalidIdentifier,
    String(String),
    FormString(String),
    UnresolvedRename(String),
    Ident(String),
    Operator(String),
    LeftParen,
    RightParen,
    Colon,
    Comma,
    Question,
    Hash,
    End,
}

#[derive(Clone)]
pub(super) struct Lexer<'a> {
    pub(super) text: &'a str,
    pos: usize,
    allow_full_space: bool,
}

impl<'a> Lexer<'a> {
    pub(super) fn new(text: &'a str, allow_full_space: bool) -> Self {
        Self {
            text,
            pos: 0,
            allow_full_space,
        }
    }

    pub(super) fn next(&mut self) -> Token {
        while let Some(ch) = self.rest().chars().next() {
            if expression_separator(ch, self.allow_full_space) {
                self.pos += ch.len_utf8();
            } else {
                break;
            }
        }
        let rest = self.rest();
        let Some(ch) = rest.chars().next() else {
            return Token::End;
        };
        if let Some(value) = rest.strip_prefix("[[")
            && let Some(end) = value.find("]]")
        {
            let end = end + 2;
            let value = rest[..end + 2].to_owned();
            self.pos += end + 2;
            return Token::UnresolvedRename(value);
        }
        if rest.starts_with("\\@")
            && let Some(end) = crate::form::form_ternary_end(self.text, self.pos)
        {
            let value = self.text[self.pos..end].to_owned();
            self.pos = end;
            return Token::FormString(value);
        }
        if ch.is_ascii_digit() {
            let (len, parsed) = scan_integer(rest);
            let raw = &rest[..len];
            self.pos += len;
            return parsed.map_or_else(|_| Token::InvalidNumber(raw.to_owned()), Token::Int);
        }
        let form_string = rest.starts_with("@\"") || rest.starts_with("@'");
        if form_string || matches!(ch, '"' | '\'') {
            if form_string {
                self.pos += 1;
            }
            let ch = self.rest().chars().next().expect("form delimiter");
            self.pos += ch.len_utf8();
            let mut out = String::new();
            if form_string {
                let mut closed = false;
                while let Some(value) = self.rest().chars().next() {
                    if value == ch {
                        self.pos += value.len_utf8();
                        closed = true;
                        break;
                    }
                    if matches!(value, '%' | '{') {
                        let close = if value == '%' { '%' } else { '}' };
                        let start = self.pos;
                        self.pos += value.len_utf8();
                        if let Some(end) =
                            crate::form::form_expression_end(self.text, self.pos, close)
                        {
                            self.pos = end + close.len_utf8();
                            out.push_str(&self.text[start..self.pos]);
                            continue;
                        }
                        out.push(value);
                        continue;
                    }
                    if value == '\\' {
                        let start = self.pos;
                        self.pos += value.len_utf8();
                        let Some(escaped) = self.rest().chars().next() else {
                            break;
                        };
                        if escaped == '@'
                            && let Some(end) = crate::form::form_ternary_end(self.text, start)
                        {
                            self.pos = end;
                            out.push_str(&self.text[start..self.pos]);
                            continue;
                        }
                        self.pos += escaped.len_utf8();
                        out.push_str(&self.text[start..self.pos]);
                        continue;
                    }
                    self.pos += value.len_utf8();
                    out.push(value);
                }
                if !closed {
                    return Token::InvalidString("unterminated string literal".into());
                }
                return Token::FormString(out);
            }
            let mut raw = String::new();
            let mut closed = false;
            while let Some(value) = self.rest().chars().next() {
                if value == ch {
                    self.pos += value.len_utf8();
                    closed = true;
                    break;
                }
                if value == '\\' {
                    raw.push(value);
                    self.pos += value.len_utf8();
                    if let Some(escaped) = self.rest().chars().next() {
                        raw.push(escaped);
                        self.pos += escaped.len_utf8();
                    }
                    continue;
                }
                self.pos += value.len_utf8();
                raw.push(value);
            }
            if !closed {
                return Token::InvalidString("unterminated string literal".into());
            }
            return Token::String(decode_string_literal(&raw));
        }
        if matches!(ch, '(' | '{') {
            self.pos += 1;
            return Token::LeftParen;
        }
        if matches!(ch, ')' | '}') {
            self.pos += 1;
            return Token::RightParen;
        }
        if ch == ':' {
            self.pos += 1;
            return Token::Colon;
        }
        if ch == ',' {
            self.pos += 1;
            return Token::Comma;
        }
        if ch == '?' {
            self.pos += 1;
            return Token::Question;
        }
        if ch == '#' {
            self.pos += 1;
            return Token::Hash;
        }
        const OPS: [&str; 25] = [
            "++", "--", "&&", "||", "^^", "!&", "!|", "==", "!=", "<=", ">=", "<<", ">>", "+", "-",
            "*", "/", "%", "<", ">", "!", "&", "|", "^", "~",
        ];
        if let Some(op) = OPS.into_iter().find(|op| rest.starts_with(op)) {
            self.pos += op.len();
            return Token::Operator(op.to_owned());
        }
        let allow_full_space = self.allow_full_space;
        let len = rest
            .char_indices()
            .take_while(|(_, value)| !identifier_separator(*value, allow_full_space))
            .map(|(index, value)| index + value.len_utf8())
            .last()
            .unwrap_or(ch.len_utf8());
        let valid = !rest[..len].chars().any(char::is_control);
        let ident = valid.then(|| rest[..len].to_owned());
        self.pos += len;
        ident.map_or(Token::InvalidIdentifier, Token::Ident)
    }

    fn rest(&self) -> &'a str {
        &self.text[self.pos..]
    }
}

pub(crate) fn lexically_valid_fragment(text: &str, allow_full_space: bool) -> bool {
    crate::form::with_form_scan_budget(text, || lexical_fragment(text, allow_full_space, 0))
        .unwrap_or(false)
}

fn lexical_fragment(text: &str, allow_full_space: bool, depth: usize) -> bool {
    if depth >= 256 {
        return false;
    }
    let mut lexer = Lexer::new(text, allow_full_space);
    let mut parentheses = 0_i64;
    let mut brackets = 0_i64;
    loop {
        let rest = lexer.rest();
        let Some(ch) = rest.chars().next() else {
            return parentheses == 0 && brackets == 0;
        };
        if expression_separator(ch, allow_full_space) {
            lexer.pos += ch.len_utf8();
            continue;
        }
        if ch == '　' && !allow_full_space {
            return false;
        }
        match ch {
            '(' => {
                parentheses += 1;
                lexer.pos += 1;
            }
            ')' => {
                parentheses -= 1;
                lexer.pos += 1;
            }
            '[' if rest.starts_with("[[") => return false,
            '[' => {
                brackets += 1;
                lexer.pos += 1;
            }
            ']' => {
                brackets -= 1;
                lexer.pos += 1;
            }
            '\'' | '$' | '{' | '}' => return false,
            '\\' if !rest.starts_with("\\@") => return false,
            '"' | '\\' | '@' if ch != '@' || rest.starts_with("@\"") => match lexer.next() {
                Token::String(_) => {}
                Token::FormString(value)
                    if valid_form_delimiters(&value, allow_full_space, depth + 1) => {}
                _ => return false,
            },
            '0'..='9' => {
                if !matches!(lexer.next(), Token::Int(_)) {
                    return false;
                }
            }
            ';' => return parentheses == 0 && brackets == 0,
            '@' | '.' => lexer.pos += ch.len_utf8(),
            _ if identifier_separator(ch, allow_full_space) => lexer.pos += ch.len_utf8(),
            _ => {
                if ch.is_control() {
                    return false;
                }
                lexer.pos += ch.len_utf8();
                while let Some(next) = lexer.rest().chars().next() {
                    if identifier_separator(next, allow_full_space)
                        || next == '　'
                        || matches!(
                            next,
                            '[' | ']' | '{' | '}' | '$' | '\\' | '\'' | '"' | '@' | '.' | ';'
                        )
                    {
                        break;
                    }
                    if next.is_control() {
                        return false;
                    }
                    lexer.pos += next.len_utf8();
                }
            }
        }
    }
}

fn valid_form_delimiters(text: &str, allow_full_space: bool, depth: usize) -> bool {
    let mut cursor = 0;
    while cursor < text.len() {
        let rest = &text[cursor..];
        let value = rest.chars().next().expect("form character");
        cursor += value.len_utf8();
        if value == '\\' {
            if let Some(escaped) = text[cursor..].chars().next() {
                cursor += escaped.len_utf8();
            }
        } else if matches!(value, '%' | '{') {
            let close = if value == '%' { '%' } else { '}' };
            let Some(end) = crate::form::form_expression_end(text, cursor, close) else {
                return false;
            };
            if !lexical_fragment(&text[cursor..end], allow_full_space, depth + 1) {
                return false;
            }
            cursor = end + close.len_utf8();
        }
    }
    true
}

#[inline]
fn identifier_separator(value: char, allow_full_space: bool) -> bool {
    expression_separator(value, allow_full_space)
        || matches!(
            value,
            '(' | ')'
                | '+'
                | '-'
                | '*'
                | '/'
                | '%'
                | '<'
                | '>'
                | '='
                | '!'
                | '&'
                | '|'
                | '^'
                | '~'
                | ':'
                | ','
                | '?'
                | '#'
        )
}

fn expression_whitespace(value: char, allow_full_space: bool) -> bool {
    matches!(value, ' ' | '\t') || (allow_full_space && value == '　')
}

fn expression_separator(value: char, allow_full_space: bool) -> bool {
    expression_whitespace(value, allow_full_space) || matches!(value, '\r' | '\n')
}

fn decode_string_literal(raw: &str) -> String {
    let mut output = String::with_capacity(raw.len());
    let mut chars = raw.chars();
    while let Some(value) = chars.next() {
        if value != '\\' {
            output.push(value);
            continue;
        }
        let Some(escaped) = chars.next() else {
            break;
        };
        output.push(match escaped {
            'n' => '\n',
            't' => '\t',
            's' => ' ',
            'S' => '　',
            other => other,
        });
    }
    output
}
fn scan_integer(text: &str) -> (usize, Result<i64, ()>) {
    let (radix, prefix) = if text.starts_with("0x") || text.starts_with("0X") {
        (16, 2)
    } else if text.starts_with("0b") || text.starts_with("0B") {
        (2, 2)
    } else {
        (10, 0)
    };
    let bytes = text.as_bytes();
    let mut end = prefix;
    if radix != 10 && bytes.get(end) == Some(&b'+') {
        end += 1;
    }
    let digits_start = end;
    while let Some(byte) = bytes.get(end) {
        let valid = if radix == 16 {
            byte.is_ascii_hexdigit()
        } else {
            byte.is_ascii_digit()
        };
        if !valid {
            break;
        }
        end += 1;
    }
    let digits = &text[digits_start..end];
    if digits.is_empty() || (radix == 2 && digits.bytes().any(|byte| !matches!(byte, b'0' | b'1')))
    {
        return (end.max(prefix), Err(()));
    }
    let significand = if radix == 10 {
        i64::from_str_radix(digits, radix).map_err(|_| ())
    } else {
        u64::from_str_radix(digits, radix)
            .map(|value| value as i64)
            .map_err(|_| ())
    };
    let Some(marker) = bytes
        .get(end)
        .copied()
        .filter(|byte| matches!(byte, b'p' | b'P' | b'e' | b'E'))
    else {
        return (end, significand);
    };
    let exponent_start = end + 1;
    let mut exponent_end = exponent_start;
    if matches!(bytes.get(exponent_end), Some(b'+' | b'-')) {
        exponent_end += 1;
    }
    let digits_start = exponent_end;
    while let Some(byte) = bytes.get(exponent_end).copied() {
        let valid = match radix {
            2 => byte.is_ascii_digit(),
            10 => byte.is_ascii_digit(),
            16 => byte.is_ascii_hexdigit(),
            _ => unreachable!(),
        };
        if !valid {
            break;
        }
        exponent_end += 1;
    }
    if digits_start == exponent_end {
        return (exponent_end, Err(()));
    }
    if radix == 2
        && text[digits_start..exponent_end]
            .bytes()
            .any(|byte| byte != b'0' && byte != b'1')
    {
        return (exponent_end, Err(()));
    }
    let exponent_digits = &text[digits_start..exponent_end];
    let exponent = i64::from_str_radix(exponent_digits, radix)
        .ok()
        .and_then(|value| {
            let value = if bytes.get(exponent_start) == Some(&b'-') {
                -value
            } else {
                value
            };
            i32::try_from(value).ok()
        })
        .ok_or(());
    let value = significand.and_then(|significand| {
        exponent.and_then(|exponent| {
            if significand == 0 {
                return Ok(0);
            }
            if exponent == 0 {
                return Ok(significand);
            }
            let base = if matches!(marker, b'p' | b'P') {
                2_i64
            } else {
                10_i64
            };
            let value = (significand as f64) * (base as f64).powi(exponent);
            if !value.is_finite() || value < i64::MIN as f64 || value > i64::MAX as f64 {
                return Err(());
            }
            if value == i64::MAX as f64 {
                Ok(i64::MIN)
            } else {
                Ok(value as i64)
            }
        })
    });
    (exponent_end, value)
}

#[cfg(test)]
mod tests {
    #[test]
    fn bounds_nested_form_scans_in_fragments() {
        let malformed = format!("({})", "@\"{@'{".repeat(500));
        assert!(!super::lexically_valid_fragment(&malformed, false));
        assert!(super::lexically_valid_fragment("A + 1", false));
    }
}
