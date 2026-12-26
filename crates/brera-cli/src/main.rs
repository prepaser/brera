use std::{
    collections::{HashMap, VecDeque},
    env,
    ffi::OsString,
    fs,
    io::{self, BufReader, Read},
    path::{Path, PathBuf},
    process::ExitCode,
    time::{Duration, Instant},
};

use brera_core::{
    CompatibilityProfile, CompileSession, CompileSourceDescriptor, CompileSourceProvider,
    DynamicMethodTraversal, ExprCode, ExprOp, FunctionCall, Instruction, Program, ProgramBundle,
    ProgramSource, compile_bundle, visit_function_calls_with, visit_instruction_function_calls,
};
use brera_vm::{OutputOp, Vm, VmEvent};
use serde_json::json;

mod trace;

fn main() -> ExitCode {
    let args = env::args_os().skip(1).collect::<Vec<_>>();
    if args.first().is_some_and(|value| value == "bench") {
        return match parse_benchmark_args(&args[1..]) {
            Ok((true, iterations)) => benchmark_suite(iterations),
            Ok((false, iterations)) => benchmark(iterations),
            Err(error) => {
                eprintln!("{error}");
                ExitCode::from(2)
            }
        };
    }
    if args.first().is_some_and(|value| value == "check") {
        let options = match CheckOptions::parse(&args[1..]) {
            Ok(options) => options,
            Err(error) => {
                eprintln!("{error}");
                return ExitCode::from(2);
            }
        };
        return check_project(
            options.path,
            options.json,
            options.require_startup,
            &options.variables,
        );
    }
    if args.first().is_some_and(|value| value == "codec") {
        if args.len() < 3 || (args.len() - 1) % 2 != 0 {
            eprintln!("usage: brera-cli codec <dat|esav|rsav> <file> [...]");
            return ExitCode::from(2);
        }
        return inspect_codecs(&args[1..]);
    }
    if args.first().is_some_and(|value| value == "trace") {
        let Some(path) = args.get(1) else {
            eprintln!(
                "usage: brera-cli trace <fixture.json> [--max-instructions N] [--max-output-bytes N] [--timeout-ms N]"
            );
            return ExitCode::from(2);
        };
        let options = args[2..]
            .iter()
            .map(|value| value.to_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>();
        let Some(options) = options else {
            eprintln!("trace options must be valid UTF-8");
            return ExitCode::from(2);
        };
        return trace::run(Path::new(path), &options);
    }
    let Some(path) = args.first() else {
        eprintln!(
            "usage: brera-cli <file.erb> | brera-cli check <project-directory> [--json] [--require-startup] [--variable NAME] | brera-cli trace <fixture.json> [limits] | brera-cli bench [iterations]"
        );
        return ExitCode::from(2);
    };
    let name = path.to_string_lossy().into_owned();
    let text = match read_source_snapshot(
        Path::new(path),
        name.clone(),
        brera_core::MAX_COMPILE_SOURCE_BYTES as usize,
    ) {
        Ok((_, text)) => text,
        Err(SourceReadError::Io(error)) => {
            eprintln!("{}: {error}", Path::new(path).display());
            return ExitCode::FAILURE;
        }
        Err(SourceReadError::Limit) => {
            for diagnostic in source_size_diagnostics() {
                eprintln!(
                    "{}:{}:{}: {}",
                    diagnostic.span.source,
                    diagnostic.span.line,
                    diagnostic.span.column,
                    diagnostic.message
                );
            }
            return ExitCode::FAILURE;
        }
    };
    let Some(mut vm) = compile(name, text) else {
        return ExitCode::FAILURE;
    };
    loop {
        match vm.run(100_000) {
            VmEvent::OutputBatch { ops } => {
                for op in ops {
                    match op {
                        OutputOp::Text { text } | OutputOp::PlainText { text } => print!("{text}"),
                        OutputOp::Button { label, .. } => print!("{label}"),
                        OutputOp::SingleLine { text } => println!("{text}"),
                        OutputOp::Newline => println!(),
                        _ => {}
                    }
                }
            }
            VmEvent::Yield => {}
            VmEvent::Halt { .. } => return ExitCode::SUCCESS,
            VmEvent::Quit { restart, confirm } => {
                if restart {
                    eprintln!("restart requested but unavailable in CLI mode");
                    return ExitCode::FAILURE;
                }
                if confirm {
                    eprintln!("quit confirmation requested in non-interactive CLI mode");
                    return ExitCode::FAILURE;
                }
                return ExitCode::SUCCESS;
            }
            VmEvent::NeedInput { .. } => {
                eprintln!("input requested in non-interactive CLI");
                return ExitCode::FAILURE;
            }
            VmEvent::DebugPause { .. } => {
                eprintln!("debugger pause is unavailable in CLI run mode");
                return ExitCode::FAILURE;
            }
            VmEvent::Fault { fault } => {
                eprintln!("{}: {}", fault.code, fault.message);
                return ExitCode::FAILURE;
            }
            VmEvent::HostRequest { .. } => {
                eprintln!("host request is unavailable in CLI");
                return ExitCode::FAILURE;
            }
        }
    }
}

fn parse_benchmark_args(args: &[OsString]) -> Result<(bool, u32), &'static str> {
    let suite = args.first().is_some_and(|value| value == "suite");
    let args = if suite { &args[1..] } else { args };
    if args.len() > 1 {
        return Err("usage: brera-cli bench [suite] [iterations]");
    }
    let iterations = match args.first() {
        Some(value) => value
            .to_str()
            .and_then(|value| value.parse().ok())
            .ok_or("benchmark iterations must be an unsigned 32-bit integer")?,
        None => 100_000,
    };
    Ok((suite, iterations))
}

struct CheckOptions<'a> {
    path: &'a Path,
    json: bool,
    require_startup: bool,
    variables: Vec<String>,
}

impl<'a> CheckOptions<'a> {
    fn parse(args: &'a [OsString]) -> Result<Self, String> {
        let path = args
            .first()
            .filter(|path| !path.is_empty() && !path.to_string_lossy().starts_with('-'))
            .ok_or("usage: brera-cli check <project-directory> [--json] [--require-startup] [--variable NAME]")?;
        let mut options = Self {
            path: Path::new(path),
            json: false,
            require_startup: false,
            variables: Vec::new(),
        };
        let mut args = args[1..].iter();
        while let Some(arg) = args.next() {
            if arg == "--json" {
                options.json = true;
            } else if arg == "--require-startup" {
                options.require_startup = true;
            } else if arg == "--variable" {
                let value = args.next().ok_or("missing value for --variable")?;
                let value = value.to_str().ok_or("variable names must be valid UTF-8")?;
                if value.is_empty() || value.starts_with('-') {
                    return Err("missing value for --variable".into());
                }
                options.variables.push(value.to_owned());
            } else {
                return Err(format!("unknown check option {}", arg.to_string_lossy()));
            }
        }
        Ok(options)
    }
}

fn inspect_codecs(arguments: &[OsString]) -> ExitCode {
    for pair in arguments.chunks_exact(2) {
        let Some(format) = pair[0].to_str() else {
            eprintln!("codec format must be valid UTF-8");
            return ExitCode::from(2);
        };
        let path = Path::new(&pair[1]);
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("{}: {error}", path.display());
                return ExitCode::FAILURE;
            }
        };
        let value = match format {
            "dat" => brera_codec::dat::decode(&bytes).map(|document| {
                json!({
                    "format": format,
                    "code": document.code,
                    "version": document.version,
                    "description": document.description,
                    "fileType": document.file_type,
                    "characters": document.characters.len(),
                    "variables": document.variables.len(),
                })
            }),
            "esav" => brera_codec::esav::decode(&bytes).map(|document| {
                json!({
                    "format": format,
                    "code": document.code,
                    "version": document.version,
                    "description": document.description,
                    "fileType": document.file_type,
                    "characters": document.characters.len(),
                    "variables": document.variables.len(),
                })
            }),
            "rsav" => brera_codec::rsav::decode(&bytes).map(|document| {
                json!({
                    "format": format,
                    "code": document.code,
                    "version": document.version,
                    "description": document.description,
                    "fields": document.body.as_map().map_or(0, Vec::len),
                })
            }),
            _ => {
                eprintln!("unsupported codec {format}");
                return ExitCode::from(2);
            }
        };
        match value {
            Ok(value) => println!("{value}"),
            Err(error) => {
                eprintln!("{}: {error}", path.display());
                return ExitCode::FAILURE;
            }
        }
    }
    ExitCode::SUCCESS
}

