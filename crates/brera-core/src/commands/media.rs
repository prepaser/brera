use crate::{AudioCommand, BackgroundImageCommand};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum MediaCommand {
    Audio(AudioCommand),
    Background(BackgroundImageCommand),
}

impl MediaCommand {
    pub(crate) fn accepts(self, count: usize) -> bool {
        match self {
            Self::Audio(AudioCommand::PlayBgm) => count == 1,
            Self::Audio(AudioCommand::PlaySound) => matches!(count, 1 | 2),
            Self::Audio(AudioCommand::StopBgm | AudioCommand::StopSound) => count == 0,
            Self::Audio(AudioCommand::SetBgmVolume | AudioCommand::SetSoundVolume) => count == 1,
            Self::Background(BackgroundImageCommand::Set) => (1..=3).contains(&count),
            Self::Background(BackgroundImageCommand::Remove) => count == 1,
            Self::Background(BackgroundImageCommand::Clear) => count == 0,
        }
    }
}

pub(crate) fn parse(command: &str) -> Option<MediaCommand> {
    Some(match command {
        "PLAYBGM" => MediaCommand::Audio(AudioCommand::PlayBgm),
        "PLAYSOUND" => MediaCommand::Audio(AudioCommand::PlaySound),
        "STOPBGM" => MediaCommand::Audio(AudioCommand::StopBgm),
        "STOPSOUND" => MediaCommand::Audio(AudioCommand::StopSound),
        "SETBGMVOLUME" => MediaCommand::Audio(AudioCommand::SetBgmVolume),
        "SETSOUNDVOLUME" => MediaCommand::Audio(AudioCommand::SetSoundVolume),
        "SETBGIMAGE" => MediaCommand::Background(BackgroundImageCommand::Set),
        "REMOVEBGIMAGE" => MediaCommand::Background(BackgroundImageCommand::Remove),
        "CLEARBGIMAGE" => MediaCommand::Background(BackgroundImageCommand::Clear),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use crate::{AudioCommand, BackgroundImageCommand};

    use super::MediaCommand;

    #[test]
    fn classifies_media_commands_and_arities() {
        let play = super::parse("PLAYSOUND").expect("PLAYSOUND");
        assert_eq!(play, MediaCommand::Audio(AudioCommand::PlaySound));
        assert!(play.accepts(1));
        assert!(play.accepts(2));
        assert!(!play.accepts(3));

        let background = super::parse("SETBGIMAGE").expect("SETBGIMAGE");
        assert_eq!(
            background,
            MediaCommand::Background(BackgroundImageCommand::Set)
        );
        assert!(background.accepts(3));
        assert!(!background.accepts(0));
    }
}
