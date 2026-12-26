use brera_codec::{dat, esav, game, legacy_text, rsav};
use brera_vm::Vm;

use super::protocol_generated::{CodecDocument, CodecFormat};

pub(crate) fn encode(
    document: CodecDocument,
    compressed: bool,
    legacy_text_output: bool,
    utf8: bool,
    vm: Option<&Vm>,
) -> Result<Vec<u8>, brera_codec::CodecError> {
    match document {
        CodecDocument::Dat(document) => dat::encode(&document, compressed),
        CodecDocument::Esav(document) if legacy_text_output => {
            let vm = vm.ok_or(brera_codec::CodecError::Unsupported(
                "legacy text save encoding requires a loaded project",
            ))?;
            let file_type = document.file_type;
            let document = game::document_to_save(document)?;
            match file_type {
                esav::SLOT => legacy_text::encode_game(&document, &vm.legacy_save_layout(), utf8),
                esav::GLOBAL => {
                    legacy_text::encode_global(&document, &vm.legacy_save_layout(), utf8)
                }
                _ => Err(brera_codec::CodecError::Unsupported(
                    "legacy text data files are not supported",
                )),
            }
        }
        CodecDocument::Esav(document) => esav::encode(&document, compressed),
        CodecDocument::Rsav(document) => rsav::encode(&document, compressed),
    }
}

pub(crate) fn decode(
    format: CodecFormat,
    data: &[u8],
    expected_file_type: Option<u32>,
    vm: Option<&Vm>,
) -> Result<CodecDocument, brera_codec::CodecError> {
    match format {
        CodecFormat::Dat => dat::decode(data).map(CodecDocument::Dat),
        CodecFormat::Esav if esav::is_esav(data) => esav::decode(data).map(CodecDocument::Esav),
        CodecFormat::Esav if expected_file_type == Some(u32::from(esav::SLOT)) => vm.map_or_else(
            || {
                Err(brera_codec::CodecError::Unsupported(
                    "legacy text save decoding requires a loaded project",
                ))
            },
            |vm| {
                legacy_text::decode_game(data, &vm.legacy_save_layout())
                    .and_then(|document| game::document_from_save_owned(document, esav::SLOT))
                    .map(CodecDocument::Esav)
            },
        ),
        CodecFormat::Esav if expected_file_type == Some(u32::from(esav::GLOBAL)) => vm.map_or_else(
            || {
                Err(brera_codec::CodecError::Unsupported(
                    "legacy text save decoding requires a loaded project",
                ))
            },
            |vm| {
                legacy_text::decode_global(data, &vm.legacy_save_layout())
                    .and_then(|document| game::document_from_save_owned(document, esav::GLOBAL))
                    .map(CodecDocument::Esav)
            },
        ),
        CodecFormat::Esav => Err(brera_codec::CodecError::Unsupported(
            "legacy text data files are not supported",
        )),
        CodecFormat::Rsav => rsav::decode(data).map(CodecDocument::Rsav),
    }
}

pub(crate) fn encode_save_document(
    document: std::borrow::Cow<'_, brera_vm::SaveDocument>,
    file_type: u32,
    compressed: bool,
    legacy_text_output: bool,
    utf8: bool,
    vm: Option<&Vm>,
) -> Result<Vec<u8>, brera_codec::CodecError> {
    let file_type = u8::try_from(file_type)
        .map_err(|_| brera_codec::CodecError::Invalid("invalid save file type".into()))?;
    if legacy_text_output {
        let vm = vm.ok_or(brera_codec::CodecError::Unsupported(
            "legacy text save encoding requires a loaded project",
        ))?;
        match file_type {
            esav::SLOT => legacy_text::encode_game(&document, &vm.legacy_save_layout(), utf8),
            esav::GLOBAL => legacy_text::encode_global(&document, &vm.legacy_save_layout(), utf8),
            _ => Err(brera_codec::CodecError::Unsupported(
                "legacy text data files are not supported",
            )),
        }
    } else {
        let document = game::document_from_save_owned(document.into_owned(), file_type)?;
        esav::encode(&document, compressed)
    }
}

pub(crate) fn decode_save_document(
    data: &[u8],
    expected_file_type: u32,
    legacy_encoding: Option<&str>,
    vm: Option<&Vm>,
) -> Result<brera_vm::SaveDocument, brera_codec::CodecError> {
    let file_type = u8::try_from(expected_file_type)
        .map_err(|_| brera_codec::CodecError::Invalid("invalid save file type".into()))?;
    if esav::is_esav(data) {
        let document = esav::decode(data)?;
        if document.file_type != file_type {
            return Err(brera_codec::CodecError::Invalid(
                "save file type mismatch".into(),
            ));
        }
        return game::document_to_save(document);
    }
    let encoding = match legacy_encoding.unwrap_or("auto") {
        "auto" => legacy_text::LegacyEncoding::Auto,
        "utf8" => legacy_text::LegacyEncoding::Utf8,
        "cp932" => legacy_text::LegacyEncoding::Cp932,
        _ => {
            return Err(brera_codec::CodecError::Invalid(
                "invalid legacy save encoding".into(),
            ));
        }
    };
    let vm = vm.ok_or(brera_codec::CodecError::Unsupported(
        "legacy text save decoding requires a loaded project",
    ))?;
    match file_type {
        esav::SLOT => {
            legacy_text::decode_game_with_encoding(data, &vm.legacy_save_layout(), encoding)
        }
        esav::GLOBAL => {
            legacy_text::decode_global_with_encoding(data, &vm.legacy_save_layout(), encoding)
        }
        _ => Err(brera_codec::CodecError::Unsupported(
            "legacy text data files are not supported",
        )),
    }
}

pub(crate) fn decode_save_header(
    data: &[u8],
    expected_file_type: u32,
    legacy_encoding: Option<&str>,
) -> Result<brera_vm::SaveDocument, brera_codec::CodecError> {
    if expected_file_type != u32::from(esav::SLOT) {
        return Err(brera_codec::CodecError::Invalid(
            "save file type mismatch".into(),
        ));
    }
    if esav::is_esav(data) {
        return esav::decode_header(data);
    }
    let encoding = match legacy_encoding.unwrap_or("auto") {
        "auto" => legacy_text::LegacyEncoding::Auto,
        "utf8" => legacy_text::LegacyEncoding::Utf8,
        "cp932" => legacy_text::LegacyEncoding::Cp932,
        _ => {
            return Err(brera_codec::CodecError::Invalid(
                "invalid legacy save encoding".into(),
            ));
        }
    };
    legacy_text::decode_game_header(data, encoding)
}