fn check_project(
    root: &Path,
    json_output: bool,
    require_startup: bool,
    inspected_variables: &[String],
) -> ExitCode {
    let mut config_paths = Vec::new();
    if let Err(error) = collect_project_config_files(root, &mut config_paths) {
        eprintln!("{}: {error}", root.display());
        return ExitCode::FAILURE;
    }
    let mut config_candidates = Vec::new();
    for path in &config_paths {
        let relative_path = path.strip_prefix(root).unwrap_or(path);
        let Some(relative) = relative_path.to_str() else {
            eprintln!("{}: project filename is not valid UTF-8", path.display());
            return ExitCode::FAILURE;
        };
        if cfg!(unix) && relative.contains('\\') {
            eprintln!(
                "{}: project filename contains a backslash; rename it",
                path.display()
            );
            return ExitCode::FAILURE;
        }
        config_candidates.push(brera_codec::project::ProjectFile {
            path: relative.replace('\\', "/"),
            text: String::new(),
            layer: 0,
        });
    }
    let selected_configs = match brera_codec::project::select_config_files(&config_candidates) {
        Ok(files) => files,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let mut config_files = Vec::new();
    for (_, candidate) in selected_configs {
        let index = config_candidates
            .iter()
            .position(|file| std::ptr::eq(file, candidate))
            .expect("selected config must come from candidate paths");
        let path = &config_paths[index];
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("{}: {error}", path.display());
                return ExitCode::FAILURE;
            }
        };
        let text = match decode_project_text(&bytes) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("{}: {error}", path.display());
                return ExitCode::FAILURE;
            }
        };
        config_files.push(brera_codec::project::ProjectFile {
            path: candidate.path.clone(),
            text,
            layer: 0,
        });
    }
    let base_bundle = ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        debug_mode: false,
        gamebase_version_defined: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: brera_core::ExtendedDataConfig::default(),
        translations: brera_core::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: Vec::new(),
    };
    let config = match brera_codec::project::prepare(base_bundle.clone(), config_files.clone()) {
        Ok(bundle) => bundle.project_config.expect("prepared project config"),
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let search_subdirectory = config.runtime_flag("SearchSubdirectory");
    let mut paths = Vec::new();
    if let Err(error) = collect_project_files(root, search_subdirectory, &mut paths) {
        eprintln!("{}: {error}", root.display());
        return ExitCode::FAILURE;
    }
    let mut source_descriptors = Vec::new();
    let mut source_files = Vec::new();
    let mut source_texts = Vec::new();
    let mut data_files = config_files;
    for path in paths {
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .map(str::to_ascii_lowercase);
        let relative_path = path.strip_prefix(root).unwrap_or(&path);
        let Some(relative) = relative_path.to_str() else {
            if extension
                .as_deref()
                .is_some_and(|value| matches!(value, "erb" | "erh" | "csv" | "als" | "erd"))
            {
                eprintln!(
                    "{}: project filename is not valid UTF-8; rename it using UTF-8",
                    path.display()
                );
                return ExitCode::FAILURE;
            }
            continue;
        };
        if cfg!(unix)
            && relative.contains('\\')
            && extension
                .as_deref()
                .is_some_and(|value| matches!(value, "erb" | "erh" | "csv" | "als" | "erd"))
        {
            eprintln!(
                "{}: project filename contains a backslash; rename it",
                path.display()
            );
            return ExitCode::FAILURE;
        }
        let relative = relative.replace('\\', "/");
        if extension
            .as_deref()
            .is_some_and(|value| matches!(value, "erb" | "erh"))
        {
            source_descriptors.push(CompileSourceDescriptor {
                path: relative,
                layer: 0,
                bytes: 0,
            });
            source_files.push(path);
            source_texts.push(None);
            continue;
        }
        if brera_core::project_config_layer(&relative).is_some()
            || brera_core::project_data_format(&relative).is_none()
        {
            continue;
        }
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => {
                eprintln!("{}: {error}", path.display());
                return ExitCode::FAILURE;
            }
        };
        let text = match decode_project_text(&bytes) {
            Ok(text) => text,
            Err(error) => {
                eprintln!("{}: {error}", path.display());
                return ExitCode::FAILURE;
            }
        };
        data_files.push(brera_codec::project::ProjectFile {
            path: relative,
            text,
            layer: 0,
        });
    }
    let bundle = match brera_codec::project::prepare_with_warnings(base_bundle, data_files) {
        Ok((bundle, warnings)) => {
            for warning in warnings {
                eprintln!(
                    "{}:{}:1 [W_PROJECT_CSV] {}",
                    warning.path, warning.line, warning.message
                );
            }
            bundle
        }
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let project_config = bundle
        .project_config
        .as_ref()
        .expect("prepared project config");
    let (source_order, _) = brera_core::compile_source_metadata(
        &source_descriptors,
        project_config.use_lazy_loading,
        project_config.runtime_flag("SortWithFilename"),
    );
    let source_paths = source_order
        .iter()
        .map(|&index| source_descriptors[index as usize].path.clone())
        .collect::<Vec<_>>();
    let mut retained_source_bytes = 0_u64;
    for index in source_order {
        let index = index as usize;
        let path = &source_files[index];
        let (descriptor, text) = match read_source_snapshot(
            &source_files[index],
            source_descriptors[index].path.clone(),
            (brera_core::MAX_COMPILE_SOURCE_BYTES - retained_source_bytes) as usize,
        ) {
            Ok(snapshot) => snapshot,
            Err(SourceReadError::Io(error)) => {
                eprintln!("{}: {error}", path.display());
                return ExitCode::FAILURE;
            }
            Err(SourceReadError::Limit) => {
                let diagnostics = source_size_diagnostics();
                return report_compile_failure(&diagnostics, &source_paths, json_output);
            }
        };
        retained_source_bytes += descriptor.bytes;
        source_descriptors[index] = descriptor;
        source_texts[index] = Some(text);
    }
    let provider = FileSourceProvider {
        descriptors: source_descriptors,
        texts: source_texts,
        retained_source_bytes,
    };
    let trace_progress = env::var_os("BRERA_COMPILE_PROGRESS").is_some();
    match CompileSession::run_provider(bundle, provider, |progress| {
        if trace_progress {
            eprintln!(
                "compile {:?} {}/{} retained={} instructions={} rss={}",
                progress.phase,
                progress.completed,
                progress.total,
                progress.retained_source_bytes,
                progress.instruction_count,
                resident_set_bytes(),
            );
        }
    }) {
        Ok(program) => {
            let source_paths = &program.sources;
            let reachability = analyze_reachability(&program);
            let mut startup_validation_failures =
                startup_validation_failures(&program, &reachability);
            startup_validation_failures.sort_by(|left, right| {
                left.name
                    .cmp(&right.name)
                    .then_with(|| left.reason.cmp(right.reason))
                    .then_with(|| left.definitely_reachable.cmp(&right.definitely_reachable))
            });
            let startup_validation_failed =
                startup_validation_failed(require_startup, &startup_validation_failures);
            if json_output {
                let compiled_builtin_usage = builtin_usage(&program);
                let potential_special_capabilities = special_capabilities(&program);
                let diagnostics = json_diagnostics(&program.diagnostics, source_paths);
                let mut skipped_functions = program
                .skipped_functions
                .iter()
                .enumerate()
                .map(|(skipped_id, function)| {
                    let function_id = reachability.skipped_function_ids[skipped_id];
                    let direct_caller_ids = function_id
                        .and_then(|id| reachability.callers.get(id))
                        .map(Vec::as_slice)
                        .or_else(|| {
                            reachability
                                .skipped_callers
                                .get(skipped_id)
                                .map(Vec::as_slice)
                        })
                        .unwrap_or(&[]);
                    let mut direct_callers = direct_caller_ids
                        .iter()
                        .filter_map(|caller| program.functions.get(*caller as usize))
                        .map(|caller| caller.name.clone())
                        .collect::<Vec<_>>();
                    direct_callers.sort();
                    let definitely_reachable = function_id
                        .and_then(|id| reachability.reachable.get(id).copied())
                        .or_else(|| reachability.skipped_reachable.get(skipped_id).copied())
                        .unwrap_or(false);
                    json!({
                        "name": function.name,
                        "path": source_paths
                            .get(function.span.source as usize)
                            .map_or("<unknown>", String::as_str),
                        "line": function.span.line,
                        "column": function.span.column,
                        "diagnostics": json_diagnostics(&function.diagnostics, source_paths),
                        "directCallers": direct_callers,
                        "eventRoot": function_id
                            .and_then(|id| program.functions.get(id))
                            .is_some_and(|function| function.event)
                            || (function_id.is_none() && STARTUP_ROOTS.contains(&function.name.as_str())),
                        "definitelyReachable": definitely_reachable,
                        "dynamicPossible": reachability.dynamic_possible,
                    })
                })
                .collect::<Vec<_>>();
                skipped_functions.sort_by(|left, right| {
                    left["path"]
                        .as_str()
                        .cmp(&right["path"].as_str())
                        .then_with(|| left["line"].as_u64().cmp(&right["line"].as_u64()))
                        .then_with(|| left["column"].as_u64().cmp(&right["column"].as_u64()))
                        .then_with(|| left["name"].as_str().cmp(&right["name"].as_str()))
                        .then_with(|| left.to_string().cmp(&right.to_string()))
                });
                let named_character_templates = program
                    .character_templates
                    .iter()
                    .filter(|template| {
                        template.values.iter().any(|value| {
                            program
                                .variables
                                .get(value.variable as usize)
                                .is_some_and(|name| name == "CSTR")
                                && value.indices.as_ref() == [99]
                        })
                    })
                    .count();
                let character_template_numbers = program
                    .character_templates
                    .iter()
                    .map(|template| template.no)
                    .collect::<std::collections::BTreeSet<_>>();
                let character_template_csv_numbers = program
                    .character_templates
                    .iter()
                    .map(|template| template.csv_no)
                    .collect::<std::collections::BTreeSet<_>>();
                let character_template_value_count = program
                    .character_templates
                    .iter()
                    .map(|template| template.values.len())
                    .sum::<usize>();
                let largest_character_template = program
                    .character_templates
                    .iter()
                    .max_by_key(|template| template.values.len())
                    .map(|template| {
                        json!({
                            "csvNo": template.csv_no,
                            "values": template.values.len(),
                        })
                    });
                let relation = program
                    .variables
                    .iter()
                    .position(|name| name == "RELATION")
                    .and_then(|index| program.variable_layouts.get(index));
                let inspected_variables = inspected_variables
                .iter()
                .map(|requested| {
                    let variable = inspected_variable(&program, requested);
                    let value = variable
                        .and_then(|variable| {
                            program.variable_layouts.get(variable).map(|layout| {
                                json!({
                                    "id": variable,
                                    "name": program.variables[variable],
                                    "dimensions": layout.dimensions,
                                    "global": layout.global,
                                    "constant": layout.constant,
                                    "character": layout.character,
                                    "saveData": layout.save_data,
                                    "dynamic": layout.dynamic,
                                    "initializers": layout.initial_values.iter().map(|code| format!("{code:?}")).collect::<Vec<_>>(),
                                })
                            })
                        });
                    (requested.clone(), value.unwrap_or(serde_json::Value::Null))
                })
                .collect::<serde_json::Map<_, _>>();
                println!(
                    "{}",
                    json!({
                        "ok": !startup_validation_failed,
                        "functions": program.functions.len(),
                        "variables": program.variables.len(),
                        "characterTemplates": program.character_templates.len(),
                        "specialCharacterTemplates": program.character_templates.iter().filter(|template| template.special).count(),
                        "namedCharacterTemplates": named_character_templates,
                        "characterTemplateNumbers": {
                            "count": character_template_numbers.len(),
                            "min": character_template_numbers.first(),
                            "max": character_template_numbers.last(),
                        },
                        "characterTemplateCsvNumbers": {
                            "count": character_template_csv_numbers.len(),
                            "min": character_template_csv_numbers.first(),
                            "max": character_template_csv_numbers.last(),
                        },
                        "characterTemplateValues": {
                            "count": character_template_value_count,
                            "largest": largest_character_template,
                        },
                        "relation": {
                            "default": program.project_config.relation_default,
                            "dimensions": relation.map(|layout| &layout.dimensions),
                        },
                        "instructions": program.compile_stats.instruction_count,
                        "builtinUsage": compiled_builtin_usage,
                        "potentialSpecialCapabilities": potential_special_capabilities,
                        "inspectedVariables": inspected_variables,
                        "diagnostics": diagnostics,
                        "skippedFunctions": skipped_functions,
                        "startupValidation": {
                            "required": require_startup,
                            "failures": startup_validation_failures.iter().map(|failure| json!({
                                "name": failure.name,
                                "reason": failure.reason,
                                "definitelyReachable": failure.definitely_reachable,
                            })).collect::<Vec<_>>(),
                        },
                        "reachability": {
                            "reachableFunctions": reachability.reachable.iter().filter(|value| **value).count(),
                            "dynamicPossible": reachability.dynamic_possible,
                            "dynamicCallers": reachability.dynamic_callers.iter().filter_map(|id| program.functions.get(*id as usize).map(|function| function.name.clone())).collect::<Vec<_>>(),
                        },
                    })
                );
            } else {
                print_diagnostics(&program.diagnostics, source_paths);
                if startup_validation_failed {
                    eprintln!("startup validation failed:");
                    for failure in &startup_validation_failures {
                        eprintln!("  {}: {}", failure.name, failure.reason);
                    }
                } else {
                    println!(
                        "ok: {} functions, {} variables, {} character templates, {} instructions, {} warnings",
                        program.functions.len(),
                        program.variables.len(),
                        program.character_templates.len(),
                        program.compile_stats.instruction_count,
                        program.diagnostics.len(),
                    );
                }
            }
            if startup_validation_failed {
                ExitCode::FAILURE
            } else {
                ExitCode::SUCCESS
            }
        }
        Err(diagnostics) => report_compile_failure(&diagnostics, &source_paths, json_output),
    }
}

fn source_size_diagnostics() -> Vec<brera_core::Diagnostic> {
    brera_core::validate_compile_sources(&[CompileSourceDescriptor {
        path: String::new(),
        layer: 0,
        bytes: brera_core::MAX_COMPILE_SOURCE_BYTES + 1,
    }])
    .expect_err("oversized source must fail validation")
}

