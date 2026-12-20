use crate::{
    BinaryOp, Diagnostic, ExprCode, ExprCompiler, ExprOp, Interner, NameMap, ResolvedIndexNames,
    Span,
};
use std::{cell::RefCell, collections::HashMap, ops::Range};

pub struct FormCompiler;

pub(crate) fn command_uses_form(command: &str) -> bool {
    crate::commands::print::standard(command)
        .is_some_and(|spec| matches!(spec.argument, crate::commands::print::PrintArgument::Form))
        || matches!(
            command,
            "DATAFORM" | "DRAWLINEFORM" | "THROW" | "REUSELASTLINE" | "PUTFORM" | "RETURNFORM"
        )
        || matches!(
            crate::commands::text_command::parse(command),
            Some(
                crate::TextCommand::Length { formed: true, .. } | crate::TextCommand::EncodeUnicode
            )
        )
        || matches!(
            crate::commands::media::parse(command),
            Some(crate::MediaCommand::Background(
                crate::BackgroundImageCommand::Set | crate::BackgroundImageCommand::Remove
            ))
        )
        || matches!(
            crate::commands::flow::parse(command, ""),
            Some(
                crate::commands::flow::FlowCommand::Call(crate::commands::flow::CallSpec {
                    dynamic: true,
                    ..
                }) | crate::commands::flow::FlowCommand::Goto(crate::commands::flow::GotoSpec {
                    dynamic: true,
                    ..
                }) | crate::commands::flow::FlowCommand::TryListItem
            )
        )
        || matches!(
            crate::commands::input::parse(command),
            Some(
                crate::commands::input::InputSpec::Input { string: true, .. }
                    | crate::commands::input::InputSpec::TimedInput { string: true, .. }
            )
        )
}

impl FormCompiler {
    pub fn compile(
        text: &str,
        vars: &mut Interner,
        strings: &mut Interner,
        span: Span,
    ) -> Result<ExprCode, Diagnostic> {
        Self::compile_resolved(text, vars, strings, None, span)
    }

    pub fn compile_resolved(
        text: &str,
        vars: &mut Interner,
        strings: &mut Interner,
        aliases: Option<&NameMap<String, crate::VariableId>>,
        span: Span,
    ) -> Result<ExprCode, Diagnostic> {
        Self::compile_linked(text, vars, strings, aliases, None, span)
    }

    pub fn compile_linked(
        text: &str,
        vars: &mut Interner,
        strings: &mut Interner,
        aliases: Option<&NameMap<String, crate::VariableId>>,
        functions: Option<&NameMap<String, u32>>,
        span: Span,
    ) -> Result<ExprCode, Diagnostic> {
        Self::compile_named(text, vars, strings, aliases, functions, None, span)
    }

