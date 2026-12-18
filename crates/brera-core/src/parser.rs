use crate::{
    Diagnostic, ProgramSource, SourceId, Span, ValueType, argument::split_top_level_once,
    lexer::Lexer, syntax::split_unquoted_once,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedLine {
    pub text: String,
    pub span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedFunction {
    pub name: String,
    pub source_name: String,
    pub parameters: Vec<ParsedParameter>,
    pub return_type: Option<ValueType>,
    pub event_priority: EventPriority,
    pub event_only: bool,
    pub event_single: bool,
    pub local_size: Option<ParsedSizeDirective>,
    pub locals_size: Option<ParsedSizeDirective>,
    pub declarations: Vec<ParsedDeclaration>,
    pub span: Span,
    pub lines: Vec<ParsedLine>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedSizeDirective {
    pub expression: String,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct EventPriority {
    pub priority: bool,
    pub later: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedParameter {
    pub target: String,
    pub default: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedDeclaration {
    pub name: String,
    pub source_name: String,
    pub string: bool,
    pub character: bool,
    pub constant: bool,
    pub global: bool,
    pub reference: bool,
    pub save_data: bool,
    pub dynamic: bool,
    pub dimensions: Vec<u32>,
    pub dimension_expressions: Vec<Option<String>>,
    pub initial_values: Vec<String>,
    pub span: Span,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedFile {
    pub source: SourceId,
    pub path: String,
    pub declarations: Vec<ParsedDeclaration>,
    pub functions: Vec<ParsedFunction>,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Default)]
pub struct Parser;

impl Parser {
    pub fn parse(&self, source: SourceId, file: &ProgramSource) -> ParsedFile {
        self.parse_mode(source, file, false, true, true)
    }

    pub fn parse_with_config(
        &self,
        source: SourceId,
        file: &ProgramSource,
        project_config: &crate::ProjectConfig,
    ) -> ParsedFile {
        self.parse_mode(
            source,
            file,
            false,
            project_config.runtime_flag("IgnoreCase"),
            project_config.runtime_flag("SystemAllowFullSpace"),
        )
    }

    #[cfg(test)]
    pub(crate) fn parse_headers(&self, source: SourceId, file: &ProgramSource) -> ParsedFile {
        self.parse_mode(source, file, true, true, true)
    }

    pub(crate) fn parse_with_case_and_space(
        &self,
        source: SourceId,
        file: &ProgramSource,
        ignore_case: bool,
        allow_full_space: bool,
    ) -> ParsedFile {
        self.parse_mode(source, file, false, ignore_case, allow_full_space)
    }

    pub(crate) fn parse_headers_with_case_and_space(
        &self,
        source: SourceId,
        file: &ProgramSource,
        ignore_case: bool,
        allow_full_space: bool,
    ) -> ParsedFile {
        self.parse_mode(source, file, true, ignore_case, allow_full_space)
    }

    fn parse_mode(
        &self,
        source: SourceId,
        file: &ProgramSource,
        headers_only: bool,
        ignore_case: bool,
        allow_full_space: bool,
    ) -> ParsedFile {
        let reject_erh_body = headers_only && crate::frontend::is_header_path(&file.path);
        let mut functions = Vec::new();
        let mut declarations = Vec::new();
        let mut diagnostics = Vec::new();
        let mut current: Option<ParsedFunction> = None;
        let mut in_function_header = false;
        for line in Lexer.lex(source, file) {
            let clean = if allow_full_space {
                line.text.trim_start()
            } else {
                line.text.trim_start_matches([' ', '\t'])
            };
            if !in_function_header
                && current.is_some()
                && clean.starts_with('#')
                && matches!(
                    configured_syntax_directive(clean, ignore_case, true).map(|spec| spec.name),
                    Some(
                        "FUNCTION"
                            | "FUNCTIONS"
                            | "PRI"
                            | "LATER"
                            | "ONLY"
                            | "SINGLE"
                            | "LOCALSIZE"
                            | "LOCALSSIZE"
                    )
                )
            {
                if !headers_only {
                    diagnostics.push(Diagnostic::warning(
                        "W_LATE_FUNCTION_DIRECTIVE",
                        "function attributes after the header are ignored",
                        line.span,
                    ));
                }
                continue;
            }
            if !allow_full_space && contains_unexpected_fullwidth_space(clean) {
                let header_candidate = line
                    .text
                    .trim_start_matches([' ', '\t', '　'])
                    .starts_with('@');
                if !header_candidate && !clean.starts_with('#') && current.is_some() {
                    in_function_header = false;
                }
                diagnostics.push(if header_candidate {
                    Diagnostic::error(
                        "E_FUNCTION_HEADER",
                        "function labels cannot contain full-width spaces when SystemAllowFullSpace is disabled",
                        line.span,
                    )
                } else {
                    Diagnostic::error(
                        "E_FULLWIDTH_SPACE",
                        "full-width spaces are disabled by SystemAllowFullSpace",
                        line.span,
                    )
                });
                if !headers_only
                    && !header_candidate
                    && recoverable_executable_line(clean, ignore_case)
                    && let Some(function) = &mut current
                {
                    function.lines.push(ParsedLine {
                        text: line.text.clone(),
                        span: line.span,
                    });
                }
                continue;
            }
            if let Some(header) = clean.strip_prefix('@') {
                if reject_erh_body {
                    diagnostics.push(Diagnostic::error(
                        "E_ERH_FUNCTION_BODY",
                        "function labels and bodies are not valid in ERH headers",
                        line.span,
                    ));
                    continue;
                }
                if let Some(function) = current.take() {
                    functions.push(function);
                }
                in_function_header = false;
                let (source_name, parameters) =
                    match parse_function_header(header, line.span, ignore_case) {
                        Ok(header) => header,
                        Err(diagnostic) => {
                            diagnostics.push(diagnostic);
                            continue;
                        }
                    };
                let name = source_name.to_uppercase();
                current = Some(ParsedFunction {
                    name,
                    source_name,
                    parameters,
                    return_type: None,
                    event_priority: EventPriority::default(),
                    event_only: false,
                    event_single: false,
                    local_size: None,
                    locals_size: None,
                    declarations: Vec::new(),
                    span: line.span,
                    lines: Vec::new(),
                });
                in_function_header = true;
                continue;
            }
            if clean.starts_with('#') {
                let span = line.span;
                let directive = configured_syntax_directive(clean, ignore_case, allow_full_space);
                if let Some(function) = &mut current {
                    match directive.map(|spec| spec.name) {
                        Some("FUNCTION" | "FUNCTIONS") => {
                            let name = directive.expect("matched directive").name;
                            let rest = clean
                                .split_once(char::is_whitespace)
                                .map_or("", |(_, rest)| rest.trim());
                            let return_type = if name == "FUNCTION" {
                                ValueType::Integer
                            } else {
                                ValueType::String
                            };
                            // The reference lexer validates ignored tokens without evaluating them.
                            if !rest.is_empty()
                                && !crate::expr::lexically_valid_fragment(rest, allow_full_space)
                            {
                                diagnostics.push(Diagnostic::error(
                                    "E_FUNCTION_DIRECTIVE",
                                    format!("#{name} has invalid trailing tokens"),
                                    span,
                                ));
                            } else if function.return_type.is_some() {
                                diagnostics.push(Diagnostic::error(
                                    "E_FUNCTION_DIRECTIVE",
                                    "a function may have only one #FUNCTION or #FUNCTIONS directive",
                                    span,
                                ));
                            } else {
                                function.return_type = Some(return_type);
                                if !headers_only && !rest.is_empty() {
                                    diagnostics.push(Diagnostic::warning(
                                        "W_FUNCTION_DIRECTIVE_TRAILING",
                                        format!("trailing tokens after #{name} are ignored"),
                                        span,
                                    ));
                                }
                            }
                        }
                        Some("PRI") => function.event_priority.priority = true,
                        Some("LATER") => function.event_priority.later = true,
                        Some("ONLY") => function.event_only = true,
                        Some("SINGLE") => function.event_single = true,
                        Some("LOCALSIZE" | "LOCALSSIZE") => {
                            let name = directive.expect("matched directive").name;
                            let expression = clean
                                .split_once(char::is_whitespace)
                                .map_or("", |(_, expression)| expression.trim());
                            if expression.is_empty() {
                                diagnostics.push(Diagnostic::warning(
                                    "W_DIRECTIVE_SIZE",
                                    format!("#{name} requires a constant integer expression"),
                                    span,
                                ));
                            } else {
                                let target = if name == "LOCALSIZE" {
                                    &mut function.local_size
                                } else {
                                    &mut function.locals_size
                                };
                                if target.is_some() {
                                    diagnostics.push(Diagnostic::warning(
                                        "W_DIRECTIVE_SIZE_DUPLICATE",
                                        format!("#{name} replaces an earlier declaration"),
                                        span,
                                    ));
                                }
                                *target = Some(ParsedSizeDirective {
                                    expression: expression.to_owned(),
                                    span,
                                });
                            }
                        }
                        Some("DIM" | "DIMS") => {
                            match parse_declaration(clean, span, true, ignore_case) {
                                Ok(Some(declaration)) if !headers_only => {
                                    function.declarations.push(declaration);
                                }
                                Ok(Some(_)) => {}
                                Ok(None) => {}
                                Err(diagnostic) => diagnostics.push(diagnostic),
                            }
                        }
                        None => diagnostics.push(unknown_directive(clean, span)),
                        _ => {}
                    }
                } else {
                    match directive.map(|spec| spec.name) {
                        Some("DIM" | "DIMS") => {
                            match parse_declaration(clean, span, false, ignore_case) {
                                Ok(Some(declaration)) => declarations.push(declaration),
                                Ok(None) => {}
                                Err(diagnostic) => diagnostics.push(diagnostic),
                            }
                        }
                        Some(name) => diagnostics.push(Diagnostic::error(
                            "E_DIRECTIVE_SCOPE",
                            format!("#{name} is only valid inside a function"),
                            span,
                        )),
                        None => diagnostics.push(unknown_directive(clean, span)),
                    }
                }
                continue;
            }
            if let Some(function) = &mut current {
                if !clean.is_empty() {
                    in_function_header = false;
                }
                if headers_only {
                    if reject_erh_body {
                        diagnostics.push(Diagnostic::error(
                            "E_ERH_FUNCTION_BODY",
                            "function labels and bodies are not valid in ERH headers",
                            line.span,
                        ));
                    } else if let Err(diagnostic) =
                        parse_dynamic_declaration(clean, line.span, ignore_case)
                    {
                        diagnostics.push(diagnostic);
                    }
                    continue;
                }
                match parse_dynamic_declaration(clean, line.span, ignore_case) {
                    Ok(Some(declaration)) => function.declarations.push(declaration),
                    Ok(None) => {}
                    Err(diagnostic) => {
                        diagnostics.push(diagnostic);
                        continue;
                    }
                }
                function.lines.push(ParsedLine {
                    text: line.text,
                    span: line.span,
                });
            } else if reject_erh_body {
                diagnostics.push(Diagnostic::error(
                    "E_ERH_FUNCTION_BODY",
                    "executable statements are not valid in ERH headers",
                    line.span,
                ));
            }
        }
        if let Some(function) = current {
            functions.push(function);
        }
        ParsedFile {
            source,
            path: file.path.clone(),
            declarations,
            functions,
            diagnostics,
        }
    }
}

fn configured_syntax_directive(
    line: &str,
    ignore_case: bool,
    allow_full_space: bool,
) -> Option<&'static crate::SyntaxDirectiveSpec> {
    let name = line
        .trim_start_matches('#')
        .split(|value: char| value.is_ascii_whitespace() || (allow_full_space && value == '　'))
        .next()
        .unwrap_or_default();
    if !ignore_case && name != name.to_uppercase() {
        return None;
    }
    crate::syntax_directive(name)
}

fn keyword_is(value: &str, expected: &str, ignore_case: bool) -> bool {
    if ignore_case {
        value.eq_ignore_ascii_case(expected)
    } else {
        value == expected
    }
}

fn unknown_directive(line: &str, span: Span) -> Diagnostic {
    let name = line
        .trim_start_matches('#')
        .split_ascii_whitespace()
        .next()
        .unwrap_or_default();
    Diagnostic::error(
        "E_DIRECTIVE_UNKNOWN",
        format!("unknown directive #{name}"),
        span,
    )
}

fn parse_function_header(
    header: &str,
    span: Span,
    ignore_case: bool,
) -> Result<(String, Vec<ParsedParameter>), Diagnostic> {
    let header = header.trim_start_matches([' ', '\t', '　']);
    let separator = header.find(['(', ',', ' ', '\t', '　']);
    let name_end = separator.unwrap_or(header.len());
    let source_name = header[..name_end].trim();
    if !valid_variable_name(source_name) {
        return Err(Diagnostic::error(
            "E_FUNCTION_HEADER",
            "function label requires a valid name",
            span,
        ));
    }
    let rest = &header[name_end..];
    let trimmed = rest.trim_start_matches([' ', '\t', '　']);
    let arguments = if trimmed.is_empty() {
        ""
    } else if let Some(arguments) = trimmed.strip_prefix('(') {
        let Some(close) = matching_header_parenthesis(trimmed) else {
            return Err(Diagnostic::error(
                "E_FUNCTION_HEADER",
                "function label is missing a closing parenthesis",
                span,
            ));
        };
        if !trimmed[close + 1..].trim().is_empty() {
            return Err(Diagnostic::error(
                "E_FUNCTION_HEADER",
                "function label has trailing text after its arguments",
                span,
            ));
        }
        &arguments[..close - 1]
    } else if let Some(arguments) = trimmed.strip_prefix(',') {
        arguments
    } else if rest.chars().next().is_some_and(char::is_whitespace) {
        trimmed
    } else {
        return Err(Diagnostic::error(
            "E_FUNCTION_HEADER",
            "function label arguments must follow a comma, space, or opening parenthesis",
            span,
        ));
    };
    let mut argument_parts = split_header_arguments(arguments);
    if argument_parts
        .last()
        .is_some_and(|argument| argument.trim().is_empty())
    {
        argument_parts.pop();
    }
    if argument_parts
        .iter()
        .any(|argument| argument.trim().is_empty())
    {
        return Err(Diagnostic::error(
            "E_FUNCTION_HEADER",
            "function label arguments cannot be empty",
            span,
        ));
    }
    if argument_parts.iter().any(|argument| {
        split_top_level_once(argument, '=')
            .map_or(argument.trim(), |(target, _)| target.trim())
            .is_empty()
    }) {
        return Err(Diagnostic::error(
            "E_FUNCTION_HEADER",
            "function label parameters require assignable targets",
            span,
        ));
    }
    let parameters = argument_parts
        .into_iter()
        .map(|argument| {
            let (target, default) = split_top_level_once(argument, '=')
                .map_or((argument, None), |(target, default)| {
                    (target, Some(default.trim().to_owned()))
                });
            ParsedParameter {
                target: target.trim().to_owned(),
                default,
            }
        })
        .filter(|parameter| !parameter.target.is_empty())
        .collect::<Vec<_>>();
    let system_name = ignore_case.then(|| crate::identifier::key(source_name));
    let system_name = system_name.as_deref().unwrap_or(source_name);
    if !parameters.is_empty() && crate::hir::is_event_label(system_name) {
        return Err(Diagnostic::error(
            "E_FUNCTION_HEADER",
            "event labels cannot have parameters",
            span,
        ));
    }
    Ok((source_name.to_owned(), parameters))
}

fn matching_header_parenthesis(text: &str) -> Option<usize> {
    crate::form::with_form_scan_budget(text, || matching_header_parenthesis_inner(text))
        .ok()
        .flatten()
}

fn matching_header_parenthesis_inner(text: &str) -> Option<usize> {
    let mut depth = 0_u32;
    let mut quote = None;
    let mut escaped = false;
    let mut cursor = 0;
    while cursor < text.len() {
        if quote.is_none()
            && (text[cursor..].starts_with("@\"") || text[cursor..].starts_with("@'"))
            && let Some(end) = crate::argument::form_string_end(text, cursor)
        {
            cursor = end;
            continue;
        }
        let ch = text[cursor..].chars().next()?;
        let index = cursor;
        cursor += ch.len_utf8();
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == delimiter {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' => quote = Some(ch),
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

fn split_header_arguments(text: &str) -> Vec<&str> {
    crate::argument::split(text)
}

fn parse_declaration(
    line: &str,
    span: Span,
    private: bool,
    ignore_case: bool,
) -> Result<Option<ParsedDeclaration>, Diagnostic> {
    let inner = line.strip_prefix('#').unwrap_or(line).trim_start();
    let (directive, rest) = inner
        .split_once(char::is_whitespace)
        .map_or((inner, ""), |(left, right)| (left, right.trim()));
    if !ignore_case && directive != directive.to_uppercase() {
        return Ok(None);
    }
    let Some(directive) = crate::syntax_directive(directive) else {
        return Ok(None);
    };
    let string = match directive.name {
        "DIM" => false,
        "DIMS" => true,
        _ => return Ok(None),
    };
    let (declaration, mut initial_values, has_initializer) =
        split_unquoted_once(rest, '=').map_or((rest, Vec::new(), false), |(left, right)| {
            (
                left.trim(),
                split_header_arguments(right)
                    .into_iter()
                    .map(str::to_owned)
                    .collect(),
                true,
            )
        });
    while initial_values.len() > 1 && initial_values.last().is_some_and(|value| value.is_empty()) {
        initial_values.pop();
    }
    let mut parts = split_header_arguments(declaration).into_iter();
    let head = parts.next().unwrap_or_default();
    let mut tokens = head.split_whitespace().collect::<Vec<_>>();
    let Some(name) = tokens.pop() else {
        return Err(Diagnostic::error(
            "E_DECLARATION",
            "variable declaration requires a name",
            span,
        ));
    };
    let source_name = name.trim().to_owned();
    let name = source_name.to_uppercase();
    if !valid_variable_name(&source_name) {
        return Err(Diagnostic::error(
            "E_DECLARATION_NAME",
            "variable declaration requires a valid name",
            span,
        ));
    }
    let attributes = tokens
        .into_iter()
        .map(|value| {
            if ignore_case {
                value.to_uppercase()
            } else {
                value.to_owned()
            }
        })
        .collect::<Vec<_>>();
    let scope = if private {
        crate::DeclarationScope::Function
    } else {
        crate::DeclarationScope::Global
    };
    for (index, attribute) in attributes.iter().enumerate() {
        if attributes[..index].contains(attribute) {
            return Err(Diagnostic::error(
                "E_DECLARATION_ATTRIBUTE_DUPLICATE",
                format!("duplicate declaration attribute {attribute}"),
                span,
            ));
        }
        let Some(spec) = (ignore_case || attribute == &attribute.to_uppercase())
            .then(|| crate::declaration_attribute(attribute))
            .flatten()
        else {
            return Err(Diagnostic::error(
                "E_DECLARATION_ATTRIBUTE",
                format!("unknown declaration attribute {attribute}"),
                span,
            ));
        };
        if !spec.scopes.contains(&scope) {
            return Err(Diagnostic::error(
                "E_DECLARATION_ATTRIBUTE_SCOPE",
                format!("{attribute} is not valid in this declaration scope"),
                span,
            ));
        }
        if let Some(conflict) = spec
            .conflicts
            .iter()
            .find(|conflict| attributes.iter().any(|value| value == **conflict))
        {
            return Err(Diagnostic::error(
                "E_DECLARATION_ATTRIBUTE_CONFLICT",
                format!("{attribute} cannot be combined with {conflict}"),
                span,
            ));
        }
    }
    let reference = attributes.iter().any(|value| value == "REF");
    let character = attributes.iter().any(|value| value == "CHARADATA");
    let constant = attributes.iter().any(|value| value == "CONST");
    let mut parsed_dimensions = parts
        .map(|value| {
            let value = value.trim();
            if reference && value.is_empty() {
                return Ok((crate::DECLARATION_LIMITS.reference_placeholder, None));
            }
            let Ok(dimension) = value.parse::<u32>() else {
                if value.is_empty() {
                    return Err(Diagnostic::error(
                        "E_DECLARATION_DIMENSION",
                        "declaration dimension cannot be empty",
                        span,
                    ));
                }
                return Ok((1, Some(value.to_owned())));
            };
            let valid = if reference {
                dimension == crate::DECLARATION_LIMITS.reference_placeholder
            } else {
                (crate::DECLARATION_LIMITS.minimum_dimension
                    ..=crate::DECLARATION_LIMITS.maximum_dimension)
                    .contains(&dimension)
            };
            if !valid {
                return Err(Diagnostic::error(
                    "E_DECLARATION_DIMENSION",
                    format!("declaration dimension {dimension} is outside the EmuEE range"),
                    span,
                ));
            }
            Ok((dimension, None))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if has_initializer && initial_values.iter().any(|value| value.is_empty()) {
        return Err(Diagnostic::error(
            "E_DECLARATION_INITIALIZER",
            "declaration initializer values cannot be omitted",
            span,
        ));
    }
    if parsed_dimensions.is_empty() {
        parsed_dimensions.push((
            if reference {
                crate::DECLARATION_LIMITS.reference_placeholder
            } else {
                initial_values.len().max(1) as u32
            },
            None,
        ));
    }
    let (dimensions, dimension_expressions): (Vec<_>, Vec<_>) =
        parsed_dimensions.into_iter().unzip();
    let maximum_rank = if character {
        crate::DECLARATION_LIMITS.maximum_character_rank
    } else {
        crate::DECLARATION_LIMITS.maximum_rank
    };
    if dimensions.len() > maximum_rank {
        return Err(Diagnostic::error(
            "E_DECLARATION_RANK",
            format!(
                "declaration rank {} exceeds {maximum_rank}",
                dimensions.len()
            ),
            span,
        ));
    }
    if has_initializer && reference {
        return Err(Diagnostic::error(
            "E_DECLARATION_INITIALIZER",
            "REF declarations cannot have initializers",
            span,
        ));
    }
    if has_initializer && character {
        return Err(Diagnostic::error(
            "E_DECLARATION_INITIALIZER",
            "CHARADATA declarations cannot have initializers",
            span,
        ));
    }
    if has_initializer && dimensions.len() > 1 {
        return Err(Diagnostic::error(
            "E_DECLARATION_INITIALIZER",
            "multidimensional declarations cannot have initializers",
            span,
        ));
    }
    if constant && !has_initializer {
        return Err(Diagnostic::error(
            "E_DECLARATION_CONST_INITIALIZER",
            "CONST declarations require an initializer for every element",
            span,
        ));
    }
    let capacity = if reference || dimension_expressions.iter().any(Option::is_some) {
        0
    } else {
        dimensions
            .iter()
            .try_fold(1_u64, |total, value| total.checked_mul(u64::from(*value)))
            .unwrap_or(u64::MAX)
    };
    if !reference && capacity > crate::DECLARATION_LIMITS.maximum_elements {
        return Err(Diagnostic::error(
            "E_DECLARATION_ELEMENTS",
            format!("declaration contains {capacity} elements"),
            span,
        ));
    }
    if has_initializer && capacity != 0 && initial_values.len() as u64 > capacity {
        return Err(Diagnostic::error(
            "E_DECLARATION_INITIALIZER_LENGTH",
            format!(
                "declaration has {} initializers for {capacity} elements",
                initial_values.len()
            ),
            span,
        ));
    }
    if constant && capacity != 0 && initial_values.len() as u64 != capacity {
        return Err(Diagnostic::error(
            "E_DECLARATION_CONST_INITIALIZER",
            format!("CONST declaration requires exactly {capacity} initializers"),
            span,
        ));
    }
    Ok(Some(ParsedDeclaration {
        name,
        source_name,
        string,
        character,
        constant,
        global: attributes.iter().any(|value| value == "GLOBAL"),
        reference,
        save_data: attributes.iter().any(|value| value == "SAVEDATA"),
        dynamic: attributes.iter().any(|value| value == "DYNAMIC"),
        dimensions,
        dimension_expressions,
        initial_values,
        span,
    }))
}

fn parse_dynamic_declaration(
    line: &str,
    span: Span,
    ignore_case: bool,
) -> Result<Option<ParsedDeclaration>, Diagnostic> {
    let (directive, rest) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(left, right)| (left, right.trim()));
    let string = keyword_is(directive, "VARS", ignore_case);
    if !string && !keyword_is(directive, "VARI", ignore_case) {
        return Ok(None);
    }
    if rest.starts_with('=') {
        return Ok(None);
    }
    let declaration = split_unquoted_once(rest, '=').map_or(rest, |(left, _)| left.trim());
    let mut parts = split_header_arguments(declaration).into_iter();
    let source_name = parts.next().unwrap_or_default().trim().to_owned();
    let name = source_name.to_uppercase();
    if !valid_variable_name(&source_name) {
        return Err(Diagnostic::error(
            "E_DYNAMIC_DECLARATION",
            format!("{directive} requires a valid local variable name"),
            span,
        ));
    }
    let dimensions = parts
        .map(|value| {
            value
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|value| (1..=1_000_000).contains(value))
                .ok_or_else(|| {
                    Diagnostic::error(
                        "E_DYNAMIC_DECLARATION_DIMENSION",
                        format!("invalid dynamic declaration dimension {value:?}"),
                        span,
                    )
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    let dimensions = if dimensions.is_empty() {
        vec![1]
    } else {
        dimensions
    };
    let elements = dimensions
        .iter()
        .try_fold(1_u64, |total, value| total.checked_mul(u64::from(*value)))
        .unwrap_or(u64::MAX);
    if dimensions.len() > 3 || elements > 1_000_000 {
        return Err(Diagnostic::error(
            "E_DYNAMIC_DECLARATION_DIMENSION",
            "dynamic declaration dimensions exceed the EmuEE limit",
            span,
        ));
    }
    let dimension_expressions = vec![None; dimensions.len()];
    Ok(Some(ParsedDeclaration {
        name,
        source_name,
        string,
        character: false,
        constant: false,
        global: false,
        reference: false,
        save_data: false,
        dynamic: true,
        dimensions,
        dimension_expressions,
        initial_values: Vec::new(),
        span,
    }))
}

fn valid_variable_name(name: &str) -> bool {
    const FORBIDDEN: &str = "+-*/%=!<>|&^~\"(){}[],.:\\@$#?;'";

    !name.is_empty()
        && name.chars().all(|value| {
            !value.is_control() && !value.is_whitespace() && !FORBIDDEN.contains(value)
        })
}

pub(crate) fn recoverable_executable_line(line: &str, ignore_case: bool) -> bool {
    let line = line.trim_start_matches([' ', '\t', '　']);
    if line.starts_with(['@', '#', '$']) {
        return false;
    }
    let (directive, rest) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(directive, rest)| {
            (directive, rest.trim_start())
        });
    let is_dynamic_declaration =
        keyword_is(directive, "VARI", ignore_case) || keyword_is(directive, "VARS", ignore_case);
    if is_dynamic_declaration
        && crate::hir::split_assignment(line)
            .is_none_or(|(target, _, _)| target.trim_end_matches('\'').trim_end() != directive)
    {
        return false;
    }
    let command = directive.to_uppercase();
    if crate::commands::data_block::parse(&command).is_some()
        || crate::commands::print::data(&command).is_some()
    {
        return false;
    }
    use crate::commands::control::ControlCommand;
    if let Some(control) = crate::commands::control::parse(&command) {
        return matches!(
            control,
            ControlCommand::If
                | ControlCommand::Sif
                | ControlCommand::ElseIf
                | ControlCommand::Case
                | ControlCommand::While
                | ControlCommand::Break
                | ControlCommand::Continue
        );
    }
    use crate::commands::flow::{FlowCommand, MissingTarget};
    match crate::commands::flow::parse(&command, rest) {
        Some(
            FlowCommand::Catch
            | FlowCommand::EndCatch
            | FlowCommand::TryList(_)
            | FlowCommand::TryListEnd
            | FlowCommand::TryListItem,
        ) => false,
        Some(FlowCommand::Call(spec)) => !spec.catches_missing,
        Some(FlowCommand::Goto(spec)) => spec.missing != MissingTarget::Catch,
        _ => true,
    }
}

pub(crate) fn contains_unexpected_fullwidth_space(line: &str) -> bool {
    let command_end = line
        .char_indices()
        .find(|(_, value)| value.is_whitespace())
        .map_or(line.len(), |(index, _)| index);
    let command = line[..command_end].to_uppercase();
    let literal_payload = crate::commands::print::standard(&command).is_some_and(|spec| {
        matches!(
            spec.argument,
            crate::commands::print::PrintArgument::Literal
        )
    }) || crate::form::command_uses_form(&command)
        || command == "DATA";
    let ignored_payload = command_ignores_arguments(&command)
        && line[command_end..]
            .trim_matches([' ', '\t', '　'])
            .is_empty();
    if literal_payload || ignored_payload {
        return crate::source::first_unquoted_fullwidth_space(line)
            .is_some_and(|first| first <= command_end);
    }
    if let Some((_, value, _)) = crate::hir::split_assignment(line) {
        return crate::source::contains_unquoted_fullwidth_space(&line[..line.len() - value.len()]);
    }
    crate::source::contains_unquoted_fullwidth_space(line)
}

fn command_ignores_arguments(command: &str) -> bool {
    crate::commands::control::parse(command)
        .is_some_and(crate::commands::control::ControlCommand::ignores_arguments)
        || crate::commands::input::parse(command)
            .is_some_and(crate::commands::input::InputSpec::ignores_arguments)
        || crate::commands::console_style::parse(command)
            .is_some_and(crate::ConsoleStyleCommand::ignores_arguments)
}

#[cfg(test)]
mod tests {
    use crate::{Parser, ProgramSource};

    #[test]
    fn bounds_nested_form_scans_in_function_headers() {
        let malformed = format!("({})", "@\"{@'{".repeat(500));
        assert_eq!(super::matching_header_parenthesis(&malformed), None);
        let valid = "(ARG, F(1, 2)) tail";
        assert_eq!(super::matching_header_parenthesis(valid), valid.rfind(')'));
    }

    #[test]
    fn control_characters_are_rejected_in_names_but_allowed_in_literals() {
        for (text, code) in [
            ("#DIM BAD\0NAME\n", "E_DECLARATION_NAME"),
            ("@BAD\0NAME\nRETURN\n", "E_FUNCTION_HEADER"),
            ("@TEST\nVARI BAD\0NAME\n", "E_DYNAMIC_DECLARATION"),
        ] {
            let source = ProgramSource {
                path: "TEST.ERB".into(),
                text: text.into(),
                layer: 0,
            };
            let file = Parser.parse(0, &source);
            assert!(
                file.diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == code),
                "{text:?}"
            );
        }
        let source = ProgramSource {
            path: "TEST.ERB".into(),
            text: "#DIMS TEXT = \"hello\0world\"\n@TEST\nPRINTL literal\0text\nRETURN\n".into(),
            layer: 0,
        };
        assert!(Parser.parse(0, &source).diagnostics.is_empty());
    }

    #[test]
    fn fullwidth_recovery_distinguishes_dynamic_declarations_from_assignments() {
        assert!(!super::recoverable_executable_line("VARI　BAD, 2", true));
        assert!(!super::recoverable_executable_line("vars　BAD, 2", true));
        assert!(super::recoverable_executable_line("vars　BAD, 2", false));
        assert!(super::recoverable_executable_line("VARS　= value", true));
        assert!(super::recoverable_executable_line("VARI　+= 1", true));
        assert!(super::recoverable_executable_line("VARS　'= value", true));
        assert!(!super::recoverable_executable_line("VARI　BAD = 2", true));
    }

    #[test]
    fn parses_functions_and_lines() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@TEST\n#DIM X\nX = 1\nPRINTVL X\n".into(),
                layer: 0,
            },
        );
        assert_eq!(parsed.functions.len(), 1);
        assert_eq!(parsed.functions[0].name, "TEST");
        assert!(parsed.functions[0].parameters.is_empty());
        assert_eq!(parsed.functions[0].lines.len(), 2);
    }

    #[test]
    fn header_scan_discards_function_bodies_and_local_declarations() {
        let parsed = Parser.parse_headers(
            0,
            &ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "#DIM GLOBAL_VALUE\n@VALUE(ARG:0)\n#FUNCTION\n#DIM LOCAL_VALUE\nLOCAL_VALUE = ARG:0\nRETURNF LOCAL_VALUE\n"
                    .into(),
                layer: 0,
            },
        );
        assert_eq!(parsed.declarations.len(), 1);
        assert_eq!(parsed.functions.len(), 1);
        assert_eq!(
            parsed.functions[0].return_type,
            Some(crate::ValueType::Integer)
        );
        assert!(parsed.functions[0].declarations.is_empty());
        assert!(parsed.functions[0].lines.is_empty());
    }

    #[test]
    fn parses_global_erh_declarations() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/CUSTOM.ERH".into(),
                text: "#DIM SAVEDATA CUSTOM_VALUE, 3\n#DIMS GLOBAL NAMES, 4\n".into(),
                layer: 0,
            },
        );
        assert_eq!(parsed.declarations.len(), 2);
        assert_eq!(parsed.declarations[0].name, "CUSTOM_VALUE");
        assert_eq!(parsed.declarations[0].dimensions, [3]);
        assert!(parsed.declarations[0].save_data);
        assert!(parsed.declarations[1].string);
        assert!(parsed.declarations[1].global);
    }

    #[test]
    fn parses_fullwidth_declaration_separators_when_enabled() {
        let mut config = crate::ProjectConfig::default();
        config.runtime_values.insert(
            "SystemAllowFullSpace".into(),
            crate::ProjectConfigValue::Int(1),
        );
        let parsed = Parser.parse_with_config(
            0,
            &ProgramSource {
                path: "ERB/FULLWIDTH.ERH".into(),
                text: "#DIM　VALUE\n#DIMS　LABELS, 2\n".into(),
                layer: 0,
            },
            &config,
        );
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(
            parsed
                .declarations
                .iter()
                .map(|declaration| declaration.name.as_str())
                .collect::<Vec<_>>(),
            ["VALUE", "LABELS"]
        );
    }

    #[test]
    fn keeps_fullwidth_literal_payloads_distinct_from_expression_syntax() {
        let mut config = crate::ProjectConfig::default();
        config.runtime_values.insert(
            "SystemAllowFullSpace".into(),
            crate::ProjectConfigValue::Int(0),
        );
        let literal = Parser.parse_with_config(
            0,
            &ProgramSource {
                path: "ERB/FULLWIDTH.ERB".into(),
                text: "@MAIN\nPRINTL 　　 　　=(x)>=*\nRETURN\n".into(),
                layer: 0,
            },
            &config,
        );
        assert!(literal.diagnostics.is_empty(), "{:?}", literal.diagnostics);

        let minimal = Parser.parse_with_config(
            0,
            &ProgramSource {
                path: "ERB/FULLWIDTH.ERB".into(),
                text: "@MAIN\nPRINTL 　=x\nRETURN\n".into(),
                layer: 0,
            },
            &config,
        );
        assert!(minimal.diagnostics.is_empty(), "{:?}", minimal.diagnostics);

        let payload = Parser.parse_with_config(
            0,
            &ProgramSource {
                path: "ERB/FULLWIDTH.ERB".into(),
                text: "@MAIN\nPRINTL 　　 　　x>*\nRETURN\n".into(),
                layer: 0,
            },
            &config,
        );
        assert!(payload.diagnostics.is_empty(), "{:?}", payload.diagnostics);

        for command in [
            "ELSE",
            "ENDIF",
            "CASEELSE",
            "ENDSELECT",
            "DO",
            "NEXT",
            "REND",
            "WEND",
            "BREAK",
            "CONTINUE",
            "WAIT",
            "FORCEWAIT",
            "WAITANYKEY",
            "RESETCOLOR",
            "RESETBGCOLOR",
            "FONTBOLD",
        ] {
            let parsed = Parser.parse_with_config(
                0,
                &ProgramSource {
                    path: "ERB/FULLWIDTH.ERB".into(),
                    text: format!("@MAIN\n{command} 　\nRETURN\n"),
                    layer: 0,
                },
                &config,
            );
            assert!(
                parsed.diagnostics.is_empty(),
                "{command}: {:?}",
                parsed.diagnostics
            );
        }

        for text in [
            "@MAIN\nRESULT　= 1\nRETURN\n",
            "@MAIN\nPRINTL　=x\nRETURN\n",
            "@MAIN\nENDIF　\nRETURN\n",
            "@MAIN\nIF 1　\nENDIF\nRETURN\n",
            "@MAIN\nNEXT 　= 1\nRETURN\n",
            "@MAIN\nENDIF 　unexpected\nRETURN\n",
        ] {
            let parsed = Parser.parse_with_config(
                0,
                &ProgramSource {
                    path: "ERB/FULLWIDTH.ERB".into(),
                    text: text.into(),
                    layer: 0,
                },
                &config,
            );
            assert!(
                parsed
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "E_FULLWIDTH_SPACE"),
                "{text:?}: {:?}",
                parsed.diagnostics
            );
        }

        for command in [
            "WAIT",
            "FORCEWAIT",
            "WAITANYKEY",
            "RESETCOLOR",
            "RESETBGCOLOR",
            "FONTBOLD",
        ] {
            let parsed = Parser.parse_with_config(
                0,
                &ProgramSource {
                    path: "ERB/FULLWIDTH.ERB".into(),
                    text: format!("@MAIN\n{command}　\nRETURN\n"),
                    layer: 0,
                },
                &config,
            );
            assert!(
                parsed
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "E_FULLWIDTH_SPACE"),
                "{command}: {:?}",
                parsed.diagnostics
            );
        }
    }

    #[test]
    fn parses_function_parameters() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@ADD, ARG:0, ARGS:0 = \"x\"\nRETURN\n@OTHER(ARG:0, ARG:1)\nRETURN\n".into(),
                layer: 0,
            },
        );
        assert_eq!(parsed.functions[0].parameters[0].target, "ARG:0");
        assert_eq!(parsed.functions[0].parameters[1].target, "ARGS:0");
        assert_eq!(
            parsed.functions[0].parameters[1].default.as_deref(),
            Some("\"x\"")
        );
        assert_eq!(parsed.functions[1].parameters[0].target, "ARG:0");
        assert_eq!(parsed.functions[1].parameters[1].target, "ARG:1");
    }

    #[test]
    fn splits_function_defaults_outside_nested_targets() {
        for target in [
            "ARG:(1 == 1)",
            "ARG:(1 != 0)",
            "ARG:(1 <= 1)",
            "ARG:(1 >= 1)",
        ] {
            let parsed = Parser.parse(
                0,
                &ProgramSource {
                    path: "PARAMS.ERB".into(),
                    text: format!("@TEST({target})\nRETURN\n"),
                    layer: 0,
                },
            );
            assert_eq!(parsed.functions[0].parameters[0].target, target);
            assert_eq!(parsed.functions[0].parameters[0].default, None);
        }
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "PARAMS.ERB".into(),
                text: r#"@TEST(ARG:(5 % 2) = 7 % 3, ARG:("a=b"), ARG:1 = @"%STRFORM("x=y")%", ARG:2 = 7)
RETURN
"#
                .into(),
                layer: 0,
            },
        );
        let parameters = &parsed.functions[0].parameters;
        assert_eq!(parameters.len(), 4);
        assert_eq!(parameters[0].target, "ARG:(5 % 2)");
        assert_eq!(parameters[0].default.as_deref(), Some("7 % 3"));
        assert_eq!(parameters[1].target, "ARG:(\"a=b\")");
        assert_eq!(parameters[1].default, None);
        assert_eq!(parameters[2].target, "ARG:1");
        assert_eq!(
            parameters[2].default.as_deref(),
            Some(r#"@"%STRFORM("x=y")%""#)
        );
        assert_eq!(parameters[3].target, "ARG:2");
        assert_eq!(parameters[3].default.as_deref(), Some("7"));
    }

    #[test]
    fn preserves_fullwidth_header_separators() {
        for header in ["@ADD　, ARG:0", "@ADD　(ARG:0)", "@ADD　ARG:0"] {
            let parsed = Parser.parse(
                0,
                &ProgramSource {
                    path: "ERB/FUNC.ERB".into(),
                    text: format!("{header}\nRETURN\n"),
                    layer: 0,
                },
            );
            assert_eq!(parsed.functions[0].source_name, "ADD");
            assert_eq!(parsed.functions[0].parameters[0].target, "ARG:0");
        }
    }

    #[test]
    fn rejects_fullwidth_header_separators_as_header_errors_when_disabled() {
        let parsed = Parser.parse_with_case_and_space(
            0,
            &ProgramSource {
                path: "ERB/FUNC.ERB".into(),
                text: "@VALID\nRETURN\n@BROKEN　ARG:0\nRETURN\n".into(),
                layer: 0,
            },
            true,
            false,
        );
        assert!(parsed.diagnostics.iter().any(|diagnostic| {
            diagnostic.code == "E_FUNCTION_HEADER" && diagnostic.span.line == 3
        }));
        assert!(
            !parsed
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_FULLWIDTH_SPACE")
        );
    }

    #[test]
    fn accepts_whitespace_after_function_marker() {
        for header in ["@ FUNC", "@\tFUNC", "@　FUNC"] {
            let parsed = Parser.parse(
                0,
                &ProgramSource {
                    path: "ERB/FUNC.ERB".into(),
                    text: format!("{header}\nRETURN\n"),
                    layer: 0,
                },
            );
            assert!(
                parsed.diagnostics.is_empty(),
                "{header}: {:?}",
                parsed.diagnostics
            );
            assert_eq!(parsed.functions[0].source_name, "FUNC");
        }
    }

    #[test]
    fn keeps_all_whitespace_separated_header_parameters() {
        for header in ["@ADD　ARG:0, ARG:1", "@ADD ARG:0 = FUNC(1), ARG:1 = 2"] {
            let parsed = Parser.parse(
                0,
                &ProgramSource {
                    path: "PARAMS.ERB".into(),
                    text: format!("{header}\nRETURN\n"),
                    layer: 0,
                },
            );
            let parameters = &parsed.functions[0].parameters;
            assert_eq!(parameters.len(), 2);
            assert_eq!(parameters[0].target, "ARG:0");
            assert_eq!(parameters[1].target, "ARG:1");
        }
    }

    #[test]
    fn rejects_malformed_function_headers() {
        for header in ["@", "@FUNC(ARG:0", "@FUNC(ARG:0) trailing", "@FUNC$"] {
            let parsed = Parser.parse(
                0,
                &ProgramSource {
                    path: "MALFORMED.ERB".into(),
                    text: format!("{header}\nRETURN\n"),
                    layer: 0,
                },
            );
            assert!(
                parsed
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "E_FUNCTION_HEADER"),
                "{header}: {:?}",
                parsed.diagnostics
            );
            assert!(parsed.functions.is_empty());
        }
    }

    #[test]
    fn accepts_trailing_commas_in_function_headers() {
        for header in ["@F, ARG:0,", "@F(ARG:0,)", "@F,"] {
            let parsed = Parser.parse(
                0,
                &ProgramSource {
                    path: "TRAILING.ERB".into(),
                    text: format!("{header}\nRETURN\n"),
                    layer: 0,
                },
            );
            assert!(
                parsed.diagnostics.is_empty(),
                "{header}: {:?}",
                parsed.diagnostics
            );
            assert_eq!(
                parsed.functions[0].parameters.len(),
                if header == "@F," { 0 } else { 1 }
            );
        }
    }

    #[test]
    fn keeps_empty_function_header_slots_invalid() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "TRAILING.ERB".into(),
                text: "@F, ARG:0,, ARG:1\nRETURN\n".into(),
                layer: 0,
            },
        );
        assert!(
            parsed
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code == "E_FUNCTION_HEADER")
        );
    }

    #[test]
    fn rejects_parameters_on_event_labels() {
        for header in ["@EVENTFIRST, ARG:0", "@EVENTSHOP(ARG:0)"] {
            let parsed = Parser.parse(
                0,
                &ProgramSource {
                    path: "SYSTEM.ERB".into(),
                    text: format!("{header}\nRETURN\n"),
                    layer: 0,
                },
            );
            assert!(
                parsed
                    .diagnostics
                    .iter()
                    .any(|diagnostic| diagnostic.code == "E_FUNCTION_HEADER"),
                "{header}: {:?}",
                parsed.diagnostics
            );
            assert!(parsed.functions.is_empty());
        }
    }

    #[test]
    fn accepts_parameters_on_non_event_system_labels() {
        for header in ["@SYSTEM_TITLE(ARG:0)", "@COM1(ARG:0)"] {
            let parsed = Parser.parse(
                0,
                &ProgramSource {
                    path: "SYSTEM.ERB".into(),
                    text: format!("{header}\nRETURN\n"),
                    layer: 0,
                },
            );
            assert!(
                parsed.diagnostics.is_empty(),
                "{header}: {:?}",
                parsed.diagnostics
            );
            assert_eq!(parsed.functions.len(), 1);
            assert_eq!(parsed.functions[0].parameters.len(), 1);
        }
    }

    #[test]
    fn accepts_default_parameters_on_numbered_ablup_labels() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ABLUP.ERB".into(),
                text: "@ABLUP0, ARG = 1\nRETURN\n".into(),
                layer: 0,
            },
        );
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(parsed.functions.len(), 1);
        assert_eq!(parsed.functions[0].source_name, "ABLUP0");
        assert_eq!(parsed.functions[0].parameters[0].target, "ARG");
        assert_eq!(
            parsed.functions[0].parameters[0].default.as_deref(),
            Some("1")
        );
    }

    #[test]
    fn keeps_long_s_system_prefix_as_a_user_function() {
        let source = ProgramSource {
            path: "UNICODE.ERB".into(),
            text: "@ſYSTEM_TITLE(ARG:0)\nRETURN\n".into(),
            layer: 0,
        };
        for ignore_case in [true, false] {
            let parsed = Parser.parse_with_case_and_space(0, &source, ignore_case, true);
            assert!(
                parsed.diagnostics.is_empty(),
                "{ignore_case}: {:?}",
                parsed.diagnostics
            );
            assert_eq!(parsed.functions.len(), 1);
            assert_eq!(parsed.functions[0].source_name, "ſYSTEM_TITLE");
        }
    }

    #[test]
    fn keeps_escaped_quotes_inside_function_parameter_defaults() {
        let source = ProgramSource {
            path: "PARAMS.ERB".into(),
            text: "@TEST(ARGS:0 = \"a\\\"b\", ARG:1 = 2)\nRETURN\n".into(),
            layer: 0,
        };
        let parsed = Parser.parse(0, &source);
        let parameters = &parsed.functions[0].parameters;
        assert_eq!(parameters.len(), 2);
        assert_eq!(parameters[0].target, "ARGS:0");
        assert_eq!(parameters[0].default.as_deref(), Some("\"a\\\"b\""));
        assert_eq!(parameters[1].target, "ARG:1");
        assert_eq!(parameters[1].default.as_deref(), Some("2"));
    }

    #[test]
    fn keeps_nested_form_strings_inside_header_arguments() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "FORM_PARAMS.ERB".into(),
                text: r#"@TEST(ARGS:0 = @"%STRFORM("x,y")%", ARG:1 = 2)