fn report_compile_failure(
    diagnostics: &[brera_core::Diagnostic],
    source_paths: &[String],
    json_output: bool,
) -> ExitCode {
    if json_output {
        let diagnostics = json_diagnostics(diagnostics, source_paths);
        println!("{}", json!({ "ok": false, "diagnostics": diagnostics }));
    } else {
        print_diagnostics(diagnostics, source_paths);
        eprintln!("{} diagnostics", diagnostics.len());
    }
    ExitCode::FAILURE
}

const STARTUP_ROOTS: [&str; 3] = ["SYSTEM_TITLE", "EVENTFIRST", "SHOW_SHOP"];

struct StartupValidationFailure {
    name: String,
    reason: &'static str,
    definitely_reachable: bool,
}

fn startup_validation_failed(require_startup: bool, failures: &[StartupValidationFailure]) -> bool {
    require_startup && !failures.is_empty()
}

fn startup_validation_failures(
    program: &Program,
    reachability: &ReachabilityAnalysis,
) -> Vec<StartupValidationFailure> {
    program
        .skipped_functions
        .iter()
        .enumerate()
        .filter_map(|(skipped_id, skipped)| {
            let function_id = reachability.skipped_function_ids[skipped_id];
            let definitely_reachable = function_id
                .and_then(|id| reachability.reachable.get(id).copied())
                .or_else(|| reachability.skipped_reachable.get(skipped_id).copied())
                .unwrap_or(false);
            let known_startup_root = STARTUP_ROOTS.contains(&skipped.name.as_str())
                && program.function_id(&skipped.name).is_none();
            let reason = if known_startup_root {
                "known startup root is skipped"
            } else if definitely_reachable {
                "definitely reachable function is skipped"
            } else {
                return None;
            };
            Some(StartupValidationFailure {
                name: skipped.name.clone(),
                reason,
                definitely_reachable,
            })
        })
        .collect()
}

struct ReachabilityAnalysis {
    reachable: Vec<bool>,
    callers: Vec<Vec<u32>>,
    skipped_reachable: Vec<bool>,
    skipped_callers: Vec<Vec<u32>>,
    dynamic_possible: bool,
    dynamic_callers: Vec<u32>,
    skipped_function_ids: Vec<Option<usize>>,
}

fn analyze_reachability(program: &Program) -> ReachabilityAnalysis {
    let mut function_ids = program
        .skipped_functions
        .iter()
        .map(|function| ((function.name.as_str(), function.span), None))
        .collect::<HashMap<_, Option<usize>>>();
    if !function_ids.is_empty() {
        for (id, function) in program.functions.iter().enumerate() {
            if let Some(found) = function_ids.get_mut(&(function.name.as_str(), function.span))
                && found.is_none()
            {
                *found = Some(id);
            }
        }
    }
    let skipped_function_ids = program
        .skipped_functions
        .iter()
        .map(|function| {
            function_ids
                .get(&(function.name.as_str(), function.span))
                .copied()
                .flatten()
        })
        .collect::<Vec<_>>();
    let mut edges = vec![Vec::<u32>::new(); program.functions.len()];
    let mut callers = vec![Vec::<u32>::new(); program.functions.len()];
    let mut skipped_callers = vec![Vec::<u32>::new(); program.skipped_functions.len()];
    let skipped_by_name = skipped_function_name_index(program, false);
    let skipped_methods = skipped_function_name_index(program, true);
    let functions_by_name = function_name_index(program);
    let mut dynamic = vec![false; program.functions.len()];
    let method_targets = program.callable_function_ids().collect::<HashMap<_, _>>();
    for function in &program.functions {
        if !function.callable {
            continue;
        }
        let mut collector = ReachabilityCollector {
            program,
            method_targets: &method_targets,
            skipped_by_name: &skipped_by_name,
            skipped_methods: &skipped_methods,
            skipped_function_ids: &skipped_function_ids,
            edges: &mut edges,
            callers: &mut callers,
            skipped_callers: &mut skipped_callers,
            dynamic: &mut dynamic,
            caller: function.id,
        };
        for parameter in function.parameters.iter() {
            for index in &parameter.target.indices {
                visit_function_calls_with(index, &mut |call| collector.visit(call));
            }
            if let Some(default) = &parameter.default {
                visit_function_calls_with(default, &mut |call| collector.visit(call));
            }
        }
        for instruction in program
            .code
            .iter_range(function.entry as usize..function.end as usize)
        {
            let instruction = instruction.untracked();
            let target = match instruction {
                Instruction::Call { function, .. }
                | Instruction::CallEvent { function, .. }
                | Instruction::Begin { function, .. } => Some(*function),
                Instruction::DynamicCall(call) => match literal_string(&call.name, program) {
                    Some(name) => {
                        if let Some(target) = resolve_function(program, &functions_by_name, &name) {
                            Some(target)
                        } else {
                            let key = program.project_config.function_name_key(&name);
                            if !collector.record_skipped(&key, false) {
                                collector.dynamic[function.id as usize] = true;
                            }
                            None
                        }
                    }
                    None => {
                        collector.dynamic[function.id as usize] = true;
                        None
                    }
                },
                _ => None,
            };
            if let Some(target) = target {
                collector.record(target);
            }
            visit_instruction_function_calls(instruction, &mut |call| collector.visit(call));
        }
    }
    let mut reachable = vec![false; program.functions.len()];
    let mut queue = VecDeque::new();
    for function in &program.functions {
        if function.callable && (Some(function.id) == program.entry || function.event) {
            reachable[function.id as usize] = true;
            queue.push_back(function.id);
        }
    }
    while let Some(function) = queue.pop_front() {
        for &target in &edges[function as usize] {
            if !reachable[target as usize] {
                reachable[target as usize] = true;
                queue.push_back(target);
            }
        }
    }
    let dynamic_callers = dynamic
        .iter()
        .enumerate()
        .filter_map(|(id, dynamic)| (*dynamic && reachable[id]).then_some(id as u32))
        .collect::<Vec<_>>();
    let skipped_reachable = skipped_callers
        .iter()
        .map(|caller_ids| {
            caller_ids
                .iter()
                .any(|caller| reachable.get(*caller as usize).copied().unwrap_or(false))
        })
        .collect();
    ReachabilityAnalysis {
        reachable,
        callers,
        skipped_reachable,
        skipped_callers,
        dynamic_possible: !dynamic_callers.is_empty(),
        dynamic_callers,
        skipped_function_ids,
    }
}

struct ReachabilityCollector<'a> {
    program: &'a Program,
    method_targets: &'a HashMap<String, u32>,
    skipped_by_name: &'a HashMap<String, Vec<usize>>,
    skipped_methods: &'a HashMap<String, Vec<usize>>,
    skipped_function_ids: &'a [Option<usize>],
    edges: &'a mut [Vec<u32>],
    callers: &'a mut [Vec<u32>],
    skipped_callers: &'a mut [Vec<u32>],
    dynamic: &'a mut [bool],
    caller: u32,
}

impl ReachabilityCollector<'_> {
    fn record(&mut self, target: u32) {
        record_reachability_edge(self.edges, self.callers, self.caller, target);
    }

    fn record_skipped(&mut self, key: &str, method: bool) -> bool {
        let index = if method {
            self.skipped_methods
        } else {
            self.skipped_by_name
        };
        let Some(skipped) = index.get(key) else {
            return false;
        };
        for &id in skipped {
            if !self.skipped_callers[id].contains(&self.caller) {
                self.skipped_callers[id].push(self.caller);
            }
            if let Some(target) = self.skipped_function_ids[id] {
                self.record(target as u32);
            }
        }
        true
    }

    fn visit(&mut self, call: FunctionCall<'_>) -> DynamicMethodTraversal {
        match call {
            FunctionCall::Static(target) => {
                self.record(target);
                DynamicMethodTraversal::All
            }
            FunctionCall::Dynamic(method) => {
                let Some(name) = literal_string(&method.name, self.program) else {
                    self.dynamic[self.caller as usize] = true;
                    return DynamicMethodTraversal::All;
                };
                let key = self
                    .program
                    .project_config
                    .function_name_key_preserving_whitespace(&name);
                if let Some(&target) = self.method_targets.get(&key) {
                    let function = &self.program.functions[target as usize];
                    let expected = if method.string_result {
                        brera_core::ValueType::String
                    } else {
                        brera_core::ValueType::Integer
                    };
                    if function.event || function.return_type != Some(expected) {
                        DynamicMethodTraversal::Neither
                    } else {
                        self.record(target);
                        DynamicMethodTraversal::Arguments
                    }
                } else if self.record_skipped(&key, true) {
                    DynamicMethodTraversal::Neither
                } else {
                    DynamicMethodTraversal::Fallback
                }
            }
        }
    }
}

fn skipped_function_name_index(
    program: &Program,
    preserve_whitespace: bool,
) -> HashMap<String, Vec<usize>> {
    let mut index = HashMap::new();
    for (id, function) in program.skipped_functions.iter().enumerate() {
        let name = if function.source_name.is_empty() {
            &function.name
        } else {
            &function.source_name
        };
        index
            .entry(if preserve_whitespace {
                program
                    .project_config
                    .function_name_key_preserving_whitespace(name)
            } else {
                program.project_config.function_name_key(name)
            })
            .or_insert_with(Vec::new)
            .push(id);
    }
    index
}

fn literal_string(expression: &ExprCode, program: &Program) -> Option<String> {
    let mut values = Vec::new();
    for operation in expression {
        match operation {
            ExprOp::String(index) => values.push(program.strings.get(*index as usize)?.clone()),
            ExprOp::Binary(brera_core::BinaryOp::Add) if values.len() >= 2 => {
                let right = values.pop().expect("checked string stack length");
                let left = values.pop().expect("checked string stack length");
                values.push(left + &right);
            }
            _ => return None,
        }
    }
    (values.len() == 1).then(|| values.pop().expect("checked string stack length"))
}

fn function_name_index(program: &Program) -> HashMap<String, (Option<u32>, u32)> {
    let mut index = HashMap::new();
    for function in &program.functions {
        let name = if function.source_name.is_empty() {
            &function.name
        } else {
            &function.source_name
        };
        let entry = index
            .entry(program.project_config.function_name_key(name))
            .or_insert((None, function.id));
        if entry.0.is_none()
            && function.callable
            && program
                .dispatch_chains
                .get(function.id as usize)
                .is_some_and(|chain| !chain.is_empty())
        {
            entry.0 = Some(function.id);
        }
    }
    index
}

fn resolve_function(
    program: &Program,
    index: &HashMap<String, (Option<u32>, u32)>,
    name: &str,
) -> Option<u32> {
    let key = program.project_config.function_name_key(name.trim());
    index
        .get(&key)
        .map(|&(callable, first)| callable.unwrap_or(first))
}

fn record_reachability_edge(
    edges: &mut [Vec<u32>],
    callers: &mut [Vec<u32>],
    caller: u32,
    target: u32,
) {
    if target as usize >= callers.len() {
        return;
    }
    let Some(target_edges) = edges.get_mut(caller as usize) else {
        return;
    };
    if target_edges.contains(&target) {
        return;
    }
    target_edges.push(target);
    if let Some(target_callers) = callers.get_mut(target as usize) {
        target_callers.push(caller);
    }
}

struct FileSourceProvider {
    descriptors: Vec<CompileSourceDescriptor>,
    texts: Vec<Option<String>>,
    retained_source_bytes: u64,
}

