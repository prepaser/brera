use std::ops::Range;

use smallvec::{SmallVec, smallvec};

use super::{
    MAX_MACRO_EXPANSION_BYTES, MacroExpansionError, MacroTable, expand_macros_once,
    has_macro_expansion, push_macro_expansion,
};

fn expression_ranges(text: &str) -> SmallVec<[Range<usize>; 8]> {
    let mut pending: SmallVec<[Range<usize>; 8]> = smallvec![0..text.len()];
    let mut expressions: SmallVec<[Range<usize>; 8]> = SmallVec::new();
    while let Some(range) = pending.pop() {
        let mut cursor = range.start;
        while cursor < range.end {
            let rest = &text[cursor..range.end];
            if rest.starts_with("\\@")
                && let Some(parts) = crate::form::form_ternary_ranges(text, cursor)
                && parts.end <= range.end
            {
                expressions.push(parts.condition);
                pending.push(parts.yes);
                pending.push(parts.no);
                cursor = parts.end;
                continue;
            }
            let value = rest.chars().next().expect("form character");
            cursor += value.len_utf8();
            if value == '\\' {
                if let Some(escaped) = text[cursor..range.end].chars().next() {
                    cursor += escaped.len_utf8();
                }
            } else if matches!(value, '%' | '{') {
                let close = if value == '%' { '%' } else { '}' };
                if let Some(end) = crate::form::form_expression_end(text, cursor, close)
                    && end < range.end
                {
                    expressions.push(cursor..end);
                    cursor = end + close.len_utf8();
                }
            }
        }
    }
    expressions.sort_unstable_by_key(|range| range.start);
    expressions
}

pub(super) fn has_form_macro_expansion(text: &str, macros: &mut MacroTable) -> bool {
    expression_ranges(text)
        .into_iter()
        .any(|range| has_macro_expansion(&text[range], macros))
}