    pub fn compile_named(
        text: &str,
        vars: &mut Interner,
        strings: &mut Interner,
        aliases: Option<&NameMap<String, crate::VariableId>>,
        functions: Option<&NameMap<String, u32>>,
        index_names: Option<&ResolvedIndexNames>,
        span: Span,
    ) -> Result<ExprCode, Diagnostic> {
        Self::compile_named_with_options(
            text,
            vars,
            strings,
            aliases,
            functions,
            index_names,
            None,
            crate::ExprBindingOptions::default(),
            span,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compile_named_with_options(
        text: &str,
        vars: &mut Interner,
        strings: &mut Interner,
        aliases: Option<&NameMap<String, crate::VariableId>>,
        functions: Option<&NameMap<String, u32>>,
        index_names: Option<&ResolvedIndexNames>,
        variable_layouts: Option<&dyn crate::expr::VariableLayouts>,
        binding: crate::ExprBindingOptions,
        span: Span,
    ) -> Result<ExprCode, Diagnostic> {
        Self::compile_named_with_form_options(
            text,
            vars,
            strings,
            aliases,
            functions,
            index_names,
            variable_layouts,
            binding,
            true,
            span,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn compile_named_with_form_options(
        text: &str,
        vars: &mut Interner,
        strings: &mut Interner,
        aliases: Option<&NameMap<String, crate::VariableId>>,
        functions: Option<&NameMap<String, u32>>,
        index_names: Option<&ResolvedIndexNames>,
        variable_layouts: Option<&dyn crate::expr::VariableLayouts>,
        binding: crate::ExprBindingOptions,
        expand_triple_symbols: bool,
        span: Span,
    ) -> Result<ExprCode, Diagnostic> {
        with_form_scan_budget(text, || {
            Self::compile_scoped(
                text,
                vars,
                strings,
                aliases,
                functions,
                index_names,
                variable_layouts,
                binding,
                expand_triple_symbols,
                span,
            )
        })
        .map_err(|_| form_scan_limit(span))?
    }

    #[allow(clippy::too_many_arguments)]
    fn compile_scoped(
        text: &str,
        vars: &mut Interner,
        strings: &mut Interner,
        aliases: Option<&NameMap<String, crate::VariableId>>,
        functions: Option<&NameMap<String, u32>>,
        index_names: Option<&ResolvedIndexNames>,
        variable_layouts: Option<&dyn crate::expr::VariableLayouts>,
        binding: crate::ExprBindingOptions,
        expand_triple_symbols: bool,
        span: Span,
    ) -> Result<ExprCode, Diagnostic> {
        let mut code = smallvec::smallvec![ExprOp::String(strings.intern(""))];
        let mut cursor = 0;
        let mut literal = 0;
        while cursor < text.len() {
            let rest = &text[cursor..];
            if rest.starts_with("\\@") {
                append_literal(
                    &text[literal..cursor],
                    strings,
                    &mut code,
                    binding.escaped_utf16,
                );
                let Some(ternary) = parse_form_ternary(text, cursor) else {
                    return Err(Diagnostic::error(
                        "E_FORM_TERNARY",
                        "form ternary is missing closing \\@",
                        span,
                    ));
                };
                append_ternary(
                    &ternary,
                    vars,
                    strings,
                    aliases,
                    functions,
                    index_names,
                    variable_layouts,
                    binding,
                    expand_triple_symbols,
                    span,
                    &mut code,
                )?;
                cursor = ternary.end;
                literal = cursor;
                continue;
            }
            if rest.starts_with('\\') {
                append_literal(
                    &text[literal..cursor],
                    strings,
                    &mut code,
                    binding.escaped_utf16,
                );
                let escaped_start = cursor + 1;
                let Some(escaped) = text[escaped_start..].chars().next() else {
                    return Err(Diagnostic::error(
                        "E_FORM_ESCAPE",
                        "form escape is missing a character",
                        span,
                    ));
                };
                if escaped == '\0' && binding.escaped_utf16 {
                    literal = escaped_start;
                    cursor = escaped_start + 1;
                    continue;
                }
                let value = match escaped {
                    's' => " ",
                    'S' => "　",
                    't' => "\t",
                    'n' => "\n",
                    _ => &text[escaped_start..escaped_start + escaped.len_utf8()],
                };
                append_literal(value, strings, &mut code, binding.escaped_utf16);
                cursor = escaped_start + escaped.len_utf8();
                literal = cursor;
                continue;
            }
            if expand_triple_symbols
                && let Some((marker, expression)) = [
                    ("***", "NAME:TARGET"),
                    ("+++", "CALLNAME:MASTER"),
                    ("===", "CALLNAME:PLAYER"),
                    ("///", "NAME:ASSI"),
                    ("$$$", "CALLNAME:TARGET"),
                ]
                .into_iter()
                .find(|(marker, _)| rest.starts_with(marker))
            {
                append_literal(
                    &text[literal..cursor],
                    strings,
                    &mut code,
                    binding.escaped_utf16,
                );
                code.extend(ExprCompiler::compile_named_with_options(
                    expression,
                    vars,
                    strings,
                    aliases,
                    functions,
                    index_names,
                    variable_layouts,
                    binding,
                    span,
                )?);
                code.push(ExprOp::Binary(BinaryOp::Add));
                cursor += marker.len();
                literal = cursor;
                continue;
            }
            let delimiter = rest.as_bytes()[0];
            if delimiter == b'%' || delimiter == b'{' {
                let close = if delimiter == b'%' { '%' } else { '}' };
                let body_start = cursor + 1;
                let Some(body_end) = find_form_end(text, body_start, close) else {
                    return Err(Diagnostic::error(
                        "E_FORM_UNCLOSED",
                        format!("unclosed {} form expression", delimiter as char),
                        span,
                    ));
                };
                if delimiter == b'%' && body_end == body_start {
                    append_literal(
                        &text[literal..cursor],
                        strings,
                        &mut code,
                        binding.escaped_utf16,
                    );
                    append_literal("%", strings, &mut code, binding.escaped_utf16);
                    cursor = body_end + close.len_utf8();
                    literal = cursor;
                    continue;
                }
                let expression =
                    trim_expression(&text[body_start..body_end], binding.allow_full_space);
                if expression.is_empty() {
                    return Err(Diagnostic::error(
                        "E_FORM_EMPTY",
                        "empty form expression",
                        span,
                    ));
                }
                append_literal(
                    &text[literal..cursor],
                    strings,
                    &mut code,
                    binding.escaped_utf16,
                );
                let fields = split_top_level(expression, binding.allow_full_space);
                let value = compile_percent_expression(
                    fields[0],
                    vars,
                    strings,
                    aliases,
                    functions,
                    index_names,
                    variable_layouts,
                    binding,
                    span,
                )?;
                if fields.len() == 1 || fields[1].is_empty() {
                    if delimiter == b'{' {
                        append_form_value(&mut code, value, true);
                    } else {
                        code.extend(value);
                        if binding.translations_enabled {
                            code.push(ExprOp::TranslateAll {
                                explicit_width: false,
                            });
                        }
                    }
                } else if fields.len() <= 3 {
                    let width = ExprCompiler::compile_named_with_options(
                        fields[1],
                        vars,
                        strings,
                        aliases,
                        functions,
                        index_names,
                        variable_layouts,
                        binding,
                        span,
                    )?;
                    let left = fields.get(2).is_some_and(|value| {
                        trim_expression(value, binding.allow_full_space)
                            .eq_ignore_ascii_case("LEFT")
                    });
                    code.push(ExprOp::Format(Box::new(crate::FormatExpr {
                        value,
                        width,
                        left,
                        translate_all: delimiter == b'%' && binding.translations_enabled,
                        numeric: delimiter == b'{',
                    })));
                } else {
                    return Err(Diagnostic::error(
                        "E_FORM_FORMAT",
                        "form expression accepts value, width, and optional LEFT",
                        span,
                    ));
                }
                code.push(ExprOp::Binary(BinaryOp::Add));
                cursor = body_end + close.len_utf8();
                literal = cursor;
                continue;
            }
            cursor += rest.chars().next().map_or(1, char::len_utf8);
        }
        append_literal(&text[literal..], strings, &mut code, binding.escaped_utf16);
        code.shrink_to_fit();
        Ok(code)
    }
}

#[allow(clippy::too_many_arguments)]
fn append_ternary(
    ternary: &ParsedFormTernary<'_>,
    vars: &mut Interner,
    strings: &mut Interner,
    aliases: Option<&NameMap<String, crate::VariableId>>,
    functions: Option<&NameMap<String, u32>>,
    index_names: Option<&ResolvedIndexNames>,
    variable_layouts: Option<&dyn crate::expr::VariableLayouts>,
    binding: crate::ExprBindingOptions,
    expand_triple_symbols: bool,
    span: Span,
    code: &mut ExprCode,
) -> Result<(), Diagnostic> {
    code.extend(compile_ternary_value(
        ternary,
        vars,
        strings,
        aliases,
        functions,
        index_names,
        variable_layouts,
        binding,
        expand_triple_symbols,
        span,
    )?);
    code.push(ExprOp::Binary(BinaryOp::Add));
    Ok(())
}

fn append_form_value(code: &mut ExprCode, value: ExprCode, numeric: bool) {
    code.push(ExprOp::Format(Box::new(crate::FormatExpr {
        value,
        width: smallvec::smallvec![ExprOp::Int(0)],
        left: false,
        translate_all: false,
        numeric,
    })));
}

#[allow(clippy::too_many_arguments)]
fn compile_ternary_value(
    ternary: &ParsedFormTernary<'_>,
    vars: &mut Interner,
    strings: &mut Interner,
    aliases: Option<&NameMap<String, crate::VariableId>>,
    functions: Option<&NameMap<String, u32>>,
    index_names: Option<&ResolvedIndexNames>,
    variable_layouts: Option<&dyn crate::expr::VariableLayouts>,
    binding: crate::ExprBindingOptions,
    expand_triple_symbols: bool,
    span: Span,
) -> Result<ExprCode, Diagnostic> {
    let mut code = ExprCompiler::compile_named_with_options(
        ternary.condition,
        vars,
        strings,
        aliases,
        functions,
        index_names,
        variable_layouts,
        binding,
        span,
    )?;
    let yes = FormCompiler::compile_named_with_form_options(
        ternary.yes,
        vars,
        strings,
        aliases,
        functions,
        index_names,
        variable_layouts,
        binding,
        expand_triple_symbols,
        span,
    )?;
    let no = FormCompiler::compile_named_with_form_options(
        ternary.no,
        vars,
        strings,
        aliases,
        functions,
        index_names,
        variable_layouts,
        binding,
        expand_triple_symbols,
        span,
    )?;
    code.push(ExprOp::Ternary(Box::new(crate::TernaryExpr { yes, no })));
    Ok(code)
}

#[allow(clippy::too_many_arguments)]
fn compile_percent_expression(
    expression: &str,
    vars: &mut Interner,
    strings: &mut Interner,
    aliases: Option<&NameMap<String, crate::VariableId>>,
    functions: Option<&NameMap<String, u32>>,
    index_names: Option<&ResolvedIndexNames>,
    variable_layouts: Option<&dyn crate::expr::VariableLayouts>,
    binding: crate::ExprBindingOptions,
    span: Span,
) -> Result<ExprCode, Diagnostic> {
    ExprCompiler::compile_named_with_options(
        expression,
        vars,
        strings,
        aliases,
        functions,
        index_names,
        variable_layouts,
        binding,
        span,
    )
}

struct ParsedFormTernary<'a> {
    condition: &'a str,
    yes: &'a str,
    no: &'a str,
    end: usize,
}

#[derive(Clone)]
pub(crate) struct FormTernaryRanges {
    pub(crate) condition: Range<usize>,
    pub(crate) yes: Range<usize>,
    pub(crate) no: Range<usize>,
    pub(crate) end: usize,
}

const MAX_FORM_TERNARY_DEPTH: usize = 128;
const MAX_FORM_CROSS_NESTING: usize = 256;
const MAX_FORM_SCAN_WORK: usize = 1_000_000;
const MAX_FORM_MACRO_SCAN_CREDIT: usize = 16 * 1024 * 1024;
const MIN_FLAT_FORM_TAIL: usize = 17;

#[derive(Clone, Copy)]
pub(crate) enum FormScanError {
    BudgetExhausted,
}

pub(crate) fn form_scan_limit(span: Span) -> Diagnostic {
    Diagnostic::error(
        "E_FORM_SCAN_LIMIT",
        "FORM scanning exceeds the nesting or work limit",
        span,
    )
}

thread_local! {
    static FORM_SCAN_BUDGET: RefCell<Option<FormScanBudget>> = const { RefCell::new(None) };
}

struct FormScanBudget {
    remaining: usize,
    macro_credit: usize,
    ternary_depth: usize,
}

pub(crate) fn with_form_scan_budget<T>(
    text: &str,
    f: impl FnOnce() -> T,
) -> Result<T, FormScanError> {
    let limit = MAX_FORM_SCAN_WORK.max(text.len());
    FORM_SCAN_BUDGET.with(|budget| {
        let active = budget.borrow().is_some();
        if !active {
            *budget.borrow_mut() = Some(FormScanBudget {
                remaining: limit,
                macro_credit: 0,
                ternary_depth: 0,
            });
        }
        let guard = FormScanBudgetGuard { active: !active };
        let result = f();
        let result = check_form_scan_budget().map(|()| result);
        drop(guard);
        result
    })
}

pub(crate) fn check_form_scan_budget() -> Result<(), FormScanError> {
    if FORM_SCAN_BUDGET.with(|budget| {
        budget
            .borrow()
            .as_ref()
            .is_some_and(|budget| budget.remaining == 0)
    }) {
        Err(FormScanError::BudgetExhausted)
    } else {
        Ok(())
    }
}

pub(crate) fn credit_form_macro_scan(bytes: usize) {
    FORM_SCAN_BUDGET.with(|budget| {
        if let Some(budget) = budget.borrow_mut().as_mut() {
            let credit = bytes
                .saturating_mul(2)
                .min(MAX_FORM_MACRO_SCAN_CREDIT - budget.macro_credit);
            budget.remaining = budget.remaining.saturating_add(credit);
            budget.macro_credit += credit;
        }
    });
}

struct FormScanBudgetGuard {
    active: bool,
}

impl Drop for FormScanBudgetGuard {
    fn drop(&mut self) {
        if self.active {
            FORM_SCAN_BUDGET.with(|budget| *budget.borrow_mut() = None);
        }
    }
}

pub(crate) fn spend_form_scan_work(work: usize) -> bool {
    FORM_SCAN_BUDGET.with(|budget| {
        let mut budget = budget.borrow_mut();
        let Some(budget) = budget.as_mut() else {
            return true;
        };
        let Some(value) = budget.remaining.checked_sub(work) else {
            budget.remaining = 0;
            return false;
        };
        budget.remaining = value;
        true
    })
}

pub(crate) fn form_ternary_end(text: &str, start: usize) -> Option<usize> {
    form_ternary_ranges(text, start).map(|ternary| ternary.end)
}

fn parse_form_ternary(text: &str, start: usize) -> Option<ParsedFormTernary<'_>> {
    let ranges = form_ternary_ranges(text, start)?;
    Some(ParsedFormTernary {
        condition: text[ranges.condition].trim(),
        yes: trim_form_branch(&text[ranges.yes]),
        no: trim_form_branch(&text[ranges.no]),
        end: ranges.end,
    })
}

fn trim_form_branch(text: &str) -> &str {
    let mut start = 0;
    let mut end = text.len();
    loop {
        let rest = &text[start..end];
        if let Some(value) = rest.chars().next()
            && matches!(value, ' ' | '\t')
        {
            start += value.len_utf8();
            continue;
        }
        if is_ascii_space_escape_start(rest) {
            start += 2;
            continue;
        }
        break;
    }
    loop {
        let rest = &text[start..end];
        if let Some(escape_start) = ascii_space_escape_end(rest) {
            end = start + escape_start;
            continue;
        }
        if let Some(value) = rest.chars().next_back()
            && matches!(value, ' ' | '\t')
        {
            end -= value.len_utf8();
            continue;
        }
        break;
    }
    &text[start..end]
}

fn is_ascii_space_escape_start(text: &str) -> bool {
    let Some(rest) = text.strip_prefix('\\') else {
        return false;
    };
    !rest.starts_with('\\')
        && rest
            .chars()
            .next()
            .is_some_and(|value| matches!(value, ' ' | '\t' | 's' | 't'))
}

fn ascii_space_escape_end(text: &str) -> Option<usize> {
    let mut chars = text.char_indices().rev();
    let (_, value) = chars.next()?;
    if !matches!(value, ' ' | '\t' | 's' | 't') {
        return None;
    }
    let (escape_start, value) = chars.next()?;
    if value != '\\' {
        return None;
    }
    let escaped_backslashes = text[..escape_start]
        .chars()
        .rev()
        .take_while(|value| *value == '\\')
        .count();
    escaped_backslashes
        .is_multiple_of(2)
        .then_some(escape_start)
}

pub(crate) fn form_ternary_ranges(text: &str, start: usize) -> Option<FormTernaryRanges> {
    with_form_scan_budget(text, || {
        match scan_form_ranges(text, start, 0, &mut FormScanMemo::default()) {
            Ok(ranges) => ranges,
            Err(_) => {
                FORM_SCAN_BUDGET.with(|budget| {
                    if let Some(budget) = budget.borrow_mut().as_mut() {
                        budget.remaining = 0;
                    }
                });
                None
            }
        }
    })
    .ok()
    .flatten()
}

struct FormTernaryDepth;

impl FormTernaryDepth {
    fn enter() -> Option<Self> {
        FORM_SCAN_BUDGET.with(|budget| {
            let mut budget = budget.borrow_mut();
            let budget = budget.as_mut()?;
            if budget.ternary_depth >= MAX_FORM_CROSS_NESTING {
                budget.remaining = 0;
                return None;
            }
            budget.ternary_depth += 1;
            Some(Self)
        })
    }
}

impl Drop for FormTernaryDepth {
    fn drop(&mut self) {
        FORM_SCAN_BUDGET.with(|budget| {
            if let Some(budget) = budget.borrow_mut().as_mut() {
                budget.ternary_depth -= 1;
            }
        });
    }
}

#[derive(Default)]
struct FormScanMemo {
    ranges: HashMap<(usize, usize), Option<FormTernaryRanges>>,
    branches: HashMap<(usize, bool, usize), Option<(usize, char)>>,
}

fn scan_form_ranges(
    text: &str,
    start: usize,
    depth: usize,
    memo: &mut FormScanMemo,
) -> Result<Option<FormTernaryRanges>, FormScanError> {
    let _depth = FormTernaryDepth::enter().ok_or(FormScanError::BudgetExhausted)?;
    let key = (start, depth);
    if let Some(result) = memo.ranges.get(&key) {
        if !spend_form_scan_work(1) {
            return Err(FormScanError::BudgetExhausted);
        }
        return Ok(result.clone());
    }
    let result = form_ranges_inner(text, start, depth, memo)?;
    memo.ranges.insert(key, result.clone());
    Ok(result)
}

fn find_ternary_branch_end(
    text: &str,
    start: usize,
    allow_hash: bool,
    depth: usize,
    memo: &mut FormScanMemo,
) -> Result<Option<(usize, char)>, FormScanError> {
    let key = (start, allow_hash, depth);
    if let Some(result) = memo.branches.get(&key) {
        if !spend_form_scan_work(1) {
            return Err(FormScanError::BudgetExhausted);
        }
        return Ok(*result);
    }
    let result = branch_end_inner(text, start, allow_hash, depth, memo)?;
    memo.branches.insert(key, result);
    Ok(result)
}

fn form_ranges_inner(
    text: &str,
    start: usize,
    depth: usize,
    memo: &mut FormScanMemo,
) -> Result<Option<FormTernaryRanges>, FormScanError> {
    if depth >= MAX_FORM_TERNARY_DEPTH || !spend_form_scan_work(1) {
        return Err(FormScanError::BudgetExhausted);
    }
    if !text
        .get(start..)
        .is_some_and(|value| value.starts_with("\\@"))
    {
        return Ok(None);
    }
    let condition_start = start + 2;
    let Some(question) = find_ternary_question(text, condition_start, depth, memo)? else {
        return Ok(None);
    };
    let yes_start = question + 1;
    let Some((yes_end, separator)) = find_ternary_branch_end(text, yes_start, true, depth, memo)?
    else {
        return Ok(None);
    };
    let (no_start, no_end, end) = if separator == '#' {
        let no_start = yes_end + 1;
        let Some((no_end, separator)) =
            find_ternary_branch_end(text, no_start, false, depth, memo)?
        else {
            return Ok(None);
        };
        if separator != '@' {
            return Ok(None);
        }
        (no_start, no_end, no_end + 2)
    } else {
        (yes_end, yes_end, yes_end + 2)
    };
    Ok(Some(FormTernaryRanges {
        condition: condition_start..question,
        yes: yes_start..yes_end,
        no: no_start..no_end,
        end,
    }))
}

fn find_ternary_question(
    text: &str,
    start: usize,
    depth: usize,
    memo: &mut FormScanMemo,
) -> Result<Option<usize>, FormScanError> {
    let mut bracket_depth = 0_u32;
    let mut quote = None;
    let mut escaped = false;
    let mut cursor = start;
    while cursor < text.len() {
        if !spend_form_scan_work(1) {
            return Err(FormScanError::BudgetExhausted);
        }
        let rest = &text[cursor..];
        if quote.is_none() && rest.starts_with("\\@") {
            let Some(nested) = scan_form_ranges(text, cursor, depth + 1, memo)? else {
                return Ok(None);
            };
            cursor = nested.end;
            continue;
        }
        let Some(value) = rest.chars().next() else {
            return Ok(None);
        };
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if value == '\\' {
                escaped = true;
            } else if value == delimiter {
                quote = None;
            }
        } else {
            match value {
                '"' | '\'' => quote = Some(value),
                '(' | '[' => bracket_depth += 1,
                ')' | ']' if bracket_depth == 0 => return Ok(None),
                ')' | ']' => bracket_depth -= 1,
                '?' if bracket_depth == 0 => return Ok(Some(cursor)),
                '#' | '\n' | '\r' if bracket_depth == 0 => return Ok(None),
                _ => {}
            }
        }
        cursor += value.len_utf8();
    }
    Ok(None)
}

fn branch_end_inner(
    text: &str,
    start: usize,
    allow_hash: bool,
    depth: usize,
    memo: &mut FormScanMemo,
) -> Result<Option<(usize, char)>, FormScanError> {
    let mut cursor = start;
    let mut fallback = None;
    while cursor < text.len() {
        if !spend_form_scan_work(1) {
            return Err(FormScanError::BudgetExhausted);
        }
        let rest = &text[cursor..];
        if let Some(after_marker) = rest.strip_prefix("\\@") {
            let after_marker = after_marker.trim_start();
            if adjacent_simple_form(after_marker)? {
                return Ok(Some((cursor, '@')));
            }
            if !after_marker.is_empty() && !after_marker.starts_with(['?', '#']) {
                match scan_form_ranges(text, cursor, depth + 1, memo)? {
                    Some(nested)
                        if starts_nested_form_expression(&text[nested.condition.clone()]) =>
                    {
                        fallback = Some((cursor, '@'));
                        cursor = nested.end;
                        continue;
                    }
                    Some(_) | None => {}
                }
            }
            return Ok(Some((cursor, '@')));
        }
        let Some(value) = rest.chars().next() else {
            return Ok(fallback);
        };
        if value == '\\' {
            cursor += value.len_utf8();
            if let Some(escaped) = text[cursor..].chars().next() {
                cursor += escaped.len_utf8();
            }
            continue;
        }
        if value == '#' && allow_hash {
            return Ok(Some((cursor, '#')));
        }
        if matches!(value, '%' | '{') {
            let close = if value == '%' { '%' } else { '}' };
            let body_start = cursor + value.len_utf8();
            if let Some(end) = find_form_end(text, body_start, close) {
                cursor = end + close.len_utf8();
                continue;
            }
        }
        if matches!(value, '\n' | '\r') {
            return Ok(fallback);
        }
        cursor += value.len_utf8();
    }
    Ok(fallback)
}

fn adjacent_simple_form(text: &str) -> Result<bool, FormScanError> {
    let Some(rest) = text.strip_prefix("\\@") else {
        return independent_form_tail(text);
    };
    let end = rest.find("\\@");
    if !spend_form_scan_work(end.map_or(rest.len(), |index| index + 2)) {
        return Err(FormScanError::BudgetExhausted);
    }
    let Some(end) = end else {
        return Ok(false);
    };
    if !simple_form_body(&rest[..end])? {
        return Ok(false);
    }
    let after = rest[end + 2..].trim_start();
    Ok(after.is_empty() || after.starts_with("\\@"))
}

fn independent_form_tail(mut text: &str) -> Result<bool, FormScanError> {
    // Long unambiguous tails avoid speculative nesting; short ambiguous forms keep their existing interpretation.
    let mut count = 0;
    loop {
        let start = text.find("\\@");
        if !spend_form_scan_work(start.map_or(text.len(), |index| index + 2)) {
            return Err(FormScanError::BudgetExhausted);
        }
        let Some(start) = start else {
            return Ok(count >= MIN_FLAT_FORM_TAIL && plain_form_separator(text));
        };
        if !plain_form_separator(&text[..start]) {
            return Ok(false);
        }
        let rest = &text[start + 2..];
        let end = rest.find("\\@");
        if !spend_form_scan_work(end.map_or(rest.len(), |index| index + 2)) {
            return Err(FormScanError::BudgetExhausted);
        }
        let Some(end) = end else {
            return Ok(false);
        };
        if !simple_form_body(&rest[..end])? {
            return Ok(false);
        }
        count += 1;
        text = &rest[end + 2..];
    }
}

fn plain_form_separator(text: &str) -> bool {
    text.chars()
        .all(|value| value.is_alphanumeric() || value == '_' || matches!(value, ' ' | '\t' | '　'))
}

fn simple_form_body(body: &str) -> Result<bool, FormScanError> {
    if !body.contains('?') {
        return Ok(false);
    }
    if !spend_form_scan_work(body.len()) {
        return Err(FormScanError::BudgetExhausted);
    }
    let mut condition = true;
    let mut close = None;
    let mut quote = None;
    let mut depth = 0_u32;
    for value in body.chars() {
        if matches!(value, '\\' | '\r' | '\n') {
            return Ok(false);
        }
        if condition || close.is_some() {
            if let Some(delimiter) = quote {
                if value == delimiter {
                    quote = None;
                }
                continue;
            }
            match value {
                '"' | '\'' => quote = Some(value),
                '(' | '[' => depth += 1,
                ')' | ']' if depth == 0 => return Ok(false),
                ')' | ']' => depth -= 1,
                '?' if condition && depth == 0 => condition = false,
                value if close == Some(value) && depth == 0 => close = None,
                '{' if close == Some('}') => return Ok(false),
                _ => {}
            }
        } else {
            match value {
                '%' => close = Some('%'),
                '{' => close = Some('}'),
                _ => {}
            }
        }
    }
    Ok(!condition && close.is_none() && quote.is_none() && depth == 0)
}

fn starts_nested_form_expression(text: &str) -> bool {
    let condition = text.trim();
    if condition.is_empty() {
        return false;
    }
    let word_count = condition.split_whitespace().count();
    let all_bare_words = condition.split_whitespace().all(|word| {
        word.chars()
            .all(|value| value.is_alphanumeric() || value == '_')
    });
    word_count <= 1 || !all_bare_words
}

fn find_form_end(text: &str, start: usize, close: char) -> Option<usize> {
    crate::argument::form_expression_end(text, start, close)
}

pub(crate) fn form_expression_end(text: &str, start: usize, close: char) -> Option<usize> {
    find_form_end(text, start, close)
}

fn append_literal(text: &str, strings: &mut Interner, code: &mut ExprCode, escaped: bool) {
    if text.is_empty() {
        return;
    }
    code.push(crate::expr::string_op(strings, text, escaped, false));
    code.push(ExprOp::Binary(BinaryOp::Add));
}

fn trim_expression(text: &str, allow_full_space: bool) -> &str {
    text.trim_matches(|ch| {
        matches!(ch, ' ' | '\t' | '\r' | '\n') || (allow_full_space && ch == '　')
    })
}

fn split_top_level(text: &str, allow_full_space: bool) -> Vec<&str> {
    let mut fields = Vec::new();
    let mut start = 0;
    let mut depth = 0_u32;
    let mut quote = None;
    let mut escaped = false;
    let mut cursor = 0;
    while cursor < text.len() {
        let rest = &text[cursor..];
        if quote.is_none()
            && rest.starts_with("\\@")
            && let Some(end) = form_ternary_end(text, cursor)
        {
            cursor = end;
            continue;
        }
        let value = rest.chars().next().expect("form field character");
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if value == '\\' {
                escaped = true;
            } else if value == delimiter {
                quote = None;
            }
            cursor += value.len_utf8();
            continue;
        }
        match value {
            '"' | '\'' => quote = Some(value),
            '(' | '[' => depth += 1,
            ')' | ']' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                fields.push(trim_expression(&text[start..cursor], allow_full_space));
                start = cursor + value.len_utf8();
            }
            _ => {}
        }
        cursor += value.len_utf8();
    }
    fields.push(trim_expression(&text[start..], allow_full_space));
    fields
}