impl CompileSourceProvider for FileSourceProvider {
    fn sources(&self) -> &[CompileSourceDescriptor] {
        &self.descriptors
    }

    fn read(&mut self, index: usize) -> Result<String, String> {
        self.texts
            .get(index)
            .and_then(Option::as_ref)
            .cloned()
            .ok_or_else(|| format!("source snapshot {index} is unavailable"))
    }

    fn read_final(&mut self, index: usize) -> Result<String, String> {
        let text = self
            .texts
            .get_mut(index)
            .and_then(Option::take)
            .ok_or_else(|| format!("source snapshot {index} is unavailable"))?;
        self.retained_source_bytes -= text.len() as u64;
        Ok(text)
    }

    fn retained_source_bytes(&self) -> u64 {
        self.retained_source_bytes
    }
}

#[derive(Debug)]
enum SourceReadError {
    Io(io::Error),
    Limit,
}

impl From<io::Error> for SourceReadError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

fn read_source_snapshot(
    path: &Path,
    relative: String,
    limit: usize,
) -> Result<(CompileSourceDescriptor, String), SourceReadError> {
    let file = fs::File::open(path)?;
    let raw_size = file.metadata()?.len();
    let mut reader = BufReader::new(file);
    let mut header = [0; 4];
    let mut header_len = 0;
    while header_len < header.len() {
        let read = reader.read(&mut header[header_len..])?;
        if read == 0 {
            break;
        }
        header_len += read;
    }
    let header = &header[..header_len];
    let text = if header.starts_with(&[0xff, 0xfe, 0x00, 0x00]) {
        decode_bounded_unicode(reader, &header[4..], limit, 4, true)?
    } else if header.starts_with(&[0x00, 0x00, 0xfe, 0xff]) {
        decode_bounded_unicode(reader, &header[4..], limit, 4, false)?
    } else if header.starts_with(&[0xff, 0xfe]) {
        decode_bounded_unicode(reader, &header[2..], limit, 2, true)?
    } else if header.starts_with(&[0xfe, 0xff]) {
        decode_bounded_unicode(reader, &header[2..], limit, 2, false)?
    } else {
        let utf8_bom = header.starts_with(&[0xef, 0xbb, 0xbf]);
        let offset = if utf8_bom { 3 } else { 0 };
        if raw_size.saturating_sub(offset as u64) > limit as u64 {
            return Err(SourceReadError::Limit);
        }
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(raw_size.saturating_sub(offset as u64) as usize)
            .map_err(|error| io::Error::other(error.to_string()))?;
        if header.len() - offset > limit {
            return Err(SourceReadError::Limit);
        }
        bytes.extend_from_slice(&header[offset..]);
        reader
            .take(
                (limit as u64)
                    .saturating_add(1)
                    .saturating_sub(bytes.len() as u64),
            )
            .read_to_end(&mut bytes)?;
        if bytes.len() > limit {
            return Err(SourceReadError::Limit);
        }
        match String::from_utf8(bytes) {
            Ok(text) => text,
            Err(error) if !utf8_bom => match brera_core::decode_cp932(&error.into_bytes(), limit) {
                Ok(text) => text,
                Err(brera_core::Cp932Error::Limit) => return Err(SourceReadError::Limit),
                Err(brera_core::Cp932Error::Malformed) => {
                    return Err(invalid_source_encoding("malformed Shift-JIS").into());
                }
                Err(brera_core::Cp932Error::Allocation) => {
                    return Err(io::Error::other("unable to allocate source text").into());
                }
            },
            Err(_) => return Err(invalid_source_encoding("malformed UTF-8").into()),
        }
    };
    let descriptor = CompileSourceDescriptor {
        path: relative,
        layer: 0,
        bytes: text.len() as u64,
    };
    Ok((descriptor, text))
}

fn decode_bounded_unicode(
    mut reader: impl Read,
    prefix: &[u8],
    limit: usize,
    width: usize,
    little_endian: bool,
) -> Result<String, SourceReadError> {
    let mut text = String::new();
    let mut buffer = [0_u8; 16 * 1024 + 3];
    buffer[..prefix.len()].copy_from_slice(prefix);
    let mut pending = prefix.len();
    let mut high_surrogate = None;
    loop {
        let read = reader.read(&mut buffer[pending..])?;
        let bytes = pending + read;
        let full = bytes - bytes % width;
        for chunk in buffer[..full].chunks_exact(width) {
            let value = if width == 2 {
                let unit = if little_endian {
                    u16::from_le_bytes([chunk[0], chunk[1]])
                } else {
                    u16::from_be_bytes([chunk[0], chunk[1]])
                };
                if let Some(high) = high_surrogate.take() {
                    if !(0xdc00..=0xdfff).contains(&unit) {
                        return Err(invalid_source_encoding("malformed UTF-16").into());
                    }
                    0x10000 + ((u32::from(high) - 0xd800) << 10) + (u32::from(unit) - 0xdc00)
                } else if (0xd800..=0xdbff).contains(&unit) {
                    high_surrogate = Some(unit);
                    continue;
                } else {
                    u32::from(unit)
                }
            } else {
                let bytes = [chunk[0], chunk[1], chunk[2], chunk[3]];
                if little_endian {
                    u32::from_le_bytes(bytes)
                } else {
                    u32::from_be_bytes(bytes)
                }
            };
            let character = char::from_u32(value).ok_or_else(|| {
                invalid_source_encoding(if width == 2 {
                    "malformed UTF-16"
                } else {
                    "malformed UTF-32"
                })
            })?;
            if text
                .len()
                .checked_add(character.len_utf8())
                .is_none_or(|bytes| bytes > limit)
            {
                return Err(SourceReadError::Limit);
            }
            text.push(character);
        }
        pending = bytes - full;
        buffer.copy_within(full..bytes, 0);
        if read == 0 {
            break;
        }
    }
    if pending != 0 {
        return Err(invalid_source_encoding(if width == 2 {
            "truncated UTF-16"
        } else {
            "truncated UTF-32"
        })
        .into());
    }
    if high_surrogate.is_some() {
        return Err(invalid_source_encoding("malformed UTF-16").into());
    }
    Ok(text)
}

fn builtin_usage(program: &Program) -> std::collections::BTreeSet<&'static str> {
    program
        .builtin_usage
        .iter()
        .filter_map(|id| brera_core::BUILTINS.get(*id as usize))
        .map(|builtin| builtin.name)
        .collect()
}

fn special_capabilities(program: &Program) -> std::collections::BTreeSet<&'static str> {
    program
        .builtin_usage
        .iter()
        .filter_map(|id| brera_core::BUILTINS.get(*id as usize)?.special_capability)
        .map(brera_core::SpecialCapability::name)
        .collect()
}

fn resident_set_bytes() -> u64 {
    fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| {
            status.lines().find_map(|line| {
                line.strip_prefix("VmRSS:")?
                    .split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()
            })
        })
        .unwrap_or(0)
        * 1024
}

fn json_diagnostics(
    diagnostics: &[brera_core::Diagnostic],
    source_paths: &[String],
) -> Vec<serde_json::Value> {
    sorted_diagnostics(diagnostics, source_paths)
        .into_iter()
        .map(|diagnostic| {
            json!({
                "path": diagnostic_path(diagnostic, source_paths),
                "line": diagnostic.span.line,
                "column": diagnostic.span.column,
                "severity": diagnostic.severity,
                "code": diagnostic.code,
                "message": diagnostic.message,
            })
        })
        .collect()
}

fn diagnostic_path<'a>(diagnostic: &brera_core::Diagnostic, source_paths: &'a [String]) -> &'a str {
    if diagnostic.span.line == 0 && diagnostic.span.column == 0 && diagnostic.span.length == 0 {
        return "<project>";
    }
    source_paths
        .get(diagnostic.span.source as usize)
        .map_or("<unknown>", String::as_str)
}

fn sorted_diagnostics<'a>(
    diagnostics: &'a [brera_core::Diagnostic],
    source_paths: &[String],
) -> Vec<&'a brera_core::Diagnostic> {
    let severity = |diagnostic: &brera_core::Diagnostic| match diagnostic.severity {
        brera_core::Severity::Error => 0,
        brera_core::Severity::Warning => 1,
    };
    let mut diagnostics = diagnostics.iter().collect::<Vec<_>>();
    diagnostics.sort_by(|left, right| {
        diagnostic_path(left, source_paths)
            .cmp(diagnostic_path(right, source_paths))
            .then_with(|| left.span.line.cmp(&right.span.line))
            .then_with(|| left.span.column.cmp(&right.span.column))
            .then_with(|| left.code.cmp(&right.code))
            .then_with(|| left.message.cmp(&right.message))
            .then_with(|| severity(left).cmp(&severity(right)))
    });
    diagnostics
}

fn print_diagnostics(diagnostics: &[brera_core::Diagnostic], source_paths: &[String]) {
    for diagnostic in sorted_diagnostics(diagnostics, source_paths) {
        let path = diagnostic_path(diagnostic, source_paths);
        eprintln!(
            "{}:{}:{}: {}: {}",
            path, diagnostic.span.line, diagnostic.span.column, diagnostic.code, diagnostic.message
        );
    }
}

fn collect_project_files(
    root: &Path,
    search_subdirectory: bool,
    output: &mut Vec<PathBuf>,
) -> std::io::Result<()> {
    let (directories, files) = read_directory_entries(root)?;
    let standard_roots = directories
        .iter()
        .filter(|directory| {
            directory
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| {
                    name.eq_ignore_ascii_case("erb") || name.eq_ignore_ascii_case("csv")
                })
        })
        .cloned()
        .collect::<Vec<_>>();
    if standard_roots.is_empty() {
        output.extend(files);
        if search_subdirectory {
            for directory in directories {
                if !is_skipped_directory(&directory)
                    && !directory
                        .file_name()
                        .is_some_and(|name| name.eq_ignore_ascii_case("extensions"))
                {
                    collect_files(&directory, search_subdirectory, output)?;
                }
            }
        }
        Ok(())
    } else {
        output.extend(files);
        for directory in standard_roots {
            if search_subdirectory {
                collect_files(&directory, true, output)?;
            } else {
                let is_erb = directory
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.eq_ignore_ascii_case("erb"));
                let (directories, files) = read_directory_entries(&directory)?;
                output.extend(files);
                for child in directories {
                    if !is_skipped_directory(&child) {
                        collect_nested_data_files(&child, is_erb, output)?;
                    }
                }
            }
        }
        Ok(())
    }
}

fn collect_project_config_files(root: &Path, output: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_file() {
            output.push(entry.path());
        } else if kind.is_dir()
            && entry.file_name().to_str().is_some_and(|name| {
                name.eq_ignore_ascii_case("csv") || name.eq_ignore_ascii_case("debug")
            })
        {
            collect_config_files_in_directory(&entry.path(), output)?;
        }
    }
    output.retain(|path| {
        path.strip_prefix(root)
            .ok()
            .and_then(|path| path.to_str())
            .is_some_and(|path| {
                (!cfg!(unix) || !path.contains('\\'))
                    && brera_core::project_config_layer(path).is_some()
            })
    });
    Ok(())
}

fn collect_config_files_in_directory(
    directory: &Path,
    output: &mut Vec<PathBuf>,
) -> std::io::Result<()> {
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            output.push(entry.path());
        }
    }
    Ok(())
}

