mod functions;
mod nodes;
mod parse;

use std::collections::HashSet;

use crate::{xml_query::XmlQueryError, xml_tree::CdataNodes};
use functions::parse_number;
use nodes::Navigator;
pub(crate) use nodes::{Namespace, Node};
use parse::{Axis, Expr, Op, Step};

#[derive(Clone, Copy)]
struct Focus<'d> {
    node: Node<'d>,
    position: usize,
    size: usize,
}

enum Value<'d> {
    Nodes(Vec<Node<'d>>),
    Text(Vec<u16>),
    Number(f64),
    Bool(bool),
}

impl<'d> Value<'d> {
    fn into_nodes(self) -> Result<Vec<Node<'d>>, String> {
        match self {
            Self::Nodes(nodes) => Ok(nodes),
            _ => Err("expected a node set".into()),
        }
    }
}

pub(crate) struct XPath(Expr);

impl XPath {
    pub(crate) fn parse(path: &str) -> Result<Self, String> {
        parse::parse(path).map(Self)
    }

    pub(crate) fn select<'d>(
        &self,
        metadata: &CdataNodes<'d>,
        node: Node<'d>,
    ) -> Result<Vec<Node<'d>>, XmlQueryError> {
        let focus = Focus {
            node,
            position: 1,
            size: 1,
        };
        let mut nav = Navigator::new(metadata);
        match nav.eval(&self.0, focus).map_err(XmlQueryError::Path)? {
            Value::Nodes(nodes) => Ok(nodes),
            _ => Err(XmlQueryError::NotNodeSet),
        }
    }
}

impl<'d> Navigator<'_, 'd> {
    fn eval(&mut self, expr: &Expr, focus: Focus<'d>) -> Result<Value<'d>, String> {
        Ok(match expr {
            Expr::Number(n) => Value::Number(*n),
            Expr::String(s) => Value::Text(s.encode_utf16().collect()),
            Expr::Call(name, args) => {
                let values = args
                    .iter()
                    .map(|arg| self.eval(arg, focus))
                    .collect::<Result<_, _>>()?;
                functions::call(name, values, focus)?
            }
            Expr::Neg(expr) => Value::Number(-self.eval(expr, focus)?.number()),
            Expr::Logic(or, terms) => {
                for term in terms {
                    if self.eval(term, focus)?.boolean() == *or {
                        return Ok(Value::Bool(*or));
                    }
                }
                Value::Bool(!or)
            }
            Expr::Binary(op, lhs, rhs) => {
                let left = self.eval(lhs, focus)?;
                let right = self.eval(rhs, focus)?;
                match op {
                    Op::Union => {
                        let mut nodes = left.into_nodes()?;
                        nodes.extend(right.into_nodes()?);
                        self.sort(&mut nodes);
                        Value::Nodes(nodes)
                    }
                    Op::Add => Value::Number(left.number() + right.number()),
                    Op::Sub => Value::Number(left.number() - right.number()),
                    Op::Mul => Value::Number(left.number() * right.number()),
                    Op::Div => Value::Number(left.number() / right.number()),
                    Op::Mod => Value::Number(left.number() % right.number()),
                    Op::Eq | Op::Ne => Value::Bool(equality(&left, &right, *op == Op::Ne)),
                    Op::Lt | Op::Le => Value::Bool(ordered(&left, &right, *op == Op::Le)),
                    Op::Gt | Op::Ge => Value::Bool(ordered(&right, &left, *op == Op::Ge)),
                }
            }
            Expr::Filter(base, predicates) => {
                let nodes = self.eval(base, focus)?.into_nodes()?;
                Value::Nodes(self.filter(nodes, predicates)?)
            }
            Expr::Path {
                base,
                absolute,
                steps,
            } => {
                let mut nodes = match base {
                    Some(base) => self.eval(base, focus)?.into_nodes()?,
                    None if *absolute => vec![focus.node.root()],
                    None => vec![focus.node],
                };
                for step in steps {
                    if nodes.is_empty() {
                        break;
                    }
                    nodes = self.step(nodes, step)?;
                }
                Value::Nodes(nodes)
            }
        })
    }

    #[allow(clippy::mutable_key_type, reason = "DOM nodes use pointer identity")]
    fn step(&mut self, input: Vec<Node<'d>>, step: &Step) -> Result<Vec<Node<'d>>, String> {
        // Axis predicates use proximity order for each input, filters use document order.
        let reverse = matches!(
            step.axis,
            Axis::Ancestor | Axis::AncestorOrSelf | Axis::Preceding | Axis::PrecedingSibling
        );
        let mut result = Vec::new();
        let overlaps = input.len() > 1
            && !matches!(
                step.axis,
                Axis::SelfNode | Axis::Child | Axis::Attribute | Axis::Namespace
            );
        let mut seen = HashSet::new();
        let mut groups = 0;
        for node in input {
            let matches = self.axis(node, step.axis, &step.test);
            let mut group = self.filter(matches, &step.predicates)?;
            if overlaps {
                group.retain(|node| seen.insert(*node));
            }
            if group.is_empty() {
                continue;
            }
            if reverse {
                group.reverse();
            }
            if groups == 0 {
                result = group;
            } else {
                result.extend(group);
            }
            groups += 1;
        }
        if groups > 1
            && !matches!(
                step.axis,
                Axis::SelfNode | Axis::Attribute | Axis::Namespace
            )
        {
            self.sort(&mut result);
        }
        Ok(result)
    }

    fn filter(
        &mut self,
        mut nodes: Vec<Node<'d>>,
        predicates: &[Expr],
    ) -> Result<Vec<Node<'d>>, String> {
        for predicate in predicates {
            let size = nodes.len();
            let mut kept = 0;
            for index in 0..size {
                let node = nodes[index];
                let position = index + 1;
                let result = self.eval(
                    predicate,
                    Focus {
                        node,
                        position,
                        size,
                    },
                )?;
                let keep = match result {
                    Value::Number(n) => n == position as f64,
                    value => value.boolean(),
                };
                if keep {
                    nodes[kept] = node;
                    kept += 1;
                }
            }
            nodes.truncate(kept);
        }
        Ok(nodes)
    }
}