#DIMS VALUES = @"%STRFORM("a,b")%", "z"
RETURN
"#
                .into(),
                layer: 0,
            },
        );
        let function = &parsed.functions[0];
        assert_eq!(function.parameters.len(), 2);
        assert_eq!(
            function.parameters[0].default.as_deref(),
            Some(r#"@"%STRFORM("x,y")%""#)
        );
        assert_eq!(function.parameters[1].target, "ARG:1");
        assert_eq!(function.declarations[0].initial_values.len(), 2);
        assert_eq!(
            function.declarations[0].initial_values[0],
            r#"@"%STRFORM("a,b")%""#
        );
        assert_eq!(function.declarations[0].initial_values[1], r#""z""#);
    }

    #[test]
    fn reference_declarations_preserve_rank_placeholders() {
        let source = ProgramSource {
            path: "REF.ERB".into(),
            text: "@TEST(A, B)\n#DIM REF A\n#DIMS REF B, 0, 0\n".into(),
            layer: 0,
        };
        let parsed = Parser.parse(0, &source);
        assert_eq!(parsed.functions[0].declarations[0].dimensions, [0]);
        assert_eq!(parsed.functions[0].declarations[1].dimensions, [0, 0]);
    }

    #[test]
    fn unsized_declarations_are_one_element_arrays() {
        let source = ProgramSource {
            path: "SCALAR.ERB".into(),
            text: "#DIM VALUE\n#DIMS TEXT = \"x\"\n".into(),
            layer: 0,
        };
        let parsed = Parser.parse(0, &source);
        assert_eq!(parsed.declarations[0].dimensions, [1]);
        assert_eq!(parsed.declarations[1].dimensions, [1]);
    }

    #[test]
    fn parses_expression_function_types() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@INT_FN\n#FUNCTION\nRETURNF 1\n@STR_FN\n#FUNCTIONS\nRETURNF \"x\"\n".into(),
                layer: 0,
            },
        );
        assert_eq!(
            parsed.functions[0].return_type,
            Some(crate::ValueType::Integer)
        );
        assert_eq!(
            parsed.functions[1].return_type,
            Some(crate::ValueType::String)
        );
    }

    #[test]
    fn parses_function_local_declarations() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: "@TEST\n#DIM COUNTER, 4\n#DIMS LABEL\nRETURN\n".into(),
                layer: 0,
            },
        );
        assert_eq!(parsed.functions[0].declarations.len(), 2);
        assert_eq!(parsed.functions[0].declarations[0].name, "COUNTER");
        assert!(parsed.functions[0].declarations[1].string);
    }

    #[test]
    fn validates_static_and_dynamic_declaration_scope() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/SCOPES.ERB".into(),
                text: "#DIM STATIC BAD_GLOBAL\n@TEST\n#DIM STATIC CACHE\n#DIM GLOBAL BAD_LOCAL\nRETURN\n"
                    .into(),
                layer: 0,
            },
        );
        assert_eq!(parsed.declarations.len(), 0);
        assert_eq!(parsed.functions[0].declarations[0].name, "CACHE");
        assert!(!parsed.functions[0].declarations[0].dynamic);
        assert_eq!(parsed.diagnostics.len(), 2);
        assert!(
            parsed
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.code == "E_DECLARATION_ATTRIBUTE_SCOPE")
        );
    }

    #[test]
    fn rejects_invalid_dynamic_declaration_dimensions_early() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/DYNAMIC.ERB".into(),
                text: "@TEST\nVARI ZERO, 0\nVARS HUGE, 1001, 1000\nRETURN\n".into(),
                layer: 0,
            },
        );
        assert!(parsed.functions[0].declarations.is_empty());
        assert_eq!(parsed.diagnostics.len(), 2);
        assert!(
            parsed
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.code == "E_DYNAMIC_DECLARATION_DIMENSION")
        );
        assert_eq!(parsed.functions[0].lines.len(), 1);
    }

    #[test]
    fn rejects_invalid_declaration_shapes_before_lowering() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/SHAPES.ERB".into(),
                text: "#DIM ZERO, 0\n#DIM TOO_MANY, 2, 2, 2, 2\n#DIM HUGE, 1001, 1000\n#DIM CHARADATA CHARA, 2, 2, 2\n#DIM REF SIZED, 2\n#DIM MATRIX, 2, 2 = 1\n"
                    .into(),
                layer: 0,
            },
        );
        assert!(parsed.declarations.is_empty());
        assert_eq!(
            parsed
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.code.as_str())
                .collect::<Vec<_>>(),
            [
                "E_DECLARATION_DIMENSION",
                "E_DECLARATION_RANK",
                "E_DECLARATION_ELEMENTS",
                "E_DECLARATION_RANK",
                "E_DECLARATION_DIMENSION",
                "E_DECLARATION_INITIALIZER",
            ]
        );
    }

    #[test]
    fn rejects_attribute_conflicts_and_incomplete_const_initializers() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/ATTRIBUTES.ERB".into(),
                text: "#DIM GLOBAL CONST CONFLICT = 1\n#DIM CONST MISSING\n#DIM CONST SHORT, 2 = 1\n#DIM VALUE =\n"
                    .into(),
                layer: 0,
            },
        );
        assert!(parsed.declarations.is_empty());
        assert_eq!(
            parsed
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.code.as_str())
                .collect::<Vec<_>>(),
            [
                "E_DECLARATION_ATTRIBUTE_CONFLICT",
                "E_DECLARATION_CONST_INITIALIZER",
                "E_DECLARATION_CONST_INITIALIZER",
                "E_DECLARATION_INITIALIZER",
            ]
        );
    }

    #[test]
    fn parses_typed_declaration_initializers_and_infers_array_size() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/VALUES.ERH".into(),
                text:
                    "#DIM VALUE = 10\n#DIM CONST BIT = 0, 1, 2\n#DIMS NAMES, 4 = \"a\", \"b,c\"\n"
                        .into(),
                layer: 0,
            },
        );
        assert_eq!(parsed.declarations[0].name, "VALUE");
        assert_eq!(parsed.declarations[0].initial_values, ["10"]);
        assert_eq!(parsed.declarations[1].dimensions, [3]);
        assert_eq!(parsed.declarations[1].initial_values, ["0", "1", "2"]);
        assert_eq!(parsed.declarations[2].dimensions, [4]);
        assert_eq!(parsed.declarations[2].initial_values, ["\"a\"", "\"b,c\""]);
    }

    #[test]
    fn defers_initializer_length_for_constant_expression_dimensions() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/DEFERRED.ERB".into(),
                text: "@TEST\n#DIMS NAMES, COUNT = \"a\", \"b\"\nRETURN\n".into(),
                layer: 0,
            },
        );
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let declaration = &parsed.functions[0].declarations[0];
        assert_eq!(declaration.dimensions, [1]);
        assert_eq!(declaration.dimension_expressions, [Some("COUNT".into())]);
        assert_eq!(declaration.initial_values, ["\"a\"", "\"b\""]);
    }

    #[test]
    fn accepts_trailing_initializer_commas_and_variable_named_vars() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/COMPAT.ERB".into(),
                text: "#DIM CONST COUNT = 20,\n@TEST\n#DIMS VARS\nVARS = value:{COUNT},\nRETURN\n"
                    .into(),
                layer: 0,
            },
        );
        assert!(parsed.diagnostics.is_empty());
        assert_eq!(parsed.declarations[0].initial_values, ["20"]);
        assert_eq!(parsed.functions[0].declarations.len(), 1);
        assert_eq!(parsed.functions[0].lines[0].text, "VARS = value:{COUNT},");
    }

    #[test]
    fn accepts_emuee_unicode_identifier_punctuation() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/UNICODE.ERH".into(),
                text: "#DIM CONST A漢～B = 1080\n\
                       #DIM CONST Cア（D） = 50\n\
                       #DIM CONST E가：F = 1000\n\
                       #DIM CONST P23漢・Q = 23\n\
                       #DIM CONST Rア_あ♪ = 2\n\
                       @TEST\n\
                       #DIM 「T가U」\n\
                       RETURN\n"
                    .into(),
                layer: 0,
            },
        );
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        assert_eq!(parsed.declarations.len(), 5);
        assert_eq!(parsed.functions[0].declarations[0].name, "「T가U」");
    }

    #[test]
    fn rejects_emuee_identifier_syntax_characters() {
        for name in ["A:B", "A+B", "A B", "A\tB", "A?B"] {
            let source = ProgramSource {
                path: "ERB/INVALID.ERH".into(),
                text: format!("#DIM {name}\n"),
                layer: 0,
            };
            let parsed = Parser.parse(0, &source);
            assert!(!parsed.diagnostics.is_empty(), "{name}");
            assert!(parsed.declarations.is_empty(), "{name}");
        }
    }

    #[test]
    fn registers_dynamic_local_declarations_and_keeps_runtime_lines() {
        let source = ProgramSource {
            path: "dynamic.erb".into(),
            text: "@TEST\nVARI COUNT = 3\nVARS NAMES, 2\n".into(),
            layer: 0,
        };
        let parsed = Parser.parse(0, &source);
        let function = &parsed.functions[0];
        assert_eq!(function.declarations.len(), 2);
        assert_eq!(function.declarations[0].name, "COUNT");
        assert!(!function.declarations[0].string);
        assert!(function.declarations[0].dynamic);
        assert_eq!(function.declarations[0].dimensions, [1]);
        assert_eq!(function.declarations[1].name, "NAMES");
        assert!(function.declarations[1].string);
        assert_eq!(function.declarations[1].dimensions, [2]);
        assert_eq!(function.lines.len(), 2);
    }

    #[test]
    fn preserves_source_spelling_for_local_declarations() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "duplicate-local.erb".into(),
                text: "@TEST\n#DIM Value\nVARS VALUE\nRETURN\n".into(),
                layer: 0,
            },
        );
        assert!(parsed.diagnostics.is_empty());
        assert_eq!(parsed.functions[0].declarations.len(), 2);
        assert_eq!(parsed.functions[0].declarations[0].name, "VALUE");
        assert_eq!(parsed.functions[0].declarations[0].source_name, "Value");
        assert_eq!(parsed.functions[0].declarations[1].source_name, "VALUE");
    }

    #[test]
    fn rejects_invalid_or_duplicate_function_return_directives() {
        for (text, expected_line) in [
            ("@VALUE\n#FUNCTION \"unterminated\nRETURN\n", 2),
            ("@VALUE\n#FUNCTION )\nRETURN\n", 2),
            ("@VALUE\n#FUNCTION [1\nRETURN\n", 2),
            ("@VALUE\n#FUNCTION 999999999999999999999999\nRETURN\n", 2),
            ("@VALUE\n#FUNCTION\n#FUNCTIONS\nRETURN\n", 3),
        ] {
            let parsed = Parser.parse(
                0,
                &ProgramSource {
                    path: "invalid-function.erb".into(),
                    text: text.into(),
                    layer: 0,
                },
            );
            assert_eq!(parsed.diagnostics.len(), 1);
            assert_eq!(parsed.diagnostics[0].code, "E_FUNCTION_DIRECTIVE");
            assert_eq!(parsed.diagnostics[0].span.line, expected_line);
        }
    }

    #[test]
    fn function_attributes_follow_header_boundaries_in_both_passes() {
        let source = ProgramSource {
            path: "attributes.erb".into(),
            text: "@VALUE\n; comment\n#FUNCTION 1\nRETURNF 42\n@EVENTCOM\nPRINTL first\n#ONLY\nVARI VALUE = 2\nRETURN\n@EVENTCOM\n#ONLY\nPRINTL second\nRETURN\n".into(),
            layer: 0,
        };
        let full = Parser.parse(0, &source);
        let headers = Parser.parse_headers(0, &source);
        for parsed in [&full, &headers] {
            assert_eq!(
                parsed.functions[0].return_type,
                Some(crate::ValueType::Integer)
            );
            assert!(!parsed.functions[1].event_only);
            assert!(parsed.functions[2].event_only);
        }
        assert_eq!(full.functions[1].declarations[0].name, "VALUE");
        assert_eq!(
            full.diagnostics
                .iter()
                .map(|d| d.code.as_str())
                .collect::<Vec<_>>(),
            ["W_FUNCTION_DIRECTIVE_TRAILING", "W_LATE_FUNCTION_DIRECTIVE"]
        );
        assert!(headers.diagnostics.is_empty());
    }

    #[test]
    fn late_function_attributes_ignore_their_unused_contents() {
        for directive in [
            "#FUNCTION 1",
            "#FUNCTIONS",
            "#PRI",
            "#LATER",
            "#ONLY",
            "#SINGLE",
            "#LOCALSIZE 4",
            "#LOCALSSIZE 4",
        ] {
            let source = ProgramSource {
                path: "late-attribute.erb".into(),
                text: format!("@EVENTCOM\nPRINTL body\n{directive}\nRETURN\n"),
                layer: 0,
            };
            let parsed = Parser.parse(0, &source);
            let function = &parsed.functions[0];
            assert_eq!(function.return_type, None, "{directive}");
            assert!(
                !function.event_priority.priority
                    && !function.event_priority.later
                    && !function.event_only
                    && !function.event_single,
                "{directive}"
            );
            assert!(
                function.local_size.is_none() && function.locals_size.is_none(),
                "{directive}"
            );
            assert_eq!(
                parsed.diagnostics[0].code, "W_LATE_FUNCTION_DIRECTIVE",
                "{directive}"
            );
        }

        let mut config = crate::ProjectConfig::default();
        config.runtime_values.insert(
            "SystemAllowFullSpace".into(),
            crate::ProjectConfigValue::Int(0),
        );
        for (line, code) in [
            ("PRINTL body\n#ONLY　unused", "W_LATE_FUNCTION_DIRECTIVE"),
            ("#ONLY　unused", "E_FULLWIDTH_SPACE"),
        ] {
            let parsed = Parser.parse_with_config(
                0,
                &ProgramSource {
                    path: "full-space-attribute.erb".into(),
                    text: format!("@EVENTCOM\n{line}\nRETURN\n"),
                    layer: 0,
                },
                &config,
            );
            assert_eq!(parsed.diagnostics[0].code, code, "{line}");
            assert!(!parsed.functions[0].event_only);
        }
    }

    #[test]
    fn ignored_function_tokens_still_require_valid_lexing() {
        for (tokens, valid) in [
            ("1 +", true),
            ("extra\"valid\"", true),
            ("(1)", true),
            ("[1]", true),
            ("@\"text\"", true),
            ("@\"\\%\"", true),
            ("@\"%1+%\"", true),
            ("\\@1?x#y\\@", true),
            ("0xFFFFFFFFFFFFFFFF", true),
            ("extra\"unclosed", false),
            ("@\"%BAD\"", false),
            ("@\"{BAD\"", false),
            ("@\"%999999999999999999999999%\"", false),
            ("(1", false),
            ("[1", false),
            ("{1}", false),
            ("'text'", false),
            ("999999999999999999999999", false),
        ] {
            let parsed = Parser.parse(
                0,
                &ProgramSource {
                    path: "tokens.erb".into(),
                    text: format!("@VALUE\n#FUNCTION {tokens}\nRETURNF 42\n"),
                    layer: 0,
                },
            );
            assert_eq!(
                parsed.functions[0].return_type,
                valid.then_some(crate::ValueType::Integer),
                "{tokens}"
            );
            assert_eq!(parsed.diagnostics.len(), 1, "{tokens}");
            assert_eq!(
                parsed.diagnostics[0].code,
                if valid {
                    "W_FUNCTION_DIRECTIVE_TRAILING"
                } else {
                    "E_FUNCTION_DIRECTIVE"
                },
                "{tokens}"
            );
        }
    }

    #[test]
    fn declaration_directives_and_attributes_follow_ignore_case() {
        let source = ProgramSource {
            path: "case.erh".into(),
            text: "#DIM global VALUE\n".into(),
            layer: 0,
        };
        let mut case_sensitive = crate::ProjectConfig::default();
        case_sensitive
            .runtime_values
            .insert("IgnoreCase".into(), crate::ProjectConfigValue::Int(0));
        let parsed = Parser.parse_with_config(0, &source, &case_sensitive);
        assert_eq!(parsed.diagnostics[0].code, "E_DECLARATION_ATTRIBUTE");

        let parsed = Parser.parse(0, &source);
        assert!(parsed.diagnostics.is_empty());
        assert!(parsed.declarations[0].global);
    }

    #[test]
    fn rejects_function_labels_and_bodies_in_erh_headers() {
        let parsed = Parser.parse_headers(
            0,
            &ProgramSource {
                path: "function.erh".into(),
                text: "#DIM VALUE\n@MAIN\nPRINTL body\n".into(),
                layer: 0,
            },
        );
        assert_eq!(parsed.diagnostics[0].code, "E_ERH_FUNCTION_BODY");
        assert_eq!(parsed.diagnostics[0].span.line, 2);
        assert!(parsed.functions.is_empty());
    }

    #[test]
    fn parses_event_modifiers() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/EVENT.ERB".into(),
                text: "@EVENTFIRST\n#PRI\n#SINGLE\nRETURN\n@EVENTSHOP\n#LATER\n#ONLY\nRETURN\n"
                    .into(),
                layer: 0,
            },
        );
        assert_eq!(
            parsed.functions[0].event_priority,
            super::EventPriority {
                priority: true,
                later: false,
            }
        );
        assert!(parsed.functions[0].event_single);
        assert_eq!(
            parsed.functions[1].event_priority,
            super::EventPriority {
                priority: false,
                later: true,
            }
        );
        assert!(parsed.functions[1].event_only);
    }

    #[test]
    fn preserves_both_event_priority_modifiers() {
        let parsed = Parser.parse(
            0,
            &ProgramSource {
                path: "ERB/EVENT.ERB".into(),
                text: "@EVENTFIRST\n#PRI\n#LATER\nRETURN\n".into(),
                layer: 0,
            },
        );
        assert_eq!(
            parsed.functions[0].event_priority,
            super::EventPriority {
                priority: true,
                later: true,
            }
        );
    }
}