fn inspected_variable(program: &Program, requested: &str) -> Option<usize> {
    if let Some((function_name, local_name)) = requested.split_once("::") {
        let function_name = program.project_config.function_name_key(function_name);
        let function = program.functions.iter().find(|function| {
            program.project_config.function_name_key(&function.name) == function_name
        })?;
        let local_name = program.project_config.variable_name_key(local_name);
        return function
            .local_names
            .iter()
            .position(|name| program.project_config.variable_name_key(name) == local_name)
            .and_then(|index| function.local_variables.get(index))
            .map(|variable| *variable as usize);
    }

    let requested = program.project_config.variable_name_key(requested);
    program
        .variables
        .iter()
        .position(|name| program.project_config.variable_name_key(name) == requested)
}

fn collect_files(
    directory: &Path,
    search_subdirectory: bool,
    output: &mut Vec<PathBuf>,
) -> std::io::Result<()> {
    let (directories, files) = read_directory_entries(directory)?;
    if search_subdirectory {
        for path in directories {
            if !is_skipped_directory(&path) {
                collect_files(&path, search_subdirectory, output)?;
            }
        }
    }
    output.extend(files);
    Ok(())
}

fn is_skipped_directory(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| {
            matches!(
                name.to_ascii_lowercase().as_str(),
                ".git" | ".svn" | "node_modules" | "sav" | ".brera-generator"
            )
        })
}

fn collect_nested_data_files(
    directory: &Path,
    is_erb_root: bool,
    output: &mut Vec<PathBuf>,
) -> std::io::Result<()> {
    let (directories, files) = read_directory_entries(directory)?;
    for path in directories {
        if !is_skipped_directory(&path) {
            collect_nested_data_files(&path, is_erb_root, output)?;
        }
    }
    output.extend(files.into_iter().filter(|path| {
        path.file_name().is_some_and(|name| {
            let lowercase = name.to_string_lossy().to_ascii_lowercase();
            (is_erb_root && lowercase.ends_with(".erd"))
                || (!is_erb_root && lowercase.ends_with(".csv") && lowercase.starts_with("varext"))
        })
    }));
    Ok(())
}

fn read_directory_entries(directory: &Path) -> std::io::Result<(Vec<PathBuf>, Vec<PathBuf>)> {
    let mut directories = Vec::new();
    let mut files = Vec::new();
    for entry in fs::read_dir(directory)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let path = entry.path();
        if file_type.is_dir() {
            directories.push(path);
        } else if file_type.is_file() {
            files.push(path);
        }
    }
    let compare = |left: &PathBuf, right: &PathBuf| match (
        left.file_name().and_then(|name| name.to_str()),
        right.file_name().and_then(|name| name.to_str()),
    ) {
        (Some(left), Some(right)) => left.encode_utf16().cmp(right.encode_utf16()),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => left.cmp(right),
    };
    directories.sort_by(compare);
    files.sort_by(compare);
    Ok((directories, files))
}

fn decode_project_text(bytes: &[u8]) -> io::Result<String> {
    if let Some(bytes) = bytes.strip_prefix(&[0xef, 0xbb, 0xbf]) {
        return std::str::from_utf8(bytes)
            .map(str::to_owned)
            .map_err(|_| invalid_source_encoding("malformed UTF-8"));
    }
    if let Some(bytes) = bytes.strip_prefix(&[0xff, 0xfe, 0x00, 0x00]) {
        return decode_utf32(bytes, u32::from_le_bytes);
    }
    if let Some(bytes) = bytes.strip_prefix(&[0x00, 0x00, 0xfe, 0xff]) {
        return decode_utf32(bytes, u32::from_be_bytes);
    }
    if let Some(bytes) = bytes.strip_prefix(&[0xff, 0xfe]) {
        return decode_utf16(bytes, u16::from_le_bytes);
    }
    if let Some(bytes) = bytes.strip_prefix(&[0xfe, 0xff]) {
        return decode_utf16(bytes, u16::from_be_bytes);
    }
    if let Ok(text) = std::str::from_utf8(bytes) {
        return Ok(text.to_owned());
    }
    brera_core::decode_cp932(bytes, usize::MAX)
        .map_err(|_| invalid_source_encoding("malformed Shift-JIS"))
}

fn decode_utf16(bytes: &[u8], decode: fn([u8; 2]) -> u16) -> io::Result<String> {
    if !bytes.len().is_multiple_of(2) {
        return Err(invalid_source_encoding("truncated UTF-16"));
    }
    let units = bytes
        .chunks_exact(2)
        .map(|bytes| decode([bytes[0], bytes[1]]));
    char::decode_utf16(units)
        .map(|value| value.map_err(|_| invalid_source_encoding("malformed UTF-16")))
        .collect()
}

fn decode_utf32(bytes: &[u8], decode: fn([u8; 4]) -> u32) -> io::Result<String> {
    if !bytes.len().is_multiple_of(4) {
        return Err(invalid_source_encoding("truncated UTF-32"));
    }
    bytes
        .chunks_exact(4)
        .map(|bytes| decode([bytes[0], bytes[1], bytes[2], bytes[3]]))
        .map(|value| {
            char::from_u32(value).ok_or_else(|| invalid_source_encoding("malformed UTF-32"))
        })
        .collect()
}

fn invalid_source_encoding(detail: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("invalid project source encoding: {detail}"),
    )
}

fn benchmark(iterations: u32) -> ExitCode {
    let source = format!("@SYSTEM_TITLE\nX = 0\nFOR I, 0, {iterations}\nX = X + I\nNEXT\nRETURN\n");
    let compile_started = Instant::now();
    let Some(mut vm) = compile("BENCH.ERB".into(), source) else {
        return ExitCode::FAILURE;
    };
    let compile_time = compile_started.elapsed();
    let run_started = Instant::now();
    let mut yields = 0_u64;
    loop {
        match vm.run(1_000_000) {
            VmEvent::Yield => yields += 1,
            VmEvent::Halt { .. } => break,
            VmEvent::OutputBatch { .. } => {}
            event => {
                eprintln!("unexpected benchmark event: {event:?}");
                return ExitCode::FAILURE;
            }
        }
    }
    let run_time = run_started.elapsed();
    println!(
        "{{\"iterations\":{iterations},\"compileMs\":{},\"runMs\":{},\"yields\":{yields}}}",
        milliseconds(compile_time),
        milliseconds(run_time)
    );
    ExitCode::SUCCESS
}

fn benchmark_suite(iterations: u32) -> ExitCode {
    let output_iterations = iterations.min(10_000);
    let sums = iterations.div_ceil(1_000);
    let workloads = [
        (
            "scalar",
            format!("@SYSTEM_TITLE\nX = 0\nFOR I, 0, {iterations}\nX = X + I\nNEXT\nRETURN\n"),
        ),
        (
            "call",
            format!(
                "@SYSTEM_TITLE\nFOR I, 0, {iterations}\nCALL INC\nNEXT\nRETURN\n@INC\nX += 1\nRETURN\n"
            ),
        ),
        (
            "indexed",
            format!(
                "#DIM A, 256\n@SYSTEM_TITLE\nFOR I, 0, {iterations}\nA:(I % 256) += I\nNEXT\nRETURN\n"
            ),
        ),
        (
            "character",
            format!(
                "@SYSTEM_TITLE\nADDVOIDCHARA\nFOR I, 0, {iterations}\nBASE:0:0 += I\nNEXT\nRETURN\n"
            ),
        ),
        (
            "expression",
            format!(
                "@SYSTEM_TITLE\nX = 1\nFOR I, 0, {iterations}\nX = ((X + I) * 3) / 3\nNEXT\nRETURN\n"
            ),
        ),
        (
            "output",
            format!("@SYSTEM_TITLE\nFOR I, 0, {output_iterations}\nPRINTV I\nNEXT\nRETURN\n"),
        ),
        (
            "characterLiteral",
            format!(
                "@SYSTEM_TITLE\nADDVOIDCHARA\nTARGET = 0\nFOR I, 0, {iterations}\nCFLAG:TARGET:1 += 1\nNEXT\nRETURN\n"
            ),
        ),
        (
            "rowSum",
            format!(
                "#DIM MATRIX, 2, 10000\n@SYSTEM_TITLE\nMATRIX:1:4 = 13\nFOR I, 0, {sums}\nX += SUMARRAY(MATRIX:1:0)\nNEXT\nRETURN\n"
            ),
        ),
    ];
    let mut results = serde_json::Map::new();
    for (name, source) in workloads {
        let compile_started = Instant::now();
        let Some(mut vm) = compile(format!("BENCH_{name}.ERB"), source) else {
            return ExitCode::FAILURE;
        };
        let compile_ms = milliseconds(compile_started.elapsed());
        let run_started = Instant::now();
        let mut yields = 0_u64;
        let mut output_batches = 0_u64;
        let mut output_ops = 0_u64;
        loop {
            match vm.run(1_000_000) {
                VmEvent::Yield => yields += 1,
                VmEvent::OutputBatch { ops } => {
                    output_batches += 1;
                    output_ops += ops.len() as u64;
                }
                VmEvent::Halt { .. } => break,
                event => {
                    eprintln!("unexpected {name} benchmark event: {event:?}");
                    return ExitCode::FAILURE;
                }
            }
        }
        results.insert(
            name.into(),
            json!({
                "compileMs": compile_ms,
                "runMs": milliseconds(run_started.elapsed()),
                "yields": yields,
                "outputBatches": output_batches,
                "outputOps": output_ops,
            }),
        );
    }
    println!(
        "{}",
        json!({ "iterations": iterations, "workloads": results })
    );
    ExitCode::SUCCESS
}

fn compile(path: String, text: String) -> Option<Vm> {
    match compile_bundle(ProgramBundle {
        profile: CompatibilityProfile::EmuEe,
        debug_mode: false,
        gamebase_version_defined: false,
        initial_variables: Vec::new(),
        character_templates: Vec::new(),
        index_names: Vec::new(),
        extended_data: brera_core::ExtendedDataConfig::default(),
        translations: brera_core::TranslationTables::default(),
        renames: Vec::new(),
        project_config: None,
        sources: vec![ProgramSource {
            path,
            text,
            layer: 0,
        }],
    }) {
        Ok(program) => Some(Vm::new(program)),
        Err(diagnostics) => {
            for diagnostic in diagnostics {
                eprintln!(
                    "{}:{}:{}: {}",
                    diagnostic.span.source,
                    diagnostic.span.line,
                    diagnostic.span.column,
                    diagnostic.message
                );
            }
            None
        }
    }
}

