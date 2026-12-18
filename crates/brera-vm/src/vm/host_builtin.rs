use super::*;

impl Vm {
    pub(super) fn eval_machine_builtin(
        &mut self,
        id: u32,
        args: &[Value],
        span: Span,
    ) -> Result<Value, VmEvent> {
        self.eval_machine_builtin_with_sprite_identity(id, args, span, None, None)
    }

    pub(super) fn eval_machine_builtin_with_sprite_identity(
        &mut self,
        id: u32,
        args: &[Value],
        span: Span,
        sprite_identity: Option<u64>,
        selected_sprite_identity: Option<u64>,
    ) -> Result<Value, VmEvent> {
        let (request, continuation) = match id {
            builtin_id::EXISTFILE | builtin_id::EXISTSOUND => {
                if args.len() != 1 {
                    let name = if id == builtin_id::EXISTSOUND {
                        "EXISTSOUND"
                    } else {
                        "EXISTFILE"
                    };
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("{name} expects 1..=1 arguments, got {}", args.len()),
                        span,
                    ));
                }
                let path = args[0].as_string();
                (
                    HostRequest::FileExists {
                        path: if id == builtin_id::EXISTSOUND {
                            format!("sound/{}", path.replace('\\', "/"))
                        } else {
                            path
                        },
                    },
                    HostContinuation::ExpressionFileExists,
                )
            }
            builtin_id::FIND_CHARADATA | builtin_id::FIND_VARDATA => {
                let name = if id == builtin_id::FIND_CHARADATA {
                    "FIND_CHARADATA"
                } else {
                    "FIND_VARDATA"
                };
                if args.len() > 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("{name} expects 0..=1 arguments, got {}", args.len()),
                        span,
                    ));
                }
                let pattern = args.first().map_or_else(|| "*".into(), Value::as_string);
                (
                    HostRequest::ListFiles {
                        path: "dat".into(),
                        recursive: false,
                    },
                    if id == builtin_id::FIND_CHARADATA {
                        HostContinuation::ExpressionFindCharaData { pattern }
                    } else {
                        HostContinuation::ExpressionFindVarData { pattern }
                    },
                )
            }
            builtin_id::CHKDATA => {
                if args.len() != 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("CHKDATA expects 1..=1 arguments, got {}", args.len()),
                        span,
                    ));
                }
                let slot = args[0].as_int();
                if !(0..=i64::from(i32::MAX)).contains(&slot) {
                    return Err(self.fault(
                        "E_CHKDATA_SLOT",
                        "CHKDATA slot must be in 0..2147483647",
                        span,
                    ));
                }
                (
                    HostRequest::ReadSaveHeader {
                        scan_remaining: None,
                        path: self.save_file_path(&format!("save{slot:02}.sav")),
                    },
                    HostContinuation::ExpressionCheckData,
                )
            }
            builtin_id::CHKGLOBALDATA => {
                if args.len() != 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("CHKGLOBALDATA expects 1..=1 arguments, got {}", args.len()),
                        span,
                    ));
                }
                (
                    HostRequest::ReadGlobalData {
                        path: self.save_file_path("global.sav"),
                    },
                    HostContinuation::ExpressionCheckData,
                )
            }
            builtin_id::ASYNC => {
                let Some((function, arguments)) = args.split_first() else {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        "ASYNC expects at least one argument",
                        span,
                    ));
                };
                (
                    HostRequest::AsyncStart {
                        function: function.as_string(),
                        arguments: arguments.to_vec(),
                    },
                    HostContinuation::ExpressionAsyncInteger { ready: false },
                )
            }
            builtin_id::ASYNCREADY
            | builtin_id::ASYNCSTATUS
            | builtin_id::ASYNCCANCEL
            | builtin_id::ASYNCRELEASE
            | builtin_id::ASYNCERROR => {
                if args.len() != 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        "async handle operation expects exactly one argument",
                        span,
                    ));
                }
                let handle = u32::try_from(args[0].as_int()).map_err(|_| {
                    self.fault(
                        "E_ASYNC_HANDLE",
                        "async task handle must be in 0..4294967295",
                        span,
                    )
                })?;
                match id {
                    builtin_id::ASYNCREADY => (
                        HostRequest::AsyncStatus { handle },
                        HostContinuation::ExpressionAsyncInteger { ready: true },
                    ),
                    builtin_id::ASYNCSTATUS => (
                        HostRequest::AsyncStatus { handle },
                        HostContinuation::ExpressionAsyncInteger { ready: false },
                    ),
                    builtin_id::ASYNCCANCEL => (
                        HostRequest::AsyncCancel { handle },
                        HostContinuation::ExpressionAsyncInteger { ready: false },
                    ),
                    builtin_id::ASYNCRELEASE => (
                        HostRequest::AsyncRelease { handle },
                        HostContinuation::ExpressionAsyncInteger { ready: false },
                    ),
                    _ => (
                        HostRequest::AsyncError { handle },
                        HostContinuation::ExpressionAsyncString,
                    ),
                }
            }
            builtin_id::ASYNCWAIT | builtin_id::ASYNCWAITS => {
                if !(1..=2).contains(&args.len()) {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        "ASYNCWAIT expects one or two arguments",
                        span,
                    ));
                }
                let handle = u32::try_from(args[0].as_int()).map_err(|_| {
                    self.fault(
                        "E_ASYNC_HANDLE",
                        "async task handle must be in 0..4294967295",
                        span,
                    )
                })?;
                let timeout_ms = args
                    .get(1)
                    .map(|value| {
                        u32::try_from(value.as_int()).map_err(|_| {
                            self.fault(
                                "E_ASYNC_TIMEOUT",
                                "async timeout must be in 0..4294967295",
                                span,
                            )
                        })
                    })
                    .transpose()?;
                (
                    HostRequest::AsyncWait { handle, timeout_ms },
                    HostContinuation::ExpressionAsyncWait {
                        string: id == builtin_id::ASYNCWAITS,
                    },
                )
            }
            builtin_id::ASYNCMEMAVAILABLE => {
                if !args.is_empty() {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        "ASYNCMEMAVAILABLE expects no arguments",
                        span,
                    ));
                }
                (
                    HostRequest::SharedMemoryAvailable,
                    HostContinuation::ExpressionSharedMemory,
                )
            }
            builtin_id::ASYNCMEM => {
                if !(1..=2).contains(&args.len()) {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        "ASYNCMEM expects one or two arguments",
                        span,
                    ));
                }
                let size = u32::try_from(args[0].as_int()).map_err(|_| {
                    self.fault(
                        "E_ASYNCMEM_SIZE",
                        "async memory size must be in 0..4294967295",
                        span,
                    )
                })?;
                (
                    HostRequest::SharedMemoryAllocate {
                        size,
                        element_type: args.get(1).map_or_else(|| "i32".into(), Value::as_string),
                    },
                    HostContinuation::ExpressionSharedMemory,
                )
            }
            builtin_id::ASYNCMEMSIZE | builtin_id::ASYNCMEMFREE => {
                if args.len() != 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        "async memory handle operation expects exactly one argument",
                        span,
                    ));
                }
                let handle = shared_memory_u32(self, &args[0], "handle", span)?;
                (
                    if id == builtin_id::ASYNCMEMSIZE {
                        HostRequest::SharedMemorySize { handle }
                    } else {
                        HostRequest::SharedMemoryFree { handle }
                    },
                    HostContinuation::ExpressionSharedMemory,
                )
            }
            builtin_id::ASYNCMEMGET | builtin_id::ASYNCRAWGET => {
                if args.len() != 2 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        "async memory read expects exactly two arguments",
                        span,
                    ));
                }
                (
                    HostRequest::SharedMemoryRead {
                        handle: shared_memory_u32(self, &args[0], "handle", span)?,
                        index: shared_memory_u32(self, &args[1], "index", span)?,
                        raw: id == builtin_id::ASYNCRAWGET,
                    },
                    HostContinuation::ExpressionSharedMemory,
                )
            }
            builtin_id::ASYNCMEMSET | builtin_id::ASYNCRAWSET => {
                if args.len() != 3 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        "async memory write expects exactly three arguments",
                        span,
                    ));
                }
                (
                    HostRequest::SharedMemoryWrite {
                        handle: shared_memory_u32(self, &args[0], "handle", span)?,
                        index: shared_memory_u32(self, &args[1], "index", span)?,
                        value: args[2].as_int(),
                        raw: id == builtin_id::ASYNCRAWSET,
                    },
                    HostContinuation::ExpressionSharedMemory,
                )
            }
            builtin_id::ASYNCMEMADD => {
                if args.len() != 3 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        "ASYNCMEMADD expects exactly three arguments",
                        span,
                    ));
                }
                (
                    HostRequest::SharedMemoryAdd {
                        handle: shared_memory_u32(self, &args[0], "handle", span)?,
                        index: shared_memory_u32(self, &args[1], "index", span)?,
                        value: args[2].as_int(),
                    },
                    HostContinuation::ExpressionSharedMemory,
                )
            }
            builtin_id::ASYNCMEMCAS => {
                if args.len() != 4 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        "ASYNCMEMCAS expects exactly four arguments",
                        span,
                    ));
                }
                (
                    HostRequest::SharedMemoryCompareExchange {
                        handle: shared_memory_u32(self, &args[0], "handle", span)?,
                        index: shared_memory_u32(self, &args[1], "index", span)?,
                        expected: args[2].as_int(),
                        value: args[3].as_int(),
                    },
                    HostContinuation::ExpressionSharedMemory,
                )
            }
            builtin_id::CHKVARDATA | builtin_id::CHKCHARADATA => {
                let name = if id == builtin_id::CHKVARDATA {
                    "CHKVARDATA"
                } else {
                    "CHKCHARADATA"
                };
                if args.len() != 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("{name} expects 1..=1 arguments, got {}", args.len()),
                        span,
                    ));
                }
                let (prefix, file_type) = if id == builtin_id::CHKVARDATA {
                    ("var_", 2)
                } else {
                    ("chara_", 3)
                };
                (
                    HostRequest::ReadDataFile {
                        path: format!("dat/{prefix}{}.dat", args[0].as_string()),
                        file_type,
                    },
                    HostContinuation::ExpressionCheckData,
                )
            }
            builtin_id::LOADTEXT => {
                if !(1..=3).contains(&args.len()) {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("LOADTEXT expects 1..=3 arguments, got {}", args.len()),
                        span,
                    ));
                }
                let force_save_folder = args.get(1).is_some_and(|value| value.as_int() != 0);
                let Some(path) = text_file_path(
                    &args[0],
                    false,
                    self.program.project_config.use_save_folder,
                    force_save_folder,
                    &self.program.project_config.valid_extensions,
                ) else {
                    return Ok(Value::String(String::new()));
                };
                (
                    HostRequest::ReadFile { path },
                    HostContinuation::ExpressionLoadText,
                )
            }
            builtin_id::SAVETEXT => {
                if !(2..=4).contains(&args.len()) {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("SAVETEXT expects 2..=4 arguments, got {}", args.len()),
                        span,
                    ));
                }
                let force_save_folder = args.get(2).is_some_and(|value| value.as_int() != 0);
                let Some(path) = text_file_path(
                    &args[1],
                    true,
                    self.program.project_config.use_save_folder,
                    force_save_folder,
                    &self.program.project_config.valid_extensions,
                ) else {
                    return Ok(Value::Int(0));
                };
                let Some(data) = encode_savetext(&args[0].as_era_string()) else {
                    return Ok(Value::Int(0));
                };
                (
                    HostRequest::WriteFile { path, data },
                    HostContinuation::ExpressionSaveText,
                )
            }
            builtin_id::OUTPUTLOG => {
                if args.len() > 2 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("OUTPUTLOG expects 0..=2 arguments, got {}", args.len()),
                        span,
                    ));
                }
                (
                    HostRequest::OutputLog {
                        path: args.first().map_or_else(String::new, Value::as_string),
                        hide_info: args.get(1).is_some_and(|value| value.as_int() == 1),
                        title: self.string_variable("GAMEBASE_TITLE"),
                        version: gamebase_version_text(self.integer_variable("GAMEBASE_VERSION")),
                    },
                    HostContinuation::ExpressionOutputLog,
                )
            }
            builtin_id::GETTIME
            | builtin_id::GETTIMES
            | builtin_id::GETSECOND
            | builtin_id::GETMILLISECOND => {
                if !args.is_empty() {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        "time builtin does not accept arguments",
                        span,
                    ));
                }
                let continuation = match id {
                    builtin_id::GETTIME => HostContinuation::ExpressionGetTime,
                    builtin_id::GETTIMES => HostContinuation::ExpressionGetTimes,
                    builtin_id::GETSECOND => HostContinuation::ExpressionGetSecond,
                    builtin_id::GETMILLISECOND => HostContinuation::ExpressionGetMillisecond,
                    _ => unreachable!(),
                };
                (HostRequest::Clock, continuation)
            }
            builtin_id::GETMEMORYUSAGE => {
                self.record_approximation(
                    "GETMEMORYUSAGE",
                    "native-owned-process-working-set",
                    span,
                );
                if !args.is_empty() {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        "GETMEMORYUSAGE does not accept arguments",
                        span,
                    ));
                }
                (
                    HostRequest::MemoryUsage,
                    HostContinuation::ExpressionMemoryUsage,
                )
            }
            builtin_id::GETDISPLAYLINE => {
                if args.len() != 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("GETDISPLAYLINE expects 1..=1 arguments, got {}", args.len()),
                        span,
                    ));
                }
                (
                    HostRequest::DisplayLine {
                        index: args[0].as_int(),
                    },
                    HostContinuation::ExpressionGetDisplayLine,
                )
            }
            builtin_id::HTML_GETPRINTEDSTR => {
                if args.len() > 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!(
                            "HTML_GETPRINTEDSTR expects 0..=1 arguments, got {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                let index = args.first().map_or(0, Value::as_int);
                if index < 0 {
                    return Err(self.fault(
                        "E_HTML_PRINTED_LINE",
                        "HTML_GETPRINTEDSTR line number must not be negative",
                        span,
                    ));
                }
                (
                    HostRequest::HtmlDisplayLine { index },
                    HostContinuation::ExpressionHtmlString,
                )
            }
            builtin_id::HTML_POPPRINTINGSTR => {
                if !args.is_empty() {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!(
                            "HTML_POPPRINTINGSTR expects 0 arguments, got {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                (
                    HostRequest::HtmlPopPrinting,
                    HostContinuation::ExpressionHtmlString,
                )
            }
            builtin_id::HTML_STRINGLEN
            | builtin_id::HTML_STRINGLINES
            | builtin_id::HTML_SUBSTRING => {
                let name = match id {
                    builtin_id::HTML_STRINGLEN => "HTML_STRINGLEN",
                    builtin_id::HTML_STRINGLINES => "HTML_STRINGLINES",
                    builtin_id::HTML_SUBSTRING => "HTML_SUBSTRING",
                    _ => unreachable!(),
                };
                let (minimum, maximum) = if id == builtin_id::HTML_STRINGLEN {
                    (1, 2)
                } else {
                    (2, 2)
                };
                if !(minimum..=maximum).contains(&args.len()) {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!(
                            "{} expects {minimum}..={maximum} arguments, got {}",
                            name,
                            args.len()
                        ),
                        span,
                    ));
                }
                let html = args[0].as_string();
                if id == builtin_id::HTML_STRINGLINES && html.is_empty() {
                    return Ok(Value::Int(0));
                }
                let base = crate::html::HtmlBase {
                    alignment: self.alignment.clone(),
                    font: self.font_explicit.then(|| self.font_name.clone()),
                    style: self.font_style,
                    foreground: self.foreground_color,
                    default_foreground: self.program.project_config.foreground_color,
                    focus: self.program.project_config.focus_color,
                    tooltip: self.tooltip.clone(),
                };
                if let Err(error) = crate::html::render(&html, &base) {
                    return Err(self.fault(error.code, &error.message, span));
                }
                let operation = match id {
                    builtin_id::HTML_STRINGLEN => crate::HtmlLayoutOperation::Length,
                    builtin_id::HTML_STRINGLINES => crate::HtmlLayoutOperation::Lines,
                    builtin_id::HTML_SUBSTRING => crate::HtmlLayoutOperation::Substring,
                    _ => unreachable!(),
                };
                (
                    HostRequest::HtmlLayout {
                        html,
                        operation,
                        argument: args.get(1).map_or(0, Value::as_int),
                        focus_color: self.program.project_config.focus_color,
                    },
                    if id == builtin_id::HTML_SUBSTRING {
                        HostContinuation::ExpressionHtmlSubstring
                    } else {
                        HostContinuation::ExpressionHtmlLayoutInteger
                    },
                )
            }
            builtin_id::GETLINESTR => {
                if args.len() != 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("GETLINESTR expects 1..=1 arguments, got {}", args.len()),
                        span,
                    ));
                }
                let pattern = args[0].as_string();
                if pattern.is_empty() {
                    return Err(self.fault(
                        "E_GETLINESTR_EMPTY",
                        "GETLINESTR pattern cannot be empty",
                        span,
                    ));
                }
                self.record_approximation("GETLINESTR", "display-cell-line-metrics", span);
                (
                    HostRequest::LineString { pattern },
                    HostContinuation::ExpressionLineString,
                )
            }
            builtin_id::CLIENTWIDTH | builtin_id::CLIENTHEIGHT => {
                if !args.is_empty() {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!(
                            "client size builtin expects 0 arguments, got {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                (
                    HostRequest::ClientSize {
                        dimension: if id == builtin_id::CLIENTWIDTH {
                            "width".into()
                        } else {
                            "height".into()
                        },
                    },
                    HostContinuation::ExpressionClientSize,
                )
            }
            builtin_id::GETTEXTBOX => {
                if !args.is_empty() {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("GETTEXTBOX expects 0..=0 arguments, got {}", args.len()),
                        span,
                    ));
                }
                (
                    HostRequest::TextBox {
                        command: TextBoxCommand::Get,
                        text: None,
                    },
                    HostContinuation::ExpressionTextBox { string: true },
                )
            }
            builtin_id::SETTEXTBOX => {
                if args.len() != 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("SETTEXTBOX expects 1..=1 arguments, got {}", args.len()),
                        span,
                    ));
                }
                (
                    HostRequest::TextBox {
                        command: TextBoxCommand::Set,
                        text: Some(args[0].as_string()),
                    },
                    HostContinuation::ExpressionTextBox { string: false },
                )
            }
            builtin_id::MOVETEXTBOX | builtin_id::RESUMETEXTBOX => {
                let resume = id == builtin_id::RESUMETEXTBOX;
                let expected = if resume { 0 } else { 3 };
                if args.len() != expected {
                    let name = if resume {
                        "RESUMETEXTBOX"
                    } else {
                        "MOVETEXTBOX"
                    };
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!(
                            "{name} expects {expected}..={expected} arguments, got {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                let (x, y, width) = if resume {
                    (None, None, None)
                } else {
                    (
                        Some(args[0].as_int() as i32),
                        Some(args[1].as_int() as i32),
                        Some(args[2].as_int() as i32),
                    )
                };
                (
                    HostRequest::TextBoxPosition { x, y, width },
                    HostContinuation::ExpressionTextBoxPosition,
                )
            }
            builtin_id::ISACTIVE => {
                if !args.is_empty() {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("ISACTIVE expects 0 arguments, got {}", args.len()),
                        span,
                    ));
                }
                (
                    HostRequest::ActiveState,
                    HostContinuation::ExpressionActiveState,
                )
            }
            builtin_id::GETKEY | builtin_id::GETKEYTRIGGERED => {
                if args.len() != 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("key state builtin expects 1 argument, got {}", args.len()),
                        span,
                    ));
                }
                let key_code = args[0].as_int();
                if !(0..=255).contains(&key_code) {
                    return Ok(Value::Int(0));
                }
                (
                    HostRequest::KeyState {
                        key_code: key_code as i32,
                        triggered: id == builtin_id::GETKEYTRIGGERED,
                    },
                    HostContinuation::ExpressionKeyState,
                )
            }
            builtin_id::MOUSEX | builtin_id::MOUSEY => {
                if !args.is_empty() {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!(
                            "mouse position builtin expects 0 arguments, got {}",
                            args.len()
                        ),
                        span,
                    ));
                }
                (
                    HostRequest::MousePosition {
                        dimension: if id == builtin_id::MOUSEX {
                            "x".into()
                        } else {
                            "y".into()
                        },
                    },
                    HostContinuation::ExpressionMousePosition,
                )
            }
            builtin_id::MOUSEB => {
                if !args.is_empty() {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("MOUSEB expects 0 arguments, got {}", args.len()),
                        span,
                    ));
                }
                (
                    HostRequest::HoveredButton,
                    HostContinuation::ExpressionHoveredButton,
                )
            }
            builtin_id::CHKFONT => {
                if args.len() != 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("CHKFONT expects 1 argument, got {}", args.len()),
                        span,
                    ));
                }
                self.record_approximation("CHKFONT", "browser-font-discovery", span);
                (
                    HostRequest::FontAvailable {
                        name: args[0].as_string(),
                    },
                    HostContinuation::ExpressionFontAvailable,
                )
            }
            builtin_id::SPRITECREATED => {
                if args.len() != 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("SPRITECREATED expects 1 argument, got {}", args.len()),
                        span,
                    ));
                }
                self.pending_sprite_generation = None;
                (
                    HostRequest::SpriteCreated {
                        name: args[0].as_string(),
                        retained_sprites: None,
                        animation_only: None,
                    },
                    HostContinuation::ExpressionSpriteCreated,
                )
            }
            builtin_id::SPRITEWIDTH
            | builtin_id::SPRITEHEIGHT
            | builtin_id::SPRITEPOSX
            | builtin_id::SPRITEPOSY => {
                let (name, property) = match id {
                    builtin_id::SPRITEWIDTH => ("SPRITEWIDTH", "width"),
                    builtin_id::SPRITEHEIGHT => ("SPRITEHEIGHT", "height"),
                    builtin_id::SPRITEPOSX => ("SPRITEPOSX", "x"),
                    builtin_id::SPRITEPOSY => ("SPRITEPOSY", "y"),
                    _ => unreachable!(),
                };
                if args.len() != 1 {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("{name} expects 1 argument, got {}", args.len()),
                        span,
                    ));
                }
                (
                    HostRequest::SpriteState {
                        name: args[0].as_string(),
                        property: property.into(),
                    },
                    HostContinuation::ExpressionSpriteState,
                )
            }
            builtin_id::GCLEAR
            | builtin_id::GCREATE
            | builtin_id::GCREATEFROMFILE
            | builtin_id::GLOAD
            | builtin_id::GSAVE
            | builtin_id::GCREATED
            | builtin_id::GDISPOSE
            | builtin_id::GDRAWG
            | builtin_id::GDRAWGWITHMASK
            | builtin_id::GDRAWGWITHROTATE
            | builtin_id::GROTATE
            | builtin_id::GDRAWSPRITE
            | builtin_id::GDRAWLINE
            | builtin_id::GDRAWTEXT
            | builtin_id::GFILLRECTANGLE
            | builtin_id::GGETCOLOR
            | builtin_id::GGETFONT
            | builtin_id::GGETFONTSIZE
            | builtin_id::GGETFONTSTYLE
            | builtin_id::GSETBRUSH
            | builtin_id::GSETFONT
            | builtin_id::GSETPEN
            | builtin_id::GDASHSTYLE
            | builtin_id::GGETTEXTSIZE
            | builtin_id::SPRITECREATE
            | builtin_id::GWIDTH
            | builtin_id::GHEIGHT
            | builtin_id::GGETBRUSH
            | builtin_id::GGETPEN
            | builtin_id::GGETPENWIDTH
            | builtin_id::GSETCOLOR
            | builtin_id::SPRITEDISPOSE
            | builtin_id::SPRITEDISPOSEALL
            | builtin_id::SPRITESETPOS
            | builtin_id::SPRITEMOVE
            | builtin_id::SPRITEANIMECREATE
            | builtin_id::SPRITEANIMEADDFRAME
            | builtin_id::SPRITEGETCOLOR
            | builtin_id::CBGCLEAR
            | builtin_id::CBGCLEARBUTTON
            | builtin_id::CBGREMOVEBMAP
            | builtin_id::CBGREMOVERANGE
            | builtin_id::CBGSETBMAPG
            | builtin_id::CBGSETBUTTONSPRITE
            | builtin_id::CBGSETG
            | builtin_id::CBGSETSPRITE => {
                let (name, command) = match id {
                    builtin_id::GCLEAR => ("GCLEAR", GraphicsCommand::Clear),
                    builtin_id::GCREATE => ("GCREATE", GraphicsCommand::Create),
                    builtin_id::GCREATEFROMFILE => {
                        ("GCREATEFROMFILE", GraphicsCommand::CreateFromFile)
                    }
                    builtin_id::GLOAD => ("GLOAD", GraphicsCommand::Load),
                    builtin_id::GSAVE => ("GSAVE", GraphicsCommand::Save),
                    builtin_id::GCREATED => ("GCREATED", GraphicsCommand::Created),
                    builtin_id::GDISPOSE => ("GDISPOSE", GraphicsCommand::Dispose),
                    builtin_id::GDRAWG => ("GDRAWG", GraphicsCommand::DrawGraphics),
                    builtin_id::GDRAWGWITHMASK => {
                        ("GDRAWGWITHMASK", GraphicsCommand::DrawGraphicsMasked)
                    }
                    builtin_id::GDRAWGWITHROTATE => {
                        ("GDRAWGWITHROTATE", GraphicsCommand::DrawGraphicsRotated)
                    }
                    builtin_id::GROTATE => ("GROTATE", GraphicsCommand::DrawGraphicsRotated),
                    builtin_id::GDRAWSPRITE => ("GDRAWSPRITE", GraphicsCommand::DrawSprite),
                    builtin_id::GDRAWLINE => ("GDRAWLINE", GraphicsCommand::DrawLine),
                    builtin_id::GDRAWTEXT => ("GDRAWTEXT", GraphicsCommand::DrawText),
                    builtin_id::GFILLRECTANGLE => {
                        ("GFILLRECTANGLE", GraphicsCommand::FillRectangle)
                    }
                    builtin_id::GGETCOLOR => ("GGETCOLOR", GraphicsCommand::GetColor),
                    builtin_id::GGETFONT => ("GGETFONT", GraphicsCommand::GetFont),
                    builtin_id::GGETFONTSIZE => ("GGETFONTSIZE", GraphicsCommand::GetFontSize),
                    builtin_id::GGETFONTSTYLE => ("GGETFONTSTYLE", GraphicsCommand::GetFontStyle),
                    builtin_id::GGETTEXTSIZE => ("GGETTEXTSIZE", GraphicsCommand::GetTextSize),
                    builtin_id::GSETBRUSH => ("GSETBRUSH", GraphicsCommand::SetBrush),
                    builtin_id::GSETFONT => ("GSETFONT", GraphicsCommand::SetFont),
                    builtin_id::GSETPEN => ("GSETPEN", GraphicsCommand::SetPen),
                    builtin_id::GDASHSTYLE => ("GDASHSTYLE", GraphicsCommand::SetDashStyle),
                    builtin_id::GWIDTH => ("GWIDTH", GraphicsCommand::GetWidth),
                    builtin_id::GHEIGHT => ("GHEIGHT", GraphicsCommand::GetHeight),
                    builtin_id::GGETBRUSH => ("GGETBRUSH", GraphicsCommand::GetBrush),
                    builtin_id::GGETPEN => ("GGETPEN", GraphicsCommand::GetPen),
                    builtin_id::GGETPENWIDTH => ("GGETPENWIDTH", GraphicsCommand::GetPenWidth),
                    builtin_id::GSETCOLOR => ("GSETCOLOR", GraphicsCommand::SetColor),
                    builtin_id::SPRITECREATE => ("SPRITECREATE", GraphicsCommand::SpriteCreate),
                    builtin_id::SPRITEDISPOSE => ("SPRITEDISPOSE", GraphicsCommand::SpriteDispose),
                    builtin_id::SPRITEDISPOSEALL => {
                        ("SPRITEDISPOSEALL", GraphicsCommand::SpriteDisposeAll)
                    }
                    builtin_id::SPRITESETPOS => {
                        ("SPRITESETPOS", GraphicsCommand::SpriteSetPosition)
                    }
                    builtin_id::SPRITEMOVE => ("SPRITEMOVE", GraphicsCommand::SpriteMove),
                    builtin_id::SPRITEANIMECREATE => {
                        ("SPRITEANIMECREATE", GraphicsCommand::SpriteAnimeCreate)
                    }
                    builtin_id::SPRITEANIMEADDFRAME => {
                        ("SPRITEANIMEADDFRAME", GraphicsCommand::SpriteAnimeAddFrame)
                    }
                    builtin_id::SPRITEGETCOLOR => {
                        ("SPRITEGETCOLOR", GraphicsCommand::SpriteGetColor)
                    }
                    builtin_id::CBGCLEAR => ("CBGCLEAR", GraphicsCommand::CbgClear),
                    builtin_id::CBGCLEARBUTTON => {
                        ("CBGCLEARBUTTON", GraphicsCommand::CbgClearButton)
                    }
                    builtin_id::CBGREMOVEBMAP => {
                        ("CBGREMOVEBMAP", GraphicsCommand::CbgRemoveButtonMap)
                    }
                    builtin_id::CBGREMOVERANGE => {
                        ("CBGREMOVERANGE", GraphicsCommand::CbgRemoveRange)
                    }
                    builtin_id::CBGSETBMAPG => ("CBGSETBMAPG", GraphicsCommand::CbgSetButtonMap),
                    builtin_id::CBGSETBUTTONSPRITE => {
                        ("CBGSETBUTTONSPRITE", GraphicsCommand::CbgSetButtonSprite)
                    }
                    builtin_id::CBGSETG => ("CBGSETG", GraphicsCommand::CbgSetGraphics),
                    builtin_id::CBGSETSPRITE => ("CBGSETSPRITE", GraphicsCommand::CbgSetSprite),
                    _ => unreachable!(),
                };
                let (min, max) = match id {
                    builtin_id::GCLEAR => (2, 6),
                    builtin_id::GCREATE
                    | builtin_id::GGETCOLOR
                    | builtin_id::GSETPEN
                    | builtin_id::GDASHSTYLE => (3, 3),
                    builtin_id::GCREATEFROMFILE => (2, 3),
                    builtin_id::GLOAD | builtin_id::GSAVE => (2, 2),
                    builtin_id::GCREATED | builtin_id::GDISPOSE => (1, 1),
                    builtin_id::GDRAWG => (10, 35),
                    builtin_id::GDRAWGWITHROTATE => (3, 5),
                    builtin_id::GROTATE => (2, 4),
                    builtin_id::GDRAWSPRITE => (2, 31),
                    builtin_id::GDRAWGWITHMASK
                    | builtin_id::GDRAWLINE
                    | builtin_id::GFILLRECTANGLE => (5, 5),
                    builtin_id::GDRAWTEXT => (2, 4),
                    builtin_id::GSETFONT | builtin_id::GGETTEXTSIZE => (3, 4),
                    builtin_id::GSETBRUSH => (2, 2),
                    builtin_id::SPRITECREATE => (2, 6),
                    builtin_id::GSETCOLOR => (4, 4),
                    builtin_id::SPRITEDISPOSE
                    | builtin_id::SPRITEDISPOSEALL
                    | builtin_id::GWIDTH
                    | builtin_id::GHEIGHT
                    | builtin_id::GGETBRUSH
                    | builtin_id::GGETFONT
                    | builtin_id::GGETFONTSIZE
                    | builtin_id::GGETFONTSTYLE
                    | builtin_id::GGETPEN
                    | builtin_id::GGETPENWIDTH => (1, 1),
                    builtin_id::SPRITEANIMEADDFRAME => (9, 9),
                    builtin_id::CBGCLEAR
                    | builtin_id::CBGCLEARBUTTON
                    | builtin_id::CBGREMOVEBMAP => (0, 0),
                    builtin_id::CBGSETBMAPG => (1, 1),
                    builtin_id::CBGREMOVERANGE => (2, 2),
                    builtin_id::CBGSETG | builtin_id::CBGSETSPRITE => (4, 4),
                    builtin_id::CBGSETBUTTONSPRITE => (6, 7),
                    _ => (3, 3),
                };
                if !(min..=max).contains(&args.len())
                    || (id == builtin_id::GCLEAR && !matches!(args.len(), 2 | 6))
                    || (id == builtin_id::SPRITECREATE && !matches!(args.len(), 2 | 6))
                    || (id == builtin_id::GDRAWTEXT && !matches!(args.len(), 2 | 4))
                    || (id == builtin_id::GDRAWSPRITE && !matches!(args.len(), 2 | 4 | 6 | 31))
                    || (id == builtin_id::GDRAWGWITHROTATE && !matches!(args.len(), 3 | 5))
                    || (id == builtin_id::GROTATE && !matches!(args.len(), 2 | 4))
                    || (id == builtin_id::GDRAWG && !matches!(args.len(), 10 | 35))
                {
                    return Err(self.fault(
                        "E_BUILTIN_ARITY",
                        &format!("{name} expects {min}..={max} arguments, got {}", args.len()),
                        span,
                    ));
                }
                if matches!(id, builtin_id::GDRAWTEXT | builtin_id::GGETTEXTSIZE) {
                    self.record_approximation(name, "canvas-text-metrics", span);
                } else if id == builtin_id::GSETFONT {
                    self.record_approximation(name, "browser-font-discovery", span);
                    self.record_approximation(name, "canvas-text-metrics", span);
                }
                if id == builtin_id::GCREATEFROMFILE {
                    self.record_approximation(name, "provider-no-os-absolute-path", span);
                }
                (
                    HostRequest::Graphics {
                        command,
                        arguments: if id == builtin_id::GROTATE {
                            let mut arguments = Vec::with_capacity(args.len() + 1);
                            arguments.push(args[0].clone());
                            arguments.push(args[0].clone());
                            arguments.extend_from_slice(&args[1..]);
                            arguments
                        } else {
                            self.graphics_host_arguments(command, args.to_vec())
                        },
                        sprite_identity,
                        selected_sprite_identity,
                        retained_sprites: None,
                    },
                    HostContinuation::ExpressionGraphics,
                )
            }
            _ => return self.eval_builtin(id, args, span),
        };
        let event = self
            .suspend_host_with(request, continuation, span)
            .map_err(|fault| VmEvent::Fault { fault })?;
        Err(event)
    }

    pub(super) fn color_matrix_values(
        &mut self,
        variable: VariableId,
        mut indices: Vec<i64>,
        error: &str,
        name: &str,
        span: Span,
    ) -> Result<Vec<Value>, VmEvent> {
        let variable = self.resolve_reference_checked(variable, span)?;
        let Some(layout) = self.resolved_layout(variable).cloned() else {
            return Err(self.fault("E_VARIABLE_ID", "invalid color matrix variable", span));
        };
        let valid_rank = if layout.character {
            layout.dimensions.len() == 2
        } else {
            matches!(layout.dimensions.len(), 2 | 3)
        };
        if layout.value_type != ValueType::Integer
            || layout.dynamic
            || layout.computed != ComputedVariable::None
            || !valid_rank
        {
            return Err(self.fault(
                error,
                &format!("{name} color matrix must be a static integer 2D or 3D array"),
                span,
            ));
        }
        let dimensions = layout
            .character
            .then_some(self.data.character_count)
            .into_iter()
            .chain(layout.dimensions.iter().copied())
            .collect::<Vec<_>>();
        if indices.len() > dimensions.len() {
            return Err(self.fault(
                error,
                &format!("{name} color matrix has too many indices"),
                span,
            ));
        }
        indices.resize(dimensions.len(), 0);
        let row_axis = dimensions.len() - 2;
        let column_axis = dimensions.len() - 1;
        for (axis, (&index, &dimension)) in indices.iter().zip(&dimensions).enumerate() {
            let required = if axis >= row_axis { 5 } else { 1 };
            if index < 0
                || index
                    .checked_add(required)
                    .is_none_or(|end| end > i64::from(dimension))
            {
                return Err(self.fault(
                    error,
                    &format!("{name} color matrix requires an in-range 5x5 region"),
                    span,
                ));
            }
        }
        let mut values = Vec::with_capacity(25);
        for row in 0..5 {
            for column in 0..5 {
                let mut cell = indices.clone();
                cell[row_axis] += row;
                cell[column_axis] += column;
                values.push(self.get_checked(variable, &cell, span)?);
            }
        }
        Ok(values)
    }

    pub(in crate::vm) fn binary_save_compressed(&self) -> bool {
        self.program.project_config.system_save_in_binary
            && matches!(
                get_config(&self.program.project_config, "ZipSaveData"),
                Some(RuntimeConfigValue::Int(value)) if value != 0
            )
    }

    pub(super) fn graphics_host_arguments(
        &self,
        command: GraphicsCommand,
        mut arguments: Vec<Value>,
    ) -> Vec<Value> {
        if matches!(command, GraphicsCommand::Load | GraphicsCommand::Save) {
            let file = arguments
                .get(1)
                .map(Value::as_int)
                .map(|file| format!("img{file:04}.png"))
                .unwrap_or_default();
            arguments.push(Value::String(self.save_file_path(&file)));
            return arguments;
        }
        if command == GraphicsCommand::DrawText {
            if arguments.len() == 2 {
                arguments.extend([Value::Int(0), Value::Int(0)]);
            }
            arguments.extend([
                Value::Int(i64::from(
                    0xff00_0000 | self.program.project_config.foreground_color,
                )),
                Value::String(self.program.project_config.font_name.clone()),
                Value::Int(i64::from(self.font_style)),
            ]);
            return arguments;
        }
        let color = match command {
            GraphicsCommand::FillRectangle => Some(self.program.project_config.background_color),
            GraphicsCommand::DrawLine | GraphicsCommand::SetDashStyle => {
                Some(self.program.project_config.foreground_color)
            }
            _ => None,
        };
        if let Some(color) = color {
            arguments.push(Value::Int(i64::from(0xff00_0000 | color)));
        }
        arguments
    }
}

fn shared_memory_u32(vm: &Vm, value: &Value, field: &str, span: Span) -> Result<u32, VmEvent> {
    u32::try_from(value.as_int()).map_err(|_| {
        vm.fault(
            "E_ASYNCMEM_RANGE",
            &format!("async memory {field} must be in 0..4294967295"),
            span,
        )
    })
}

fn encode_savetext(value: &EraString) -> Option<Vec<u8>> {
    match value {
        EraString::Utf8(text) => Some(encode_text_file(text)),
        EraString::Utf16(units) => String::from_utf16(units)
            .ok()
            .map(|text| encode_text_file(&text)),
    }
}
