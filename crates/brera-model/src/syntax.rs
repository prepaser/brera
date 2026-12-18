#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SyntaxDirectiveScope {
    GlobalOrFunction,
    Function,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SyntaxDirectiveSpec {
    pub name: &'static str,
    pub scope: SyntaxDirectiveScope,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DeclarationScope {
    Global,
    Function,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeclarationAttributeSpec {
    pub name: &'static str,
    pub scopes: &'static [DeclarationScope],
    pub conflicts: &'static [&'static str],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DeclarationLimitsSpec {
    pub minimum_dimension: u32,
    pub maximum_dimension: u32,
    pub maximum_rank: usize,
    pub maximum_character_rank: usize,
    pub maximum_elements: u64,
    pub reference_placeholder: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreprocessorControlKind {
    ConditionalElse,
    ConditionalEnd,
    MacroConditional,
    MacroElseIf,
    DebugConditional,
    ReleaseConditional,
    SkipEnd,
    SkipStart,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PreprocessorArgument {
    None,
    MacroName,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PreprocessorControlSpec {
    pub name: &'static str,
    pub kind: PreprocessorControlKind,
    pub argument: PreprocessorArgument,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MacroDirectiveSpec {
    pub name: &'static str,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OperatorAssociativity {
    Left,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperatorSpec {
    pub token: &'static str,
    pub precedence: u8,
    pub associativity: OperatorAssociativity,
}

include!(concat!(env!("OUT_DIR"), "/syntax.rs"));

pub fn syntax_directive(name: &str) -> Option<&'static SyntaxDirectiveSpec> {
    let name = name
        .trim()
        .trim_start_matches('#')
        .split_ascii_whitespace()
        .next()
        .unwrap_or_default();
    registry_entry(SYNTAX_DIRECTIVES, name, |spec| spec.name)
}

pub fn declaration_attribute(name: &str) -> Option<&'static DeclarationAttributeSpec> {
    registry_entry(DECLARATION_ATTRIBUTES, name, |spec| spec.name)
}

pub fn preprocessor_control(name: &str) -> Option<&'static PreprocessorControlSpec> {
    registry_entry(PREPROCESSOR_CONTROLS, name, |spec| spec.name)
}

pub fn macro_directive(name: &str) -> Option<&'static MacroDirectiveSpec> {
    registry_entry(MACRO_DIRECTIVES, name, |spec| spec.name)
}

fn registry_entry<T>(
    registry: &'static [T],
    name: &str,
    key: impl Fn(&T) -> &'static str,
) -> Option<&'static T> {
    let name = name.trim();
    registry_lookup(registry, name, &key).or_else(|| {
        let upper = name.to_uppercase();
        registry_lookup(registry, &upper, &key)
    })
}

fn registry_lookup<T>(
    registry: &'static [T],
    name: &str,
    key: &impl Fn(&T) -> &'static str,
) -> Option<&'static T> {
    registry
        .binary_search_by(|spec| key(spec).cmp(name))
        .ok()
        .map(|index| &registry[index])
}

pub fn operator(token: &str) -> Option<&'static OperatorSpec> {
    OPERATORS.iter().find(|spec| spec.token == token)
}

#[cfg(test)]
mod tests {
    use super::{
        DECLARATION_ATTRIBUTES, DECLARATION_LIMITS, MACRO_DIRECTIVES, OPERATORS,
        PREPROCESSOR_CONTROLS, SYNTAX_DIRECTIVES, declaration_attribute, macro_directive, operator,
        preprocessor_control, syntax_directive,
    };

    #[test]
    fn generated_syntax_registry_is_complete_and_addressable() {
        assert_eq!(SYNTAX_DIRECTIVES.len(), 10);
        assert_eq!(DECLARATION_ATTRIBUTES.len(), 7);
        assert_eq!(PREPROCESSOR_CONTROLS.len(), 8);
        assert_eq!(MACRO_DIRECTIVES.len(), 1);
        assert_eq!(OPERATORS.len(), 23);
        assert_eq!(DECLARATION_LIMITS.maximum_rank, 3);
        assert_eq!(DECLARATION_LIMITS.maximum_elements, 1_000_000);
        for directive in SYNTAX_DIRECTIVES {
            assert_eq!(syntax_directive(directive.name), Some(directive));
            assert_eq!(
                syntax_directive(&format!("#{} ARG", directive.name)),
                Some(directive)
            );
        }
        for attribute in DECLARATION_ATTRIBUTES {
            assert_eq!(declaration_attribute(attribute.name), Some(attribute));
        }
        for control in PREPROCESSOR_CONTROLS {
            assert_eq!(preprocessor_control(control.name), Some(control));
        }
        for directive in MACRO_DIRECTIVES {
            assert_eq!(macro_directive(directive.name), Some(directive));
        }
        for spec in OPERATORS {
            assert_eq!(operator(spec.token), Some(spec));
        }
    }
}
