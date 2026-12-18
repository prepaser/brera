use crate::{
    BinaryOp, EventPriority, FunctionId, ParsedFile, ProgramSource, SourceId, Span, ValueType,
};

pub(crate) struct HirProgram {
    pub declarations: Vec<HirDeclaration>,
    pub functions: Vec<HirFunction>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HirDeclaration {
    pub name: String,
    pub source_name: String,
    pub value_type: ValueType,
    pub dimensions: Vec<u32>,
    pub dimension_expressions: Vec<Option<String>>,
    pub character: bool,
    pub constant: bool,
    pub global: bool,
    pub reference: bool,
    pub save_data: bool,
    pub dynamic: bool,
    pub initial_values: Vec<String>,
    pub source: SourceId,
    pub span: Span,
}

pub(crate) struct HirFunction {
    pub id: FunctionId,
    pub name: String,
    pub source_name: String,
    pub source: SourceId,
    pub layer: i32,
    pub return_type: Option<ValueType>,
    pub event_priority: EventPriority,
    pub event_only: bool,
    pub event_single: bool,
    pub local_size: Option<HirSizeDirective>,
    pub locals_size: Option<HirSizeDirective>,
    pub span: Span,
    pub parameters: Vec<HirParameter>,
    pub declarations: Vec<HirDeclaration>,
    pub lines: Vec<HirLine>,
}

pub(crate) struct HirSizeDirective {
    pub expression: String,
    pub span: Span,
}

pub(crate) struct HirParameter {
    pub target: String,
    pub default: Option<String>,
}

pub(crate) struct HirLine {
    pub command: String,
    pub command_is_uppercase: bool,
    pub translation_context: u8,
    pub builtin: Option<u32>,
    pub argument: String,
    pub command_kind: HirCommand,
    pub kind: HirLineKind,
    pub span: Span,
    pub full_width_error: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HirCommand {
    Array(crate::ArrayCommand),
    Assignment(crate::AssignmentCommand),
    Character(crate::commands::character::CharacterCommand),
    ConsoleControl(crate::ConsoleControlCommand),
    ConsoleStyle(crate::ConsoleStyleCommand),
    Control(crate::commands::control::ControlCommand),
    Csv(crate::CsvCommand),
    DataBlock(crate::commands::data_block::DataBlockCommand),
    DataTable(crate::DataTableCommand),
    Flow(crate::commands::flow::FlowCommand),
    Graphics(crate::commands::graphics::GraphicsSpec),
    Host(crate::HostCommand),
    Input(crate::commands::input::InputSpec),
    Media(crate::MediaCommand),
    MethodReturn(ValueType),
    Output(crate::OutputCommand),
    Print(HirPrint),
    Random(crate::RandomCommand),
    Reference(crate::ReferenceCommand),
    RuntimeControl(crate::RuntimeControlCommand),
    Save(crate::commands::save::SaveCommand),
    StatusOutput(crate::StatusOutputCommand),
    Text(crate::TextCommand),
    Training(crate::TrainingCommand),
    Variable(crate::commands::variable_command::VariableCommand),
    Unknown,
}

macro_rules! command_accessor {
    ($name:ident, $variant:ident, $value:ty) => {
        impl HirLine {
            #[allow(dead_code)]
            fn $name(&self) -> Option<$value> {
                match self.command_kind {
                    HirCommand::$variant(value) => Some(value),
                    _ => None,
                }
            }
        }
    };
}

command_accessor!(array, Array, crate::ArrayCommand);
command_accessor!(
    character,
    Character,
    crate::commands::character::CharacterCommand
);
command_accessor!(
    console_control,
    ConsoleControl,
    crate::ConsoleControlCommand
);
command_accessor!(console_style, ConsoleStyle, crate::ConsoleStyleCommand);
command_accessor!(control, Control, crate::commands::control::ControlCommand);
command_accessor!(csv, Csv, crate::CsvCommand);
command_accessor!(
    data_block,
    DataBlock,
    crate::commands::data_block::DataBlockCommand
);
command_accessor!(flow, Flow, crate::commands::flow::FlowCommand);
command_accessor!(graphics, Graphics, crate::commands::graphics::GraphicsSpec);
command_accessor!(host, Host, crate::HostCommand);
command_accessor!(media, Media, crate::MediaCommand);
command_accessor!(method_return, MethodReturn, ValueType);
command_accessor!(output, Output, crate::OutputCommand);
command_accessor!(print, Print, HirPrint);
command_accessor!(
    runtime_control,
    RuntimeControl,
    crate::RuntimeControlCommand
);
command_accessor!(save, Save, crate::commands::save::SaveCommand);
command_accessor!(status_output, StatusOutput, crate::StatusOutputCommand);
command_accessor!(training, Training, crate::TrainingCommand);
command_accessor!(
    variable,
    Variable,
    crate::commands::variable_command::VariableCommand
);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum HirPrint {
    Data(crate::commands::print::PrintSpec),
    Standard(crate::commands::print::PrintSpec),
}

pub(crate) enum HirLineKind {
    Assignment {
        target: String,
        value: String,
        operation: Option<BinaryOp>,
    },
    Command,
    Increment {
        target: String,
        delta: i64,
    },
    Label(String),
}

#[cfg(test)]
pub(crate) fn lower(files: &[ParsedFile], sources: &[ProgramSource]) -> HirProgram {
    lower_owned(files.to_vec(), sources)
}

#[cfg(test)]
pub(crate) fn lower_owned(files: Vec<ParsedFile>, sources: &[ProgramSource]) -> HirProgram {
    let mut declarations = Vec::new();
    let mut functions = Vec::new();
    for file in files {
        let source = &sources[file.source as usize];
        lower_file_owned(file, source, &mut declarations, &mut functions);
    }
    HirProgram {
        declarations,
        functions,
    }
}

#[cfg(test)]
pub(crate) fn lower_file_owned(
    file: ParsedFile,
    source: &ProgramSource,
    declarations: &mut Vec<HirDeclaration>,
    functions: &mut Vec<HirFunction>,
) {
    lower_file_owned_with_translation(file, source, declarations, functions, false);
}

pub(crate) fn lower_file_owned_with_translation(
    file: ParsedFile,
    source: &ProgramSource,
    declarations: &mut Vec<HirDeclaration>,
    functions: &mut Vec<HirFunction>,
    translations_enabled: bool,
) {
    declarations.extend(
        file.declarations
            .into_iter()
            .map(|declaration| lower_declaration_owned(declaration, file.source)),
    );
    for parsed in file.functions {
        functions.push(HirFunction {
            id: functions.len() as FunctionId,
            name: parsed.name,
            source_name: parsed.source_name,
            source: file.source,
            layer: source.layer,
            return_type: parsed.return_type,
            event_priority: parsed.event_priority,
            event_only: parsed.event_only,
            event_single: parsed.event_single,
            local_size: parsed.local_size.map(|size| HirSizeDirective {
                expression: size.expression,
                span: size.span,
            }),
            locals_size: parsed.locals_size.map(|size| HirSizeDirective {
                expression: size.expression,
                span: size.span,
            }),
            span: parsed.span,
            parameters: parsed
                .parameters
                .into_iter()
                .map(|parameter| HirParameter {
                    target: parameter.target,
                    default: parameter.default,
                })
                .collect(),
            declarations: parsed
                .declarations
                .into_iter()
                .map(|declaration| lower_declaration_owned(declaration, file.source))
                .collect(),
            lines: parsed
                .lines
                .into_iter()
                .map(|line| lower_line(&line, translations_enabled))
                .collect(),
        });
    }
}

fn lower_line(line: &crate::ParsedLine, translations_enabled: bool) -> HirLine {
    let translation_context = if translations_enabled {
        crate::TranslationTable::context_from_source_line(&line.text)
    } else {
        0
    };
    let split = line
        .text
        .char_indices()
        .find(|(_, value)| value.is_whitespace() || *value == '　')
        .map(|(index, _)| index)
        .unwrap_or(line.text.len());
    let source_command = line.text[..split].trim();
    let command_is_uppercase = source_command == source_command.to_uppercase();
    let command = source_command.to_uppercase();
    let punctuation_only = line
        .text
        .chars()
        .all(|value| value.is_whitespace() || (!value.is_alphanumeric() && value != '_'));
    let literal_command = crate::commands::print::standard(&command).is_some()
        || punctuation_only
        || matches!(
            crate::commands::console_control::parse(&command),
            Some(crate::ConsoleControlCommand::DrawLine(_))
        );
    let kind = if literal_command {
        HirLineKind::Command
    } else if let Some(label) = line.text.strip_prefix('$') {
        HirLineKind::Label(label.trim().to_owned())
    } else if let Some((target, delta)) = increment_target(&line.text) {
        HirLineKind::Increment {
            target: target.to_owned(),
            delta,
        }
    } else if let Some((target, value, operation)) = split_assignment(&line.text) {
        HirLineKind::Assignment {
            target: target.to_owned(),
            value: value.to_owned(),
            operation,
        }
    } else {
        HirLineKind::Command
    };
    let preserves_payload = crate::commands::print::standard(&command).is_some_and(|spec| {
        matches!(
            spec.argument,
            crate::commands::print::PrintArgument::Literal
                | crate::commands::print::PrintArgument::Form
        )
    }) || matches!(
        crate::commands::data_block::parse(&command),
        Some(
            crate::commands::data_block::DataBlockCommand::Literal
                | crate::commands::data_block::DataBlockCommand::Form
        )
    );
    let argument = if preserves_payload {
        line.text[split..]
            .chars()
            .next()
            .map_or_else(String::new, |separator| {
                line.text[split + separator.len_utf8()..].to_owned()
            })
    } else {
        line.text[split..].trim().to_owned()
    };
    let builtin_spec = matches!(&kind, HirLineKind::Command)
        .then(|| crate::builtin(&command))
        .flatten();
    let builtin = builtin_spec.map(|spec| spec.id);
    let command_kind = if matches!(&kind, HirLineKind::Command) {
        classify_command(&command, &argument, builtin_spec)
    } else {
        HirCommand::Unknown
    };
    HirLine {
        command_is_uppercase,
        translation_context,
        builtin,
        command,
        argument,
        command_kind,
        kind,
        span: line.span,
        full_width_error: line.text.contains('　')
            && crate::parser::contains_unexpected_fullwidth_space(&line.text),
    }
}

fn classify_command(
    command: &str,
    argument: &str,
    builtin: Option<&crate::BuiltinSpec>,
) -> HirCommand {
    macro_rules! classify {
        ($parser:expr, $variant:ident) => {
            if let Some(value) = $parser {
                return HirCommand::$variant(value);
            }
        };
    }

    classify!(crate::commands::data_block::parse(command), DataBlock);
    classify!(
        crate::commands::print::data(command)
            .map(HirPrint::Data)
            .or_else(|| crate::commands::print::standard(command).map(HirPrint::Standard)),
        Print
    );
    classify!(
        crate::commands::assignment_command::parse(command),
        Assignment
    );
    classify!(crate::commands::character::parse(command), Character);
    classify!(
        crate::commands::data_table_command::parse(command),
        DataTable
    );
    classify!(crate::commands::variable_command::parse(command), Variable);
    classify!(crate::commands::save::parse(command), Save);
    classify!(crate::commands::array_command::parse(command), Array);
    classify!(crate::commands::media::parse(command), Media);
    classify!(crate::commands::training::parse(command), Training);
    classify!(crate::commands::output_command::parse(command), Output);
    classify!(crate::commands::console_style::parse(command), ConsoleStyle);
    classify!(
        crate::commands::console_control::parse(command),
        ConsoleControl
    );
    classify!(
        crate::commands::runtime_control::parse(command),
        RuntimeControl
    );
    classify!(crate::commands::status_output::parse(command), StatusOutput);
    classify!(crate::commands::host_command::parse(command), Host);
    classify!(
        crate::commands::reference_command::parse(command),
        Reference
    );
    classify!(crate::commands::text_command::parse(command), Text);
    classify!(crate::commands::random_command::parse(command), Random);
    classify!(crate::commands::csv_command::parse(command), Csv);
    classify!(crate::commands::control::parse(command), Control);
    classify!(crate::commands::flow::parse(command, argument), Flow);
    classify!(crate::commands::input::parse(command), Input);
    classify!(crate::commands::graphics::parse(command), Graphics);
    classify!(builtin.and_then(method_command_return), MethodReturn);
    HirCommand::Unknown
}

fn method_command_return(builtin: &crate::BuiltinSpec) -> Option<ValueType> {
    builtin
        .forms
        .iter()
        .any(|form| {
            matches!(
                form.kind,
                crate::BuiltinKind::Command | crate::BuiltinKind::Hybrid
            )
        })
        .then_some(())?;
    builtin.forms.iter().find_map(|form| {
        matches!(
            form.kind,
            crate::BuiltinKind::Expression | crate::BuiltinKind::Hybrid
        )
        .then(|| match form.returns {
            crate::BuiltinValueType::Integer => Some(ValueType::Integer),
            crate::BuiltinValueType::String => Some(ValueType::String),
            _ => None,
        })
        .flatten()
    })
}

pub(crate) fn split_assignment(text: &str) -> Option<(&str, &str, Option<BinaryOp>)> {
    let mut quote = None;
    let mut escaped = false;
    let mut depth = 0_u32;
    let mut assignment_index = None;
    for (index, value) in text.char_indices() {
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if value == '\\' {
                escaped = true;
            } else if value == delimiter {
                quote = None;
            }
            continue;
        }
        match value {
            '"' | '\'' if !is_string_assignment_operator(text, index) => quote = Some(value),
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            '=' if depth == 0 => {
                assignment_index = Some(index);
                break;
            }
            _ => {}
        }
    }
    let index = assignment_index?;
    let double = text.as_bytes().get(index + 1) == Some(&b'=');
    let before = &text[..index];
    let value = &text[index + 1 + usize::from(double)..];
    if double {
        return assignment(before, value, None);
    }
    for (suffix, operation) in [
        ("<<", BinaryOp::ShiftLeft),
        (">>", BinaryOp::ShiftRight),
        ("+", BinaryOp::Add),
        ("-", BinaryOp::Sub),
        ("*", BinaryOp::Mul),
        ("/", BinaryOp::Div),
        ("%", BinaryOp::Rem),
        ("&", BinaryOp::BitAnd),
        ("|", BinaryOp::BitOr),
        ("^", BinaryOp::BitXor),
    ] {
        if let Some(target) = before.trim_end().strip_suffix(suffix) {
            return assignment(
                target.trim_end().strip_suffix(',').unwrap_or(target),
                value,
                Some(operation),
            );
        }
    }
    assignment(before, value, None)
}

fn assignment<'a>(
    target: &'a str,
    value: &'a str,
    operation: Option<BinaryOp>,
) -> Option<(&'a str, &'a str, Option<BinaryOp>)> {
    let target = target.trim();
    let validated = target.strip_suffix(',').map_or(target, str::trim_end);
    let validated = validated
        .strip_suffix('\'')
        .map_or(validated, str::trim_end);
    let mut quote = None;
    let mut escaped = false;
    let mut depth = 0_u32;
    let characters = validated.chars().collect::<Vec<_>>();
    let mut index = 0;
    while index < characters.len() {
        let character = characters[index];
        if let Some(delimiter) = quote {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == delimiter {
                quote = None;
            }
        } else if matches!(character, '"' | '\'') {
            quote = Some(character);
        } else {
            match character {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.saturating_sub(1),
                _ if character.is_whitespace() && depth == 0 => {
                    let previous = characters[..index]
                        .iter()
                        .rev()
                        .find(|value| !value.is_whitespace());
                    let next = characters[index + 1..]
                        .iter()
                        .find(|value| !value.is_whitespace());
                    if previous != Some(&':') && next != Some(&':') {
                        return None;
                    }
                }
                _ => {}
            }
        }
        index += 1;
    }
    (!validated.is_empty()).then_some((target, value, operation))
}

