use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::Path,
    process::ExitCode,
    time::Instant,
};

use brera_core::{
    CompatibilityProfile, EraString, ProgramBundle, ProgramSource, Value, compile_bundle,
};
use brera_vm::{InputKind, OutputOp, Vm, VmEvent};
use serde::{Deserialize, Serialize};

const FIXTURE_VERSION: u32 = 1;
const TRACE_VERSION: u32 = 1;
const DEFAULT_MAX_INSTRUCTIONS: u64 = 10_000_000;
const DEFAULT_MAX_OUTPUT_BYTES: usize = 8 * 1024 * 1024;
const DEFAULT_TIMEOUT_MS: u64 = 30_000;
const MIN_MAX_OUTPUT_BYTES: usize = 512;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Fixture {
    #[serde(default = "fixture_version")]
    version: u32,
    #[serde(default = "default_entry")]
    entry: String,
    sources: Vec<ProgramSource>,
    #[serde(default)]
    inputs: Vec<serde_json::Value>,
    #[serde(default)]
    inspect: Vec<String>,
    #[serde(default)]
    gamebase_version_defined: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Trace {
    version: u32,
    runtime: &'static str,
    status: &'static str,
    output_lines: Vec<String>,
    output_line_units: Vec<Vec<u16>>,
    output_ops: Vec<serde_json::Value>,
    input_kinds: Vec<&'static str>,
    inputs: Vec<TraceValue>,
    variables: BTreeMap<String, TraceValue>,
    fault: Option<TraceFault>,
    host_request: Option<serde_json::Value>,
    quit: Option<TraceQuit>,
}

#[derive(Serialize, Debug, Eq, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase")]
enum TraceValue {
    Empty,
    Int { value: String },
    String { units: Vec<u16> },
}

#[derive(Serialize)]
struct TraceFault {
    code: String,
    message: String,
}

#[derive(Serialize, Debug, Eq, PartialEq)]
#[serde(rename_all = "camelCase")]
struct TraceQuit {
    restart: bool,
    confirm: bool,
}

#[derive(Clone, Copy)]
struct Limits {
    max_instructions: u64,
    max_output_bytes: usize,
    timeout_ms: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_instructions: DEFAULT_MAX_INSTRUCTIONS,
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
            timeout_ms: DEFAULT_TIMEOUT_MS,
        }
    }
}

impl Limits {
    fn parse(args: &[String]) -> Result<Self, String> {
        let mut limits = Self::default();
        let mut index = 0;
        while index < args.len() {
            let name = &args[index];
            let value = args
                .get(index + 1)
                .ok_or_else(|| format!("missing value for {name}"))?;
            match name.as_str() {
                "--max-instructions" => {
                    limits.max_instructions = positive(value, name)?;
                }
                "--max-output-bytes" => {
                    limits.max_output_bytes = usize::try_from(positive(value, name)?)
                        .map_err(|_| format!("invalid value for {name}: {value}"))?;
                    if limits.max_output_bytes < MIN_MAX_OUTPUT_BYTES {
                        return Err(format!("{name} must be at least {MIN_MAX_OUTPUT_BYTES}"));
                    }
                }
                "--timeout-ms" => {
                    limits.timeout_ms = positive(value, name)?;
                }
                _ => return Err(format!("unknown trace option {name}")),
            }
            index += 2;
        }
        Ok(limits)
    }
}

#[derive(Default)]
struct OutputBudget {
    bytes: usize,
}

impl OutputBudget {
    fn add(&mut self, amount: usize, limit: usize) -> Result<(), &'static str> {
        let Some(bytes) = self.bytes.checked_add(amount) else {
            return Err("trace output exceeded byte limit");
        };
        if bytes > limit {
            return Err("trace output exceeded byte limit");
        }
        self.bytes = bytes;
        Ok(())
    }
}

#[derive(Default)]
struct TraceOutput {
    lines: Vec<String>,
    line_units: Vec<Vec<u16>>,
    ops: Vec<serde_json::Value>,
    line: String,
    units: Vec<u16>,
    budget: OutputBudget,
}