fn equality(left: &Value<'_>, right: &Value<'_>, unequal: bool) -> bool {
    use Value::*;
    match (left, right) {
        (Bool(_), _) | (_, Bool(_)) => (left.boolean() == right.boolean()) != unequal,
        (Nodes(a), Nodes(b)) => {
            if a.is_empty() || b.is_empty() {
                return false;
            }
            // Both '=' and '!=' are existential, so both may hold for the same pair of sets.
            if unequal {
                let first = a[0].string_value();
                return a[1..]
                    .iter()
                    .chain(b)
                    .any(|node| node.string_value() != first);
            }
            let (small, large) = if a.len() <= b.len() { (a, b) } else { (b, a) };
            let values: HashSet<_> = small.iter().map(|node| node.string_value()).collect();
            large
                .iter()
                .any(|node| values.contains(&node.string_value()))
        }
        (Nodes(nodes), Number(n)) | (Number(n), Nodes(nodes)) => nodes
            .iter()
            .any(|node| (parse_number(&node.string_value()) == *n) != unequal),
        (Nodes(nodes), Text(text)) | (Text(text), Nodes(nodes)) => nodes
            .iter()
            .any(|node| node.string_value().encode_utf16().eq(text.iter().copied()) != unequal),
        (Number(_), _) | (_, Number(_)) => (left.number() == right.number()) != unequal,
        (Text(a), Text(b)) => (a == b) != unequal,
    }
}

fn ordered(left: &Value<'_>, right: &Value<'_>, inclusive: bool) -> bool {
    fn extreme(value: &Value<'_>, other: &Value<'_>, choose: fn(f64, f64) -> f64) -> f64 {
        match value {
            Value::Nodes(_) if matches!(other, Value::Bool(_)) => u8::from(value.boolean()) as f64,
            Value::Nodes(nodes) => nodes
                .iter()
                .map(|node| parse_number(&node.string_value()))
                .fold(f64::NAN, choose),
            _ => value.number(),
        }
    }
    let low = extreme(left, right, f64::min);
    let high = extreme(right, left, f64::max);
    if inclusive { low <= high } else { low < high }
}