#[cfg(test)]
mod tests {
    use super::{command_uses_form, split_top_level, trim_expression, trim_form_branch};
    use crate::{BinaryOp, ExprOp, FormCompiler, Interner, NameMap, Span};

    #[test]
    fn field_whitespace_obeys_full_space_setting() {
        assert_eq!(trim_expression("　42　", false), "　42　");
        assert_eq!(trim_expression("　42　", true), "42");
        assert_eq!(split_top_level("42,　5", false), ["42", "　5"]);
        assert_eq!(split_top_level("42,　5", true), ["42", "5"]);
    }

    #[test]
    fn classifies_all_form_argument_commands() {
        for command in [
            "PRINTFORM",
            "DATAFORM",
            "REUSELASTLINE",
            "DRAWLINEFORM",
            "THROW",
            "STRLENFORM",
            "ENCODETOUNI",
            "SETBGIMAGE",
            "CALLFORM",
            "GOTOFORM",
            "FUNC",
            "INPUTS",
        ] {
            assert!(command_uses_form(command), "{command}");
        }
        for command in ["PRINT", "PRINTS", "PRINTFORMS", "INPUT", "SETBGCOLOR"] {
            assert!(!command_uses_form(command), "{command}");
        }
    }

    #[test]
    fn finished_forms_release_unused_expression_capacity() {
        for text in [
            "",
            "literal",
            "value={VALUE} suffix",
            "\\@ FLAG ? yes # no\\@",
        ] {
            let code = FormCompiler::compile(
                text,
                &mut Interner::default(),
                &mut Interner::default(),
                Span::default(),
            )
            .unwrap();
            if code.spilled() {
                assert_eq!(code.capacity(), code.len());
            } else {
                assert!(code.len() <= 1);
            }
        }
    }