impl TraceOutput {
    fn append(&mut self, ops: &[OutputOp], limit: usize) -> Result<(), &'static str> {
        for op in ops {
            if self.budget.bytes.saturating_add(output_op_lower_bound(op)) > limit {
                return Err("trace output exceeded byte limit");
            }
            let trace_op = trace_output_op(op).map_err(|_| "trace output serialization failed")?;
            let size_limit = limit.saturating_sub(self.budget.bytes).saturating_sub(1);
            let size = serialized_json_size(&trace_op, size_limit)
                .map_err(|_| "trace output exceeded byte limit")?;
            self.budget.add(size + 1, limit)?;
            self.ops.push(trace_op);
            self.append_summary(op, limit)?;
        }
        Ok(())
    }

    fn append_summary(&mut self, op: &OutputOp, limit: usize) -> Result<(), &'static str> {
        match op {
            OutputOp::Text { text }
            | OutputOp::PlainText { text }
            | OutputOp::Button { label: text, .. }
            | OutputOp::Reuse { text } => self.append_summary_text(text, limit),
            OutputOp::SingleLine { text } => {
                self.append_summary_text(text, limit)?;
                self.finish_line(limit)
            }
            OutputOp::Newline => self.finish_line(limit),
            OutputOp::Division { ops, .. } | OutputOp::HtmlIsland { ops } => {
                for op in ops {
                    self.append_summary(op, limit)?;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    fn append_summary_text(&mut self, text: &EraString, limit: usize) -> Result<(), &'static str> {
        let raw_units = text.to_utf16();
        let summary = text.to_string_lossy();
        let encoded =
            serde_json::to_string(&summary).map_err(|_| "trace output serialization failed")?;
        self.budget.add(encoded.len().saturating_sub(2), limit)?;
        self.line.push_str(&summary);
        let units_size = raw_units
            .iter()
            .map(|unit| unit.to_string().len() + 1)
            .sum();
        self.budget.add(units_size, limit)?;
        self.units.extend(raw_units);
        Ok(())
    }

    fn finish_line(&mut self, limit: usize) -> Result<(), &'static str> {
        self.budget.add(4, limit)?;
        self.lines.push(std::mem::take(&mut self.line));
        self.line_units.push(std::mem::take(&mut self.units));
        Ok(())
    }
}

const fn fixture_version() -> u32 {
    FIXTURE_VERSION
}

fn default_entry() -> String {
    "TEST".into()
}

fn positive(value: &str, option: &str) -> Result<u64, String> {
    let parsed = value
        .parse::<u64>()
        .map_err(|_| format!("invalid value for {option}: {value}"))?;
    if parsed == 0 {
        return Err(format!("{option} must be greater than zero"));
    }
    Ok(parsed)
}

