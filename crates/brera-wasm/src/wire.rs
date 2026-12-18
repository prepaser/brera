use brera_core::{
    Diagnostic, ProgramLayoutIssue, ProjectConfig, ProjectConfigDefault, ProjectConfigValue,
    Severity, project_config_spec,
};
use brera_vm::{AsyncTaskEvent, HotReloadError};

use super::protocol_generated::{
    CompileDiagnostic, CompileStats, ConsoleDisplay, ReloadIssue, Response,
    SkippedFunctionDiagnostic,
};

pub(crate) fn task_event(event: AsyncTaskEvent) -> Response {
    match event {
        AsyncTaskEvent::Running => Response::TaskEvent {
            state: "running".into(),
            value: None,
            fault: None,
        },
        AsyncTaskEvent::HostRequest { id, request } => Response::TaskHostRequest { id, request },
        AsyncTaskEvent::Complete(value) => Response::TaskEvent {
            state: "complete".into(),
            value: Some(value),
            fault: None,
        },
        AsyncTaskEvent::Fault(fault) => Response::TaskEvent {
            state: "fault".into(),
            value: None,
            fault: Some(fault),
        },
        AsyncTaskEvent::Cancelled => Response::TaskEvent {
            state: "cancelled".into(),
            value: None,
            fault: None,
        },
    }
}

pub(crate) fn is_terminal_task_event(event: &AsyncTaskEvent) -> bool {
    !matches!(
        event,
        AsyncTaskEvent::Running | AsyncTaskEvent::HostRequest { .. }
    )
}

pub(crate) fn diagnostic(diagnostic: &Diagnostic) -> CompileDiagnostic {
    CompileDiagnostic {
        severity: match diagnostic.severity {
            Severity::Error => "error",
            Severity::Warning => "warning",
        }
        .into(),
        code: diagnostic.code.clone(),
        message: diagnostic.message.clone(),
        span: diagnostic.span,
    }
}

pub(crate) fn compile_stats(stats: &brera_core::CompileStats) -> CompileStats {
    CompileStats {
        source_count: stats.source_count,
        source_bytes: stats.source_bytes,
        function_count: stats.function_count,
        callable_functions: stats.callable_functions,
        skipped_functions: stats.skipped_functions,
        instruction_count: stats.instruction_count,
    }
}

pub(crate) fn console_display(config: &ProjectConfig) -> ConsoleDisplay {
    ConsoleDisplay {
        window_x: resolved_config_int(config, "WindowX"),
        window_y: resolved_config_int(config, "WindowY"),
        font_size: resolved_config_int(config, "FontSize"),
        line_height: resolved_config_int(config, "LineHeight"),
        sizable_window: resolved_config_int(config, "SizableWindow") != 0,
        button_wrap: resolved_config_int(config, "ButtonWrap") != 0,
        legacy_linefeed: resolved_config_int(config, "CompatiLinefeedAs1739") != 0,
        max_log: resolved_config_int(config, "MaxLog").max(500),
        use_mouse: resolved_config_int(config, "UseMouse") != 0,
        use_key_macro: resolved_config_int(config, "UseKeyMacro") != 0,
        font_name: config.font_name.clone(),
        draw_line_string: config.draw_line_string.clone(),
        foreground_color: config.foreground_color,
        background_color: config.background_color,
    }
}

fn resolved_config_int(config: &ProjectConfig, key: &str) -> i32 {
    let value = config
        .runtime_values
        .get(key)
        .and_then(|value| match value {
            ProjectConfigValue::Int(value) => Some(*value),
            ProjectConfigValue::String(_) => None,
        })
        .or_else(|| {
            project_config_spec(key).and_then(|spec| match spec.default {
                ProjectConfigDefault::Int(value) => Some(value),
                ProjectConfigDefault::String(_) => None,
            })
        })
        .unwrap_or_default();
    value.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

pub(crate) fn skipped_functions(
    skipped: &[brera_core::SkippedFunction],
) -> Vec<SkippedFunctionDiagnostic> {
    skipped
        .iter()
        .map(|function| SkippedFunctionDiagnostic {
            name: function.name.clone(),
            span: function.span,
            diagnostics: function.diagnostics.iter().map(diagnostic).collect(),
        })
        .collect()
}

pub(crate) fn reload_issues(error: &HotReloadError) -> Vec<ReloadIssue> {
    let HotReloadError::Layout(issues) = error else {
        return Vec::new();
    };
    issues.iter().map(reload_issue).collect()
}

fn reload_issue(issue: &ProgramLayoutIssue) -> ReloadIssue {
    match issue {
        ProgramLayoutIssue::Profile { current, candidate } => ReloadIssue {
            kind: "profile".into(),
            index: None,
            current: Some(format!("{current:?}")),
            candidate: Some(format!("{candidate:?}")),
        },
        ProgramLayoutIssue::SourceCount { current, candidate } => ReloadIssue {
            kind: "sourceCount".into(),
            index: None,
            current: Some(current.to_string()),
            candidate: Some(candidate.to_string()),
        },
        ProgramLayoutIssue::Source {
            index,
            current,
            candidate,
        } => ReloadIssue {
            kind: "source".into(),
            index: Some(*index),
            current: Some(current.clone()),
            candidate: Some(candidate.clone()),
        },
        ProgramLayoutIssue::VariableCount { current, candidate } => ReloadIssue {
            kind: "variableCount".into(),
            index: None,
            current: Some(current.to_string()),
            candidate: Some(candidate.to_string()),
        },
        ProgramLayoutIssue::Variable {
            index,
            current,
            candidate,
        } => ReloadIssue {
            kind: "variable".into(),
            index: Some(*index),
            current: Some(format!("{current:?}")),
            candidate: Some(format!("{candidate:?}")),
        },
        ProgramLayoutIssue::FunctionCount { current, candidate } => ReloadIssue {
            kind: "functionCount".into(),
            index: None,
            current: Some(current.to_string()),
            candidate: Some(candidate.to_string()),
        },
        ProgramLayoutIssue::Function {
            index,
            current,
            candidate,
        } => ReloadIssue {
            kind: "function".into(),
            index: Some(*index),
            current: Some(format!("{current:?}")),
            candidate: Some(format!("{candidate:?}")),
        },
        ProgramLayoutIssue::State { component } => ReloadIssue {
            kind: "state".into(),
            index: None,
            current: Some(component.clone()),
            candidate: None,
        },
    }
}
