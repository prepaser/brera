use std::{env, fs, path::PathBuf};

fn main() {
    generate_builtins();
    generate_variables();
    generate_runtime_config();
    generate_project_data();
    generate_syntax();
}

fn generate_syntax() {
    let path = PathBuf::from("../../spec/syntax.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let source = fs::read_to_string(&path).expect("read spec/syntax.json");
    let registry: serde_json::Value = serde_json::from_str(&source).expect("parse syntax registry");
    let mut generated = String::from("pub static SYNTAX_DIRECTIVES: &[SyntaxDirectiveSpec] = &[\n");
    for directive in registry["directives"]
        .as_array()
        .expect("syntax directives")
    {
        let name = directive["name"].as_str().expect("directive name");
        let scope = pascal(directive["scope"].as_str().expect("directive scope"));
        generated.push_str(&format!(
            "SyntaxDirectiveSpec {{ name: {name:?}, scope: SyntaxDirectiveScope::{scope} }},\n"
        ));
    }
    generated.push_str("];\npub static DECLARATION_ATTRIBUTES: &[DeclarationAttributeSpec] = &[\n");
    for attribute in registry["declarationAttributes"]
        .as_array()
        .expect("declaration attributes")
    {
        let name = attribute["name"].as_str().expect("attribute name");
        let scopes = attribute["scopes"]
            .as_array()
            .expect("declaration attribute scopes")
            .iter()
            .map(|scope| {
                format!(
                    "DeclarationScope::{}",
                    pascal(scope.as_str().expect("declaration attribute scope"))
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        let conflicts = attribute["conflicts"]
            .as_array()
            .expect("declaration attribute conflicts")
            .iter()
            .map(|conflict| format!("{:?}", conflict.as_str().expect("attribute conflict")))
            .collect::<Vec<_>>()
            .join(", ");
        generated.push_str(&format!(
            "DeclarationAttributeSpec {{ name: {name:?}, scopes: &[{scopes}], conflicts: &[{conflicts}] }},\n"
        ));
    }
    let limits = &registry["declarationLimits"];
    let minimum_dimension = limits["minimumDimension"]
        .as_u64()
        .expect("minimum declaration dimension");
    let maximum_dimension = limits["maximumDimension"]
        .as_u64()
        .expect("maximum declaration dimension");
    let maximum_rank = limits["maximumRank"]
        .as_u64()
        .expect("maximum declaration rank");
    let maximum_character_rank = limits["maximumCharacterRank"]
        .as_u64()
        .expect("maximum character declaration rank");
    let maximum_elements = limits["maximumElements"]
        .as_u64()
        .expect("maximum declaration elements");
    let reference_placeholder = limits["referencePlaceholder"]
        .as_u64()
        .expect("reference declaration placeholder");
    generated.push_str(&format!(
        "];\npub static DECLARATION_LIMITS: DeclarationLimitsSpec = DeclarationLimitsSpec {{ minimum_dimension: {minimum_dimension}, maximum_dimension: {maximum_dimension}, maximum_rank: {maximum_rank}, maximum_character_rank: {maximum_character_rank}, maximum_elements: {maximum_elements}, reference_placeholder: {reference_placeholder} }};\npub static PREPROCESSOR_CONTROLS: &[PreprocessorControlSpec] = &[\n"
    ));
    for control in registry["preprocessorControls"]
        .as_array()
        .expect("preprocessor controls")
    {
        let name = control["name"].as_str().expect("preprocessor control name");
        let kind = pascal(control["kind"].as_str().expect("preprocessor control kind"));
        let argument = pascal(
            control["argument"]
                .as_str()
                .expect("preprocessor control argument"),
        );
        generated.push_str(&format!(
            "PreprocessorControlSpec {{ name: {name:?}, kind: PreprocessorControlKind::{kind}, argument: PreprocessorArgument::{argument} }},\n"
        ));
    }
    generated.push_str("];\npub static MACRO_DIRECTIVES: &[MacroDirectiveSpec] = &[\n");
    for directive in registry["macroDirectives"]
        .as_array()
        .expect("macro directives")
    {
        let name = directive["name"].as_str().expect("macro directive name");
        generated.push_str(&format!("MacroDirectiveSpec {{ name: {name:?} }},\n"));
    }
    generated.push_str("];\npub static OPERATORS: &[OperatorSpec] = &[\n");
    for operator in registry["operators"].as_array().expect("operators") {
        let token = operator["token"].as_str().expect("operator token");
        let precedence = operator["precedence"]
            .as_u64()
            .expect("operator precedence");
        let associativity = pascal(
            operator["associativity"]
                .as_str()
                .expect("operator associativity"),
        );
        generated.push_str(&format!(
            "OperatorSpec {{ token: {token:?}, precedence: {precedence}, associativity: OperatorAssociativity::{associativity} }},\n"
        ));
    }
    generated.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("syntax.rs"),
        generated,
    )
    .expect("write syntax registry");
}

fn generate_project_data() {
    let path = PathBuf::from("../../spec/project-data.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let source = fs::read_to_string(&path).expect("read spec/project-data.json");
    let registry: serde_json::Value =
        serde_json::from_str(&source).expect("parse project data registry");
    let phases = registry["loadPhases"]
        .as_array()
        .expect("project load phases array");
    let mut generated =
        String::from("pub static PROJECT_LOAD_PHASES: &[ProjectLoadPhaseSpec] = &[\n");
    for phase in phases {
        let id = phase["id"].as_str().expect("project load phase id");
        let rank = phase["rank"].as_u64().expect("project load phase rank");
        let requires = phase["requires"]
            .as_array()
            .expect("project load phase requirements")
            .iter()
            .map(|dependency| {
                format!(
                    "ProjectLoadPhase::{}",
                    pascal(dependency.as_str().expect("project load phase dependency"))
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        generated.push_str(&format!(
            "ProjectLoadPhaseSpec {{ phase: ProjectLoadPhase::{}, rank: {rank}, requires: &[{requires}] }},\n",
            pascal(id)
        ));
    }
    generated.push_str("];\n");
    let formats = registry["formats"]
        .as_array()
        .expect("project formats array");
    generated.push_str("pub static PROJECT_DATA_FORMATS: &[ProjectDataFormatSpec] = &[\n");
    for format in formats {
        let id = format["id"].as_str().expect("project format id");
        let matchers = format["matches"]
            .as_array()
            .expect("project format matches")
            .iter()
            .map(|matcher| project_data_matcher(matcher.as_str().expect("project format match")))
            .collect::<Vec<_>>()
            .join(", ");
        generated.push_str(&format!(
            "ProjectDataFormatSpec {{ id: {id:?}, matchers: &[{matchers}] }},\n"
        ));
    }
    generated.push_str("];\n");
    let tables = registry["formats"]
        .as_array()
        .and_then(|formats| formats.iter().find(|format| format["id"] == "name-table"))
        .and_then(|format| format["tables"].as_array())
        .expect("name-table tables array");
    generated.push_str("pub static PROJECT_NAME_TABLES: &[ProjectNameTableSpec] = &[\n");
    for table in tables {
        let stem = table["stem"].as_str().expect("table stem");
        let optional = |key: &str| {
            table[key]
                .as_str()
                .map_or_else(|| "None".into(), |value| format!("Some({value:?})"))
        };
        let name_variable = optional("nameVariable");
        let string_variable = optional("stringVariable");
        let price_variable = optional("priceVariable");
        let targets = table["targets"].as_array().expect("table targets");
        let targets = targets
            .iter()
            .map(|target| {
                let variable = target["variable"].as_str().expect("target variable");
                let dimension = target["dimension"].as_u64().expect("target dimension");
                format!("ProjectIndexTarget {{ variable: {variable:?}, dimension: {dimension} }}")
            })
            .collect::<Vec<_>>()
            .join(", ");
        generated.push_str(&format!(
            "ProjectNameTableSpec {{ stem: {stem:?}, name_variable: {name_variable}, string_variable: {string_variable}, price_variable: {price_variable}, targets: &[{targets}] }},\n"
        ));
    }
    generated.push_str("];\n");
    let extended_data_keys = registry["formats"]
        .as_array()
        .and_then(|formats| {
            formats
                .iter()
                .find(|format| format["id"] == "extended-data")
        })
        .and_then(|format| format["keys"].as_array())
        .expect("extended-data keys array");
    generated
        .push_str("pub static PROJECT_EXTENDED_DATA_KEYS: &[ProjectExtendedDataKeySpec] = &[\n");
    for key in extended_data_keys {
        let name = key["name"].as_str().expect("extended-data key name");
        let scope = pascal(key["scope"].as_str().expect("extended-data key scope"));
        let resource = pascal(
            key["resource"]
                .as_str()
                .expect("extended-data key resource"),
        );
        generated.push_str(&format!(
            "ProjectExtendedDataKeySpec {{ name: {name:?}, scope: ProjectExtendedDataScope::{scope}, resource: ProjectExtendedDataResource::{resource} }},\n"
        ));
    }
    generated.push_str("];\n");
    let gamebase_fields = registry["formats"]
        .as_array()
        .and_then(|formats| formats.iter().find(|format| format["id"] == "gamebase"))
        .and_then(|format| format["fields"].as_array())
        .expect("gamebase fields array");
    generated.push_str("pub static PROJECT_GAMEBASE_FIELDS: &[ProjectGameBaseFieldSpec] = &[\n");
    for field in gamebase_fields {
        let label = field["label"].as_str().expect("gamebase field label");
        let kind = pascal(field["kind"].as_str().expect("gamebase field kind"));
        let variables = field["variables"]
            .as_array()
            .expect("gamebase field variables")
            .iter()
            .map(|variable| format!("{:?}", variable.as_str().expect("gamebase variable")))
            .collect::<Vec<_>>()
            .join(", ");
        let default_int = field["default"].as_i64().unwrap_or_default();
        let default_string = field["default"].as_str().unwrap_or_default();
        generated.push_str(&format!(
            "ProjectGameBaseFieldSpec {{ label: {label:?}, kind: ProjectGameBaseFieldKind::{kind}, variables: &[{variables}], default_int: {default_int}, default_string: {default_string:?} }},\n"
        ));
    }
    generated.push_str("];\n");
    let relations = registry["formats"]
        .as_array()
        .and_then(|formats| {
            formats
                .iter()
                .find(|format| format["id"] == "variable-size")
        })
        .and_then(|format| format["relations"].as_array())
        .expect("variable-size relations array");
    generated.push_str(
        "pub static PROJECT_VARIABLE_SIZE_RELATIONS: &[ProjectVariableSizeRelationSpec] = &[\n",
    );
    for relation in relations {
        let kind = pascal(
            relation["kind"]
                .as_str()
                .expect("variable-size relation kind"),
        );
        let variables = relation["variables"]
            .as_array()
            .expect("variable-size relation variables")
            .iter()
            .map(|variable| {
                format!(
                    "{:?}",
                    variable.as_str().expect("variable-size relation variable")
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        generated.push_str(&format!(
            "ProjectVariableSizeRelationSpec {{ kind: ProjectVariableSizeRelationKind::{kind}, variables: &[{variables}] }},\n"
        ));
    }
    generated.push_str("];\n");
    let fields = registry["formats"]
        .as_array()
        .and_then(|formats| {
            formats
                .iter()
                .find(|format| format["id"] == "character-template")
        })
        .and_then(|format| format["fields"].as_array())
        .expect("character-template fields array");
    generated.push_str("pub static PROJECT_CHARACTER_FIELDS: &[ProjectCharacterFieldSpec] = &[\n");
    for field in fields {
        let aliases = field["aliases"]
            .as_array()
            .expect("character field aliases")
            .iter()
            .map(|alias| format!("{:?}", alias.as_str().expect("character field alias")))
            .collect::<Vec<_>>()
            .join(", ");
        let kind = match field["kind"].as_str().expect("character field kind") {
            "string" => "ProjectCharacterFieldKind::String",
            "integer" => "ProjectCharacterFieldKind::Integer",
            "stringArray" => "ProjectCharacterFieldKind::StringArray",
            "ignored" => "ProjectCharacterFieldKind::Ignored",
            kind => panic!("unknown character field kind: {kind}"),
        };
        let optional = |key: &str| {
            field[key]
                .as_str()
                .map_or_else(|| "None".into(), |value| format!("Some({value:?})"))
        };
        generated.push_str(&format!(
            "ProjectCharacterFieldSpec {{ aliases: &[{aliases}], kind: {kind}, variable: {}, index_table: {} }},\n",
            optional("variable"),
            optional("indexTable")
        ));
    }
    generated.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("project_data.rs"),
        generated,
    )
    .expect("write project data registry");
}

fn project_data_matcher(pattern: &str) -> String {
    if pattern == "custom *.csv" {
        return "ProjectDataMatcher::CustomCsv".into();
    }
    if let Some(extension) = pattern.strip_prefix("*.") {
        return format!(
            "ProjectDataMatcher::Extension({:?})",
            extension.to_ascii_lowercase()
        );
    }
    if let Some((prefix, suffix)) = pattern.split_once('*') {
        let prefix = prefix.to_ascii_lowercase();
        let suffix = suffix.to_ascii_lowercase();
        return format!(
            "ProjectDataMatcher::PrefixSuffix {{ prefix: {prefix:?}, suffix: {suffix:?} }}"
        );
    }
    format!("ProjectDataMatcher::Exact({pattern:?})")
}

fn generate_runtime_config() {
    let path = PathBuf::from("../../spec/runtime-config.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let source = fs::read_to_string(&path).expect("read spec/runtime-config.json");
    let registry: serde_json::Value =
        serde_json::from_str(&source).expect("parse runtime config registry");
    let layers = registry["layers"].as_array().expect("config layers array");
    let mut generated =
        String::from("pub static PROJECT_CONFIG_LAYERS: &[ProjectConfigLayerSpec] = &[\n");
    for layer in layers {
        let filename = layer["filename"].as_str().expect("config layer filename");
        let path = layer["path"].as_str().expect("config layer path");
        let fallback_filename = layer["fallbackFilename"]
            .as_str()
            .map_or_else(|| "None".into(), |value| format!("Some({value:?})"));
        let fallback_path = layer["fallbackPath"]
            .as_str()
            .map_or_else(|| "None".into(), |value| format!("Some({value:?})"));
        let rank = layer["rank"].as_u64().expect("config layer rank");
        let parser = pascal(layer["parser"].as_str().expect("config layer parser"));
        generated.push_str(&format!(
            "ProjectConfigLayerSpec {{ filename: {filename:?}, path: {path:?}, fallback_filename: {fallback_filename}, fallback_path: {fallback_path}, rank: {rank}, parser: ProjectConfigLayerParser::{parser} }},\n"
        ));
    }
    generated.push_str("];\n");
    let settings = registry["settings"].as_array().expect("settings array");
    generated.push_str("pub static PROJECT_CONFIG: &[ProjectConfigSpec] = &[\n");
    for setting in settings {
        let code = setting["code"].as_str().expect("config code");
        let japanese = setting["japanese"].as_str().expect("Japanese label");
        let english = setting["english"].as_str().expect("English label");
        let kind = pascal(setting["kind"].as_str().expect("config kind"));
        let source = setting["source"].as_str().expect("config source");
        let default = if let Some(value) = setting["default"].as_i64() {
            format!("ProjectConfigDefault::Int({value})")
        } else {
            let value = setting["default"].as_str().expect("config string default");
            format!("ProjectConfigDefault::String({value:?})")
        };
        generated.push_str(&format!(
            "ProjectConfigSpec {{ code: {code:?}, japanese: {japanese:?}, english: {english:?}, kind: ProjectConfigKind::{kind}, default: {default}, source: {source:?} }},\n"
        ));
    }
    generated.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("runtime_config.rs"),
        generated,
    )
    .expect("write runtime config registry");
}

fn generate_builtins() {
    let path = PathBuf::from("../../spec/builtins.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let source = fs::read_to_string(&path).expect("read spec/builtins.json");
    let registry: serde_json::Value =
        serde_json::from_str(&source).expect("parse builtin registry");
    let builtins = registry["builtins"].as_array().expect("builtins array");
    let mut generated = String::from("#[allow(dead_code)]\npub mod builtin_id {\n");
    for builtin in builtins {
        let id = builtin["id"].as_u64().expect("builtin id");
        let name = builtin["name"].as_str().expect("builtin name");
        generated.push_str(&format!("pub const {name}: u32 = {id};\n"));
    }
    generated.push_str("}\npub static BUILTINS: &[BuiltinSpec] = &[\n");
    for builtin in builtins {
        let id = builtin["id"].as_u64().expect("builtin id");
        let name = builtin["name"].as_str().expect("builtin name");
        let profiles = builtin["profiles"]
            .as_array()
            .expect("builtin profiles")
            .iter()
            .map(|profile| match profile.as_str().expect("builtin profile") {
                "emuee" => "BuiltinProfile::EmuEe",
                "brera" => "BuiltinProfile::Brera",
                profile => panic!("unknown builtin profile {profile}"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        let kind = pascal(builtin["kind"].as_str().expect("builtin kind"));
        let capability = pascal(builtin["capability"].as_str().expect("builtin capability"));
        let special_capability = builtin
            .get("specialCapability")
            .and_then(serde_json::Value::as_str)
            .map(|value| format!("Some(SpecialCapability::{})", pascal(value)))
            .unwrap_or_else(|| "None".into());
        let suspension = pascal(builtin["suspension"].as_str().expect("builtin suspension"));
        let constant_evaluation = pascal(
            builtin["constantEvaluation"]
                .as_str()
                .expect("builtin constant evaluation"),
        );
        let implementation = pascal(
            builtin["implementation"]
                .as_str()
                .expect("builtin implementation"),
        );
        let replacement = builtin["deprecated"]["replacement"]
            .as_str()
            .map_or_else(|| "None".to_owned(), |value| format!("Some({value:?})"));
        let signature = builtin["signature"].as_object().expect("builtin signature");
        let signature_status = pascal(
            signature["status"]
                .as_str()
                .expect("builtin signature status"),
        );
        let forms = signature["forms"].as_array().expect("builtin forms");
        generated.push_str(&format!(
            "BuiltinSpec {{ id: {id}, name: {name:?}, profiles: &[{profiles}], kind: BuiltinKind::{kind}, capability: HostCapability::{capability}, special_capability: {special_capability}, suspension: BuiltinSuspension::{suspension}, constant_evaluation: BuiltinConstantEvaluation::{constant_evaluation}, implementation: BuiltinImplementation::{implementation}, replacement: {replacement}, signature_status: BuiltinSignatureStatus::{signature_status}, forms: &[\n"
        ));
        for form in forms {
            generate_builtin_form(&mut generated, form);
        }
        generated.push_str("] },\n");
    }
    generated.push_str("];\n");
    let mut name_order = (0..builtins.len()).collect::<Vec<_>>();
    name_order.sort_by_key(|index| builtins[*index]["name"].as_str().expect("builtin name"));
    generated.push_str("static BUILTIN_NAME_ORDER: &[usize] = &[");
    for index in name_order {
        generated.push_str(&format!("{index},"));
    }
    generated.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("builtins.rs"),
        generated,
    )
    .expect("write builtin registry");
}

fn generate_builtin_form(generated: &mut String, form: &serde_json::Value) {
    let name = form["name"].as_str().expect("form name");
    let kind = pascal(form["kind"].as_str().expect("form kind"));
    let returns = pascal(form["returns"].as_str().expect("form return type"));
    let same_type = form["sameType"].as_bool().unwrap_or(false);
    let arity = form["arity"].as_object().expect("form arity");
    let min_arity = arity["min"].as_u64().expect("minimum arity");
    let max_arity = arity["max"]
        .as_u64()
        .map_or_else(|| "None".to_owned(), |value| format!("Some({value})"));
    let raw_arguments = form["rawArguments"].as_str().expect("raw arguments");
    generated.push_str(&format!(
        "BuiltinFormSpec {{ name: {name:?}, kind: BuiltinKind::{kind}, parameters: &[\n"
    ));
    for parameter in form["parameters"].as_array().expect("form parameters") {
        let name = parameter["name"].as_str().expect("parameter name");
        let value_type = pascal(parameter["type"].as_str().expect("parameter type"));
        let mode = pascal(parameter["mode"].as_str().expect("parameter mode"));
        let optional = parameter["optional"].as_bool().expect("optional flag");
        let variadic = parameter["variadic"].as_bool().expect("variadic flag");
        generated.push_str(&format!(
            "BuiltinParameterSpec {{ name: {name:?}, value_type: BuiltinValueType::{value_type}, mode: BuiltinParameterMode::{mode}, optional: {optional}, variadic: {variadic} }},\n"
        ));
    }
    generated.push_str(&format!(
        "], returns: BuiltinValueType::{returns}, same_type: {same_type}, min_arity: {min_arity}, max_arity: {max_arity}, raw_arguments: {raw_arguments:?} }},\n"
    ));
}

fn generate_variables() {
    let path = PathBuf::from("../../spec/variables.json");
    println!("cargo:rerun-if-changed={}", path.display());
    let source = fs::read_to_string(&path).expect("read spec/variables.json");
    let registry: serde_json::Value =
        serde_json::from_str(&source).expect("parse variable registry");
    let variables = registry["variables"].as_array().expect("variables array");
    let mut generated = String::from("pub static VARIABLES: &[VariableRegistrySpec] = &[\n");
    for variable in variables {
        let name = variable["name"].as_str().expect("variable name");
        let string = variable["string"].as_bool().expect("string flag");
        let character = variable["character"].as_bool().expect("character flag");
        let constant = variable["constant"].as_bool().expect("constant flag");
        let global = variable["global"].as_bool().expect("global flag");
        let reference = variable["reference"].as_bool().expect("reference flag");
        let save_data = variable["saveData"].as_bool().expect("saveData flag");
        let dynamic = variable["dynamic"].as_bool().expect("dynamic flag");
        let computed = pascal(variable["computed"].as_str().unwrap_or("none"));
        let can_forbid = variable["canForbid"].as_bool().expect("canForbid flag");
        let default_int = variable["defaultInt"].as_i64().expect("default int");
        let dimensions = variable["dimensions"]
            .as_array()
            .expect("dimensions")
            .iter()
            .map(|value| value.as_u64().expect("dimension"))
            .map(|value| value.to_string())
            .collect::<Vec<_>>()
            .join(",");
        generated.push_str(&format!(
            "VariableRegistrySpec {{ name: {name:?}, string: {string}, character: {character}, constant: {constant}, global: {global}, reference: {reference}, save_data: {save_data}, dynamic: {dynamic}, computed: ComputedVariable::{computed}, can_forbid: {can_forbid}, default_int: {default_int}, dimensions: &[{dimensions}] }},\n"
        ));
    }
    generated.push_str("];\npub static ENUMERABLE_VARIABLES: &[&str] = &[\n");
    for variable in registry["enumerationOrder"]
        .as_array()
        .expect("variable enumeration order")
    {
        let name = variable.as_str().expect("enumerable variable name");
        generated.push_str(&format!("{name:?},\n"));
    }
    generated.push_str("];\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("variables.rs"),
        generated,
    )
    .expect("write variable registry");
}

fn pascal(value: &str) -> String {
    value
        .split('_')
        .map(|part| {
            let mut chars = part.chars();
            chars
                .next()
                .map(char::to_uppercase)
                .into_iter()
                .flatten()
                .chain(chars)
                .collect::<String>()
        })
        .collect()
}