pub fn run(path: &Path, args: &[String]) -> ExitCode {
    let limits = match Limits::parse(args) {
        Ok(limits) => limits,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::from(2);
        }
    };
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("{}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };
    let fixture: Fixture = match serde_json::from_slice(&bytes) {
        Ok(fixture) => fixture,
        Err(error) => {
            eprintln!("{}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };
    if fixture.version != FIXTURE_VERSION {
        eprintln!("unsupported trace fixture version {}", fixture.version);
        return ExitCode::from(2);
    }
    let mut program = match compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        sources: fixture.sources,
        gamebase_version_defined: fixture.gamebase_version_defined,
        ..ProgramBundle::default()
    }) {
        Ok(program) => program,
        Err(diagnostics) => {
            for diagnostic in diagnostics {
                eprintln!(
                    "{}:{}:{}: {}: {}",
                    diagnostic.span.source,
                    diagnostic.span.line,
                    diagnostic.span.column,
                    diagnostic.code,
                    diagnostic.message
                );
            }
            return ExitCode::FAILURE;
        }
    };
    let entry_name = program.project_config.function_name_key(&fixture.entry);
    let Some(entry) = program
        .functions
        .iter()
        .find(|function| program.project_config.function_name_key(&function.name) == entry_name)
        .map(|function| function.id)
    else {
        eprintln!("missing trace entry {}", fixture.entry);
        return ExitCode::FAILURE;
    };
    program.entry = Some(entry);

    let mut vm = Vm::new_without_load_label(program);
    let started = Instant::now();
    let mut instructions = 0;
    let mut input_index = 0;
    let mut input_kinds = Vec::new();
    let mut inputs = Vec::new();
    let mut output = TraceOutput::default();
    let (status, fault, host_request, quit) = loop {
        if started.elapsed().as_millis() >= u128::from(limits.timeout_ms) {
            break (
                "fault",
                Some(limit_fault(
                    "E_TRACE_TIMEOUT",
                    "trace exceeded its wall-time limit",
                )),
                None,
                None,
            );
        }
        if instructions >= limits.max_instructions {
            break (
                "fault",
                Some(limit_fault(
                    "E_TRACE_INSTRUCTION_LIMIT",
                    "trace exceeded its instruction limit",
                )),
                None,
                None,
            );
        }
        instructions += 1;
        match vm.run(1) {
            VmEvent::OutputBatch { ops } => {
                if let Err(message) = output.append(&ops, limits.max_output_bytes) {
                    break (
                        "fault",
                        Some(limit_fault("E_TRACE_OUTPUT_LIMIT", message)),
                        None,
                        None,
                    );
                }
            }
            VmEvent::Yield => {}
            VmEvent::NeedInput {
                kind, generation, ..
            } => {
                let kind = input_kind(kind);
                let kind_size = kind.len() + 3;
                if output
                    .budget
                    .add(kind_size, limits.max_output_bytes)
                    .is_err()
                {
                    break (
                        "fault",
                        Some(limit_fault(
                            "E_TRACE_OUTPUT_LIMIT",
                            "trace output exceeded byte limit",
                        )),
                        None,
                        None,
                    );
                }
                input_kinds.push(kind);
                let Some(input) = fixture.inputs.get(input_index) else {
                    break (
                        "fault",
                        Some(TraceFault {
                            code: "E_TRACE_INPUT".into(),
                            message: format!("missing fixture input at index {input_index}"),
                        }),
                        None,
                        None,
                    );
                };
                let input = match input_value(input) {
                    Ok(input) => input,
                    Err(message) => {
                        break (
                            "fault",
                            Some(TraceFault {
                                code: "E_TRACE_INPUT".into(),
                                message: format!(
                                    "invalid fixture input at index {input_index}: {message}"
                                ),
                            }),
                            None,
                            None,
                        );
                    }
                };
                if output
                    .budget
                    .bytes
                    .saturating_add(value_lower_bound(&input))
                    > limits.max_output_bytes
                {
                    break (
                        "fault",
                        Some(limit_fault(
                            "E_TRACE_OUTPUT_LIMIT",
                            "trace output exceeded byte limit",
                        )),
                        None,
                        None,
                    );
                }
                let trace_input = trace_value(&input);
                let input_size_limit = limits
                    .max_output_bytes
                    .saturating_sub(output.budget.bytes)
                    .saturating_sub(1);
                let input_size = match serialized_json_size(&trace_input, input_size_limit) {
                    Ok(size) => size,
                    Err(()) => {
                        break (
                            "fault",
                            Some(limit_fault(
                                "E_TRACE_OUTPUT_LIMIT",
                                "trace output exceeded byte limit",
                            )),
                            None,
                            None,
                        );
                    }
                };
                if output
                    .budget
                    .add(input_size + 1, limits.max_output_bytes)
                    .is_err()
                {
                    break (
                        "fault",
                        Some(limit_fault(
                            "E_TRACE_OUTPUT_LIMIT",
                            "trace output exceeded byte limit",
                        )),
                        None,
                        None,
                    );
                }
                if let Err(error) = vm.resume_input(generation, input) {
                    break (
                        "fault",
                        Some(TraceFault {
                            code: error.code,
                            message: error.message.into(),
                        }),
                        None,
                        None,
                    );
                }
                inputs.push(trace_input);
                input_index += 1;
            }
            VmEvent::HostRequest { request, .. } => {
                let request_limit = limits
                    .max_output_bytes
                    .saturating_sub(output.budget.bytes)
                    .saturating_sub(1);
                let recorded = match trace_host_request_bounded(&request, request_limit) {
                    Ok((request, size)) => {
                        if output
                            .budget
                            .add(size + 1, limits.max_output_bytes)
                            .is_err()
                        {
                            break (
                                "fault",
                                Some(limit_fault(
                                    "E_TRACE_OUTPUT_LIMIT",
                                    "trace output exceeded byte limit",
                                )),
                                None,
                                None,
                            );
                        }
                        request
                    }
                    Err(TraceHostRequestError::Limit) => {
                        break (
                            "fault",
                            Some(limit_fault(
                                "E_TRACE_OUTPUT_LIMIT",
                                "trace output exceeded byte limit",
                            )),
                            None,
                            None,
                        );
                    }
                    Err(TraceHostRequestError::Serialization(message)) => {
                        break (
                            "fault",
                            Some(limit_fault("E_TRACE_SERIALIZE", &message)),
                            None,
                            None,
                        );
                    }
                };
                break (
                    "fault",
                    Some(TraceFault {
                        code: "E_TRACE_HOST".into(),
                        message: "host requests are recorded but unsupported by portable traces"
                            .into(),
                    }),
                    Some(recorded),
                    None,
                );
            }
            VmEvent::DebugPause { .. } => {
                break (
                    "fault",
                    Some(TraceFault {
                        code: "E_TRACE_DEBUG".into(),
                        message: "debugger pause is unavailable in portable traces".into(),
                    }),
                    None,
                    None,
                );
            }
            VmEvent::Quit { restart, confirm } => {
                break ("quit", None, None, Some(TraceQuit { restart, confirm }));
            }
            VmEvent::Halt { .. } => break ("halt", None, None, None),
            VmEvent::Fault { fault } => {
                break (
                    "fault",
                    Some(TraceFault {
                        code: fault.code,
                        message: fault.message.into(),
                    }),
                    None,
                    None,
                );
            }
        }
    };
    if !output.line.is_empty() && output.finish_line(limits.max_output_bytes).is_err() {
        return write_limit_trace("E_TRACE_OUTPUT_LIMIT");
    }
    let inspected = vm.inspect().into_iter().collect::<BTreeMap<_, _>>();
    let mut variables = BTreeMap::new();
    for name in fixture.inspect {
        if variables.contains_key(&name) {
            continue;
        }
        let value = inspected
            .get(&vm.program().project_config.variable_name_key(&name))
            .or_else(|| inspected.get(&name));
        if value.is_some_and(|value| {
            output.budget.bytes.saturating_add(value_lower_bound(value)) > limits.max_output_bytes
        }) {
            return write_limit_trace("E_TRACE_OUTPUT_LIMIT");
        }
        let value = value.map(trace_value).unwrap_or(TraceValue::Empty);
        let key_size_limit = limits.max_output_bytes.saturating_sub(output.budget.bytes);
        let key_size = match serialized_json_size(&name, key_size_limit) {
            Ok(size) => size,
            Err(()) => return write_limit_trace("E_TRACE_OUTPUT_LIMIT"),
        };
        let value_size_limit = key_size_limit.saturating_sub(key_size).saturating_sub(1);
        let size = match serialized_json_size(&value, value_size_limit) {
            Ok(size) => size,
            Err(()) => return write_limit_trace("E_TRACE_OUTPUT_LIMIT"),
        };
        if output
            .budget
            .add(size + key_size + 1, limits.max_output_bytes)
            .is_err()
        {
            return write_limit_trace("E_TRACE_OUTPUT_LIMIT");
        }
        variables.insert(name, value);
    }
    let trace = Trace {
        version: TRACE_VERSION,
        runtime: "brera",
        status,
        output_lines: output.lines,
        output_line_units: output.line_units,
        output_ops: output.ops,
        input_kinds,
        inputs,
        variables,
        fault,
        host_request,
        quit,
    };
    match serde_json::to_string(&trace) {
        Ok(value) if value.len().saturating_add(1) <= limits.max_output_bytes => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Ok(_) => write_limit_trace("E_TRACE_OUTPUT_LIMIT"),
        Err(error) => {
            eprintln!("trace serialization failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn write_limit_trace(code: &str) -> ExitCode {
    let trace = Trace {
        version: TRACE_VERSION,
        runtime: "brera",
        status: "fault",
        output_lines: Vec::new(),
        output_line_units: Vec::new(),
        output_ops: Vec::new(),
        input_kinds: Vec::new(),
        inputs: Vec::new(),
        variables: BTreeMap::new(),
        fault: Some(limit_fault(code, "trace output exceeded byte limit")),
        host_request: None,
        quit: None,
    };
    match serde_json::to_string(&trace) {
        Ok(value) => {
            println!("{value}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("trace serialization failed: {error}");
            ExitCode::FAILURE
        }
    }
}

fn limit_fault(code: &str, message: &str) -> TraceFault {
    TraceFault {
        code: code.into(),
        message: message.into(),
    }
}

fn output_op_lower_bound(op: &OutputOp) -> usize {
    fn string_size(value: &str) -> usize {
        value.len()
    }
    fn era_size(value: &EraString) -> usize {
        era_string_lower_bound(value)
    }
    match op {
        OutputOp::Text { text }
        | OutputOp::PlainText { text }
        | OutputOp::DebugText { text }
        | OutputOp::SingleLine { text }
        | OutputOp::Reuse { text } => era_size(text),
        OutputOp::Button { label, value } => {
            era_size(label).saturating_add(value_lower_bound(value))
        }
        OutputOp::ButtonGroup { value } => value.as_ref().map_or(0, value_lower_bound),
        OutputOp::Rule { pattern } => pattern.as_deref().map_or(0, string_size),
        OutputOp::Font { name } => name.as_deref().map_or(0, string_size),
        OutputOp::Alignment { value } => string_size(value),
        OutputOp::Image {
            source,
            button_source,
            mapping_source,
            alt,
            value,
            ..
        } => string_size(source)
            .saturating_add(button_source.as_deref().map_or(0, string_size))
            .saturating_add(mapping_source.as_deref().map_or(0, string_size))
            .saturating_add(string_size(alt))
            .saturating_add(value.as_ref().map_or(0, value_lower_bound)),
        OutputOp::Rectangle { alt, value, .. } => {
            string_size(alt).saturating_add(value.as_ref().map_or(0, value_lower_bound))
        }
        OutputOp::Division { head, ops, .. } => {
            string_size(head).saturating_add(lower_sum(ops.iter().map(output_op_lower_bound)))
        }
        OutputOp::HtmlIsland { ops } => lower_sum(ops.iter().map(output_op_lower_bound)),
        OutputOp::Tooltip { content, font, .. } => content
            .as_deref()
            .map_or(0, string_size)
            .saturating_add(string_size(font)),
        _ => 0,
    }
}

fn trace_output_op(op: &OutputOp) -> Result<serde_json::Value, serde_json::Error> {
    let mut output = serde_json::to_value(op)?;
    let Some(object) = output.as_object_mut() else {
        return Ok(output);
    };
    match op {
        OutputOp::Text { text }
        | OutputOp::PlainText { text }
        | OutputOp::DebugText { text }
        | OutputOp::SingleLine { text }
        | OutputOp::Reuse { text } => {
            object.insert("text".into(), trace_string(text));
        }
        OutputOp::Button { label, value } => {
            object.insert("label".into(), trace_string(label));
            object.insert("value".into(), trace_value_json(value));
        }
        OutputOp::ButtonGroup { value } => {
            object.insert(
                "value".into(),
                value
                    .as_ref()
                    .map_or(serde_json::Value::Null, trace_value_json),
            );
        }
        OutputOp::Image { value, .. } | OutputOp::Rectangle { value, .. } => {
            object.insert(
                "value".into(),
                value
                    .as_ref()
                    .map_or(serde_json::Value::Null, trace_value_json),
            );
        }
        OutputOp::Division { ops, .. } | OutputOp::HtmlIsland { ops } => {
            object.insert(
                "ops".into(),
                serde_json::Value::Array(
                    ops.iter()
                        .map(trace_output_op)
                        .collect::<Result<Vec<_>, _>>()?,
                ),
            );
        }
        OutputOp::Tooltip { font_size, .. } => {
            object.insert(
                "fontSize".into(),
                serde_json::json!({
                    "type": "integer",
                    "value": font_size.to_string(),
                }),
            );
        }
        _ => {}
    }
    Ok(output)
}

fn trace_string(value: &EraString) -> serde_json::Value {
    serde_json::json!({ "type": "string", "units": value.to_utf16() })
}

fn trace_value(value: &Value) -> TraceValue {
    match value {
        Value::Empty => TraceValue::Empty,
        Value::Int(value) => TraceValue::Int {
            value: value.to_string(),
        },
        Value::Text(value) => TraceValue::String {
            units: value.to_utf16(),
        },
    }
}

fn trace_value_json(value: &Value) -> serde_json::Value {
    match value {
        Value::Empty => serde_json::json!({ "type": "empty" }),
        Value::Int(value) => {
            serde_json::json!({ "type": "int", "value": value.to_string() })
        }
        Value::Text(value) => {
            serde_json::json!({ "type": "string", "units": value.to_utf16() })
        }
    }
}

struct SizeLimitWriter {
    bytes: usize,
    limit: usize,
}

impl Write for SizeLimitWriter {
    fn write(&mut self, buffer: &[u8]) -> io::Result<usize> {
        let Some(bytes) = self.bytes.checked_add(buffer.len()) else {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "serialized trace value exceeded byte limit",
            ));
        };
        if bytes > self.limit {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "serialized trace value exceeded byte limit",
            ));
        }
        self.bytes = bytes;
        Ok(buffer.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn serialized_json_size<T: Serialize>(value: &T, limit: usize) -> Result<usize, ()> {
    let mut writer = SizeLimitWriter { bytes: 0, limit };
    serde_json::to_writer(&mut writer, value).map_err(|_| ())?;
    Ok(writer.bytes)
}

enum TraceHostRequestError {
    Limit,
    Serialization(String),
}

fn host_request_lower_bound(request: &brera_vm::HostRequest) -> usize {
    use brera_vm::HostRequest as H;

    match request {
        H::ReadFile { path }
        | H::ListFiles { path, .. }
        | H::DirectoryExists { path }
        | H::FileExists { path }
        | H::DeleteFile { path }
        | H::ReadSaveHeader { path, .. }
        | H::ReadSaveData { path }
        | H::ReadGlobalData { path }
        | H::ReadDataFile { path, .. } => path.len(),
        H::WriteFile { path, data } => path.len().saturating_add(data.len()),
        H::WriteDataFile { path, document, .. } | H::WriteSaveData { path, document, .. } => path
            .len()
            .saturating_add(save_document_lower_bound(document)),
        H::HtmlLayout { html, .. } => html.len(),
        H::OutputLog {
            path,
            title,
            version,
            ..
        } => lower_sum([path.len(), title.len(), version.len()]),
        H::LineString { pattern } => pattern.len(),
        H::ClientSize { dimension } | H::MousePosition { dimension } => dimension.len(),
        H::TextBox { text, .. } => text.as_deref().map_or(0, str::len),
        H::FontAvailable { name }
        | H::SpriteCreated { name, .. }
        | H::RemoveBackgroundImage { name } => name.len(),
        H::SpriteState { name, property } => name.len().saturating_add(property.len()),
        H::UpdateCheck { url, version } => url.len().saturating_add(version.len()),
        H::Audio { path, .. } => path.as_deref().map_or(0, str::len),
        H::SetBackgroundImage { name, .. } => name.len(),
        H::Graphics { arguments, .. } => lower_sum(arguments.iter().map(value_lower_bound)),
        H::AsyncStart {
            function,
            arguments,
        } => function
            .len()
            .saturating_add(lower_sum(arguments.iter().map(value_lower_bound))),
        H::SharedMemoryAllocate { element_type, .. } => element_type.len(),
        _ => 0,
    }
}

fn save_document_lower_bound(document: &brera_vm::SaveDocument) -> usize {
    let characters = document
        .characters
        .iter()
        .flatten()
        .map(save_entry_lower_bound);
    let variables = document.variables.iter().map(save_entry_lower_bound);
    let user_variables = document
        .user_character_variables
        .iter()
        .map(|value| value.len().saturating_add(1));
    document
        .description
        .len()
        .saturating_add(lower_sum(characters))
        .saturating_add(lower_sum(variables))
        .saturating_add(lower_sum(user_variables))
}

fn save_entry_lower_bound(entry: &brera_vm::SaveEntry) -> usize {
    entry
        .key
        .len()
        .saturating_add(save_payload_lower_bound(&entry.value))
        .saturating_add(1)
}

fn save_payload_lower_bound(payload: &brera_vm::SavePayload) -> usize {
    use brera_vm::SavePayload as P;

    match payload {
        P::Int(_) => 1,
        P::IntArray { dimensions, values } => dimensions.len().saturating_add(values.len()),
        P::SparseIntArray {
            dimensions,
            default_ranges,
            values,
            ..
        } => dimensions
            .len()
            .saturating_add(1)
            .saturating_add(lower_sum(
                default_ranges
                    .iter()
                    .map(|range| range.dimensions.len().saturating_add(1)),
            ))
            .saturating_add(values.len()),
        P::LegacyIntArray { dimensions, rows } => dimensions.len().saturating_add(lower_sum(
            rows.iter()
                .map(|row| row.coordinates.len().saturating_add(row.values.len())),
        )),
        P::String(value) => era_string_lower_bound(value),
        P::StringArray { dimensions, values } => dimensions.len().saturating_add(lower_sum(
            values
                .iter()
                .map(|value| era_string_lower_bound(value).saturating_add(1)),
        )),
        P::SparseStringArray {
            dimensions,
            default,
            default_ranges,
            values,
        } => dimensions
            .len()
            .saturating_add(era_string_lower_bound(default))
            .saturating_add(lower_sum(default_ranges.iter().map(|range| {
                range
                    .dimensions
                    .len()
                    .saturating_add(era_string_lower_bound(&range.value))
                    .saturating_add(1)
            })))
            .saturating_add(lower_sum(
                values
                    .iter()
                    .map(|(_, value)| era_string_lower_bound(value).saturating_add(1)),
            )),
        P::Map(values) => lower_sum(values.iter().map(|(key, value)| {
            era_string_lower_bound(key)
                .saturating_add(era_string_lower_bound(value))
                .saturating_add(1)
        })),
        P::Xml(value) => value.len(),
        P::DataTable { schema, data } => schema.len().saturating_add(data.len()),
    }
}

fn value_lower_bound(value: &Value) -> usize {
    match value {
        Value::Empty | Value::Int(_) => 1,
        Value::Text(value) => era_string_lower_bound(value).saturating_add(1),
    }
}

fn era_string_lower_bound(value: &EraString) -> usize {
    value.as_str().map_or_else(|| value.utf16_len(), str::len)
}

fn lower_sum(values: impl IntoIterator<Item = usize>) -> usize {
    values.into_iter().fold(0, usize::saturating_add)
}

#[cfg(test)]
fn trace_host_request(
    request: &brera_vm::HostRequest,
) -> Result<(serde_json::Value, usize), String> {
    trace_host_request_bounded(request, usize::MAX).map_err(|error| match error {
        TraceHostRequestError::Limit => "trace output exceeded byte limit".into(),
        TraceHostRequestError::Serialization(message) => message,
    })
}

fn trace_host_request_bounded(
    request: &brera_vm::HostRequest,
    limit: usize,
) -> Result<(serde_json::Value, usize), TraceHostRequestError> {
    if host_request_lower_bound(request) > limit {
        return Err(TraceHostRequestError::Limit);
    }
    let value = serde_json::to_value(request)
        .map_err(|error| TraceHostRequestError::Serialization(error.to_string()))?;
    let value = normalize_host_value(value);
    let size = serialized_json_size(&value, limit).map_err(|_| TraceHostRequestError::Limit)?;
    Ok((value, size))
}

fn normalize_host_value(value: serde_json::Value) -> serde_json::Value {
    match value {
        serde_json::Value::Number(value)
            if value
                .as_i64()
                .is_some_and(|value| value.unsigned_abs() > 9_007_199_254_740_991)
                || value
                    .as_u64()
                    .is_some_and(|value| value > 9_007_199_254_740_991) =>
        {
            serde_json::json!({ "type": "integer", "value": value.to_string() })
        }
        value @ serde_json::Value::Number(_) => value,
        serde_json::Value::Array(values) => {
            serde_json::Value::Array(values.into_iter().map(normalize_host_value).collect())
        }
        serde_json::Value::Object(mut values) => {
            match values.get("type").and_then(serde_json::Value::as_str) {
                Some("string") => {
                    if let Some(value) = values.get_mut("value") {
                        *value = normalize_era_slot(std::mem::take(value));
                    }
                }
                Some("stringArray") => {
                    if let Some(array) = values
                        .get_mut("value")
                        .and_then(serde_json::Value::as_object_mut)
                        .and_then(|value| value.get_mut("values"))
                        .and_then(serde_json::Value::as_array_mut)
                    {
                        for value in array {
                            *value = normalize_era_slot(std::mem::take(value));
                        }
                    }
                }
                Some("sparseStringArray") => {
                    if let Some(value) = values
                        .get_mut("value")
                        .and_then(serde_json::Value::as_object_mut)
                    {
                        if let Some(default) = value.get_mut("default") {
                            *default = normalize_era_slot(std::mem::take(default));
                        }
                        if let Some(entries) = value
                            .get_mut("values")
                            .and_then(serde_json::Value::as_array_mut)
                        {
                            for entry in entries {
                                if let Some(pair) = entry.as_array_mut()
                                    && let Some(value) = pair.get_mut(1)
                                {
                                    *value = normalize_era_slot(std::mem::take(value));
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
            serde_json::Value::Object(
                values
                    .into_iter()
                    .map(|(key, value)| (key, normalize_host_value(value)))
                    .collect(),
            )
        }
        value => value,
    }
}

fn normalize_era_slot(value: serde_json::Value) -> serde_json::Value {
    utf16_extension(&value)
        .map(|units| serde_json::json!({ "units": units }))
        .unwrap_or_else(|| normalize_host_value(value))
}

fn utf16_extension(value: &serde_json::Value) -> Option<Vec<u16>> {
    let extension = match value {
        serde_json::Value::Array(extension) => extension,
        serde_json::Value::Object(value) => value.get("_ExtStruct")?.as_array()?,
        _ => return None,
    };
    if extension.len() != 2 || extension[0].as_i64()? != 42 {
        return None;
    }
    let bytes = extension[1].as_array()?;
    if bytes.len() % 2 != 0 {
        return None;
    }
    bytes
        .chunks_exact(2)
        .map(|pair| {
            Some(u16::from_le_bytes([
                u8::try_from(pair[0].as_u64()?).ok()?,
                u8::try_from(pair[1].as_u64()?).ok()?,
            ]))
        })
        .collect()
}

fn input_value(value: &serde_json::Value) -> Result<Value, &'static str> {
    if let Some(input) = value.as_object()
        && let Some(kind) = input.get("type").and_then(serde_json::Value::as_str)
    {
        return match kind {
            "empty" => Ok(Value::Empty),
            "int" => input
                .get("value")
                .and_then(serde_json::Value::as_str)
                .ok_or("typed integer input requires a decimal string")?
                .parse::<i64>()
                .map(Value::Int)
                .map_err(|_| "typed integer input is outside signed 64-bit range"),
            "string" => {
                let units = input
                    .get("units")
                    .and_then(serde_json::Value::as_array)
                    .ok_or("typed string input requires UTF-16 units")?
                    .iter()
                    .map(|unit| {
                        unit.as_u64()
                            .and_then(|unit| u16::try_from(unit).ok())
                            .ok_or("UTF-16 units must be integers from 0 to 65535")
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Value::Text(EraString::from_utf16(units)))
            }
            _ => Err("unknown typed input kind"),
        };
    }
    Ok(match value {
        serde_json::Value::Number(value) => Value::Int(
            value
                .as_i64()
                .ok_or("number is not a signed 64-bit integer")?,
        ),
        serde_json::Value::String(value) => Value::String(value.clone()),
        serde_json::Value::Bool(value) => Value::Int(i64::from(*value)),
        serde_json::Value::Null => Value::Empty,
        value => Value::String(value.to_string()),
    })
}

const fn input_kind(kind: InputKind) -> &'static str {
    match kind {
        InputKind::Integer => "integer",
        InputKind::String => "string",
        InputKind::AnyValue => "anyValue",
        InputKind::EnterKey => "enterKey",
        InputKind::AnyKey => "anyKey",
        InputKind::PrimitiveMouseKey => "primitiveMouseKey",
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Limits, TraceQuit, TraceValue, input_value, output_op_lower_bound, trace_host_request,
        trace_host_request_bounded, trace_output_op, trace_string, trace_value,
    };
    use brera_core::{EraString, Value};
    use brera_vm::{HostRequest, OutputOp, SaveDocument, SaveEntry, SavePayload};

    #[test]
    fn trace_values_preserve_i64_and_unpaired_utf16() {
        assert_eq!(
            trace_value(&Value::Int(9_007_199_254_740_993)),
            TraceValue::Int {
                value: "9007199254740993".into()
            }
        );
        assert_eq!(
            trace_value(&Value::Text(EraString::from_utf16([0xd800]))),
            TraceValue::String {
                units: vec![0xd800]
            }
        );
    }

    #[test]
    fn inputs_accept_json_primitives() {
        assert_eq!(input_value(&serde_json::json!(-7)).unwrap(), Value::Int(-7));
        assert!(input_value(&serde_json::json!(1.5)).is_err());
        assert!(input_value(&serde_json::json!(u64::MAX)).is_err());
        assert_eq!(
            input_value(&serde_json::json!({"type":"int","value":"7"})).unwrap(),
            Value::Int(7)
        );
    }

    #[test]
    fn inputs_accept_exact_integers_and_utf16_units() {
        assert_eq!(
            input_value(&serde_json::json!({"type":"int","value":"9007199254740993"})).unwrap(),
            Value::Int(9_007_199_254_740_993)
        );
        assert_eq!(
            input_value(&serde_json::json!({"type":"string","units":[55296]})).unwrap(),
            Value::Text(EraString::from_utf16([0xd800]))
        );
        assert!(input_value(&serde_json::json!({"type":"int","value":"1.5"})).is_err());
        assert!(input_value(&serde_json::json!({"type":"string","units":[65536]})).is_err());
    }

    #[test]
    fn output_ops_use_lossless_values_and_keep_nested_structure() {
        let op = OutputOp::Division {
            x: 0,
            x_px: false,
            y: 0,
            y_px: false,
            width: 1,
            width_px: false,
            height: 1,
            height_px: false,
            depth: 0,
            color: None,
            relative: false,
            margin: vec![],
            margin_px: vec![],
            padding: vec![],
            padding_px: vec![],
            border: vec![],
            border_px: vec![],
            radius: vec![],
            radius_px: vec![],
            border_colors: vec![],
            head: "".into(),
            ops: vec![OutputOp::Button {
                label: EraString::from_utf16([b'A' as u16, 0xd800]),
                value: Value::Int(9_007_199_254_740_993),
            }],
        };
        let encoded = trace_output_op(&op).unwrap();
        assert_eq!(
            encoded["ops"][0]["label"]["units"],
            serde_json::json!([65, 55296])
        );
        assert_eq!(
            encoded["ops"][0]["value"],
            serde_json::json!({"type":"int","value":"9007199254740993"})
        );
        let encoded_size = super::serialized_json_size(&encoded, usize::MAX).unwrap();
        assert!(output_op_lower_bound(&op) <= encoded_size);
    }

    #[test]
    fn trace_string_representation_is_utf16_code_units() {
        assert_eq!(
            trace_string(&EraString::from("😀")),
            serde_json::json!({"type":"string","units":[55357,56832]})
        );
        assert_eq!(
            serde_json::to_value(TraceQuit {
                restart: true,
                confirm: false
            })
            .unwrap(),
            serde_json::json!({"restart":true,"confirm":false})
        );
        assert_eq!(Limits::default().max_output_bytes, 8 * 1024 * 1024);
        assert!(Limits::parse(&["--max-output-bytes".into(), "511".into()]).is_err());
        assert!(Limits::parse(&["--max-output-bytes".into(), "512".into()]).is_ok());
    }

    #[test]
    fn host_request_values_keep_exact_integers_and_utf16() {
        let (request, _) = trace_host_request(&HostRequest::SharedMemoryWrite {
            handle: 7,
            index: 2,
            value: 9_007_199_254_740_993,
            raw: false,
        })
        .unwrap();
        assert_eq!(
            request["value"],
            serde_json::json!({"type":"integer","value":"9007199254740993"})
        );

        let (request, _) = trace_host_request(&HostRequest::AsyncStart {
            function: "TEST".into(),
            arguments: vec![Value::Text(EraString::from_utf16([0xd800]))],
        })
        .unwrap();
        assert_eq!(
            request["arguments"][0]["value"],
            serde_json::json!({"units":[55296]})
        );

        let (request, _) = trace_host_request(&HostRequest::WriteSaveData {
            path: "save.dat".into(),
            document: std::sync::Arc::new(SaveDocument {
                legacy_text: false,
                code: 1,
                version: 1,
                description: String::new(),
                characters: vec![],
                variables: vec![
                    SaveEntry {
                        key: "dense".into(),
                        value: SavePayload::StringArray {
                            dimensions: vec![1],
                            values: vec![EraString::from_utf16([0xd800])],
                        },
                    },
                    SaveEntry {
                        key: "sparse".into(),
                        value: SavePayload::SparseStringArray {
                            dimensions: vec![43],
                            default: EraString::from(""),
                            default_ranges: Vec::new(),
                            values: vec![(42, EraString::from_utf16([0xdc00]))],
                        },
                    },
                ],
                user_character_variables: Vec::new(),
            }),
            binary: false,
            utf8: true,
            compressed: false,
        })
        .unwrap();
        assert_eq!(
            request["document"]["variables"][0]["value"]["value"]["values"][0]["units"],
            serde_json::json!([0xd800])
        );
        assert_eq!(
            request["document"]["variables"][1]["value"]["value"]["values"][0],
            serde_json::json!([42, { "units": [0xdc00] }])
        );
    }

    #[test]
    fn bounded_host_request_uses_exact_serialized_size() {
        let request = HostRequest::HtmlLayout {
            html: "a".repeat(43),
            operation: brera_vm::HtmlLayoutOperation::Length,
            argument: 0,
            focus_color: 0xff0000,
        };
        let (_, size) = trace_host_request(&request).unwrap();
        assert!(trace_host_request_bounded(&request, size).is_ok());
        assert!(matches!(
            trace_host_request_bounded(&request, size - 1),
            Err(super::TraceHostRequestError::Limit)
        ));

        let request = HostRequest::WriteSaveData {
            path: "save.dat".into(),
            document: std::sync::Arc::new(SaveDocument {
                legacy_text: false,
                code: 1,
                version: 1,
                description: String::new(),
                characters: Vec::new(),
                variables: vec![SaveEntry {
                    key: "values".into(),
                    value: SavePayload::IntArray {
                        dimensions: vec![1024],
                        values: vec![0; 1024],
                    },
                }],
                user_character_variables: Vec::new(),
            }),
            binary: false,
            compressed: false,
            utf8: true,
        };
        assert!(matches!(
            trace_host_request_bounded(&request, 512),
            Err(super::TraceHostRequestError::Limit)
        ));

        let request = HostRequest::WriteSaveData {
            path: "save.dat".into(),
            document: std::sync::Arc::new(SaveDocument {
                legacy_text: false,
                code: 1,
                version: 1,
                description: String::new(),
                characters: Vec::new(),
                variables: vec![SaveEntry {
                    key: "values".into(),
                    value: SavePayload::StringArray {
                        dimensions: vec![1024],
                        values: vec![EraString::new(); 1024],
                    },
                }],
                user_character_variables: Vec::new(),
            }),
            binary: false,
            compressed: false,
            utf8: true,
        };
        assert!(matches!(
            trace_host_request_bounded(&request, 512),
            Err(super::TraceHostRequestError::Limit)
        ));
    }
}