    #[test]
    fn compiles_numeric_string_and_character_shorthand() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let code = FormCompiler::compile(
            "day={DAY} %NAME:0% ***",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .unwrap();
        assert_eq!(
            code.iter()
                .filter(|op| matches!(op, ExprOp::Binary(BinaryOp::Add)))
                .count(),
            6
        );
        let indexed = code
            .iter()
            .filter(|op| matches!(op, ExprOp::LoadIndexed(_)))
            .count()
            + code
                .iter()
                .filter_map(|op| match op {
                    ExprOp::Format(expression) => Some(&expression.value),
                    _ => None,
                })
                .map(|value| {
                    value
                        .iter()
                        .filter(|op| matches!(op, ExprOp::LoadIndexed(_)))
                        .count()
                })
                .sum::<usize>();
        assert!(indexed >= 2);
    }

    #[test]
    fn can_leave_triple_symbols_for_runtime_expansion() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let code = FormCompiler::compile_named_with_form_options(
            "***",
            &mut vars,
            &mut strings,
            None,
            None,
            None,
            None,
            crate::ExprBindingOptions::default(),
            false,
            Span::default(),
        )
        .unwrap();
        assert!(code.iter().any(|operation| {
            matches!(operation, ExprOp::String(id) if strings.get(*id) == Some("***"))
        }));
    }

    #[test]
    fn rejects_unclosed_forms() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let error =
            FormCompiler::compile("{DAY", &mut vars, &mut strings, Span::default()).unwrap_err();
        assert_eq!(error.code, "E_FORM_UNCLOSED");
    }

    #[test]
    fn compiles_width_and_alignment() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let code = FormCompiler::compile(
            "[%NAME:0, 10, LEFT%][{DAY, 4}]",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .unwrap();
        assert_eq!(
            code.iter()
                .filter(|op| matches!(op, ExprOp::Format(_)))
                .count(),
            2
        );
        let formats = code.iter().filter_map(|op| match op {
            ExprOp::Format(expression) => Some(expression),
            _ => None,
        });
        let formats = formats.collect::<Vec<_>>();
        assert!(!formats[0].numeric);
        assert!(formats[1].numeric);
    }

    #[test]
    fn compiles_form_ternaries() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let code = FormCompiler::compile(
            "state=\\@ FLAG ? active # inactive \\@",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .unwrap();
        assert!(code.iter().any(|op| matches!(op, ExprOp::Ternary(_))));
    }

    #[test]
    fn compiles_adjacent_ternaries_with_a_literal_question_after_the_close() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let code = FormCompiler::compile(
            r"\@ 1 ? A # B \@? \@ 0 ? C # D \@?",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("adjacent form ternaries");
        assert_eq!(
            code.iter()
                .filter(|op| matches!(op, ExprOp::Ternary(_)))
                .count(),
            2
        );
    }

    #[test]
    fn compiles_many_independent_form_ternaries() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        for segment in [r"\@1?x#y\@", r"\@1?%TOSTR(1)%#y\@", r"\@1?{1}#y\@"] {
            for separator in ["", " literal "] {
                let input = format!("{segment}{separator}").repeat(100);
                let code = FormCompiler::compile(&input, &mut vars, &mut strings, Span::default())
                    .expect("independent form ternaries");
                assert_eq!(
                    code.iter()
                        .filter(|op| matches!(op, ExprOp::Ternary(_)))
                        .count(),
                    100
                );
            }
        }
        let input = r##"\@1?"x"#"y"\@"##.repeat(100);
        let code = FormCompiler::compile(&input, &mut vars, &mut strings, Span::default())
            .expect("quoted form ternaries");
        assert_eq!(
            code.iter()
                .filter(|op| matches!(op, ExprOp::Ternary(_)))
                .count(),
            100
        );
    }

    #[test]
    fn compiles_large_quoted_expression_within_scan_budget() {
        let input = format!("{{STRLENS(\"{}\")}}", "x".repeat(1_001_000));
        FormCompiler::compile(
            &input,
            &mut Interner::default(),
            &mut Interner::default(),
            Span::default(),
        )
        .expect("large linear form expression");
    }

    #[test]
    fn keeps_literal_question_text_after_a_closed_ternary_outside_the_next_one() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let code = FormCompiler::compile(
            "\\@ 1 ? A # B \\@literal text?\u{3000}otherwise,\\@(0) ? C # D\\@?",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("sibling form ternaries with literal question text");
        assert_eq!(
            code.iter()
                .filter(|op| matches!(op, ExprOp::Ternary(_)))
                .count(),
            2
        );
    }

    #[test]
    fn keeps_a_nested_ternary_after_literal_branch_text() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let code = FormCompiler::compile(
            r"\@ 1 ? prefix \@ 0 == 0 ? nested # other \@ # fallback \@",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("nested form ternary after branch text");
        assert!(code.iter().any(|op| matches!(op, ExprOp::Ternary(_))));
    }

    #[test]
    fn keeps_nested_condition_for_a_function_named_like_a_builtin() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let functions = NameMap::from_iter([("STRLENS".into(), 0)]);
        FormCompiler::compile_linked(
            r"\@ 1 ? prefix \@ STRLENS(1, 2) ? nested # other \@ # fallback \@",
            &mut vars,
            &mut strings,
            None,
            Some(&functions),
            Span::default(),
        )
        .expect("nested condition with a registered function");
    }

    #[test]
    fn compiles_nested_form_ternary_in_condition() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        for text in [
            r"\@ STRLENS(\@ 1 ? a # b \@) ? yes # no \@",
            r#"\@ \@ 1 ? a # b \@ == "a" ? yes # no \@"#,
            r#"\@ \@ 1 ? a # b \@ == "a" ? yes # no \@ tail"#,
            r"\@ STRLENS(\@ 1 ? a # b \@) + 1 ? yes # no \@",
            r"\@ 1 ? \@ -1 ? a # b \@ # c \@",
        ] {
            let code = FormCompiler::compile(text, &mut vars, &mut strings, Span::default())
                .expect("nested form ternary");
            assert!(code.iter().any(|op| matches!(op, ExprOp::Ternary(_))));
        }
    }

    #[test]
    fn exposes_untrimmed_form_ternary_ranges() {
        let text = "\\@  FLAG ?  yes text  #  no text  \\@ tail";
        let ranges = super::form_ternary_ranges(text, 0).expect("form ternary");

        assert_eq!(&text[ranges.condition], "  FLAG ");
        assert_eq!(&text[ranges.yes], "  yes text  ");
        assert_eq!(&text[ranges.no], "  no text  ");
        assert_eq!(&text[ranges.end..], " tail");
    }

    #[test]
    fn rejects_forms_when_scan_budget_is_exhausted() {
        let depth = 129;
        let mut text = "\\@ 1 ? ".repeat(depth);
        text.push_str(&"x".repeat(5000));
        for _ in 0..depth {
            text.push_str(" # x \\@");
        }
        assert!(super::form_ternary_ranges(&text, 0).is_none());
        let error = FormCompiler::compile(
            &text,
            &mut Interner::default(),
            &mut Interner::default(),
            Span::default(),
        )
        .unwrap_err();
        assert_eq!(error.code, "E_FORM_SCAN_LIMIT");
    }

    #[test]
    fn compiles_many_sibling_ternaries_inside_a_branch() {
        let text = format!("\\@1?{}#z\\@", "\\@1?x#y\\@".repeat(140));
        FormCompiler::compile(
            &text,
            &mut Interner::default(),
            &mut Interner::default(),
            Span::default(),
        )
        .expect("sibling ternaries inside a branch");
    }

    #[test]
    fn trims_decoded_ascii_edges_in_form_branches() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        FormCompiler::compile(
            r"\@ FLAG ? \syes\t # \sno\s \@",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("form ternary");
        assert!(strings.values().iter().any(|value| value == "yes"));
        assert!(strings.values().iter().any(|value| value == "no"));
        assert_eq!(trim_form_branch(r"\\\s"), r"\\");
        assert_eq!(trim_form_branch("\\ "), "");
    }

    #[test]
    fn skips_ordinary_escapes_when_finding_form_branch_end() {
        for (text, yes, no) in [
            (r"\@ 1 ? \# # no \@", r" \# ", r" no "),
            (r"\@ 1 ? \%foo#bar\% # no \@", r" \%foo", r"bar\% # no "),
            (r"\@ 1 ? \{foo#bar\} # no \@", r" \{foo", r"bar\} # no "),
            (r"\@ 1 ? \\@ # no \@", r" \\@ ", r" no "),
        ] {
            let ranges = super::form_ternary_ranges(text, 0).expect("form ternary");
            assert_eq!(&text[ranges.yes], yes);
            assert_eq!(&text[ranges.no], no);
        }
    }

    #[test]
    fn compiles_form_ternaries_without_a_false_branch() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let code = FormCompiler::compile(
            "state=\\@ FLAG ? active \\@",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .unwrap();
        assert!(code.iter().any(|op| matches!(op, ExprOp::Ternary(_))));
    }

    #[test]
    fn compiles_nested_form_ternaries_and_formatted_branches() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let code = FormCompiler::compile(
            "\\@ A ? %\"yes\", 20% # %\\@ B ? nested # other \\@% \\@",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("nested form ternaries");
        let ExprOp::Ternary(expression) = code
            .iter()
            .find(|op| matches!(op, ExprOp::Ternary(_)))
            .expect("outer ternary")
        else {
            unreachable!();
        };
        assert!(
            expression
                .no
                .iter()
                .any(|op| matches!(op, ExprOp::Ternary(_)))
        );
    }

    #[test]
    fn compiles_percent_wrapped_ternaries_with_form_branches() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let code = FormCompiler::compile(
            "%\\@ FLAG ? %NAME:0% # %CALLNAME:0% \\@%",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("percent-wrapped ternary");
        assert!(code.iter().any(|op| matches!(op, ExprOp::Ternary(_))));
    }

    #[test]
    fn compiles_width_on_percent_wrapped_ternaries() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let code = FormCompiler::compile(
            "%\\@ FLAG ? yes, please # no \\@, 6%",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("formatted ternary width");
        assert!(code.iter().any(|op| matches!(
            op,
            ExprOp::Format(expression)
                if expression.value.iter().any(|nested| matches!(nested, ExprOp::Ternary(_)))
        )));
    }

    #[test]
    fn compiles_inline_ternaries_inside_percent_expressions() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        FormCompiler::compile(
            "%LOCALS + \\@ FLAG ? %\" \"% # \\@%%NAME:0%",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("inline form ternary");
    }

    #[test]
    fn ignores_ternary_markers_inside_expression_form_strings() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        FormCompiler::compile(
            "%@\"\\@ FLAG ? yes # no\\@\", 20, LEFT%",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("quoted form ternary marker");
    }

    #[test]
    fn keeps_modulo_operators_inside_percent_forms() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        FormCompiler::compile(
            "%LOCALS:((FLAG:5002%1000)>=100)%",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("compile modulo inside a percent form");
    }

    #[test]
    fn compiles_escaped_form_literals() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        FormCompiler::compile(
            "rate={RATE, 3}\\%\\nnext",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("escaped form literals");
    }

    #[test]
    fn compiles_nested_form_string_with_escaped_percent() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        FormCompiler::compile(
            "%@\"BGM: {BGMVOLUME}\\% \", 10,LEFT%",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("nested form string");
    }

    #[test]
    fn compiles_single_quoted_form_string_with_escaped_percent() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        FormCompiler::compile("%@'a\\%b'%", &mut vars, &mut strings, Span::default())
            .expect("single-quoted form string");
    }

    #[test]
    fn keeps_nested_single_quoted_form_boundaries() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        FormCompiler::compile(
            "%@'x%STRLENS(\"a'b\")%y'%",
            &mut vars,
            &mut strings,
            Span::default(),
        )
        .expect("nested single-quoted form");
    }

    #[test]
    fn compiles_percent_markers_inside_quoted_expression_arguments() {
        let mut vars = Interner::default();
        let mut strings = Interner::default();
        let functions = NameMap::from_iter([("TEXTR".into(), 0)]);
        FormCompiler::compile_linked(
            "（@%TEXTR(\"line one/%MASTER% line two/line three\")%）",
            &mut vars,
            &mut strings,
            None,
            Some(&functions),
            Span::default(),
        )
        .expect("quoted percent markers");
    }
}
