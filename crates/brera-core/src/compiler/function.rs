use super::{
    Compiler,
    control_flow::{
        ConditionalCommand, ControlFlowState, LoopCommand, SelectCommand, patch_conditional,
        scalar_target,
    },
    function_call::FunctionCallContext,
    function_catch::CatchBoundary,
};
use crate::{Diagnostic, FunctionId, Instruction, NameMap};

impl Compiler {
    pub(super) fn compile_function(
        &mut self,
        function_id: FunctionId,
        function: &crate::hir::HirFunction,
        functions: &NameMap<String, FunctionId>,
        return_types: &[Option<crate::ValueType>],
        code: &mut super::CodeBuffer,
    ) -> Result<(Vec<crate::LocalLabel>, Vec<u32>), ()> {
        let mut flow_state = ControlFlowState::new(function_id);
        let check_full_width = self.project_config.runtime_flag("CompatiErrorLine")
            && !self.project_config.runtime_flag("SystemAllowFullSpace");
        let ignore_case = self.project_config.runtime_flag("IgnoreCase");
        macro_rules! reject_line {
            ($start:expr, $diagnostic_start:expr, $span:expr, $pending_skip:expr, $kind:expr) => {{
                let ordinary_statement = matches!($kind,
                    crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::Return(_)))
                    || matches!($kind,
                        crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::Call(spec)) if !spec.catches_missing);
                let allowed: &[&str] = if ordinary_statement {
                    &["E_CALLFORM_ARGS", "E_BEGIN_PHASE", "E_FULLWIDTH_SPACE", "E_CASE", "E_RETURN_ARGS", "E_EXPR_TRAILING", "E_EXPR_VALUE", "E_EXPR_CALL_PAREN", "E_EXPR_IDENTIFIER"]
                } else {
                    &["E_CALLFORM_ARGS", "E_BEGIN_PHASE", "E_FULLWIDTH_SPACE", "E_CASE"]
                };
                let recovered = self.recover_error_line(
                    $diagnostic_start,
                    code,
                    $start,
                    $span,
                    allowed,
                );
                if !recovered {
                    code.truncate($start);
                }
                if let Some(index) = $pending_skip {
                    patch_conditional(code, index, code.len() as u32);
                }
                continue;
            }};
        }
        for (line_index, line) in function.lines.iter().enumerate() {
            if code.len() > crate::MAX_COMPILE_INSTRUCTIONS {
                return Err(());
            }
            if line_index < flow_state.block_skip_until {
                continue;
            }
            let pending_skip = flow_state.skip_next.take();
            let body_start = code.len();
            let diagnostic_start = self.diagnostics.len();
            if let Some(diagnostic) = flow_state.check_structure(line.command_kind, line.span) {
                self.diagnostics.push(diagnostic);
            }
            let invalid_full_width = check_full_width && line.full_width_error;
            let orphan_branch = matches!(
                line.command_kind,
                crate::hir::HirCommand::Control(crate::commands::control::ControlCommand::Case)
            ) && flow_state.select_stack.is_empty()
                || matches!(
                    line.command_kind,
                    crate::hir::HirCommand::Control(
                        crate::commands::control::ControlCommand::ElseIf
                    )
                ) && flow_state.if_stack.is_empty();
            let deferred_full_width = invalid_full_width
                && !orphan_branch
                && matches!(
                    line.command_kind,
                    crate::hir::HirCommand::Control(
                        crate::commands::control::ControlCommand::If
                            | crate::commands::control::ControlCommand::Sif
                            | crate::commands::control::ControlCommand::ElseIf
                            | crate::commands::control::ControlCommand::Case
                            | crate::commands::control::ControlCommand::While
                    )
                );
            if invalid_full_width && !deferred_full_width {
                let message = "full-width spaces are disabled by SystemAllowFullSpace";
                self.diagnostics.push(Diagnostic::warning(
                    "W_COMPAT_ERROR_LINE",
                    format!("{message} will fail when executed"),
                    line.span,
                ));
                code.push(Instruction::Fault(Box::new(crate::FaultInstruction {
                    code: "E_FULLWIDTH_SPACE".into(),
                    message: message.into(),
                    checks: Vec::new(),
                    span: line.span,
                })));
                if let Some(index) = pending_skip {
                    patch_conditional(code, index, code.len() as u32);
                }
                continue;
            }
            if deferred_full_width
                && matches!(
                    line.command_kind,
                    crate::hir::HirCommand::Control(crate::commands::control::ControlCommand::Case)
                )
            {
                flow_state.invalidate_select_dispatch();
            }
            if let crate::hir::HirLineKind::Label(label) = &line.kind {
                let label = self.variable_name_key(label);
                if label.is_empty() {
                    self.diagnostics.push(Diagnostic::error(
                        "E_LABEL_EMPTY",
                        "label name is empty",
                        line.span,
                    ));
                } else if flow_state
                    .labels
                    .insert(label.clone(), code.len() as u32)
                    .is_some()
                {
                    self.diagnostics.push(Diagnostic::error(
                        "E_LABEL_DUPLICATE",
                        format!("duplicate label {label}"),
                        line.span,
                    ));
                }
                if let Some(index) = pending_skip {
                    flow_state.skip_next = Some(index);
                }
                continue;
            }
            if let crate::hir::HirLineKind::Increment { target, delta } = &line.kind {
                let Some(target) = self.target(target, line.span) else {
                    continue;
                };
                code.push(Instruction::Add(Box::new(crate::AddInstruction {
                    target,
                    value: smallvec::smallvec![crate::ExprOp::Int(*delta)],
                    span: line.span,
                })));
                if let Some(index) = pending_skip {
                    let target = code.len() as u32;
                    patch_conditional(code, index, target);
                }
                continue;
            }
            if !ignore_case
                && line.command_kind != crate::hir::HirCommand::Unknown
                && !line.command_is_uppercase
                && matches!(&line.kind, crate::hir::HirLineKind::Command)
            {
                self.diagnostics.push(Diagnostic::error(
                    "E_COMMAND_CASE",
                    "command names are case-sensitive when IgnoreCase is disabled",
                    line.span,
                ));
                continue;
            }
            let command = &line.command;
            let arg = if deferred_full_width {
                "0"
            } else if line.argument.trim().is_empty()
                && matches!(
                    command.as_str(),
                    "PRINT_ABL"
                        | "PRINT_TALENT"
                        | "PRINT_MARK"
                        | "PRINT_EXP"
                        | "PRINT_PALAM"
                        | "CUPCHECK"
                        | "LOADDATA"
                        | "REDRAW"
                        | "CALLTRAIN"
                        | "DOTRAIN"
                        | "RESET_STAIN"
                        | "FORCEKANA"
                        | "SKIPDISP"
                        | "CLEARLINE"
                )
            {
                self.diagnostics.push(Diagnostic::warning(
                    "W_ARGUMENT_DEFAULT",
                    format!("{command} omitted its integer argument; using zero"),
                    line.span,
                ));
                "0"
            } else {
                line.argument.as_str()
            };
            let arguments = || {
                crate::argument::split(arg)
                    .into_iter()
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            };
            let tracked_builtin = line
                .builtin
                .filter(|_| tracks_runtime_instruction(line.command_kind));
            let command_start = code.len();
            if line.translation_context != 0 {
                self.translation_contexts
                    .push(crate::SourceTranslationContext {
                        source: line.span.source,
                        line: line.span.line,
                        context: line.translation_context,
                    });
            }
            self.record_builtin(line.builtin);
            match line.command_kind {
                crate::hir::HirCommand::DataBlock(
                    crate::commands::data_block::DataBlockCommand::StringData,
                ) => {
                    let Ok(end) = self.compile_string_data(
                        &function.lines,
                        line_index + 1,
                        arg,
                        code,
                        line.span,
                    ) else {
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    };
                    if let Some(end) = end {
                        flow_state.block_skip_until = end;
                    }
                }
                crate::hir::HirCommand::Print(crate::hir::HirPrint::Data(spec)) => {
                    let Ok(end) = self.compile_print_data(
                        spec,
                        &function.lines,
                        line_index + 1,
                        arg,
                        code,
                        line.span,
                    ) else {
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    };
                    if let Some(end) = end {
                        flow_state.block_skip_until = end;
                    }
                }
                crate::hir::HirCommand::DataBlock(
                    crate::commands::data_block::DataBlockCommand::ListStart
                    | crate::commands::data_block::DataBlockCommand::ListEnd
                    | crate::commands::data_block::DataBlockCommand::BlockEnd,
                ) => {
                    self.diagnostics.push(Diagnostic::error(
                        "E_DATA_BLOCK",
                        format!("{command} is only valid inside PRINTDATA or STRDATA"),
                        line.span,
                    ));
                }
                crate::hir::HirCommand::DataBlock(
                    crate::commands::data_block::DataBlockCommand::Form
                    | crate::commands::data_block::DataBlockCommand::Literal,
                ) => self.compile_command_fault(command, code, line.span),
                crate::hir::HirCommand::Print(crate::hir::HirPrint::Standard(spec)) => {
                    if !spec.debug || self.debug_mode {
                        self.compile_standard_print(spec, arg, code, line.span);
                    }
                }
                crate::hir::HirCommand::Assignment(spec) => {
                    self.compile_assignment_command(spec, arg, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::Character(spec) => {
                    self.compile_character_command(spec, command, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::DataTable(spec) => {
                    self.compile_data_table_command(spec, arg, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::Variable(spec) => {
                    self.compile_variable_command(
                        spec,
                        command,
                        arg,
                        &arguments(),
                        code,
                        line.span,
                    );
                }
                crate::hir::HirCommand::Save(spec) => {
                    self.compile_save_command(spec, command, arg, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::Array(spec) => {
                    self.compile_array_command(spec, command, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::Media(spec) => {
                    self.compile_media_command(spec, command, arg, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::Training(spec) => {
                    self.compile_training_command(spec, arg, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::Output(spec) => {
                    self.compile_output_command(spec, arg, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::ConsoleStyle(spec) => {
                    self.compile_console_style(spec, command, arg, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::ConsoleControl(spec) => {
                    self.compile_console_control(spec, command, arg, code, line.span);
                }
                crate::hir::HirCommand::RuntimeControl(spec) => {
                    self.compile_runtime_control(spec, arg, code, line.span);
                }
                crate::hir::HirCommand::StatusOutput(spec) => {
                    self.compile_status_output(spec, command, arg, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::Host(spec) => {
                    self.compile_host_command(spec, arg, code, line.span);
                }
                crate::hir::HirCommand::Reference(spec) => {
                    self.compile_reference_command(spec, command, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::Text(spec) => {
                    self.compile_text_command(spec, arg, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::Random(spec) => {
                    self.compile_random_command(spec, command, arg, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::Csv(spec) => {
                    self.compile_csv_command(
                        spec,
                        command,
                        line.builtin.expect("CSV command has a builtin id"),
                        &arguments(),
                        code,
                        line.span,
                    );
                }
                crate::hir::HirCommand::Control(crate::commands::control::ControlCommand::If) => {
                    self.compile_conditional_command(
                        ConditionalCommand::If,
                        arg,
                        &mut flow_state,
                        code,
                        line.span,
                    );
                }
                crate::hir::HirCommand::Control(crate::commands::control::ControlCommand::Sif) => {
                    self.compile_conditional_command(
                        ConditionalCommand::Sif,
                        arg,
                        &mut flow_state,
                        code,
                        line.span,
                    );
                }
                crate::hir::HirCommand::Control(
                    crate::commands::control::ControlCommand::ElseIf,
                ) => {
                    if !self.compile_conditional_command(
                        ConditionalCommand::ElseIf,
                        arg,
                        &mut flow_state,
                        code,
                        line.span,
                    ) {
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    }
                }
                crate::hir::HirCommand::Control(crate::commands::control::ControlCommand::Else) => {
                    if !self.compile_conditional_command(
                        ConditionalCommand::Else,
                        arg,
                        &mut flow_state,
                        code,
                        line.span,
                    ) {
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    }
                }
                crate::hir::HirCommand::Control(
                    crate::commands::control::ControlCommand::EndIf,
                ) => {
                    self.compile_conditional_command(
                        ConditionalCommand::EndIf,
                        arg,
                        &mut flow_state,
                        code,
                        line.span,
                    );
                }
                crate::hir::HirCommand::Control(
                    crate::commands::control::ControlCommand::SelectCase,
                ) => {
                    self.compile_select_command(
                        SelectCommand::Start,
                        arg,
                        &mut flow_state,
                        code,
                        line.span,
                    );
                }
                crate::hir::HirCommand::Control(crate::commands::control::ControlCommand::Case) => {
                    if !self.compile_select_command(
                        SelectCommand::Case,
                        arg,
                        &mut flow_state,
                        code,
                        line.span,
                    ) {
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    }
                }
                crate::hir::HirCommand::Control(
                    crate::commands::control::ControlCommand::CaseElse,
                ) => {
                    if !self.compile_select_command(
                        SelectCommand::Else,
                        arg,
                        &mut flow_state,
                        code,
                        line.span,
                    ) {
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    }
                }
                crate::hir::HirCommand::Control(
                    crate::commands::control::ControlCommand::EndSelect,
                ) => {
                    if !self.compile_select_command(
                        SelectCommand::End,
                        arg,
                        &mut flow_state,
                        code,
                        line.span,
                    ) {
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    }
                }
                crate::hir::HirCommand::Control(
                    command @ (crate::commands::control::ControlCommand::For
                    | crate::commands::control::ControlCommand::Next
                    | crate::commands::control::ControlCommand::Repeat
                    | crate::commands::control::ControlCommand::Rend
                    | crate::commands::control::ControlCommand::While
                    | crate::commands::control::ControlCommand::Wend
                    | crate::commands::control::ControlCommand::Do
                    | crate::commands::control::ControlCommand::Loop
                    | crate::commands::control::ControlCommand::Break
                    | crate::commands::control::ControlCommand::Continue),
                ) => {
                    let command = match command {
                        crate::commands::control::ControlCommand::For => LoopCommand::For,
                        crate::commands::control::ControlCommand::Next => LoopCommand::Next,
                        crate::commands::control::ControlCommand::Repeat => LoopCommand::Repeat,
                        crate::commands::control::ControlCommand::Rend => LoopCommand::Rend,
                        crate::commands::control::ControlCommand::While => LoopCommand::While,
                        crate::commands::control::ControlCommand::Wend => LoopCommand::Wend,
                        crate::commands::control::ControlCommand::Do => LoopCommand::Do,
                        crate::commands::control::ControlCommand::Loop => LoopCommand::Loop,
                        crate::commands::control::ControlCommand::Break => LoopCommand::Break,
                        crate::commands::control::ControlCommand::Continue => LoopCommand::Continue,
                        _ => unreachable!(),
                    };
                    if !self.compile_loop_command(
                        command,
                        arg,
                        &arguments(),
                        &mut flow_state,
                        code,
                        line.span,
                    ) {
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    }
                }
                crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::Goto(spec)) => {
                    self.compile_function_jump(
                        spec,
                        arg,
                        command,
                        &mut flow_state,
                        code,
                        line.span,
                    );
                }
                crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::TryList(kind)) => {
                    let block =
                        self.collect_try_list(&function.lines, line_index + 1, kind, command);
                    let Some(end) = block.end else {
                        self.diagnostics.push(Diagnostic::error(
                            "E_TRYLIST_UNCLOSED",
                            format!("{command} block is not closed"),
                            line.span,
                        ));
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    };
                    flow_state.block_skip_until = end;
                    self.compile_try_list(kind, block.candidates, code);
                }
                crate::hir::HirCommand::Flow(
                    crate::commands::flow::FlowCommand::TryListItem
                    | crate::commands::flow::FlowCommand::TryListEnd,
                ) => {
                    self.diagnostics.push(Diagnostic::error(
                        "E_TRYLIST_ORPHAN",
                        format!("{command} has no matching TRYLIST block"),
                        line.span,
                    ));
                }
                crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::Call(spec)) => {
                    if !self.compile_function_call(
                        spec,
                        FunctionCallContext {
                            argument: arg,
                            command,
                            functions,
                            return_types,
                            span: line.span,
                        },
                        &mut flow_state,
                        code,
                    ) {
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    }
                }
                crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::Catch) => {
                    if !self.compile_function_catch(
                        CatchBoundary::Catch,
                        &mut flow_state,
                        code,
                        line.span,
                    ) {
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    }
                }
                crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::EndCatch) => {
                    if !self.compile_function_catch(
                        CatchBoundary::End,
                        &mut flow_state,
                        code,
                        line.span,
                    ) {
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    }
                }
                crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::Begin(target)) => {
                    let phase = arg.trim().to_uppercase();
                    let Some(target) = target else {
                        self.diagnostics.push(Diagnostic::error(
                            "E_BEGIN_PHASE",
                            format!("unknown {command} phase {phase}"),
                            line.span,
                        ));
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    };
                    let mut target = target;
                    target.force = command.eq_ignore_ascii_case("FORCE_BEGIN");
                    self.compile_begin(target, command, &phase, functions, code, line.span);
                }
                crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::CallEvent) => {
                    if crate::hir::is_event_label(
                        &self.project_config.function_name_key(&function.source_name),
                    ) && !self.project_config.runtime_flag("CompatiCallEvent")
                    {
                        self.diagnostics.push(Diagnostic::error(
                            "E_CALLEVENT_NESTED",
                            "CALLEVENT cannot be used inside an event function",
                            line.span,
                        ));
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    }
                    let raw = self.project_config.function_name_key(arg.trim());
                    if raw.is_empty() {
                        self.diagnostics.push(Diagnostic::error(
                            "E_CALLEVENT_ARGS",
                            "CALLEVENT requires an event name",
                            line.span,
                        ));
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    }
                    if let Some(function) = functions.get(&raw) {
                        if crate::hir::is_event_label(&raw) {
                            code.push(Instruction::CallEvent {
                                function: *function,
                                span: line.span,
                            });
                        } else {
                            code.push(Instruction::Fault(Box::new(crate::FaultInstruction {
                                code: "E_CALLEVENT_TARGET".into(),
                                message: format!("{raw} is not an event function"),
                                checks: Vec::new(),
                                span: line.span,
                            })));
                        }
                    }
                }
                crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::Return(kind)) => {
                    let compiled = self.compile_function_return(
                        kind,
                        function.return_type,
                        arg,
                        &arguments(),
                        code,
                        line.span,
                    );
                    if !compiled {
                        reject_line!(
                            body_start,
                            diagnostic_start,
                            line.span,
                            pending_skip,
                            line.command_kind
                        );
                    }
                }
                crate::hir::HirCommand::Input(spec) => {
                    self.compile_input_command(spec, command, arg, &arguments(), code, line.span);
                }
                crate::hir::HirCommand::Graphics(spec) => {
                    self.compile_graphics_command(
                        spec,
                        command,
                        arg,
                        &arguments(),
                        code,
                        line.span,
                    );
                }
                crate::hir::HirCommand::MethodReturn(return_type) => {
                    let expression = format!("{command}({arg})");
                    if let Some(value) = self.expr(&expression, line.span) {
                        let result = match return_type {
                            crate::ValueType::Integer => self.variables.intern("RESULT"),
                            crate::ValueType::String => self.variables.intern("RESULTS"),
                        };
                        code.push(Instruction::Set(std::sync::Arc::new(
                            crate::SetInstruction {
                                target: scalar_target(result),
                                value,
                                span: line.span,
                            },
                        )));
                    }
                }
                crate::hir::HirCommand::Unknown
                    if matches!(line.kind, crate::hir::HirLineKind::Assignment { .. }) =>
                {
                    self.record_builtin(crate::builtin("SET").map(|spec| spec.id));
                    let crate::hir::HirLineKind::Assignment {
                        target,
                        value,
                        operation,
                    } = &line.kind
                    else {
                        unreachable!()
                    };
                    self.compile_assignment_parts(target, value, *operation, line.span, code);
                }
                _ => {
                    if line.builtin.is_some_and(|builtin| {
                        self.compile_expression_command(builtin, arg, code, line.span)
                    }) {
                        // Expression statements store their result in the matching result variable.
                    } else if command
                        .chars()
                        .all(|value| !value.is_alphanumeric() && value != '_')
                    {
                        self.diagnostics.push(Diagnostic::warning(
                            "W_PUNCTUATION_LINE",
                            "punctuation-only source line is ignored",
                            line.span,
                        ));
                    } else {
                        self.compile_command_fault(command, code, line.span);
                    }
                }
            }
            if deferred_full_width {
                self.deferred_line_errors.push(Diagnostic::error(
                    "E_FULLWIDTH_SPACE",
                    "full-width spaces are disabled by SystemAllowFullSpace",
                    line.span,
                ));
            }
            if matches!(
                line.command_kind,
                crate::hir::HirCommand::Print(crate::hir::HirPrint::Standard(_))
                    | crate::hir::HirCommand::Assignment(_)
                    | crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::Return(_))
            ) || matches!(line.kind, crate::hir::HirLineKind::Assignment { .. })
                || matches!(line.command_kind, crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::Call(spec)) if !spec.catches_missing)
            {
                self.recover_error_line(
                    diagnostic_start,
                    code,
                    body_start,
                    line.span,
                    &[
                        "E_FORM_UNCLOSED",
                        "E_EXPR_TRAILING",
                        "E_EXPR_VALUE",
                        "E_EXPR_CALL_PAREN",
                        "E_EXPR_IDENTIFIER",
                        "E_ASSIGN_TARGET",
                        "E_FULLWIDTH_SPACE",
                        "E_BUILTIN_ARITY",
                        "E_EXPR_DEPTH",
                    ],
                );
            }
            if code.len() > command_start {
                if let Some(builtin) = tracked_builtin {
                    self.builtin_sites.push((body_start as u32, builtin));
                }
            } else if command_start > body_start {
                code.truncate(body_start);
            }
            if let Some(index) = pending_skip {
                if body_start == code.len() {
                    self.diagnostics.push(Diagnostic::warning(
                        "W_SIF_NOOP",
                        "SIF body resolves to a no-op",
                        line.span,
                    ));
                    let target = code.len() as u32 + 1;
                    code.push(Instruction::Jump {
                        target,
                        span: line.span,
                    });
                }
                let target = code.len() as u32;
                patch_conditional(code, index, target);
            }
        }
        if code.len() > crate::MAX_COMPILE_INSTRUCTIONS {
            return Err(());
        }
        let temporary_ids = std::mem::take(&mut flow_state.temporary_ids);
        Ok((
            self.finish_control_flow(function.span, flow_state, code),
            temporary_ids,
        ))
    }
}

fn tracks_runtime_instruction(command: crate::hir::HirCommand) -> bool {
    !matches!(
        command,
        crate::hir::HirCommand::Control(
            crate::commands::control::ControlCommand::EndIf
                | crate::commands::control::ControlCommand::EndSelect
                | crate::commands::control::ControlCommand::Do
        ) | crate::hir::HirCommand::Flow(crate::commands::flow::FlowCommand::EndCatch)
    )
}