fn is_string_assignment_operator(text: &str, index: usize) -> bool {
    if !text
        .as_bytes()
        .get(index..)
        .is_some_and(|bytes| bytes.starts_with(b"'="))
    {
        return false;
    }
    let previous = text[..index]
        .chars()
        .rev()
        .find(|value| !value.is_whitespace());
    !matches!(previous, Some(':' | '(' | '[' | '{' | ',' | '@'))
}

fn increment_target(text: &str) -> Option<(&str, i64)> {
    let text = text.trim();
    let result = if let Some(target) = text.strip_suffix("++") {
        Some((target.trim_end(), 1))
    } else if let Some(target) = text.strip_suffix("--") {
        Some((target.trim_end(), -1))
    } else if let Some(target) = text.strip_prefix("++") {
        Some((target.trim_start(), 1))
    } else {
        text.strip_prefix("--")
            .map(|target| (target.trim_start(), -1))
    };
    result.filter(|(target, _)| assignment(target, "", None).is_some())
}

pub(crate) fn is_event_label(name: &str) -> bool {
    matches!(
        name,
        "EVENTFIRST"
            | "EVENTTRAIN"
            | "EVENTSHOP"
            | "EVENTBUY"
            | "EVENTCOM"
            | "EVENTTURNEND"
            | "EVENTCOMEND"
            | "EVENTEND"
            | "EVENTLOAD"
    )
}

