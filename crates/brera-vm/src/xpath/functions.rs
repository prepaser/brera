use super::{Focus, Node, Value, parse::Expr};
use crate::{data_table::format_double, text::find_utf16, xml_query::XML_NAMESPACE};

pub(super) fn validate(name: &str, args: &[Expr]) -> Result<(), String> {
    let arity = args.len();
    let valid = match name {
        "last" | "position" | "true" | "false" => arity == 0,
        "count" | "id" | "boolean" | "not" | "lang" | "sum" | "floor" | "ceiling" | "round" => {
            arity == 1
        }
        "local-name" | "namespace-uri" | "name" | "string" | "string-length"
        | "normalize-space" | "number" => arity <= 1,
        "starts-with" | "contains" | "substring-before" | "substring-after" => arity == 2,
        "substring" => (2..=3).contains(&arity),
        "translate" => arity == 3,
        "concat" => arity >= 2,
        _ => return Err(format!("unknown XPath function {name}")),
    };
    if !valid {
        return Err(format!("invalid argument count for {name}"));
    }
    if matches!(
        name,
        "count" | "sum" | "name" | "local-name" | "namespace-uri"
    ) && let Some(arg) = args.first()
    {
        arg.require_nodes()?;
    }
    Ok(())
}

impl Value<'_> {
    pub(super) fn boolean(&self) -> bool {
        match self {
            Self::Nodes(nodes) => !nodes.is_empty(),
            Self::Text(text) => !text.is_empty(),
            Self::Number(number) => *number != 0.0 && !number.is_nan(),
            Self::Bool(value) => *value,
        }
    }

    pub(super) fn number(&self) -> f64 {
        match self {
            Self::Number(number) => *number,
            Self::Bool(value) => u8::from(*value) as f64,
            Self::Text(text) => {
                String::from_utf16(text).map_or(f64::NAN, |text| parse_number(&text))
            }
            Self::Nodes(nodes) => nodes
                .first()
                .map_or(f64::NAN, |node| parse_number(&node.string_value())),
        }
    }

    pub(super) fn text(&self) -> Vec<u16> {
        match self {
            Self::Text(text) => text.clone(),
            Self::Nodes(nodes) => nodes.first().map_or_else(Vec::new, |node| {
                node.string_value().encode_utf16().collect()
            }),
            Self::Bool(value) => if *value { "true" } else { "false" }
                .encode_utf16()
                .collect(),
            Self::Number(value) => format_double(*value).encode_utf16().collect(),
        }
    }
}

pub(super) fn parse_number(s: &str) -> f64 {
    let s = s.trim_matches([' ', '\t', '\n', '\r']);
    let special = s.trim();
    if special.eq_ignore_ascii_case("Infinity") {
        return f64::INFINITY;
    }
    if special.eq_ignore_ascii_case("-Infinity") {
        return f64::NEG_INFINITY;
    }
    let digits = s.strip_prefix('-').unwrap_or(s);
    if digits.is_empty()
        || !digits.bytes().any(|b| b.is_ascii_digit())
        || digits.bytes().filter(|b| *b == b'.').count() > 1
        || !digits.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return f64::NAN;
    }
    s.parse().unwrap_or(f64::NAN)
}

fn xpath_round(value: f64) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let floor = value.floor();
    if value - floor < 0.5 {
        return floor;
    }
    if floor == -1.0 { -0.0 } else { floor + 1.0 }
}

fn nodes<'a, 'd>(value: &'a Value<'d>) -> Result<&'a [Node<'d>], String> {
    match value {
        Value::Nodes(nodes) => Ok(nodes),
        _ => Err("expected node-set".into()),
    }
}

