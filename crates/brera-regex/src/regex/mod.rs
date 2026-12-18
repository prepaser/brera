mod regex_blocks;
mod regex_compat;
mod regex_group_layout;
mod regex_linear;
mod regex_shared;
mod regex_utf16_pattern;

pub use regex_compat::{
    CompiledRegex, DotnetCaptures, RegexMatch, ReplaceError, compile_regex_utf16,
    count_dotnet_utf16, decode_regex_text, encode_regex_text, has_unsupported_dotnet_regex,
    replace_dotnet, replace_dotnet_utf16,
};