fn lower_declaration_owned(
    declaration: crate::ParsedDeclaration,
    source: SourceId,
) -> HirDeclaration {
    HirDeclaration {
        name: declaration.name,
        source_name: declaration.source_name,
        value_type: if declaration.string {
            ValueType::String
        } else {
            ValueType::Integer
        },
        dimensions: declaration.dimensions,
        dimension_expressions: declaration.dimension_expressions,
        character: declaration.character,
        constant: declaration.constant,
        global: declaration.global,
        reference: declaration.reference,
        save_data: declaration.save_data,
        dynamic: declaration.dynamic,
        initial_values: declaration.initial_values,
        source,
        span: declaration.span,
    }
}

#[cfg(test)]
mod tests {
    use crate::{Parser, ProgramSource};

    #[test]
    fn carries_fullwidth_syntax_errors_without_flagging_literal_content() {
        for (text, expected) in [
            ("PRINTL　hello", true),
            ("RETURN　1", true),
            ("IF　1", true),
            ("WAIT　1", true),
            ("PRINTL hello　world", false),
            ("PRINTL \"hello　world\"", false),
            ("RETURN 1", false),
        ] {
            let line = crate::ParsedLine {
                text: text.into(),
                span: crate::Span::default(),
            };
            assert_eq!(
                super::lower_line(&line, false).full_width_error,
                expected,
                "{text}"
            );
        }
    }