pub(super) fn call<'d>(
    name: &str,
    args: Vec<Value<'d>>,
    focus: Focus<'d>,
) -> Result<Value<'d>, String> {
    let arg_text = |i: usize| {
        args.get(i).map_or_else(
            || focus.node.string_value().encode_utf16().collect(),
            Value::text,
        )
    };
    let focus_node = || -> Result<Option<Node<'d>>, String> {
        if let Some(value) = args.first() {
            Ok(nodes(value)?.first().copied())
        } else {
            Ok(Some(focus.node))
        }
    };
    let result = match name {
        "last" => Value::Number(focus.size as f64),
        "position" => Value::Number(focus.position as f64),
        "count" => Value::Number(nodes(&args[0])?.len() as f64),
        // XML documents cannot declare ID attributes because Brera rejects DTDs.
        "id" => Value::Nodes(Vec::new()),
        "name" | "local-name" | "namespace-uri" => {
            let name = match focus_node()? {
                Some(node) if name == "name" => node.lexical_name(),
                Some(node) if name == "local-name" => node.local_name().to_owned(),
                Some(node) => node.namespace_uri().to_owned(),
                None => String::new(),
            };
            Value::Text(name.encode_utf16().collect())
        }
        "string" => Value::Text(arg_text(0)),
        "concat" => Value::Text(args.iter().flat_map(Value::text).collect()),
        "starts-with" => Value::Bool(arg_text(0).starts_with(&arg_text(1))),
        "contains" => Value::Bool(find_utf16(&arg_text(0), &arg_text(1)).is_some()),
        "substring-before" | "substring-after" => {
            let source = arg_text(0);
            let pattern = arg_text(1);
            let found = find_utf16(&source, &pattern);
            let result = found.map_or(&[][..], |index| {
                if name == "substring-before" {
                    &source[..index]
                } else {
                    &source[index + pattern.len()..]
                }
            });
            Value::Text(result.to_vec())
        }
        "substring" => {
            let text = arg_text(0);
            let start = xpath_round(args[1].number());
            let end = args
                .get(2)
                .map_or(f64::INFINITY, |value| start + xpath_round(value.number()));
            Value::Text(
                text.into_iter()
                    .enumerate()
                    .filter_map(|(i, c)| {
                        let pos = (i + 1) as f64;
                        (pos >= start && pos < end).then_some(c)
                    })
                    .collect(),
            )
        }
        "string-length" => Value::Number(arg_text(0).len() as f64),
        "normalize-space" => {
            let mut result = Vec::new();
            let mut space = false;
            for c in arg_text(0) {
                if matches!(c, 0x20 | 0x09 | 0x0a | 0x0d) {
                    space = !result.is_empty();
                } else {
                    if space {
                        result.push(0x20);
                        space = false;
                    }
                    result.push(c);
                }
            }
            Value::Text(result)
        }
        "translate" => {
            let text = arg_text(0);
            let from = arg_text(1);
            let to = arg_text(2);
            let mut map = std::collections::HashMap::with_capacity(from.len());
            for (i, c) in from.iter().copied().enumerate() {
                map.entry(c).or_insert_with(|| to.get(i).copied());
            }
            Value::Text(
                text.into_iter()
                    .filter_map(|c| map.get(&c).copied().unwrap_or(Some(c)))
                    .collect(),
            )
        }
        "boolean" => Value::Bool(args[0].boolean()),
        "not" => Value::Bool(!args[0].boolean()),
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        "lang" => {
            let wanted = String::from_utf16_lossy(&arg_text(0)).to_ascii_lowercase();
            let mut current = Some(focus.node);
            let mut result = false;
            while let Some(node) = current {
                if let Node::Element(element) = node
                    && let Some(lang) = element.attribute_value((XML_NAMESPACE, "lang"))
                {
                    let lang = lang.to_ascii_lowercase();
                    result = lang == wanted
                        || lang
                            .strip_prefix(&wanted)
                            .is_some_and(|suffix| suffix.starts_with('-'));
                    break;
                }
                current = node.parent();
            }
            Value::Bool(result)
        }
        "number" => Value::Number(
            args.first()
                .map_or_else(|| parse_number(&focus.node.string_value()), Value::number),
        ),
        "sum" => Value::Number(
            nodes(&args[0])?
                .iter()
                .map(|node| parse_number(&node.string_value()))
                .sum(),
        ),
        "floor" => Value::Number(args[0].number().floor()),
        "ceiling" => Value::Number(args[0].number().ceil()),
        "round" => Value::Number(xpath_round(args[0].number())),
        _ => unreachable!(),
    };
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::{parse_number, xpath_round};
    use crate::data_table::format_double;

    #[test]
    fn numeric_conversions_match_xpath() {
        for (text, expected) in [
            ("-.5", -0.5),
            (" 1. ", 1.0),
            ("inFinity", f64::INFINITY),
            ("-INFINITY", f64::NEG_INFINITY),
        ] {
            assert_eq!(parse_number(text), expected, "{text}");
        }
        for text in ["", "+1", "1e2", "0x10", " 1 2 ", "　1　"] {
            assert!(parse_number(text).is_nan(), "{text}");
        }
        assert_eq!(xpath_round(4503599627370497.0), 4503599627370497.0);
        assert_eq!(xpath_round(0.5_f64.next_down()), 0.0);
        assert!(xpath_round(-0.5).is_sign_negative());
        assert_eq!(xpath_round((-0.5_f64).next_down()), -1.0);
        assert_eq!(format_double(-0.0), "-0");
        assert_eq!(format_double(0.00001), "1E-05");
    }
}
