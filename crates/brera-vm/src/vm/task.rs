use brera_core::{Span, ValueType};

use super::{
    HostRequest, HostResponse, OutputTransaction, PreparedCallArgument, RuntimeFault, Value, Vm,
    VmEvent,
};

#[cfg(test)]
use super::{Arc, RuntimeMetadata};

pub struct AsyncTask {
    vm: Vm,
    terminal: Option<AsyncTaskEvent>,
}

#[cfg(test)]
impl AsyncTask {
    pub(super) fn metadata(&self) -> &Arc<RuntimeMetadata> {
        &self.vm.metadata
    }

    pub(super) fn value_ptr(&self, variable: super::VariableId, indices: &[i64]) -> *const Value {
        self.vm.get(variable, indices) as *const Value
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AsyncTaskEvent {
    Running,
    HostRequest { id: u64, request: HostRequest },
    Complete(Value),
    Fault(RuntimeFault),
    Cancelled,
}

struct AsyncTaskPlan {
    function: u32,
    return_type: ValueType,
    values: super::PreparedCallArguments,
}

impl Vm {
    pub fn fork_async_task(
        &self,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<AsyncTask, RuntimeFault> {
        let plan = self.async_task_plan(name, arguments)?;
        let mut vm = Vm::new_without_initial_data(self.program.clone(), self.metadata.clone());
        vm.host_initial_values.clone_from(&self.host_initial_values);
        vm.data.clone_from(&self.data);
        Self::start_async_task(vm, plan)
    }

    /// Moves the data into a task and leaves a lightweight VM for a later restore.
    #[doc(hidden)]
    pub fn take_async_task(
        &mut self,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<AsyncTask, RuntimeFault> {
        let plan = self.async_task_plan(name, arguments);
        let shell = Vm::new_without_initial_data(self.program.clone(), self.metadata.clone());
        let (vm, plan) = {
            let source = std::mem::replace(self, shell);
            let plan = plan?;
            let mut vm =
                Vm::new_without_initial_data(source.program.clone(), source.metadata.clone());
            vm.host_initial_values = source.host_initial_values;
            vm.data = source.data;
            (vm, plan)
        };
        Self::start_async_task(vm, plan)
    }

    fn async_task_plan(
        &self,
        name: &str,
        arguments: Vec<Value>,
    ) -> Result<AsyncTaskPlan, RuntimeFault> {
        let key = self.program.project_config.function_name_key(name);
        let Some(function_id) = self.function_ids.get(&key).copied() else {
            return Err(task_fault(
                "E_ASYNC_FUNCTION",
                &format!("async function {name} does not exist"),
                Span::default(),
            ));
        };
        let function = &self.program.functions[function_id as usize];
        let Some(return_type) = function.return_type else {
            return Err(task_fault(
                "E_ASYNC_FUNCTION_KIND",
                "async tasks require a #FUNCTION or #FUNCTIONS target",
                function_span(&self.program, function_id),
            ));
        };
        if function.event {
            return Err(task_fault(
                "E_ASYNC_EVENT",
                "async tasks cannot target event functions",
                function_span(&self.program, function_id),
            ));
        }
        if arguments.len() > function.parameters.len() {
            return Err(task_fault(
                "E_ASYNC_ARGUMENTS",
                &format!(
                    "async function {} accepts at most {} arguments, received {}",
                    function.name,
                    function.parameters.len(),
                    arguments.len()
                ),
                function_span(&self.program, function_id),
            ));
        }
        if function.parameters.iter().any(|parameter| {
            self.program
                .variable_layouts
                .get(parameter.target.variable as usize)
                .is_some_and(|layout| layout.reference)
        }) {
            return Err(task_fault(
                "E_ASYNC_REFERENCE",
                "async task parameters cannot be reference variables",
                function_span(&self.program, function_id),
            ));
        }
        let mut values: super::PreparedCallArguments = arguments
            .into_iter()
            .map(|value| Some(PreparedCallArgument::Value(value)))
            .collect();
        if !function.parameters.is_empty() {
            for parameter in function.parameters.iter().skip(values.len()) {
                if parameter.default.is_some()
                    || self
                        .program
                        .project_config
                        .runtime_flag("CompatiFuncArgOptional")
                {
                    values.push(None);
                } else {
                    return Err(task_fault(
                        "E_ASYNC_ARGUMENTS",
                        &format!("async function {} requires more arguments", function.name),
                        function_span(&self.program, function_id),
                    ));
                }
            }
        }
        Ok(AsyncTaskPlan {
            function: function_id,
            return_type,
            values,
        })
    }

    fn start_async_task(mut vm: Vm, plan: AsyncTaskPlan) -> Result<AsyncTask, RuntimeFault> {
        vm.output = OutputTransaction::default();
        vm.startup_output_pending = false;
        vm.set_current_function(None);
        vm.call_stack.clear();
        vm.pending_event = None;
        vm.default_title = None;
        vm.halted = false;
        vm.function_result = match plan.return_type {
            ValueType::Integer => Value::Int(0),
            ValueType::String => Value::String(String::new()),
        };
        match vm.enter_prepared_call(
            plan.function,
            plan.values,
            true,
            function_span(&vm.program, plan.function),
            true,
        ) {
            Ok(Some(VmEvent::Yield)) => {}
            Ok(Some(event)) => return Err(event_fault(event)),
            Ok(None) => {}
            Err(event) => return Err(event_fault(event)),
        }
        Ok(AsyncTask { vm, terminal: None })
    }
}

impl AsyncTask {
    #[cfg(target_arch = "wasm32")]
    pub fn set_jit_enabled(&mut self, enabled: bool) {
        self.vm.set_jit_enabled(enabled);
    }

    pub fn run(&mut self, budget: u32) -> AsyncTaskEvent {
        if let Some(event) = &self.terminal {
            return event.clone();
        }
        match self.vm.run(budget) {
            VmEvent::Yield => AsyncTaskEvent::Running,
            VmEvent::Halt { .. } => {
                self.terminal(AsyncTaskEvent::Complete(self.vm.function_result.clone()))
            }
            VmEvent::Fault { fault } => self.fail(fault),
            VmEvent::OutputBatch { .. } => self
                .fail(self.forbidden("E_ASYNC_OUTPUT", "async tasks cannot write console output")),
            VmEvent::NeedInput { .. } => {
                self.fail(self.forbidden("E_ASYNC_INPUT", "async tasks cannot request input"))
            }
            VmEvent::DebugPause { .. } => {
                self.fail(self.forbidden("E_ASYNC_DEBUG", "async tasks cannot enter the debugger"))
            }
            VmEvent::Quit { .. } => self.fail(self.forbidden(
                "E_ASYNC_HOST",
                "async tasks cannot request lifecycle operations",
            )),
            VmEvent::HostRequest { id, request } if is_shared_memory_request(&request) => {
                AsyncTaskEvent::HostRequest { id, request }
            }
            VmEvent::HostRequest { .. } => self.fail(self.forbidden(
                "E_ASYNC_HOST",
                "async tasks cannot request host capabilities",
            )),
        }
    }

    pub fn resume_host(&mut self, id: u64, response: HostResponse) -> Result<(), RuntimeFault> {
        if self.terminal.is_some() {
            return Err(task_fault(
                "E_ASYNC_STATE",
                "async task is no longer active",
                Span::default(),
            ));
        }
        match self.vm.resume_host(id, response) {
            Ok(()) => Ok(()),
            Err(fault)
                if matches!(
                    fault.code.as_str(),
                    "E_HOST_GENERATION" | "E_HOST_RESPONSE" | "E_ASYNC_RESULT_TYPE"
                ) =>
            {
                Err(fault)
            }
            Err(fault) => {
                self.terminal(AsyncTaskEvent::Fault(fault.clone()));
                Err(fault)
            }
        }
    }

    pub fn is_terminal(&self) -> bool {
        self.terminal.is_some()
    }

    pub fn cancel(&mut self) -> bool {
        if self.terminal.is_some() {
            return false;
        }
        self.terminal = Some(AsyncTaskEvent::Cancelled);
        true
    }

    fn fail(&mut self, fault: RuntimeFault) -> AsyncTaskEvent {
        self.terminal(AsyncTaskEvent::Fault(fault))
    }

    fn terminal(&mut self, event: AsyncTaskEvent) -> AsyncTaskEvent {
        self.terminal = Some(event.clone());
        event
    }

    fn forbidden(&self, code: &str, message: &str) -> RuntimeFault {
        let span = self
            .vm
            .inspect_frames()
            .first()
            .map_or(Span::default(), |(_, span)| *span);
        task_fault(code, message, span)
    }
}

fn is_shared_memory_request(request: &HostRequest) -> bool {
    matches!(
        request,
        HostRequest::SharedMemoryAvailable
            | HostRequest::SharedMemoryAllocate { .. }
            | HostRequest::SharedMemorySize { .. }
            | HostRequest::SharedMemoryFree { .. }
            | HostRequest::SharedMemoryRead { .. }
            | HostRequest::SharedMemoryWrite { .. }
            | HostRequest::SharedMemoryAdd { .. }
            | HostRequest::SharedMemoryCompareExchange { .. }
    )
}

fn function_span(program: &brera_core::Program, function: u32) -> Span {
    program
        .function(function)
        .and_then(|function| program.code.get(function.entry as usize))
        .map_or(Span::default(), brera_core::Instruction::span)
}

fn event_fault(event: VmEvent) -> RuntimeFault {
    match event {
        VmEvent::Fault { fault } => fault,
        _ => task_fault(
            "E_ASYNC_START",
            "async task could not enter its target function",
            Span::default(),
        ),
    }
}

fn task_fault(code: &str, message: &str, span: Span) -> RuntimeFault {
    RuntimeFault {
        code: code.into(),
        message: message.into(),
        span,
        function: None,
        frames: Box::new([]),
        variable: None,
        indices: Box::new([]),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use brera_core::{
        CompatibilityProfile, ProgramBundle, ProgramSource, ProjectConfig, ProjectConfigValue,
        compile_bundle,
    };

    use super::{AsyncTaskEvent, HostRequest, HostResponse, Value, Vm};
    use crate::{SaveEntry, SavePayload};

    fn vm(source: &str) -> Vm {
        Vm::new(
            compile_bundle(ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                sources: vec![ProgramSource {
                    path: "task.erb".into(),
                    text: source.into(),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .expect("compile task fixture"),
        )
    }

    fn vm_with_runtime_flags(source: &str, flags: &[(&str, i64)]) -> Vm {
        let mut config = ProjectConfig::default();
        for &(name, value) in flags {
            config
                .runtime_values
                .insert(name.into(), ProjectConfigValue::Int(value));
        }
        Vm::new(
            compile_bundle(ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                project_config: Some(config),
                sources: vec![ProgramSource {
                    path: "task.erb".into(),
                    text: source.into(),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .expect("compile task fixture"),
        )
    }

    #[test]
    fn rejects_arguments_for_a_parameterless_task() {
        let runtime = vm("@TASK\n#FUNCTION\nRETURNF 42\n");
        let error = runtime
            .fork_async_task("TASK", vec![Value::Int(1)])
            .err()
            .unwrap();
        assert_eq!(error.code, "E_ASYNC_ARGUMENTS");
        let mut task = runtime.fork_async_task("TASK", Vec::new()).unwrap();
        assert_eq!(task.run(100), AsyncTaskEvent::Complete(Value::Int(42)));
    }

    #[test]
    fn runs_a_function_against_an_independent_snapshot() {
        let vm = vm("@TASK(ARG:0)\n#FUNCTION\nRETURNF ARG:0 + 2\n");
        let mut task = vm
            .fork_async_task("task", vec![Value::Int(40)])
            .expect("fork task");
        assert_eq!(task.run(100), AsyncTaskEvent::Complete(Value::Int(42)));
        assert_eq!(task.run(100), AsyncTaskEvent::Complete(Value::Int(42)));
        assert!(!task.cancel());
    }

    #[test]
    fn ignores_constructor_output_for_custom_foreground_colors() {
        let runtime = Vm::new(
            compile_bundle(ProgramBundle {
                profile: CompatibilityProfile::EmuEe,
                project_config: Some(ProjectConfig {
                    foreground_color: 1,
                    ..ProjectConfig::default()
                }),
                sources: vec![ProgramSource {
                    path: "task.erb".into(),
                    text: "@SYSTEM_TITLE\nRETURN\n@TASK()\n#FUNCTION\nRETURNF 42\n".into(),
                    layer: 0,
                }],
                ..ProgramBundle::default()
            })
            .expect("compile task fixture"),
        );
        let mut task = runtime.fork_async_task("TASK", Vec::new()).unwrap();
        assert_eq!(task.run(100), AsyncTaskEvent::Complete(Value::Int(42)));
    }

    #[test]
    fn inherits_sparse_default_ranges_when_forking_a_task() {
        let mut program = vm("#DIM SAVEDATA BIG, 4\n@TASK()\n#FUNCTION\nRETURNF BIG:0\n").program;
        let variable = program
            .variables
            .iter()
            .position(|name| name == "BIG")
            .expect("sparse variable") as u32;
        Arc::make_mut(&mut program).variable_layouts[variable as usize].dimensions =
            vec![3_000_000];
        let mut runtime = Vm::new(program);
        let layout = runtime.program.variable_layouts[variable as usize].clone();
        runtime.load_typed_entry(
            &SaveEntry {
                key: "BIG".into(),
                value: SavePayload::SparseIntArray {
                    dimensions: vec![2_000_000],
                    default: 7,
                    default_ranges: Vec::new(),
                    values: Vec::new(),
                },
            },
            variable,
            &layout,
            None,
        );
        let mut task = runtime
            .fork_async_task("TASK", Vec::new())
            .expect("fork sparse task");
        assert_eq!(task.run(100), AsyncTaskEvent::Complete(Value::Int(7)));
    }

    #[test]
    fn preserves_restored_dense_lengths_when_forking_a_task() {
        let mut program = vm("@TASK(ARG:0)\n#FUNCTION\nRETURNF ARG:0 + 2\n").program;
        let density = program
            .variables
            .iter()
            .position(|name| name == "RESULT")
            .expect("density fixture variable");
        Arc::make_mut(&mut program).variable_layouts[density].dimensions = vec![1_000, 2_000];
        let runtime = Vm::new(program);
        let function = runtime.function_ids["TASK"];
        let argument = runtime.program.function(function).unwrap().parameters[0]
            .target
            .variable;
        let dimensions = runtime.program.variable_layouts[argument as usize]
            .dimensions
            .clone();
        let length = dimensions
            .iter()
            .try_fold(1_usize, |length, dimension| {
                length.checked_mul(*dimension as usize)
            })
            .expect("argument dimensions fit");
        assert!(!dimensions.is_empty());
        assert!(runtime.data.frame_dense_lengths[argument as usize].is_none());

        let mut snapshot = runtime.snapshot();
        snapshot.dense_variables[argument as usize] = Some(vec![Value::Int(0); length]);
        let restored = Vm::restore(runtime.program.clone(), snapshot).expect("restore dense task");
        assert_eq!(
            restored.data.frame_dense_lengths[argument as usize],
            Some(length)
        );

        let mut task = restored
            .fork_async_task("TASK", vec![Value::Int(40)])
            .expect("fork restored dense task");
        assert_eq!(task.run(100), AsyncTaskEvent::Complete(Value::Int(42)));
    }

    #[test]
    fn accepts_positional_and_default_arguments() {
        let vm = vm(
            "@POSITIONAL(ARG:0, ARG:1)\n#FUNCTION\nRETURNF ARG:0 + ARG:1\n@DEFAULTED(ARG:0, ARG:1 = 2)\n#FUNCTION\nRETURNF ARG:0 + ARG:1\n",
        );
        let mut positional = vm
            .fork_async_task("POSITIONAL", vec![Value::Int(20), Value::Int(22)])
            .expect("fork positional task");
        assert_eq!(
            positional.run(100),
            AsyncTaskEvent::Complete(Value::Int(42))
        );

        let mut defaulted = vm
            .fork_async_task("DEFAULTED", vec![Value::Int(40)])
            .expect("fork defaulted task");
        assert_eq!(defaulted.run(100), AsyncTaskEvent::Complete(Value::Int(42)));
    }

    #[test]
    fn task_defaults_bind_after_arguments_and_optional_arguments_follow_config() {
        let vm = vm_with_runtime_flags(
            "@OPTIONAL(ARG:0, ARG:1)\n#FUNCTION\nRETURNF ARG:0\n\
             @DEFAULTED(ARG:0, ARG:1 = ADD1(ARG:0))\n#FUNCTION\nRETURNF ARG:1\n\
             @ADD1(ARG:0)\n#FUNCTION\nRETURNF ARG:0 + 1\n",
            &[("CompatiFuncArgOptional", 1)],
        );
        let mut optional = vm
            .fork_async_task("OPTIONAL", vec![Value::Int(7)])
            .expect("optional task");
        assert_eq!(optional.run(100), AsyncTaskEvent::Complete(Value::Int(7)));

        let mut defaulted = vm
            .fork_async_task("DEFAULTED", vec![Value::Int(5)])
            .expect("defaulted task");
        assert_eq!(defaulted.run(100), AsyncTaskEvent::Complete(Value::Int(6)));
    }

    #[test]
    fn faults_on_console_and_input_capabilities() {
        let vm = vm(
            "@OUTPUT(ARG:0)\n#FUNCTION\nPRINTVL ARG:0\nRETURNF ARG:0\n@READ()\n#FUNCTION\nINPUT\nRETURNF RESULT\n",
        );
        let mut output = vm
            .fork_async_task("OUTPUT", vec![Value::Int(1)])
            .expect("fork output task");
        let AsyncTaskEvent::Fault(fault) = output.run(100) else {
            panic!("output task did not fault");
        };
        assert_eq!(fault.code, "E_ASYNC_OUTPUT");

        let mut input = vm
            .fork_async_task("READ", Vec::new())
            .expect("fork input task");
        let AsyncTaskEvent::Fault(fault) = input.run(100) else {
            panic!("input task did not fault");
        };
        assert_eq!(fault.code, "E_ASYNC_INPUT");
    }

    #[test]
    fn quit_requests_are_rejected_inside_async_tasks() {
        let vm = vm("@QUIT_TASK()\n#FUNCTION\nQUIT\nRETURNF 1\n");
        let mut task = vm
            .fork_async_task("QUIT_TASK", Vec::new())
            .expect("fork quit task");
        let AsyncTaskEvent::Fault(fault) = task.run(100) else {
            panic!("quit task did not fail at its lifecycle request");
        };
        assert_eq!(fault.code, "E_ASYNC_HOST");
        assert!(fault.message.contains("lifecycle"));
    }

    #[test]
    fn capability_faults_are_terminal_and_cannot_resume_host_waits() {
        let vm = vm(
            "@OUTPUT()\n#FUNCTION\nPRINTL \"x\"\nRETURNF ASYNCMEMGET(7, 0)\n@CLOCK()\n#FUNCTION\nGETTIME\nRETURNF RESULT\n",
        );
        let mut output = vm
            .fork_async_task("OUTPUT", Vec::new())
            .expect("fork output task");
        let AsyncTaskEvent::Fault(fault) = output.run(100) else {
            panic!("output task did not fault");
        };
        assert_eq!(fault.code, "E_ASYNC_OUTPUT");
        assert_eq!(output.run(100), AsyncTaskEvent::Fault(fault));

        let mut clock = vm
            .fork_async_task("CLOCK", Vec::new())
            .expect("fork clock task");
        let AsyncTaskEvent::Fault(fault) = clock.run(100) else {
            panic!("clock task did not fault");
        };
        assert_eq!(fault.code, "E_ASYNC_HOST");
        let error = clock
            .resume_host(
                1,
                HostResponse::Clock {
                    packed: 0,
                    text: String::new(),
                    milliseconds: 0,
                },
            )
            .expect_err("faulted task must not resume host work");
        assert_eq!(error.code, "E_ASYNC_STATE");
    }

    #[test]
    fn cancellation_is_terminal() {
        let vm = vm("@TASK()\n#FUNCTION\nRETURNF 1\n");
        let mut task = vm.fork_async_task("TASK", Vec::new()).expect("fork task");
        assert!(task.cancel());
        assert!(!task.cancel());
        assert_eq!(task.run(1), AsyncTaskEvent::Cancelled);
    }

    #[test]
    fn resumes_only_shared_memory_host_requests() {
        let vm = vm("@TASK(ARG:0)\n#FUNCTION\nRETURNF ASYNCMEMGET(ARG:0, 1)\n");
        let mut task = vm
            .fork_async_task("TASK", vec![Value::Int(7)])
            .expect("fork shared memory task");
        let AsyncTaskEvent::HostRequest { id, request } = task.run(100) else {
            panic!("shared memory task did not suspend");
        };
        assert_eq!(
            request,
            HostRequest::SharedMemoryRead {
                handle: 7,
                index: 1,
                raw: false,
            }
        );
        task.resume_host(id, HostResponse::Integer { value: 42 })
            .expect("resume shared memory request");
        assert_eq!(task.run(100), AsyncTaskEvent::Complete(Value::Int(42)));
    }

    #[test]
    fn shared_memory_host_faults_are_terminal() {
        let vm = vm("@TASK()\n#FUNCTION\nRETURNF ASYNCMEMGET(7, 0)\n");
        let mut task = vm.fork_async_task("TASK", Vec::new()).expect("fork task");
        let AsyncTaskEvent::HostRequest { id, .. } = task.run(100) else {
            panic!("shared memory task did not suspend");
        };
        let fault = task
            .resume_host(
                id,
                HostResponse::Error {
                    message: "invalid shared memory handle".into(),
                },
            )
            .expect_err("invalid shared memory handle must fault");
        assert_eq!(task.run(100), AsyncTaskEvent::Fault(fault));
    }
}
