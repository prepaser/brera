use crate::{
    AudioCommand, BackgroundImageCommand, Compiler, Diagnostic, Instruction, MediaCommand, Span,
};

impl Compiler {
    pub(super) fn compile_media_command(
        &mut self,
        spec: MediaCommand,
        command: &str,
        argument: &str,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let form_arguments = matches!(spec, MediaCommand::Background(_)).then(|| {
            crate::argument::split_forms(argument)
                .into_iter()
                .map(str::to_owned)
                .collect::<Vec<_>>()
        });
        let arguments = if argument.trim().is_empty() {
            &[][..]
        } else {
            form_arguments.as_deref().unwrap_or(arguments)
        };
        if !spec.accepts(arguments.len()) {
            let message = match spec {
                MediaCommand::Audio(AudioCommand::PlayBgm | AudioCommand::PlaySound) => {
                    format!("{command} requires a path and optional repeat count")
                }
                MediaCommand::Audio(AudioCommand::StopBgm | AudioCommand::StopSound) => {
                    format!("{command} does not accept arguments")
                }
                MediaCommand::Audio(AudioCommand::SetBgmVolume | AudioCommand::SetSoundVolume) => {
                    format!("{command} requires one volume argument")
                }
                MediaCommand::Background(BackgroundImageCommand::Set) => {
                    "SETBGIMAGE requires a name and up to two optional form arguments".into()
                }
                MediaCommand::Background(BackgroundImageCommand::Remove) => {
                    "REMOVEBGIMAGE requires one form argument".into()
                }
                MediaCommand::Background(BackgroundImageCommand::Clear) => {
                    "CLEARBGIMAGE does not accept arguments".into()
                }
            };
            self.diagnostics.push(Diagnostic::error(
                if matches!(spec, MediaCommand::Audio(_)) {
                    "E_AUDIO_ARGS"
                } else {
                    "E_BACKGROUND_ARGS"
                },
                message,
                span,
            ));
            return;
        }
        match spec {
            MediaCommand::Audio(command) => self.compile_audio(command, arguments, code, span),
            MediaCommand::Background(command) => {
                self.compile_background_image(command, arguments, code, span)
            }
        }
    }

    fn compile_audio(
        &mut self,
        command: AudioCommand,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let Some(arguments) = arguments
            .iter()
            .map(|argument| self.expr(argument, span))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        let mut arguments = arguments.into_iter();
        let path = matches!(command, AudioCommand::PlayBgm | AudioCommand::PlaySound)
            .then(|| arguments.next().expect("validated audio path"));
        let value = arguments.next();
        code.push(Instruction::Audio(Box::new(crate::AudioInstruction {
            command,
            path,
            value,
            span,
        })));
    }

    fn compile_background_image(
        &mut self,
        command: BackgroundImageCommand,
        arguments: &[String],
        code: &mut super::CodeBuffer,
        span: Span,
    ) {
        let Some(arguments) = arguments
            .iter()
            .map(|argument| self.form(argument, span))
            .collect::<Option<Vec<_>>>()
        else {
            return;
        };
        code.push(Instruction::BackgroundImage {
            command,
            arguments,
            span,
        });
    }
}