    #[test]
    fn preserves_typed_headers_and_provenance() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE, ARG:0\n#FUNCTIONS\n#PRI\nPRINTVL ARG:0\n".into(),
            layer: 3,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let function = &hir.functions[0];
        assert_eq!(function.id, 0);
        assert_eq!(function.name, "VALUE");
        assert_eq!(function.return_type, Some(crate::ValueType::String));
        assert_eq!(
            function.event_priority,
            crate::EventPriority {
                priority: true,
                later: false,
            }
        );
        assert_eq!(sources[function.source as usize].path, "ERB/FUNC.ERB");
        assert_eq!(function.layer, 3);
        assert_eq!(function.parameters[0].target, "ARG:0");
        assert_eq!(function.lines[0].command, "PRINTVL");
        assert_eq!(function.lines[0].builtin, Some(crate::builtin_id::PRINTVL));
        assert_eq!(function.lines[0].argument, "ARG:0");
        assert!(matches!(
            function.lines[0].print(),
            Some(super::HirPrint::Standard(
                crate::commands::print::PrintSpec {
                    argument: crate::commands::print::PrintArgument::Expressions(None),
                    newline: true,
                    ..
                }
            ))
        ));
        assert!(matches!(
            function.lines[0].kind,
            super::HirLineKind::Command
        ));
    }

    #[test]
    fn preserves_command_argument_text() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nDT_ROW_SET \"db\", FUNC(1, 2), \"x,y\",\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        assert_eq!(
            hir.functions[0].lines[0].argument,
            "\"db\", FUNC(1, 2), \"x,y\","
        );
    }

    #[test]
    fn keeps_drawlineform_patterns_as_command_arguments() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nDRAWLINEFORM =\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        assert!(matches!(
            hir.functions[0].lines[0].kind,
            super::HirLineKind::Command
        ));
        assert_eq!(hir.functions[0].lines[0].argument, "=");
    }

    #[test]
    fn lowers_graphics_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nGDRAWSPRITE 0, \"sprite\"\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let spec = hir.functions[0].lines[0].graphics().expect("GDRAWSPRITE");
        assert_eq!(spec.command, crate::GraphicsCommand::DrawSprite);
        assert!(spec.accepts(2));
        assert!(!spec.accepts(3));
    }

    #[test]
    fn lowers_character_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nADDSPCHARA 1\nSWAPCHARA 0, 1\nSORTCHARA BACK\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(
            lines[0].character(),
            Some(crate::commands::character::CharacterCommand::Add {
                default: false,
                special: true,
            })
        );
        assert!(matches!(
            lines[1].character(),
            Some(crate::commands::character::CharacterCommand::Operation {
                operation: crate::CharacterOperation::Swap,
                minimum: 2,
                maximum: Some(2),
            })
        ));
        assert_eq!(
            lines[2].character(),
            Some(crate::commands::character::CharacterCommand::Sort)
        );
    }

    #[test]
    fn lowers_variable_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nVARSET VALUES, 1\nCVARSET CFLAG\nVARS MESSAGE = \"x\"\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(
            lines[0].variable(),
            Some(crate::commands::variable_command::VariableCommand::Set { character: false })
        );
        assert_eq!(
            lines[1].variable(),
            Some(crate::commands::variable_command::VariableCommand::Set { character: true })
        );
        assert_eq!(
            lines[2].variable(),
            Some(
                crate::commands::variable_command::VariableCommand::Dynamic {
                    value_type: crate::ValueType::String,
                }
            )
        );
    }

    #[test]
    fn lowers_save_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nSAVEDATA 0, \"slot\"\nLOADGLOBAL\nSAVECHARA \"chara\", \"desc\", 0\nLOADGAME\n"
                .into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(
            lines[0].save(),
            Some(crate::commands::save::SaveCommand::Data {
                operation: crate::commands::save::DataOperation::Save,
            })
        );
        assert_eq!(
            lines[1].save(),
            Some(crate::commands::save::SaveCommand::Global { save: false })
        );
        assert_eq!(
            lines[2].save(),
            Some(crate::commands::save::SaveCommand::Character { save: true })
        );
        assert_eq!(
            lines[3].save(),
            Some(crate::commands::save::SaveCommand::Game { save: false })
        );
    }

    #[test]
    fn lowers_media_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nPLAYSOUND \"sound.wav\", 2\nSTOPBGM\nSETBGIMAGE background, 1, 255\nCLEARBGIMAGE\n"
                .into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(
            lines[0].media(),
            Some(crate::MediaCommand::Audio(crate::AudioCommand::PlaySound))
        );
        assert_eq!(
            lines[1].media(),
            Some(crate::MediaCommand::Audio(crate::AudioCommand::StopBgm))
        );
        assert_eq!(
            lines[2].media(),
            Some(crate::MediaCommand::Background(
                crate::BackgroundImageCommand::Set
            ))
        );
        assert_eq!(
            lines[3].media(),
            Some(crate::MediaCommand::Background(
                crate::BackgroundImageCommand::Clear
            ))
        );
    }

    #[test]
    fn lowers_array_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nSPLIT \"a,b\", \",\", RESULTS\nARRAYSORT VALUES, BACK\nINVERTBIT FLAGS, 1\n"
                .into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(lines[0].array(), Some(crate::ArrayCommand::Split));
        assert_eq!(lines[1].array(), Some(crate::ArrayCommand::Sort));
        assert_eq!(
            lines[2].array(),
            Some(crate::ArrayCommand::Bit(crate::BitOperation::Invert))
        );
    }

    #[test]
    fn lowers_training_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nUPCHECK\nCUPCHECK TARGET\nCALLTRAIN 2\nSTOPCALLTRAIN\nDOTRAIN 1\n"
                .into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(
            lines[0].training(),
            Some(crate::TrainingCommand::ParameterUpdate { character: false })
        );
        assert_eq!(
            lines[1].training(),
            Some(crate::TrainingCommand::ParameterUpdate { character: true })
        );
        assert_eq!(lines[2].training(), Some(crate::TrainingCommand::Call));
        assert_eq!(lines[3].training(), Some(crate::TrainingCommand::Stop));
        assert_eq!(lines[4].training(), Some(crate::TrainingCommand::Execute));
    }

    #[test]
    fn lowers_output_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nPRINTBUTTONC \"start\", 0\nHTML_PRINT \"<b>x</b>\"\nHTML_PRINT_ISLAND_CLEAR\nPRINT_IMG \"title\"\nPRINT_RECT 10\n"
                .into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(
            lines[0].output(),
            Some(crate::OutputCommand::Button { column: Some(true) })
        );
        assert_eq!(lines[1].output(), Some(crate::OutputCommand::Html));
        assert_eq!(
            lines[2].output(),
            Some(crate::OutputCommand::ClearHtmlIsland)
        );
        assert_eq!(lines[3].output(), Some(crate::OutputCommand::Image));
        assert_eq!(
            lines[4].output(),
            Some(crate::OutputCommand::Shape(crate::PrintShape::Rectangle))
        );
    }

    #[test]
    fn lowers_console_style_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nALIGNMENT CENTER\nFONTBOLD\nTOOLTIP_SETCOLOR 1, 2\nSETBGCOLOR 3\nRESETCOLOR\n"
                .into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(
            lines[0].console_style(),
            Some(crate::ConsoleStyleCommand::Alignment)
        );
        assert_eq!(
            lines[1].console_style(),
            Some(crate::ConsoleStyleCommand::FontStyle {
                value: Some(1),
                add: true,
            })
        );
        assert_eq!(
            lines[2].console_style(),
            Some(crate::ConsoleStyleCommand::Tooltip(
                crate::TooltipCommand::SetColor
            ))
        );
        assert_eq!(
            lines[3].console_style(),
            Some(crate::ConsoleStyleCommand::SetColor { background: true })
        );
        assert_eq!(
            lines[4].console_style(),
            Some(crate::ConsoleStyleCommand::ResetColor { background: false })
        );
    }

    #[test]
    fn lowers_console_control_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nBREAKBUTTON\nREUSELASTLINE value\nREDRAW 1\nDRAWLINEFORM {LOCAL}\nENDNOSKIP\n"
                .into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(
            lines[0].console_control(),
            Some(crate::ConsoleControlCommand::BreakButton)
        );
        assert_eq!(
            lines[1].console_control(),
            Some(crate::ConsoleControlCommand::ReuseLastLine)
        );
        assert_eq!(
            lines[2].console_control(),
            Some(crate::ConsoleControlCommand::Redraw)
        );
        assert_eq!(
            lines[3].console_control(),
            Some(crate::ConsoleControlCommand::DrawLine(
                crate::DrawLineCommand::Form
            ))
        );
        assert_eq!(
            lines[4].console_control(),
            Some(crate::ConsoleControlCommand::NoSkip { enter: false })
        );
    }

    #[test]
    fn lowers_runtime_control_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nRESETGLOBAL\nTHROW failed\nASSERT 1\nAWAIT 10\nUPDATECHECK\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(
            lines[0].runtime_control(),
            Some(crate::RuntimeControlCommand::ResetGlobal)
        );
        assert_eq!(
            lines[1].runtime_control(),
            Some(crate::RuntimeControlCommand::Throw)
        );
        assert_eq!(
            lines[2].runtime_control(),
            Some(crate::RuntimeControlCommand::Assert)
        );
        assert_eq!(
            lines[3].runtime_control(),
            Some(crate::RuntimeControlCommand::Await)
        );
        assert_eq!(
            lines[4].runtime_control(),
            Some(crate::RuntimeControlCommand::UpdateCheck)
        );
    }

    #[test]
    fn lowers_status_output_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nPRINT_ABL TARGET\nPRINT_PALAM 0\nPRINT_ITEM\nPRINT_SHOPITEM\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(
            lines[0].status_output(),
            Some(crate::StatusOutputCommand::Character(
                crate::StatusPrint::Ability
            ))
        );
        assert_eq!(
            lines[1].status_output(),
            Some(crate::StatusOutputCommand::Character(
                crate::StatusPrint::Parameter
            ))
        );
        assert_eq!(
            lines[2].status_output(),
            Some(crate::StatusOutputCommand::Global(crate::StatusPrint::Item))
        );
        assert_eq!(
            lines[3].status_output(),
            Some(crate::StatusOutputCommand::Global(
                crate::StatusPrint::ShopItem
            ))
        );
    }

    #[test]
    fn lowers_host_commands_to_typed_specs() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nASYNCSTART \"WORK\", 1\nCLEARTEXTBOX\nSETTEXTBOX \"value\"\nGETTIME\n"
                .into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(lines[0].host(), Some(crate::HostCommand::AsyncStart));
        assert_eq!(lines[1].host(), Some(crate::HostCommand::ClearTextBox));
        assert_eq!(lines[2].host(), Some(crate::HostCommand::SetTextBox));
        assert_eq!(lines[3].host(), Some(crate::HostCommand::GetTime));
    }

    #[test]
    fn classifies_registry_and_csv_command_adapters() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nCHKDATA 0\nCSVCSTR 0, 1\nCSVNAME 0\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(lines[0].method_return(), Some(crate::ValueType::Integer));
        assert_eq!(
            lines[1].csv(),
            Some(crate::CsvCommand::Status {
                string_result: true,
            })
        );
        assert_eq!(lines[2].csv(), Some(crate::CsvCommand::Name));
    }

    #[test]
    fn lowers_control_flow_commands_to_typed_kinds() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nIF 1\nELSE\nENDIF\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(
            lines[0].control(),
            Some(crate::commands::control::ControlCommand::If)
        );
        assert_eq!(
            lines[1].control(),
            Some(crate::commands::control::ControlCommand::Else)
        );
        assert_eq!(
            lines[2].control(),
            Some(crate::commands::control::ControlCommand::EndIf)
        );
    }

    #[test]
    fn lowers_function_flow_to_typed_semantics() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nTRYCGOTOFORM %LABEL%\nTRYCJUMP TARGET\nCALLFORMF %NAME%\nRETURN\n"
                .into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert!(matches!(
            lines[0].flow(),
            Some(crate::commands::flow::FlowCommand::Goto(
                crate::commands::flow::GotoSpec {
                    dynamic: true,
                    missing: crate::commands::flow::MissingTarget::Catch,
                }
            ))
        ));
        assert!(matches!(
            lines[1].flow(),
            Some(crate::commands::flow::FlowCommand::Call(
                crate::commands::flow::CallSpec {
                    dynamic: false,
                    tail: true,
                    catches_missing: true,
                    ..
                }
            ))
        ));
        assert!(matches!(
            lines[2].flow(),
            Some(crate::commands::flow::FlowCommand::Call(
                crate::commands::flow::CallSpec {
                    dynamic: true,
                    expression_only: true,
                    ..
                }
            ))
        ));
        assert_eq!(
            lines[3].flow(),
            Some(crate::commands::flow::FlowCommand::Return(
                crate::commands::flow::ReturnKind::Procedure
            ))
        );
    }

    #[test]
    fn lowers_data_block_tokens() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nSTRDATA RESULT\nDATALIST\nDATAFORM value=%RESULT%\nENDLIST\nENDDATA\n"
                .into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(
            lines[0].data_block(),
            Some(crate::commands::data_block::DataBlockCommand::StringData)
        );
        assert_eq!(
            lines[1].data_block(),
            Some(crate::commands::data_block::DataBlockCommand::ListStart)
        );
        assert_eq!(
            lines[2].data_block(),
            Some(crate::commands::data_block::DataBlockCommand::Form)
        );
        assert_eq!(
            lines[4].data_block(),
            Some(crate::commands::data_block::DataBlockCommand::BlockEnd)
        );
    }

    #[test]
    fn preserves_event_label_source_names_for_configurable_linking() {
        let sources = vec![ProgramSource {
            path: "ERB/EVENT.ERB".into(),
            text: "@EVENTSHOP\n@SYSTEM_TITLE\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        assert_eq!(hir.functions[0].name, "EVENTSHOP");
        assert_eq!(hir.functions[0].source_name, "EVENTSHOP");
        assert_eq!(hir.functions[1].source_name, "SYSTEM_TITLE");
    }

    #[test]
    fn classifies_labels_increments_and_full_width_command_spacing() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\n$local\nARG++\nA = 1\nPRINTVL　ARG\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert!(matches!(
            &lines[0].kind,
            super::HirLineKind::Label(name) if name == "local"
        ));
        assert!(matches!(
            &lines[1].kind,
            super::HirLineKind::Increment { target, delta }
                if target == "ARG" && *delta == 1
        ));
        assert!(matches!(
            &lines[2].kind,
            super::HirLineKind::Assignment { target, value, operation }
                if target.trim() == "A" && value.trim() == "1" && operation.is_none()
        ));
        assert_eq!(lines[3].command, "PRINTVL");
        assert_eq!(lines[3].argument, "ARG");
    }

    #[test]
    fn lowers_only_top_level_assignments() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nA:(B == C) += 2\nPRINTL a=b\nS = \"a=b\"\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert!(matches!(
            &lines[0].kind,
            super::HirLineKind::Assignment { target, value, operation }
                if target == "A:(B == C)"
                    && value.trim() == "2"
                    && *operation == Some(crate::BinaryOp::Add)
        ));
        assert!(matches!(lines[1].kind, super::HirLineKind::Command));
        assert!(matches!(
            &lines[2].kind,
            super::HirLineKind::Assignment { target, value, operation }
                if target.trim() == "S" && value.trim() == "\"a=b\"" && operation.is_none()
        ));
    }

    #[test]
    fn does_not_treat_string_content_as_a_postfix_decrement() {
        let line = crate::ParsedLine {
            text: "ARGS = ----".into(),
            span: crate::Span::default(),
        };
        assert!(matches!(
            super::lower_line(&line, false).kind,
            super::HirLineKind::Assignment { ref target, ref value, .. }
                if target == "ARGS" && value.trim() == "----"
        ));
    }

    #[test]
    fn keeps_print_payloads_that_end_in_increment_tokens_as_commands() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nPRINTL -----GAMEOVER-----\nPRINTFORM  ==>\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        assert!(
            hir.functions[0]
                .lines
                .iter()
                .all(|line| matches!(line.kind, super::HirLineKind::Command))
        );
    }

    #[test]
    fn consumes_only_the_print_command_delimiter() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nPRINTFORM  ({2000,5}/{2000,5})\nPRINT   \nPRINTVL 1   \n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let lines = &hir.functions[0].lines;
        assert_eq!(lines[0].argument, " ({2000,5}/{2000,5})");
        assert_eq!(lines[1].argument, "  ");
        assert_eq!(lines[2].argument, "1");
    }

    #[test]
    fn consumes_only_the_data_command_delimiter() {
        for (command, argument) in [("DATA", "  foo"), ("DATAFORM", "  foo")] {
            let line = crate::ParsedLine {
                text: format!("{command}   foo"),
                span: crate::Span::default(),
            };
            assert_eq!(super::lower_line(&line, false).argument, argument);
        }
    }

    #[test]
    fn accepts_whitespace_around_assignment_index_colons() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nLOCAL : 901 = 1000\nPRINTL A = B\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        assert!(matches!(
            hir.functions[0].lines[0].kind,
            super::HirLineKind::Assignment { .. }
        ));
        assert!(matches!(
            hir.functions[0].lines[1].kind,
            super::HirLineKind::Command
        ));
    }

    #[test]
    fn ignores_equals_inside_quoted_assignment_indices() {
        for text in [
            r#"PALAM:"has=value" = 1"#,
            r#"PALAM:'has=value' = 1"#,
            r#"PALAM:'=value' = 1"#,
            r#"PALAM:'has\'=value' = 1"#,
        ] {
            let (target, value, operation) =
                super::split_assignment(text).expect("quoted index assignment");
            assert_eq!(target, text.split_once(" = ").unwrap().0);
            assert_eq!(value, " 1");
            assert_eq!(operation, None);
        }
        assert_eq!(
            super::split_assignment("VALUE '= SUBSTRING(TEXT, 1)"),
            Some(("VALUE '", " SUBSTRING(TEXT, 1)", None))
        );
    }

    #[test]
    fn accepts_legacy_comma_before_compound_assignment() {
        let sources = vec![ProgramSource {
            path: "legacy-assignment.erb".into(),
            text: "@MAIN\nVALUE, += 2\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let program = super::lower(&files, &sources);
        assert!(matches!(
            &program.functions[0].lines[0].kind,
            super::HirLineKind::Assignment {
                operation: Some(crate::BinaryOp::Add),
                ..
            }
        ));
    }

    #[test]
    fn accepts_a_trailing_comma_before_string_assignment() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nLOCALS:98 ,= %CALLNAME:(CFLAG:69:TARGET_NAME)%\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        assert!(matches!(
            &hir.functions[0].lines[0].kind,
            super::HirLineKind::Assignment { target, value, operation }
                if target == "LOCALS:98 ,"
                    && value.trim() == "%CALLNAME:(CFLAG:69:TARGET_NAME)%"
                    && operation.is_none()
        ));
    }

    #[test]
    fn treats_custom_drawline_patterns_as_literal_commands() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nCUSTOMDRAWLINE =\nCUSTOMDRAWLINE -\nDRAWLINE =\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        assert!(
            hir.functions[0]
                .lines
                .iter()
                .all(|line| matches!(line.kind, super::HirLineKind::Command))
        );
    }

    #[test]
    fn permits_builtin_names_as_assignment_targets() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "@VALUE\nDATA '= DT_TOXML(\"db\", SCHEMA)\n".into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        assert!(matches!(
            &hir.functions[0].lines[0].kind,
            super::HirLineKind::Assignment { target, value, operation }
                if target == "DATA '" && value.trim_start().starts_with("DT_TOXML") && operation.is_none()
        ));
        assert_eq!(
            hir.functions[0].lines[0].command_kind,
            super::HirCommand::Unknown
        );
        assert_eq!(hir.functions[0].lines[0].builtin, None);
    }

    #[test]
    fn lowers_typed_global_and_local_declarations() {
        let sources = vec![ProgramSource {
            path: "ERB/FUNC.ERB".into(),
            text: "#DIMS GLOBAL SAVEDATA LABEL, 2 = \"A\", \"B\"\n\
                   @VALUE\n\
                   #DIM REF LOCAL, 0\n"
                .into(),
            layer: 0,
        }];
        let files = [Parser.parse(0, &sources[0])];
        let hir = super::lower(&files, &sources);
        let global = &hir.declarations[0];
        assert_eq!(global.name, "LABEL");
        assert_eq!(global.value_type, crate::ValueType::String);
        assert_eq!(global.dimensions, [2]);
        assert!(global.global);
        assert!(global.save_data);
        assert_eq!(global.initial_values, ["\"A\"", "\"B\""]);
        assert_eq!(global.source, 0);

        let local = &hir.functions[0].declarations[0];
        assert_eq!(local.name, "LOCAL");
        assert_eq!(local.value_type, crate::ValueType::Integer);
        assert_eq!(local.dimensions, [0]);
        assert!(local.reference);
        assert!(!local.global);
    }
}