pub(super) fn expand_form_macros_once(
    text: &str,
    macros: &mut MacroTable,
    limit: usize,
) -> Result<Option<String>, MacroExpansionError> {
    let mut output = None;
    let mut copied = 0;
    for range in expression_ranges(text) {
        let Some(expanded) = expand_macros_once(&text[range.clone()], macros, limit)? else {
            continue;
        };
        if text.len() > MAX_MACRO_EXPANSION_BYTES {
            return Err(MacroExpansionError::SizeLimit);
        }
        let output = output.get_or_insert_with(String::new);
        push_macro_expansion(output, &text[copied..range.start], limit)?;
        push_macro_expansion(output, &expanded, limit)?;
        copied = range.end;
    }
    if let Some(output) = &mut output {
        push_macro_expansion(output, &text[copied..], limit)?;
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use crate::preprocessor::{MacroTable, expand_source_line};

    #[test]
    fn expands_only_expression_regions_in_output_arguments() {
        let mut macros = MacroTable::empty(true);
        macros.define("TOKEN", "NEXT");
        macros.define("NEXT", "7");
        macros.define("조수", "CALLNAME:ASSI");
        for (source, expected) in [
            (
                "PRINTL ★:조수 ○:조수가능 ●:전 조수",
                "PRINTL ★:조수 ○:조수가능 ●:전 조수",
            ),
            ("PRINTPLAIN TOKEN {TOKEN}", "PRINTPLAIN TOKEN {TOKEN}"),
            ("DEBUGPRINT TOKEN", "DEBUGPRINT TOKEN"),
            ("DATA TOKEN", "DATA TOKEN"),
            ("CUSTOMDRAWLINE TOKEN", "CUSTOMDRAWLINE TOKEN"),
            (
                "PRINTFORML TOKEN={TOKEN};TOKEN",
                "PRINTFORML TOKEN={7};TOKEN",
            ),
            ("DATAFORM TOKEN={TOKEN}", "DATAFORM TOKEN={7}"),
            ("DRAWLINEFORM TOKEN={TOKEN}", "DRAWLINEFORM TOKEN={7}"),
            ("THROW TOKEN={TOKEN}", "THROW TOKEN={7}"),
            (
                "SETBGIMAGE TOKEN, {TOKEN}, {TOKEN}",
                "SETBGIMAGE TOKEN, {7}, {7}",
            ),
            ("REMOVEBGIMAGE TOKEN", "REMOVEBGIMAGE TOKEN"),
            ("REMOVEBGIMAGE TOKEN{TOKEN}", "REMOVEBGIMAGE TOKEN{7}"),
            ("CALLFORM TOKEN, TOKEN", "CALLFORM TOKEN, 7"),
            ("CALLFORM TOKEN{TOKEN}(TOKEN)", "CALLFORM TOKEN{7}(7)"),
            ("FUNC TOKEN, TOKEN", "FUNC TOKEN, 7"),
            ("GOTOFORM TOKEN", "GOTOFORM TOKEN"),
            ("INPUTS TOKEN, TOKEN", "INPUTS TOKEN, 7"),
            (
                "INPUTS \"TOKEN\" + TOSTR(TOKEN), TOKEN",
                "INPUTS \"TOKEN\" + TOSTR(7), 7",
            ),
            (
                "TINPUTS TOKEN, \"%TOKEN%\" + TOSTR(TOKEN), TOKEN, TOKEN",
                "TINPUTS 7, \"%TOKEN%\" + TOSTR(7), 7, 7",
            ),
            (
                "PRINTFORM \\{TOKEN} \\%TOKEN \\@ TOKEN ? TOKEN {TOKEN} # TOKEN\\@",
                "PRINTFORM \\{TOKEN} \\%TOKEN \\@ 7 ? TOKEN {7} # TOKEN\\@",
            ),
            (
                "PRINTFORM \\@ TOKEN ? \\@ TOKEN ? TOKEN # {TOKEN}\\@ # TOKEN\\@",
                "PRINTFORM \\@ 7 ? \\@ 7 ? TOKEN # {7}\\@ # TOKEN\\@",
            ),
            (
                "PRINTSL @\"TOKEN:\\@ TOKEN ? TOKEN {TOKEN} # TOKEN\\@\"",
                "PRINTSL @\"TOKEN:\\@ 7 ? TOKEN {7} # TOKEN\\@\"",
            ),
            (
                "PRINTFORM %FUNC(@\"TOKEN:{TOKEN}\", \"TOKEN\")%",
                "PRINTFORM %FUNC(@\"TOKEN:{7}\", \"TOKEN\")%",
            ),
            ("PRINTFORM %@'TOKEN\\%b'%", "PRINTFORM %@'TOKEN\\%b'%"),
            ("PRINTVL TOKEN", "PRINTVL 7"),
            ("PRINTFORMS TOKEN", "PRINTFORMS 7"),
            ("PRINTSL \"TOKEN\"", "PRINTSL \"TOKEN\""),
            ("STRDATA TOKEN", "STRDATA 7"),
            ("VALUE = TOKEN", "VALUE = TOKEN"),
            ("VALUE '= \"TOKEN\"", "VALUE '= \"TOKEN\""),
        ] {
            assert_eq!(
                expand_source_line(source, &mut macros).unwrap(),
                expected,
                "{source}"
            );
        }
    }

    #[test]
    fn recursive_macro_names_in_literals_do_not_trigger_expansion_limits() {
        let mut macros = MacroTable::empty(true);
        macros.define("TOKEN", "TOKEN");
        for source in [
            "PRINTL TOKEN",
            "PRINTFORM TOKEN",
            "SETBGIMAGE TOKEN",
            "REMOVEBGIMAGE TOKEN",
            "CALLFORM TOKEN",
            "GOTOFORM TOKEN",
            "FUNC TOKEN",
            "INPUTS TOKEN",
            "PRINTSL @\"TOKEN:\\@ 1 ? TOKEN # TOKEN\\@\"",
        ] {
            assert_eq!(expand_source_line(source, &mut macros).unwrap(), source);
        }
        assert!(expand_source_line("PRINTFORM {TOKEN}", &mut macros).is_err());
    }
}