fn milliseconds(duration: Duration) -> f64 {
    duration.as_secs_f64() * 1_000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use brera_core::{Diagnostic, Span};

    #[test]
    fn benchmark_options_reject_invalid_counts() {
        for (args, expected) in [
            (vec![], (false, 100_000)),
            (vec!["1"], (false, 1)),
            (vec!["suite"], (true, 100_000)),
            (vec!["suite", "1"], (true, 1)),
            (vec!["0"], (false, 0)),
        ] {
            let args = args.into_iter().map(OsString::from).collect::<Vec<_>>();
            assert_eq!(parse_benchmark_args(&args), Ok(expected));
        }
        for args in [
            vec!["1x"],
            vec!["suite", "1x"],
            vec!["-1"],
            vec!["4294967296"],
            vec!["1", "extra"],
            vec!["suite", "1", "extra"],
        ] {
            let args = args.into_iter().map(OsString::from).collect::<Vec<_>>();
            assert!(parse_benchmark_args(&args).is_err(), "{args:?}");
        }
    }

    #[test]
    fn check_options_validate_flags_and_values() {
        let args = [
            "project",
            "--variable",
            "A",
            "--json",
            "--variable",
            "F::B",
            "--require-startup",
        ]
        .map(OsString::from);
        let options = CheckOptions::parse(&args).unwrap();
        assert_eq!(options.path, Path::new("project"));
        assert!(options.json && options.require_startup);
        assert_eq!(options.variables, ["A", "F::B"]);

        for args in [
            vec![],
            vec![""],
            vec!["--json"],
            vec!["project", "--require-startu"],
            vec!["project", "--variable"],
            vec!["project", "--variable", "--json"],
            vec!["project", "--variable", ""],
            vec!["project", "extra"],
        ] {
            let args = args.into_iter().map(OsString::from).collect::<Vec<_>>();
            assert!(CheckOptions::parse(&args).is_err(), "{args:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn check_options_accept_non_unicode_paths_but_not_variable_names() {
        use std::os::unix::ffi::OsStringExt;

        let name = OsString::from_vec(b"a\xff".to_vec());
        assert!(CheckOptions::parse(std::slice::from_ref(&name)).is_ok());
        let args = [
            OsString::from("project"),
            OsString::from("--variable"),
            name,
        ];
        assert!(CheckOptions::parse(&args).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn project_check_reads_only_selected_config_alias() {
        let root =
            std::env::temp_dir().join(format!("brera-cli-config-alias-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n").unwrap();
        fs::write(root.join("emuera.config"), "SearchSubdirectory:NO\n").unwrap();
        fs::write(root.join("EMUERA.CONFIG"), [0xef, 0xbb, 0xbf, 0xff]).unwrap();
        assert_eq!(check_project(&root, true, true, &[]), ExitCode::SUCCESS);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn project_check_rejects_non_unicode_source_paths() {
        use std::os::unix::ffi::OsStringExt;
        let root =
            std::env::temp_dir().join(format!("brera-cli-invalid-path-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n").unwrap();
        let invalid = std::ffi::OsString::from_vec(b"A\xff.ERB".to_vec());
        fs::write(root.join(invalid), "@EXTRA\nRETURN\n").unwrap();
        assert_eq!(check_project(&root, true, true, &[]), ExitCode::FAILURE);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn project_check_rejects_backslashes_in_source_names() {
        let root = std::env::temp_dir().join(format!("brera-cli-backslash-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n").unwrap();
        fs::write(root.join("ERB\\FOO.ERB"), "@OTHER\nRETURN\n").unwrap();
        assert_eq!(check_project(&root, true, true, &[]), ExitCode::FAILURE);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn project_check_ignores_backslashes_in_unrelated_config_names() {
        let root =
            std::env::temp_dir().join(format!("brera-cli-raw-config-{}", std::process::id()));
        fs::create_dir_all(root.join("CSV")).unwrap();
        fs::write(root.join("MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n").unwrap();
        fs::write(root.join("CSV/_default.config"), "SearchSubdirectory:NO\n").unwrap();
        fs::write(
            root.join("CSV\\_default.config"),
            "SearchSubdirectory:YES\n",
        )
        .unwrap();
        assert_eq!(check_project(&root, true, true, &[]), ExitCode::SUCCESS);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn project_check_rejects_invalid_nested_erd_and_varext_names() {
        use std::os::unix::ffi::OsStringExt;
        let root =
            std::env::temp_dir().join(format!("brera-cli-nested-name-{}", std::process::id()));
        fs::create_dir_all(root.join("ERB/nested")).unwrap();
        fs::create_dir_all(root.join("CSV/nested")).unwrap();
        fs::write(root.join("ERB/MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n").unwrap();
        fs::write(root.join("emuera.config"), "SearchSubdirectory:NO\n").unwrap();
        let erd = root
            .join("ERB/nested")
            .join(OsString::from_vec(b"invalid-\xff.ERD".to_vec()));
        fs::write(&erd, "").unwrap();
        assert_eq!(check_project(&root, true, true, &[]), ExitCode::FAILURE);
        fs::remove_file(erd).unwrap();
        let varext = root
            .join("CSV/nested")
            .join(OsString::from_vec(b"VarExt-\xff.csv".to_vec()));
        fs::write(varext, "").unwrap();
        assert_eq!(check_project(&root, true, true, &[]), ExitCode::FAILURE);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn project_check_skips_generator_coordination_directory() {
        let root =
            std::env::temp_dir().join(format!("brera-cli-coordination-{}", std::process::id()));
        fs::create_dir_all(root.join(".brera-generator")).unwrap();
        fs::write(root.join("MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n").unwrap();
        fs::write(root.join("emuera.config"), "SearchSubdirectory:YES\n").unwrap();
        fs::write(
            root.join(".brera-generator/BAD.ERB"),
            [0xef, 0xbb, 0xbf, 0xff],
        )
        .unwrap();
        assert_eq!(check_project(&root, true, true, &[]), ExitCode::SUCCESS);
        fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn project_check_accepts_non_unicode_root() {
        use std::os::unix::ffi::OsStringExt;
        let mut name = format!("brera-cli-root-{}-", std::process::id()).into_bytes();
        name.push(0xff);
        let root = std::env::temp_dir().join(std::ffi::OsString::from_vec(name));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n").unwrap();
        assert_eq!(check_project(&root, true, true, &[]), ExitCode::SUCCESS);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn lazy_source_companions_are_not_read() {
        let root = std::env::temp_dir().join(format!("brera-cli-lazy-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("emuera.config"), "UseLazyLoading:YES\n").unwrap();
        fs::write(root.join("MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n").unwrap();
        fs::write(root.join("MAIN_T.ERB"), [0xef, 0xbb, 0xbf, 0xff]).unwrap();
        assert_eq!(check_project(&root, true, true, &[]), ExitCode::SUCCESS);
        fs::write(root.join("emuera.config"), "UseLazyLoading:NO\n").unwrap();
        assert_eq!(check_project(&root, true, true, &[]), ExitCode::FAILURE);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn project_check_accepts_hotkey_only_snapshot() {
        let root = std::env::temp_dir().join(format!("brera-cli-hotkey-{}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("HOTKEY.ERB"), "@HOTKEY(KEY)\nRETURN -1\n").unwrap();
        assert_eq!(check_project(&root, false, false, &[]), ExitCode::SUCCESS);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn diagnostics_are_sorted_independently_of_input_order() {
        let paths = vec!["B.ERB".into(), "A.ERB".into()];
        let diagnostics = vec![
            Diagnostic::warning(
                "W_Z",
                "warning",
                Span {
                    source: 0,
                    line: 3,
                    column: 1,
                    length: 1,
                },
            ),
            Diagnostic::error(
                "E_B",
                "error",
                Span {
                    source: 1,
                    line: 2,
                    column: 1,
                    length: 1,
                },
            ),
            Diagnostic::error(
                "E_A",
                "error",
                Span {
                    source: 1,
                    line: 2,
                    column: 1,
                    length: 1,
                },
            ),
        ];
        let forward = json_diagnostics(&diagnostics, &paths);
        let reversed = json_diagnostics(&diagnostics.into_iter().rev().collect::<Vec<_>>(), &paths);
        assert_eq!(forward, reversed);
        assert_eq!(
            forward
                .iter()
                .map(|entry| entry["code"].as_str().unwrap())
                .collect::<Vec<_>>(),
            ["E_A", "E_B", "W_Z"]
        );
        let warning =
            Diagnostic::warning("W_SHADOWED_SOURCE_COMPANION", "shadowed", Span::default());
        assert_eq!(json_diagnostics(&[warning], &paths)[0]["path"], "<project>");
    }

    fn compile(source: &str) -> Program {
        compile_bundle(ProgramBundle {
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: source.into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap()
    }

    fn compile_with_config(source: &str, project_config: brera_core::ProjectConfig) -> Program {
        compile_bundle(ProgramBundle {
            project_config: Some(project_config),
            sources: vec![ProgramSource {
                path: "ERB/TEST.ERB".into(),
                text: source.into(),
                layer: 0,
            }],
            ..ProgramBundle::default()
        })
        .unwrap()
    }

    #[test]
    fn variable_inspection_uses_runtime_identifier_keys() {
        let program = compile("#DIM Straße, 2\n#DIM STRASSE, 3\n@SYSTEM_TITLE\nRETURN\n");
        let strasse = inspected_variable(&program, "Straße").unwrap();
        let strasse_expanded = inspected_variable(&program, "STRASSE").unwrap();
        assert_ne!(strasse, strasse_expanded);
        assert_eq!(program.variable_layouts[strasse].dimensions, [2]);
        assert_eq!(program.variable_layouts[strasse_expanded].dimensions, [3]);
    }

    #[test]
    fn variable_inspection_uses_runtime_keys_for_qualified_locals() {
        let program = compile("@SYSTEM_TITLE\nRETURN\n@SHOW\n#FUNCTION\n#DIM Straße, 2\nRETURN\n");
        let variable = inspected_variable(&program, "show::STRASSE");
        assert!(variable.is_none());
        assert!(inspected_variable(&program, "SHOW::straße").is_some());
    }

    #[test]
    fn reachability_finds_direct_skipped_targets() {
        let program = compile(
            "@SYSTEM_TITLE\nCALL BROKEN\nRETURN\n@BROKEN\nNOT_A_COMMAND\n@UNUSED\nRETURN\n",
        );
        let analysis = analyze_reachability(&program);
        let broken = program
            .functions
            .iter()
            .position(|function| function.name == "BROKEN")
            .unwrap();
        assert!(analysis.reachable[broken]);
        assert_eq!(analysis.callers[broken].len(), 1);
        assert!(!analysis.dynamic_possible);
    }

    #[test]
    fn skipped_function_identity_lookup_matches_first_exact_function() {
        let mut program = compile("@SYSTEM_TITLE\nRETURN\n@BROKEN\nPRINTSL ESCAPE(1)\nRETURN\n");
        let skipped = &program.skipped_functions[0];
        let first = program
            .functions
            .iter()
            .position(|candidate| candidate.name == skipped.name && candidate.span == skipped.span)
            .unwrap();
        program.functions.push(program.functions[first].clone());
        let analysis = analyze_reachability(&program);
        for (index, skipped) in program.skipped_functions.iter().enumerate() {
            assert_eq!(
                analysis.skipped_function_ids[index],
                program.functions.iter().position(|candidate| {
                    candidate.name == skipped.name && candidate.span == skipped.span
                })
            );
        }
    }

    #[test]
    fn reachability_finds_literal_dynamic_calls_to_skipped_targets() {
        let program = compile(
            "@SYSTEM_TITLE\nCALLFORM %\"BROKEN\"%\nRETURN\n@BROKEN\nPRINTSL ESCAPE(1)\nRETURN\n",
        );
        let analysis = analyze_reachability(&program);
        let broken = program
            .functions
            .iter()
            .position(|function| function.name == "BROKEN")
            .unwrap();
        assert!(!program.functions[broken].callable);
        assert!(analysis.reachable[broken]);
        assert!(!analysis.dynamic_possible);
        let failures = startup_validation_failures(&program, &analysis);
        assert_eq!(failures[0].name, "BROKEN");
    }

    #[test]
    fn reachability_tracks_method_targets_and_the_selected_branch() {
        let broken = "@BROKEN\n#FUNCTION\nNOT_A_COMMAND\n";
        let good = "@GOOD\n#FUNCTION\nRETURNF 42\n";
        for expression in [
            r#"GETMETH("BROKEN", 7)"#,
            r#"5 + GETMETH("BRO" + "KEN", 7)"#,
            r#"GETMETH("broken", 7)"#,
        ] {
            let program = compile(&format!(
                "@SYSTEM_TITLE\nPRINTVL {expression}\nRETURN\n{broken}"
            ));
            let analysis = analyze_reachability(&program);
            assert!(!analysis.dynamic_possible, "{expression}");
            assert_eq!(
                startup_validation_failures(&program, &analysis).len(),
                1,
                "{expression}"
            );
        }
        for expression in [
            r#"GETMETH("GOOD", BROKEN())"#,
            r#"GETMETH("MISSING", 7, BROKEN())"#,
        ] {
            let program = compile(&format!(
                "@SYSTEM_TITLE\nPRINTVL {expression}\nRETURN\n{good}{broken}"
            ));
            let analysis = analyze_reachability(&program);
            assert!(
                startup_validation_failures(&program, &analysis).is_empty(),
                "{expression}"
            );
            assert!(!analysis.dynamic_possible, "{expression}");
        }
        let program = compile(&format!(
            "@SYSTEM_TITLE\nPRINTVL GETMETH(\"OTHER\", BROKEN())\nRETURN\n@OTHER\n#FUNCTIONS\nRETURNF \"no\"\n{broken}"
        ));
        let analysis = analyze_reachability(&program);
        assert!(startup_validation_failures(&program, &analysis).is_empty());
        let other = program
            .functions
            .iter()
            .position(|function| function.name == "OTHER")
            .unwrap();
        assert!(!analysis.reachable[other]);
        let program = compile(&format!(
            "@SYSTEM_TITLE\nLOCALS = BROKEN\nPRINTVL GETMETH(LOCALS, 7)\nRETURN\n{broken}"
        ));
        let analysis = analyze_reachability(&program);
        assert!(analysis.dynamic_possible);
        assert!(startup_validation_failures(&program, &analysis).is_empty());
        let program = compile(&format!(
            r#"@SYSTEM_TITLE
PRINTVL GETMETH(" BROKEN ", 7)
RETURN
{broken}"#
        ));
        let analysis = analyze_reachability(&program);
        assert!(startup_validation_failures(&program, &analysis).is_empty());
        assert!(!analysis.dynamic_possible);

        let mut program = compile(&format!(
            r#"@SYSTEM_TITLE
PRINTVL GETMETH(" BROKEN ", 7)
RETURN
{broken}"#
        ));
        program.skipped_functions[0].source_name = " BROKEN ".into();
        let analysis = analyze_reachability(&program);
        assert_eq!(startup_validation_failures(&program, &analysis).len(), 1);
    }

    #[test]
    fn reachability_tracks_string_methods_and_nested_names() {
        let program = compile(
            r#"@SYSTEM_TITLE
PRINTSL GETMETHS("BROKEN", "fallback")
RETURN
@BROKEN
#FUNCTIONS
NOT_A_COMMAND
"#,
        );
        let analysis = analyze_reachability(&program);
        assert_eq!(startup_validation_failures(&program, &analysis).len(), 1);
        assert!(!analysis.dynamic_possible);

        let program = compile(
            r#"@SYSTEM_TITLE
PRINTVL GETMETH(GETMETHS("NAME", "NO"), 7)
RETURN
@NAME
#FUNCTIONS
NOT_A_COMMAND
"#,
        );
        let analysis = analyze_reachability(&program);
        assert_eq!(startup_validation_failures(&program, &analysis).len(), 1);
        assert!(analysis.dynamic_possible);
    }

    #[test]
    fn function_lookup_prefers_callable_dispatch_then_first_fallback() {
        let mut program = compile("@SYSTEM_TITLE\nRETURN\n@OTHER\nRETURN\n");
        program.functions[0].source_name = " target ".into();
        program.functions[0].callable = false;
        program.functions[1].source_name.clear();
        program.functions[1].name = "target".into();
        let index = function_name_index(&program);
        assert_eq!(program.function_id("target"), Some(1));
        assert_eq!(resolve_function(&program, &index, " target "), Some(1));
        assert_eq!(resolve_function(&program, &index, "missing"), None);

        program.dispatch_chains[1].clear();
        let index = function_name_index(&program);
        assert_eq!(program.function_id("target"), None);
        assert_eq!(resolve_function(&program, &index, "target"), Some(0));
    }

    #[test]
    fn reachability_finds_parser_removed_skipped_targets() {
        for call in ["CALL BROKEN", "CALLFORM %\"BROKEN\"%"] {
            let mut config = brera_core::ProjectConfig::default();
            config.runtime_values.insert(
                "SystemAllowFullSpace".into(),
                brera_core::ProjectConfigValue::Int(0),
            );
            let program = compile_with_config(
                &format!("@SYSTEM_TITLE\n{call}\nRETURN\n@BROKEN\nRESULT　= 1\nRETURN\n"),
                config,
            );
            assert_eq!(program.functions.len(), 1);
            let broken = program
                .skipped_functions
                .iter()
                .position(|function| function.name == "BROKEN")
                .unwrap();
            let analysis = analyze_reachability(&program);
            assert!(analysis.skipped_reachable[broken]);
            assert_eq!(analysis.skipped_callers[broken], [0]);
            assert!(!analysis.dynamic_possible);
            let failures = startup_validation_failures(&program, &analysis);
            assert_eq!(failures.len(), 1);
            assert_eq!(failures[0].name, "BROKEN");
            assert!(failures[0].definitely_reachable);
        }
    }

    #[test]
    fn reachability_separates_unknown_dynamic_calls() {
        let program = compile("#DIMS TARGET\n@SYSTEM_TITLE\nCALLFORM TARGET\nRETURN\n");
        let analysis = analyze_reachability(&program);
        assert!(analysis.dynamic_possible);
        assert_eq!(analysis.dynamic_callers.len(), 1);
    }

    #[test]
    fn reachability_finds_expression_function_calls() {
        let program = compile(
            "#DIM RESULT, 1\n@SYSTEM_TITLE\nRESULT = VALUE(3, 4)\nRETURN\n@VALUE, ARG:0, ARG:1\n#FUNCTION\nRETURNF ARG:0 + ARG:1\n",
        );
        let analysis = analyze_reachability(&program);
        let value = program
            .functions
            .iter()
            .position(|function| function.source_name == "VALUE")
            .unwrap();
        assert!(analysis.reachable[value]);
        assert_eq!(analysis.callers[value].len(), 1);
    }

    #[test]
    fn startup_validation_rejects_a_reachable_skipped_function() {
        let program =
            compile("@SYSTEM_TITLE\nCALL BROKEN\nRETURN\n@BROKEN\nPRINTSL ESCAPE(1)\nRETURN\n");
        let analysis = analyze_reachability(&program);
        let failures = startup_validation_failures(&program, &analysis);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].name, "BROKEN");
        assert_eq!(
            failures[0].reason,
            "definitely reachable function is skipped"
        );
        assert!(failures[0].definitely_reachable);
        assert!(startup_validation_failed(true, &failures));
    }

    #[test]
    fn startup_validation_rejects_a_skipped_eventfirst_root() {
        let program = compile("@SYSTEM_TITLE\nRETURN\n@EVENTFIRST\nPRINTSL ESCAPE(1)\nRETURN\n");
        let analysis = analyze_reachability(&program);
        let failures = startup_validation_failures(&program, &analysis);
        assert_eq!(failures.len(), 1);
        assert_eq!(failures[0].name, "EVENTFIRST");
        assert_eq!(failures[0].reason, "known startup root is skipped");
        assert!(!failures[0].definitely_reachable);
    }

    #[test]
    fn startup_validation_allows_unreachable_optional_skips_and_default_mode() {
        let program = compile("@SYSTEM_TITLE\nRETURN\n@OPTIONAL\nPRINTSL ESCAPE(1)\nRETURN\n");
        let analysis = analyze_reachability(&program);
        let failures = startup_validation_failures(&program, &analysis);
        assert!(failures.is_empty());
        assert!(!startup_validation_failed(false, &failures));
        assert!(
            program
                .skipped_functions
                .iter()
                .any(|function| function.name == "OPTIONAL")
        );
    }

    #[test]
    fn startup_validation_ignores_skipped_event_handler_with_valid_representative() {
        let program =
            compile("@SYSTEM_TITLE\nRETURN\n@EVENTFIRST\nNOT_A_COMMAND\n@EVENTFIRST\nRETURN\n");
        let analysis = analyze_reachability(&program);
        assert!(program.function_id("EVENTFIRST").is_some());
        assert!(
            program
                .skipped_functions
                .iter()
                .any(|function| function.name == "EVENTFIRST")
        );
        assert!(
            startup_validation_failures(&program, &analysis)
                .iter()
                .all(|failure| failure.name != "EVENTFIRST")
        );
    }

    #[test]
    fn builtin_usage_includes_expression_functions() {
        let program = compile("#DIM RESULT\n@SYSTEM_TITLE\nRESULT = STRLENS(\"あ\")\nRETURN\n");
        assert!(builtin_usage(&program).contains("STRLENS"));
    }

    #[test]
    fn source_descriptor_uses_decoded_text_bytes() {
        let source = "@SYSTEM_TITLE\nPRINTL あ\nRETURN\n";
        let (bytes, _, malformed) = encoding_rs::SHIFT_JIS.encode(source);
        assert!(!malformed);
        let path = std::env::temp_dir().join(format!(
            "brera-cli-source-{}-{}.erb",
            std::process::id(),
            source.len(),
        ));
        fs::write(&path, bytes).unwrap();
        let (descriptor, _) =
            read_source_snapshot(&path, "ERB/TEST.ERB".into(), usize::MAX).unwrap();
        fs::remove_file(&path).unwrap();
        assert_eq!(descriptor.bytes, source.len() as u64);
    }

    #[test]
    fn source_snapshot_enforces_decoded_budget_across_encodings() {
        let source = "abcあ🙂";
        let cp932_source = "abcあ";
        let mut utf8_bom = vec![0xef, 0xbb, 0xbf];
        utf8_bom.extend_from_slice(source.as_bytes());
        let mut utf16_le = vec![0xff, 0xfe];
        let mut utf16_be = vec![0xfe, 0xff];
        for unit in source.encode_utf16() {
            utf16_le.extend_from_slice(&unit.to_le_bytes());
            utf16_be.extend_from_slice(&unit.to_be_bytes());
        }
        let mut utf32_le = vec![0xff, 0xfe, 0, 0];
        let mut utf32_be = vec![0, 0, 0xfe, 0xff];
        for character in source.chars() {
            utf32_le.extend_from_slice(&u32::from(character).to_le_bytes());
            utf32_be.extend_from_slice(&u32::from(character).to_be_bytes());
        }
        let cp932 = encoding_rs::SHIFT_JIS.encode(cp932_source).0.into_owned();
        let cases = [
            (source.as_bytes().to_vec(), source),
            (utf8_bom, source),
            (utf16_le, source),
            (utf16_be, source),
            (utf32_le, source),
            (utf32_be, source),
            (cp932, cp932_source),
        ];
        let path =
            std::env::temp_dir().join(format!("brera-cli-source-budget-{}", std::process::id()));
        for (bytes, expected) in cases {
            fs::write(&path, bytes).unwrap();
            let (descriptor, text) =
                read_source_snapshot(&path, "TEST.ERB".into(), expected.len()).unwrap();
            assert_eq!(text, expected);
            assert_eq!(descriptor.bytes, expected.len() as u64);
            assert!(matches!(
                read_source_snapshot(&path, "TEST.ERB".into(), expected.len() - 1),
                Err(SourceReadError::Limit)
            ));
        }
        fs::write(&path, [0xef, 0xbb, 0xbf]).unwrap();
        assert_eq!(
            read_source_snapshot(&path, "TEST.ERB".into(), 0).unwrap().1,
            ""
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn source_snapshot_checks_unicode_across_chunk_boundaries() {
        let source = format!("{}🙂", "a".repeat(8192));
        let mut bytes = vec![0xff, 0xfe];
        for unit in source.encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let path =
            std::env::temp_dir().join(format!("brera-cli-source-chunks-{}", std::process::id()));
        fs::write(&path, &bytes).unwrap();
        assert_eq!(
            read_source_snapshot(&path, "TEST.ERB".into(), source.len())
                .unwrap()
                .1,
            source
        );
        bytes.pop();
        fs::write(&path, &bytes).unwrap();
        assert!(
            matches!(read_source_snapshot(&path, "TEST.ERB".into(), usize::MAX), Err(SourceReadError::Io(error)) if error.kind() == io::ErrorKind::InvalidData)
        );
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn file_source_provider_uses_discovery_snapshot_after_same_length_mutation() {
        let source = "@SYSTEM_TITLE\nPRINTL A\nRETURN\n";
        let replacement = "@SYSTEM_TITLE\nPRINTL B\nRETURN\n";
        assert_eq!(source.len(), replacement.len());
        let path = std::env::temp_dir().join(format!(
            "brera-cli-provider-snapshot-{}-{}",
            std::process::id(),
            source.len(),
        ));
        fs::write(&path, source).unwrap();
        let (descriptor, snapshot) =
            read_source_snapshot(&path, "ERB/TEST.ERB".into(), usize::MAX).unwrap();
        let mut provider = FileSourceProvider {
            descriptors: vec![descriptor],
            retained_source_bytes: snapshot.len() as u64,
            texts: vec![Some(snapshot)],
        };
        fs::write(&path, replacement).unwrap();
        assert_eq!(provider.retained_source_bytes(), source.len() as u64);
        assert_eq!(provider.read(0).unwrap(), source);
        assert_eq!(provider.read_final(0).unwrap(), source);
        assert_eq!(provider.retained_source_bytes(), 0);
        assert!(provider.read(0).is_err());
        assert!(provider.read_final(0).is_err());
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn lazy_source_paths_match_compiler_filtering() {
        let descriptors = [
            CompileSourceDescriptor {
                path: "ERB/A.ERB".into(),
                layer: 0,
                bytes: 1,
            },
            CompileSourceDescriptor {
                path: "ERB/A_t.ERB".into(),
                layer: 0,
                bytes: 1,
            },
            CompileSourceDescriptor {
                path: "ERB/Z.ERB".into(),
                layer: 0,
                bytes: 1,
            },
        ];
        assert_eq!(
            brera_core::compile_source_paths(&descriptors, true, false),
            ["ERB/A.ERB", "ERB/Z.ERB"]
        );
        assert_eq!(
            brera_core::compile_source_paths(&descriptors, false, false),
            ["ERB/A.ERB", "ERB/A_t.ERB", "ERB/Z.ERB"]
        );
    }

    #[test]
    fn decodes_supported_single_file_source_encodings() {
        let source = "@SYSTEM_TITLE\nPRINTL あ\nRETURN\n";
        let mut utf8_bom = vec![0xef, 0xbb, 0xbf];
        utf8_bom.extend_from_slice(source.as_bytes());
        assert_eq!(decode_project_text(&utf8_bom).unwrap(), source);

        let (shift_jis, _, had_errors) = encoding_rs::SHIFT_JIS.encode(source);
        assert!(!had_errors);
        assert_eq!(decode_project_text(&shift_jis).unwrap(), source);
        assert_eq!(
            decode_project_text(&[0xa0, 0xfd, 0xfe, 0xff]).unwrap(),
            "\u{f8f0}\u{f8f1}\u{f8f2}\u{f8f3}"
        );

        let mut utf16 = vec![0xff, 0xfe];
        for unit in source.encode_utf16() {
            utf16.extend_from_slice(&unit.to_le_bytes());
        }
        assert_eq!(decode_project_text(&utf16).unwrap(), source);

        let mut utf32 = vec![0x00, 0x00, 0xfe, 0xff];
        for value in source.chars().map(u32::from) {
            utf32.extend_from_slice(&value.to_be_bytes());
        }
        assert_eq!(decode_project_text(&utf32).unwrap(), source);
    }

    #[test]
    fn rejects_malformed_project_source_encodings() {
        let cases = [
            vec![0xff, 0xfe, 0x41],
            vec![0xff, 0xfe, 0x00, 0xd8],
            vec![0xff, 0xfe, 0x00, 0x00, 0x41],
            vec![0xff, 0xfe, 0x00, 0x00, 0x00, 0x00, 0x11, 0x00],
            vec![0x82],
            vec![0xef, 0xbb, 0xbf, 0x82, 0xa0],
        ];
        for bytes in cases {
            let error = decode_project_text(&bytes).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        }
    }

    #[cfg(unix)]
    #[test]
    fn project_walker_skips_directory_symlinks() {
        use std::{
            os::unix::fs::symlink,
            sync::atomic::{AtomicUsize, Ordering},
        };

        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let root = std::env::temp_dir().join(format!(
            "brera-cli-walker-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        let project = root.join("ERB");
        fs::create_dir_all(project.join("nested")).unwrap();
        fs::create_dir_all(root.join("CSV/nested")).unwrap();
        fs::write(project.join("MAIN.ERB"), "@SYSTEM_TITLE\nRETURN\n").unwrap();
        fs::write(project.join("nested/INNER.ERB"), "@INNER\nRETURN\n").unwrap();
        fs::write(project.join("nested/INDEX.ERD"), "").unwrap();
        fs::write(project.join("INDEX.ERD"), "").unwrap();
        fs::write(root.join("CSV/nested/VarExtAddon.csv"), "").unwrap();
        fs::write(root.join("CSV/VarExtData.csv"), "").unwrap();
        fs::write(root.join("CSV/nested/INDEX.ERD"), "").unwrap();
        symlink(&root, project.join("loop")).unwrap();

        let mut paths = Vec::new();
        collect_project_files(&root, true, &mut paths).unwrap();
        let mut paths = paths
            .iter()
            .map(|path| path.strip_prefix(&root).unwrap().to_path_buf())
            .collect::<Vec<_>>();
        paths.sort();
        assert_eq!(
            paths,
            vec![
                PathBuf::from("CSV/VarExtData.csv"),
                PathBuf::from("CSV/nested/INDEX.ERD"),
                PathBuf::from("CSV/nested/VarExtAddon.csv"),
                PathBuf::from("ERB/INDEX.ERD"),
                PathBuf::from("ERB/MAIN.ERB"),
                PathBuf::from("ERB/nested/INDEX.ERD"),
                PathBuf::from("ERB/nested/INNER.ERB"),
            ]
        );
        let mut top_level_paths = Vec::new();
        collect_project_files(&root, false, &mut top_level_paths).unwrap();
        let mut top_level_paths = top_level_paths
            .iter()
            .map(|path| path.strip_prefix(&root).unwrap().to_path_buf())
            .collect::<Vec<_>>();
        top_level_paths.sort();
        assert_eq!(
            top_level_paths,
            vec![
                PathBuf::from("CSV/VarExtData.csv"),
                PathBuf::from("CSV/nested/VarExtAddon.csv"),
                PathBuf::from("ERB/INDEX.ERD"),
                PathBuf::from("ERB/MAIN.ERB"),
                PathBuf::from("ERB/nested/INDEX.ERD"),
            ]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn fallback_project_walker_skips_generated_and_metadata_directories() {
        let root = std::env::temp_dir().join(format!(
            "brera-cli-fallback-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        fs::create_dir_all(root.join("nested")).unwrap();
        fs::write(root.join("ROOT.ERB"), "@SYSTEM_TITLE\nRETURN\n").unwrap();
        fs::write(root.join("nested/KEEP.ERB"), "@KEEP\nRETURN\n").unwrap();
        for directory in [
            ".git",
            ".svn",
            "node_modules",
            "sav",
            "NoDe_Modules",
            "ExTenSions",
        ] {
            fs::create_dir_all(root.join(directory)).unwrap();
            fs::write(root.join(directory).join("SKIP.ERB"), "@SKIP\nRETURN\n").unwrap();
        }

        let mut paths = Vec::new();
        collect_project_files(&root, true, &mut paths).unwrap();
        let mut paths = paths
            .iter()
            .map(|path| path.strip_prefix(&root).unwrap().to_path_buf())
            .collect::<Vec<_>>();
        paths.sort();
        assert_eq!(
            paths,
            [PathBuf::from("ROOT.ERB"), PathBuf::from("nested/KEEP.ERB")]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn recursive_project_walker_visits_directories_before_files() {
        let root = std::env::temp_dir().join(format!(
            "brera-cli-order-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        let erb = root.join("ERB");
        fs::create_dir_all(erb.join("sub")).unwrap();
        fs::create_dir_all(erb.join("deep")).unwrap();
        fs::write(erb.join("Z.ERB"), "@Z\nRETURN\n").unwrap();
        fs::write(erb.join("sub/INNER.ERB"), "@INNER\nRETURN\n").unwrap();
        fs::write(erb.join("A.ERB"), "@A\nRETURN\n").unwrap();
        fs::write(erb.join("deep/DEEP.ERB"), "@DEEP\nRETURN\n").unwrap();

        let mut paths = Vec::new();
        collect_project_files(&root, true, &mut paths).unwrap();
        let paths = paths
            .iter()
            .map(|path| {
                path.strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            paths,
            [
                "ERB/deep/DEEP.ERB",
                "ERB/sub/INNER.ERB",
                "ERB/A.ERB",
                "ERB/Z.ERB",
            ]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn project_walker_orders_root_and_nested_files_by_utf16() {
        let root = std::env::temp_dir().join(format!(
            "brera-cli-ordinal-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        ));
        #[cfg(unix)]
        use std::os::unix::ffi::OsStringExt;
        let cases = [
            (OsString::from("standard"), "ERB"),
            (OsString::from("fallback"), "nested"),
            #[cfg(unix)]
            (OsString::from_vec(b"nonutf8-\xff".to_vec()), "ERB"),
        ];
        for (name, directory) in cases {
            let project = root.join(name);
            fs::create_dir_all(project.join(directory)).unwrap();
            for path in [
                "Z.ERB".to_owned(),
                "A.ERB".to_owned(),
                format!("{directory}/\u{e000}.ERB"),
                format!("{directory}/\u{10000}.ERB"),
            ] {
                fs::write(project.join(path), "@TEST\nRETURN\n").unwrap();
            }
            let mut paths = Vec::new();
            collect_project_files(&project, true, &mut paths).unwrap();
            let paths = paths
                .iter()
                .map(|path| {
                    path.strip_prefix(&project)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/")
                })
                .collect::<Vec<_>>();
            assert_eq!(
                paths,
                [
                    "A.ERB".to_owned(),
                    "Z.ERB".to_owned(),
                    format!("{directory}/\u{10000}.ERB"),
                    format!("{directory}/\u{e000}.ERB"),
                ]
            );
        }
        fs::remove_dir_all(root).unwrap();
    }
}
