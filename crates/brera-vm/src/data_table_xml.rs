use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    mem::size_of,
};

use quick_xml::{
    NsReader, XmlVersion,
    events::Event,
    name::{QName, ResolveResult},
};
use thiserror::Error;

use crate::data_table::{
    DataColumn, DataKind, DataRow, DataTable, DataValue, DateTimeMode, MAX_DATA_TABLE_BYTES,
    MAX_DATA_TABLE_CELLS, MAX_DATA_TABLE_COLUMNS, MAX_DATA_TABLE_CONSTRAINT_FIELDS,
    MAX_DATA_TABLE_CONSTRAINTS, MAX_DATA_TABLE_ROWS, UniqueConstraint, data_table_timezone,
    data_value_allocation_bytes, era_string_allocation_bytes, row_allocation_bytes,
};
use crate::xml_document::is_xml_whitespace;

const XSD_NAMESPACE: &[u8] = b"http://www.w3.org/2001/XMLSchema";
const MSDATA_NAMESPACE: &[u8] = b"urn:schemas-microsoft-com:xml-msdata";
const XSI_NAMESPACE: &[u8] = b"http://www.w3.org/2001/XMLSchema-instance";

#[derive(Debug, Error, Eq, PartialEq)]
pub enum DataTableXmlError {
    #[error("invalid DataTable XML: {0}")]
    Invalid(String),
    #[error("unsupported DataTable schema: {0}")]
    UnsupportedSchema(String),
    #[error("DataTable XML DTDs and custom entities are not supported")]
    UnsupportedDocumentType,
}

pub(crate) fn preflight_schema(expected_name: &str, schema: &str) -> Result<(), DataTableXmlError> {
    crate::xml_document::validate_document(schema)
        .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?;
    let Ok(zone) = jiff::tz::TimeZone::try_system() else {
        return Ok(());
    };
    match parse_schema(schema, &zone) {
        Ok((name, _, _, _)) if name != expected_name => Err(DataTableXmlError::Invalid(format!(
            "schema table {name} does not match {expected_name}"
        ))),
        Ok(_) | Err(DataTableXmlError::UnsupportedSchema(_)) => Ok(()),
        Err(error) => Err(error),
    }
}

pub fn to_xml(name: &str, table: &DataTable) -> Result<(String, String), DataTableXmlError> {
    to_xml_with_limit(name, table, None)
}

pub fn to_xml_with_limit(
    name: &str,
    table: &DataTable,
    max_output_bytes: Option<usize>,
) -> Result<(String, String), DataTableXmlError> {
    if !is_xml_serializable(table) {
        return Err(DataTableXmlError::Invalid(
            "DataTable contains a value that cannot be represented in XML".into(),
        ));
    }
    let timezone = data_table_timezone(&table.timezone)
        .expect("validated DataTable timezone identifiers resolve");
    let table_name = encode_name(name);
    ensure_encoded_name_budget(&table_name, max_output_bytes)?;
    let mut column_names = Vec::with_capacity(table.columns.len());
    let mut column_name_bytes = table_name.len();
    for column in &table.columns {
        let column_name = encode_name(&column.name.to_string_lossy());
        ensure_encoded_name_budget(&column_name, max_output_bytes)?;
        column_name_bytes = column_name_bytes
            .checked_add(column_name.len())
            .and_then(|bytes| bytes.checked_add(size_of::<String>()))
            .ok_or_else(output_limit_error)?;
        if max_output_bytes.is_some_and(|limit| column_name_bytes > limit) {
            return Err(output_limit_error());
        }
        column_names.push(column_name);
    }
    let schema_capacity = 1024_usize.saturating_add(table.columns.len().saturating_mul(96));
    let mut schema = String::with_capacity(
        max_output_bytes.map_or(schema_capacity, |limit| schema_capacity.min(limit)),
    );
    schema.push_str(
        "<?xml version=\"1.0\" encoding=\"utf-16\"?>\n\
<xs:schema id=\"NewDataSet\" xmlns=\"\" xmlns:xs=\"http://www.w3.org/2001/XMLSchema\" xmlns:msdata=\"urn:schemas-microsoft-com:xml-msdata\">\n\
  <xs:element name=\"NewDataSet\" msdata:IsDataSet=\"true\" msdata:MainDataTable=\"",
    );
    ensure_output_budget(&schema, "", max_output_bytes, 0)?;
    ensure_escaped_budget(&schema, "", &table_name, true, max_output_bytes)?;
    escape_attribute(&mut schema, &table_name);
    ensure_output_budget(&schema, "", max_output_bytes, 0)?;
    if table.case_sensitive {
        schema.push_str("\" msdata:CaseSensitive=\"true");
    }
    schema.push_str(
        "\" msdata:UseCurrentLocale=\"true\">\n\
    <xs:complexType>\n\
      <xs:choice minOccurs=\"0\" maxOccurs=\"unbounded\">\n\
        <xs:element name=\"",
    );
    ensure_escaped_budget(&schema, "", &table_name, true, max_output_bytes)?;
    escape_attribute(&mut schema, &table_name);
    ensure_output_budget(&schema, "", max_output_bytes, 0)?;
    let _ = write!(
        schema,
        "\" msdata:CaseSensitive=\"{}\">\n\
          <xs:complexType>\n\
            <xs:sequence>\n",
        if table.case_sensitive {
            "True"
        } else {
            "False"
        }
    );
    ensure_output_budget(&schema, "", max_output_bytes, 0)?;
    for (column_index, column) in table.columns.iter().enumerate() {
        let column_name = &column_names[column_index];
        ensure_escaped_budget(&schema, "", column_name, true, max_output_bytes)?;
        schema.push_str("              <xs:element name=\"");
        escape_attribute(&mut schema, column_name);
        schema.push_str("\" type=\"xs:");
        schema.push_str(data_kind_name(column.kind));
        if column.kind == DataKind::DateTime {
            schema.push_str("\" msdata:DateTimeMode=\"");
            schema.push_str(date_time_mode_name(column.date_time_mode));
        }
        schema.push('"');
        if let Some(value) = &column.default {
            schema.push_str(" default=\"");
            let value = data_value_string_for_column(value, column, &timezone);
            ensure_escaped_budget(&schema, "", &value, true, max_output_bytes)?;
            escape_attribute(&mut schema, &value);
            schema.push('"');
        }
        if column.nullable {
            schema.push_str(" minOccurs=\"0\"");
        }
        schema.push_str(" />\n");
        ensure_output_budget(&schema, "", max_output_bytes, 0)?;
    }
    schema.push_str(
        "            </xs:sequence>\n\
          </xs:complexType>\n\
        </xs:element>\n\
      </xs:choice>\n\
    </xs:complexType>\n",
    );
    ensure_output_budget(&schema, "", max_output_bytes, 0)?;
    for (constraint_index, constraint) in table.constraints.iter().enumerate() {
        let _ = write!(
            schema,
            "    <xs:unique name=\"Constraint{}\"{}>\n\
      <xs:selector xpath=\".//",
            constraint_index + 1,
            if constraint.primary_key {
                " msdata:PrimaryKey=\"true\""
            } else {
                ""
            }
        );
        ensure_output_budget(&schema, "", max_output_bytes, 0)?;
        ensure_escaped_budget(&schema, "", &table_name, true, max_output_bytes)?;
        escape_attribute(&mut schema, &table_name);
        schema.push_str("\" />\n");
        for &column in &constraint.columns {
            let column_name = &column_names[column];
            ensure_escaped_budget(&schema, "", column_name, true, max_output_bytes)?;
            schema.push_str("      <xs:field xpath=\"");
            escape_attribute(&mut schema, column_name);
            schema.push_str("\" />\n");
            ensure_output_budget(&schema, "", max_output_bytes, 0)?;
        }
        schema.push_str("    </xs:unique>\n");
    }
    schema.push_str("  </xs:element>\n</xs:schema>");
    ensure_output_budget(&schema, "", max_output_bytes, 0)?;

    let data_capacity = 64_usize.saturating_add(
        table
            .rows
            .len()
            .saturating_mul(table.columns.len())
            .saturating_mul(24),
    );
    let mut data = String::with_capacity(
        max_output_bytes.map_or(data_capacity, |limit| data_capacity.min(limit)),
    );
    data.push_str("<DocumentElement>");
    if !table.rows.is_empty() {
        data.push('\n');
    }
    let escaped_table_name = escaped_xml_len(&table_name, false).ok_or_else(output_limit_error)?;
    let row_fixed_bytes = 11_usize
        .checked_add(escaped_table_name.saturating_mul(2))
        .ok_or_else(output_limit_error)?;
    for row in &table.rows {
        let mut cells = Vec::new();
        let mut row_bytes = row_fixed_bytes;
        for (column_index, (column, value)) in table.columns.iter().zip(&row.values).enumerate() {
            let Some(value) = value else {
                continue;
            };
            let column_name = &column_names[column_index];
            let escaped_name =
                escaped_xml_len(column_name, false).ok_or_else(output_limit_error)?;
            let value = data_value_string_for_column(value, column, &timezone);
            let escaped_value = escaped_xml_len(&value, false).ok_or_else(output_limit_error)?;
            let cell_bytes = 10_usize
                .checked_add(escaped_name.saturating_mul(2))
                .and_then(|bytes| bytes.checked_add(escaped_value))
                .ok_or_else(output_limit_error)?;
            row_bytes = row_bytes
                .checked_add(cell_bytes)
                .ok_or_else(output_limit_error)?;
            cells.push((column_index, value));
        }
        ensure_output_budget(&schema, &data, max_output_bytes, row_bytes)?;
        data.push_str("  <");
        data.push_str(&table_name);
        data.push_str(">\n");
        for (column_index, value) in cells {
            let column_name = &column_names[column_index];
            data.push_str("    <");
            data.push_str(column_name);
            data.push('>');
            escape_text(&mut data, &value);
            data.push_str("</");
            data.push_str(column_name);
            data.push_str(">\n");
        }
        data.push_str("  </");
        data.push_str(&table_name);
        data.push_str(">\n");
        ensure_output_budget(&schema, &data, max_output_bytes, 0)?;
    }
    data.push_str("</DocumentElement>");
    ensure_output_budget(&schema, &data, max_output_bytes, 0)?;
    Ok((schema, data))
}

fn output_limit_error() -> DataTableXmlError {
    DataTableXmlError::Invalid("DataTable XML expanded output exceeds the runtime limit".into())
}

fn ensure_output_budget(
    schema: &str,
    data: &str,
    max_output_bytes: Option<usize>,
    extra: usize,
) -> Result<(), DataTableXmlError> {
    let Some(max_output_bytes) = max_output_bytes else {
        return Ok(());
    };
    schema
        .len()
        .checked_add(data.len())
        .and_then(|bytes| bytes.checked_add(extra))
        .filter(|&bytes| bytes <= max_output_bytes)
        .map(|_| ())
        .ok_or_else(output_limit_error)
}

fn ensure_encoded_name_budget(
    value: &str,
    max_output_bytes: Option<usize>,
) -> Result<(), DataTableXmlError> {
    if max_output_bytes.is_some_and(|limit| value.len() > limit) {
        return Err(output_limit_error());
    }
    Ok(())
}

fn ensure_escaped_budget(
    schema: &str,
    data: &str,
    value: &str,
    attribute: bool,
    max_output_bytes: Option<usize>,
) -> Result<(), DataTableXmlError> {
    let Some(escaped) = escaped_xml_len(value, attribute) else {
        return Err(output_limit_error());
    };
    ensure_output_budget(schema, data, max_output_bytes, escaped)
}

fn escaped_xml_len(value: &str, attribute: bool) -> Option<usize> {
    value.chars().try_fold(0_usize, |length, character| {
        let extra = match character {
            '&' => 5,
            '<' | '>' => 4,
            '"' if attribute => 6,
            '\'' if attribute => 6,
            '\r' | '\n' | '\t' => 5,
            _ => character.len_utf8(),
        };
        length.checked_add(extra)
    })
}

pub fn is_xml_serializable(table: &DataTable) -> bool {
    table.columns.iter().all(|column| {
        column.name.as_str().is_some()
            && column.default.as_ref().is_none_or(data_value_is_xml_string)
    }) && table
        .rows
        .iter()
        .all(|row| row.values.iter().flatten().all(data_value_is_xml_string))
}

fn data_value_is_xml_string(value: &DataValue) -> bool {
    !matches!(value, DataValue::String(value) if !era_string_is_xml_text(value))
}

fn era_string_is_xml_text(value: &brera_core::EraString) -> bool {
    value.as_str().is_some_and(|value| {
        value.chars().all(|character| {
            matches!(
                character as u32,
                0x9 | 0xa | 0xd | 0x20..=0xd7ff | 0xe000..=0xfffd | 0x10000..=0x10ffff
            )
        })
    })
}

pub fn from_xml(
    expected_name: &str,
    schema: &str,
    data: &str,
) -> Result<DataTable, DataTableXmlError> {
    from_xml_with_system_timezone(expected_name, schema, data, false)
}

pub(crate) fn from_save_xml(
    expected_name: &str,
    schema: &str,
    data: &str,
) -> Result<DataTable, DataTableXmlError> {
    from_xml_with_system_timezone(expected_name, schema, data, true)
}

fn from_xml_with_system_timezone(
    expected_name: &str,
    schema: &str,
    data: &str,
    restore_conflicts: bool,
) -> Result<DataTable, DataTableXmlError> {
    if schema
        .len()
        .checked_add(data.len())
        .is_none_or(|bytes| bytes > MAX_DATA_TABLE_BYTES)
    {
        return Err(DataTableXmlError::Invalid(
            "DataTable XML exceeds its allocation budget".into(),
        ));
    }
    let zone = jiff::tz::TimeZone::try_system().map_err(|error| {
        DataTableXmlError::Invalid(format!("cannot determine system timezone: {error}"))
    })?;
    let setting = std::env::var("TZ").ok();
    let timezone = serializable_system_timezone(&zone, setting.as_deref(), schema)?;
    from_xml_with_timezone_rules(expected_name, schema, data, &timezone, restore_conflicts)
}

fn serializable_system_timezone(
    zone: &jiff::tz::TimeZone,
    setting: Option<&str>,
    schema: &str,
) -> Result<String, DataTableXmlError> {
    if let Some(name) = zone.iana_name() {
        return Ok(name.to_owned());
    }
    if let Some(rule) =
        setting.filter(|rule| jiff::tz::TimeZone::posix(rule).is_ok_and(|parsed| parsed == *zone))
    {
        return Ok(format!("POSIX:{rule}"));
    }
    let (_, _, columns, _) = parse_schema(schema, zone)?;
    if columns
        .iter()
        .all(|column| column.kind != DataKind::DateTime)
    {
        return Ok("Etc/UTC".into());
    }
    Err(DataTableXmlError::Invalid(
        "system timezone has no serializable identifier".into(),
    ))
}

#[cfg(test)]
pub fn from_xml_with_timezone(
    expected_name: &str,
    schema: &str,
    data: &str,
    timezone: &str,
) -> Result<DataTable, DataTableXmlError> {
    from_xml_with_timezone_rules(expected_name, schema, data, timezone, false)
}

fn from_xml_with_timezone_rules(
    expected_name: &str,
    schema: &str,
    data: &str,
    timezone: &str,
    restore_conflicts: bool,
) -> Result<DataTable, DataTableXmlError> {
    crate::xml_document::validate_document(schema)
        .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?;
    crate::xml_document::validate_document(data)
        .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?;
    let xml_bytes = schema
        .len()
        .checked_add(data.len())
        .filter(|&bytes| bytes <= MAX_DATA_TABLE_BYTES)
        .ok_or_else(|| {
            DataTableXmlError::Invalid("DataTable XML exceeds its allocation budget".into())
        })?;
    let zone = data_table_timezone(timezone).map_err(|error| {
        DataTableXmlError::Invalid(format!("unknown timezone {timezone:?}: {error}"))
    })?;
    let timezone = zone.iana_name().unwrap_or(timezone).to_owned();
    let (schema_name, case_sensitive, columns, constraints) = parse_schema(schema, &zone)?;
    if schema_name != expected_name {
        return Err(DataTableXmlError::Invalid(format!(
            "schema table {schema_name} does not match {expected_name}"
        )));
    }
    if columns.is_empty()
        || columns[0].name != brera_core::EraString::from("id")
        || columns[0].kind != DataKind::Int64
        || columns[0].nullable
    {
        return Err(DataTableXmlError::Invalid(
            "DataTable schema requires a non-null unique int64 id as its first column".into(),
        ));
    }
    ImportBudget::new(xml_bytes, &timezone, &columns, &constraints)?;
    let rows = parse_data(
        &schema_name,
        &columns,
        &constraints,
        data,
        &zone,
        &timezone,
        xml_bytes,
    )?;
    let next_id = rows
        .iter()
        .filter_map(|row| match row.values.first().and_then(Option::as_ref) {
            Some(DataValue::Int(id)) => Some(*id),
            _ => None,
        })
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| DataTableXmlError::Invalid("DataTable row id overflow".into()))?;
    let mut table = DataTable {
        case_sensitive,
        constraint_conflict: false,
        timezone,
        columns,
        constraints,
        select_indexes: std::cell::RefCell::new(Vec::new()),
        rows,
        next_id,
    };
    if restore_conflicts {
        table.restore_constraint_state()
    } else {
        table.validate_snapshot()
    }
    .map_err(|message| DataTableXmlError::Invalid(message.into()))?;
    Ok(table)
}

fn parse_schema(
    schema: &str,
    zone: &jiff::tz::TimeZone,
) -> Result<(String, bool, Vec<DataColumn>, Vec<UniqueConstraint>), DataTableXmlError> {
    let mut reader = NsReader::from_str(schema);
    reader.config_mut().check_end_names = true;
    reader.config_mut().trim_text(true);
    let mut table_name = None;
    let mut case_sensitive = None;
    let mut columns = Vec::new();
    let mut constraints = vec![UniqueConstraint {
        columns: vec![0],
        primary_key: true,
    }];
    let mut unique = None::<(usize, bool, Option<String>, Vec<String>)>;
    let mut stack = Vec::<Vec<u8>>::new();
    let mut main_table_depth = None;
    let mut roots = 0_usize;
    let mut constraint_fields = 1_usize;
    let mut saw_event = false;
    loop {
        let (namespace, event) = reader
            .read_resolved_event()
            .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?;
        if matches!(&event, Event::Decl(_)) {
            if saw_event {
                return Err(DataTableXmlError::Invalid(
                    "XML declaration is not at the document start".into(),
                ));
            }
            saw_event = true;
        } else if !matches!(&event, Event::Eof) {
            saw_event = true;
        }
        let empty = matches!(&event, Event::Empty(_));
        match event {
            Event::Start(start) | Event::Empty(start) => {
                let local = start.local_name().as_ref().to_vec();
                if namespace != ResolveResult::Bound(quick_xml::name::Namespace(XSD_NAMESPACE)) {
                    let message = "schema elements must use the XML Schema namespace".into();
                    return Err(if stack.is_empty() {
                        DataTableXmlError::Invalid(message)
                    } else {
                        DataTableXmlError::UnsupportedSchema(message)
                    });
                }
                if stack.is_empty() {
                    roots += 1;
                    if local.as_slice() != b"schema" {
                        return Err(DataTableXmlError::Invalid(
                            "schema root is not xs:schema".into(),
                        ));
                    }
                }
                let attributes = schema_attributes(&reader, &start)?;
                validate_schema_attributes(&local, &attributes)?;
                if local == b"schema"
                    && (attribute(&attributes, None, b"targetNamespace")
                        .is_some_and(|value| !value.is_empty())
                        || attribute(&attributes, None, b"elementFormDefault")
                            .is_some_and(|value| value != "unqualified")
                        || attribute(&attributes, None, b"attributeFormDefault")
                            .is_some_and(|value| value != "unqualified"))
                {
                    return Err(DataTableXmlError::UnsupportedSchema(
                        "qualified DataTable schema namespaces are not supported".into(),
                    ));
                }
                if local == b"complexType"
                    && attribute(&attributes, None, b"mixed")
                        .is_some_and(|value| parse_xml_bool(value).unwrap_or(true))
                {
                    return Err(DataTableXmlError::UnsupportedSchema(
                        "mixed XML Schema complex types are not supported".into(),
                    ));
                }
                let is_child = |name: &[u8]| stack.last().is_some_and(|parent| parent == name);
                let is_schema_path = stack.iter().any(|element| element == b"schema");
                let element_name = attribute(&attributes, None, b"name");
                if local == b"keyref" || local == b"key" {
                    return Err(DataTableXmlError::UnsupportedSchema(
                        "xs:key and xs:keyref are not supported".into(),
                    ));
                }
                if local == b"unique" {
                    if unique.is_some()
                        || !is_schema_path
                        || constraints.len() >= MAX_DATA_TABLE_CONSTRAINTS
                    {
                        return Err(DataTableXmlError::Invalid(
                            "nested or misplaced xs:unique".into(),
                        ));
                    }
                    if empty {
                        return Err(DataTableXmlError::Invalid(
                            "xs:unique must contain a selector and fields".into(),
                        ));
                    }
                    let primary_key = attribute(&attributes, Some(MSDATA_NAMESPACE), b"PrimaryKey")
                        .map(parse_xml_bool)
                        .transpose()?
                        .unwrap_or(false);
                    if !empty {
                        unique = Some((stack.len() + 1, primary_key, None, Vec::new()));
                    }
                } else if local == b"element" {
                    if attribute(&attributes, None, b"ref").is_some()
                        || attribute(&attributes, None, b"substitutionGroup").is_some()
                        || attribute(&attributes, None, b"abstract")
                            .is_some_and(|value| parse_xml_bool(value).unwrap_or(true))
                    {
                        return Err(DataTableXmlError::UnsupportedSchema(
                            "XML Schema element references and abstractions are not supported"
                                .into(),
                        ));
                    }
                    if let Some(name) =
                        attribute(&attributes, Some(MSDATA_NAMESPACE), b"MainDataTable")
                        && table_name.replace(decode_name(name)?).is_some()
                    {
                        return Err(DataTableXmlError::Invalid(
                            "duplicate msdata:MainDataTable".into(),
                        ));
                    }
                    if let Some(value) =
                        attribute(&attributes, Some(MSDATA_NAMESPACE), b"CaseSensitive")
                    {
                        case_sensitive = Some(parse_xml_bool(value)?);
                    }
                    if let Some(value) =
                        attribute(&attributes, Some(MSDATA_NAMESPACE), b"IsDataSet")
                        && !parse_xml_bool(value)?
                    {
                        return Err(DataTableXmlError::Invalid(
                            "msdata:IsDataSet must be true".into(),
                        ));
                    }
                    if let Some(value) =
                        attribute(&attributes, Some(MSDATA_NAMESPACE), b"UseCurrentLocale")
                        && !parse_xml_bool(value)?
                    {
                        return Err(DataTableXmlError::UnsupportedSchema(
                            "msdata:UseCurrentLocale=false is not supported".into(),
                        ));
                    }
                    let schema_table = table_name.as_deref().is_some_and(|table| {
                        element_name
                            .is_some_and(|name| decode_name(name).is_ok_and(|name| name == table))
                            && is_child(b"choice")
                    });
                    if schema_table {
                        main_table_depth = Some(stack.len() + 1);
                    } else if is_child(b"choice") && element_name.is_some() {
                        return Err(DataTableXmlError::UnsupportedSchema(
                            "multiple DataSet tables are not supported".into(),
                        ));
                    } else if main_table_depth.is_some()
                        && is_child(b"sequence")
                        && element_name.is_some()
                    {
                        let name = decode_name(element_name.unwrap())?;
                        let kind_name = attribute(&attributes, None, b"type").ok_or_else(|| {
                            DataTableXmlError::UnsupportedSchema(format!(
                                "column {name:?} has no type"
                            ))
                        })?;
                        let kind = resolve_data_kind(&reader, kind_name)?;
                        if columns.len() >= MAX_DATA_TABLE_COLUMNS {
                            return Err(DataTableXmlError::UnsupportedSchema(
                                "DataTable schema exceeds its column budget".into(),
                            ));
                        }
                        let mode =
                            match attribute(&attributes, Some(MSDATA_NAMESPACE), b"DateTimeMode") {
                                Some(value) => parse_date_time_mode(value)?,
                                None => DateTimeMode::UnspecifiedLocal,
                            };
                        if kind != DataKind::DateTime && mode != DateTimeMode::UnspecifiedLocal {
                            return Err(DataTableXmlError::Invalid(
                                "msdata:DateTimeMode is only valid on xs:dateTime columns".into(),
                            ));
                        }
                        let nullable = match attribute(&attributes, None, b"minOccurs") {
                            None | Some("1") => false,
                            Some("0") => true,
                            Some(_) => {
                                return Err(DataTableXmlError::UnsupportedSchema(
                                    "unsupported column minOccurs".into(),
                                ));
                            }
                        };
                        if !matches!(attribute(&attributes, None, b"maxOccurs"), None | Some("1")) {
                            return Err(DataTableXmlError::UnsupportedSchema(
                                "repeating DataTable columns are not supported".into(),
                            ));
                        }
                        let nillable = attribute(&attributes, None, b"nillable")
                            .map(|value| parse_xml_bool(value.trim()))
                            .transpose()?
                            .unwrap_or(false);
                        let nullable = nullable || nillable;
                        if attribute(&attributes, None, b"fixed").is_some() {
                            return Err(DataTableXmlError::UnsupportedSchema(
                                "fixed DataTable column values are not supported".into(),
                            ));
                        }
                        let default = attribute(&attributes, None, b"default")
                            .map(|value| parse_value(kind, value, mode, zone))
                            .transpose()?;
                        columns.push(DataColumn {
                            name: name.into(),
                            kind,
                            nullable,
                            default,
                            date_time_mode: mode,
                        });
                    }
                } else if local == b"selector" {
                    if let Some(unique) = unique.as_mut() {
                        let xpath = attribute(&attributes, None, b"xpath").ok_or_else(|| {
                            DataTableXmlError::Invalid("xs:selector has no xpath".into())
                        })?;
                        let table = table_name.as_deref().ok_or_else(|| {
                            DataTableXmlError::UnsupportedSchema("missing MainDataTable".into())
                        })?;
                        if !xpath
                            .strip_prefix(".//")
                            .is_some_and(|name| decode_name(name).is_ok_and(|name| name == table))
                            || unique.2.replace(xpath.into()).is_some()
                        {
                            return Err(DataTableXmlError::UnsupportedSchema(
                                "unsupported xs:selector xpath".into(),
                            ));
                        }
                    } else {
                        return Err(DataTableXmlError::Invalid(
                            "xs:selector is outside xs:unique".into(),
                        ));
                    }
                } else if local == b"field" {
                    if let Some(unique) = unique.as_mut() {
                        let xpath = attribute(&attributes, None, b"xpath").ok_or_else(|| {
                            DataTableXmlError::Invalid("xs:field has no xpath".into())
                        })?;
                        let field = xpath.strip_prefix("./").unwrap_or(xpath);
                        if field.contains('/') || field.is_empty() {
                            return Err(DataTableXmlError::UnsupportedSchema(
                                "unsupported xs:field xpath".into(),
                            ));
                        }
                        constraint_fields = constraint_fields
                            .checked_add(1)
                            .filter(|&count| count <= MAX_DATA_TABLE_CONSTRAINT_FIELDS)
                            .ok_or_else(|| {
                                DataTableXmlError::UnsupportedSchema(
                                    "DataTable schema exceeds its constraint budget".into(),
                                )
                            })?;
                        unique.3.push(decode_name(field)?);
                    } else {
                        return Err(DataTableXmlError::Invalid(
                            "xs:field is outside xs:unique".into(),
                        ));
                    }
                } else if !matches!(
                    local.as_slice(),
                    b"schema"
                        | b"complexType"
                        | b"choice"
                        | b"sequence"
                        | b"annotation"
                        | b"documentation"
                ) {
                    return Err(DataTableXmlError::UnsupportedSchema(format!(
                        "unsupported XML Schema element {}",
                        String::from_utf8_lossy(&local)
                    )));
                }
                if !empty {
                    stack.push(local);
                }
            }
            Event::End(end) => {
                if namespace != ResolveResult::Bound(quick_xml::name::Namespace(XSD_NAMESPACE)) {
                    return Err(DataTableXmlError::Invalid(
                        "schema elements must use the XML Schema namespace".into(),
                    ));
                }
                let local = end.local_name().as_ref().to_vec();
                if local == b"unique"
                    && let Some((_, primary_key, selector, fields)) = unique.take()
                {
                    if selector.is_none() || fields.is_empty() {
                        return Err(DataTableXmlError::Invalid(
                            "xs:unique requires a selector and fields".into(),
                        ));
                    }
                    let indices = fields
                        .iter()
                        .map(|field| {
                            columns
                                .iter()
                                .position(|column| column.name.as_str() == Some(field))
                                .ok_or_else(|| {
                                    DataTableXmlError::Invalid(format!(
                                        "xs:unique references unknown column {field:?}"
                                    ))
                                })
                        })
                        .collect::<Result<Vec<_>, _>>()?;
                    if indices
                        .iter()
                        .enumerate()
                        .any(|(index, column)| indices[..index].contains(column))
                    {
                        return Err(DataTableXmlError::Invalid(
                            "xs:unique repeats a field".into(),
                        ));
                    }
                    if primary_key {
                        if indices != [0] {
                            return Err(DataTableXmlError::UnsupportedSchema(
                                "only the id field can be the DataTable primary key".into(),
                            ));
                        }
                        constraints[0].primary_key = true;
                    } else if indices != [0] {
                        if constraints.len() >= MAX_DATA_TABLE_CONSTRAINTS {
                            return Err(DataTableXmlError::Invalid(
                                "DataTable schema exceeds its constraint budget".into(),
                            ));
                        }
                        constraints.push(UniqueConstraint {
                            columns: indices,
                            primary_key: false,
                        });
                    }
                }
                if local == b"element" && main_table_depth == Some(stack.len()) {
                    main_table_depth = None;
                }
                if stack.pop().as_deref() != Some(local.as_slice()) {
                    return Err(DataTableXmlError::Invalid(
                        "invalid schema element nesting".into(),
                    ));
                }
            }
            Event::DocType(_) => return Err(DataTableXmlError::UnsupportedDocumentType),
            Event::GeneralRef(reference) => {
                if reference
                    .resolve_char_ref()
                    .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?
                    .is_none()
                    && !(stack
                        .last()
                        .is_some_and(|element| element == b"documentation")
                        && matches!(
                            reference.as_ref(),
                            b"amp" | b"lt" | b"gt" | b"quot" | b"apos"
                        ))
                {
                    return Err(DataTableXmlError::UnsupportedDocumentType);
                }
            }
            Event::CData(_)
                if stack
                    .last()
                    .is_some_and(|element| element == b"documentation") => {}
            Event::CData(_) => {
                return Err(DataTableXmlError::Invalid(
                    "CDATA is not allowed in a schema".into(),
                ));
            }
            Event::Eof => break,
            Event::Text(text) => {
                let value = text
                    .decode()
                    .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?;
                if stack
                    .last()
                    .is_none_or(|element| element != b"documentation")
                    && !is_xml_whitespace(value.as_ref())
                {
                    return Err(DataTableXmlError::Invalid(
                        "text is not allowed in a schema".into(),
                    ));
                }
            }
            Event::Comment(_) | Event::Decl(_) | Event::PI(_) => {}
        }
    }
    if roots != 1 || !stack.is_empty() {
        return Err(DataTableXmlError::Invalid(
            "schema must contain exactly one complete root".into(),
        ));
    }
    let table_name = table_name
        .ok_or_else(|| DataTableXmlError::UnsupportedSchema("missing MainDataTable".into()))?;
    for constraint in &constraints {
        if constraint
            .columns
            .iter()
            .any(|&column| column >= columns.len())
        {
            return Err(DataTableXmlError::UnsupportedSchema(
                "xs:unique references an unknown column".into(),
            ));
        }
    }
    Ok((
        table_name,
        case_sensitive.unwrap_or(false),
        columns,
        constraints,
    ))
}

fn parse_data(
    table_name: &str,
    columns: &[DataColumn],
    constraints: &[UniqueConstraint],
    data: &str,
    timezone: &jiff::tz::TimeZone,
    timezone_name: &str,
    xml_bytes: usize,
) -> Result<Vec<DataRow>, DataTableXmlError> {
    let index_budget = column_index_map_budget_bytes(columns).ok_or_else(|| {
        DataTableXmlError::Invalid("DataTable XML exceeds its allocation budget".into())
    })?;
    let xml_bytes = xml_bytes
        .checked_add(index_budget)
        .filter(|&bytes| bytes <= MAX_DATA_TABLE_BYTES)
        .ok_or_else(|| {
            DataTableXmlError::Invalid("DataTable XML exceeds its allocation budget".into())
        })?;
    let mut budget = ImportBudget::new(xml_bytes, timezone_name, columns, constraints)?;
    let mut column_indices = HashMap::with_capacity(columns.len());
    for (index, column) in columns.iter().enumerate() {
        if column_indices.insert(column.name.clone(), index).is_some() {
            return Err(DataTableXmlError::Invalid(
                "DataTable column names are not distinct".into(),
            ));
        }
    }
    let mut reader = NsReader::from_str(data);
    reader.config_mut().check_end_names = true;
    reader.config_mut().trim_text(false);
    let mut depth = 0_usize;
    let mut roots = 0_usize;
    let mut row = None::<DataRow>;
    let mut row_bytes = None::<usize>;
    let mut cell = None::<(usize, String, bool)>;
    let mut row_seen = HashSet::new();
    let mut rows = Vec::new();
    let mut ids = HashSet::new();
    let mut saw_event = false;
    loop {
        let (namespace, event) = reader
            .read_resolved_event()
            .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?;
        if matches!(&event, Event::Decl(_)) {
            if saw_event {
                return Err(DataTableXmlError::Invalid(
                    "XML declaration is not at the document start".into(),
                ));
            }
            saw_event = true;
        } else if !matches!(&event, Event::Eof) {
            saw_event = true;
        }
        match event {
            Event::Start(start) => {
                if namespace != ResolveResult::Unbound {
                    return Err(DataTableXmlError::Invalid(
                        "namespaced DataTable data is not supported".into(),
                    ));
                }
                depth += 1;
                let nil = validate_data_attributes(&reader, &start, depth == 3)?;
                let qname = start.name();
                let name = qname.as_ref();
                match depth {
                    1 => {
                        roots += 1;
                        if name != b"DocumentElement" {
                            return Err(DataTableXmlError::Invalid(
                                "data root must be DocumentElement".into(),
                            ));
                        }
                    }
                    2 if decode_data_name(name) == table_name => {
                        ensure_row_budget(rows.len(), columns.len())?;
                        budget.ensure_default_row(rows.len())?;
                        let current = DataRow {
                            values: columns
                                .iter()
                                .map(|column| {
                                    if column.nullable {
                                        None
                                    } else {
                                        column.default.clone().map(DataValue::into_row_value)
                                    }
                                })
                                .collect(),
                        };
                        row_bytes =
                            Some(row_allocation_bytes(&current).ok_or_else(import_budget_error)?);
                        row = Some(current);
                        row_seen.clear();
                    }
                    3 if row.is_some() => {
                        let name = decode_data_name(name);
                        let lookup = name.clone().into();
                        let Some(&index) = column_indices.get(&lookup) else {
                            return Err(DataTableXmlError::Invalid(format!(
                                "unknown DataTable column {name}"
                            )));
                        };
                        if !row_seen.insert(index) {
                            return Err(DataTableXmlError::Invalid(format!(
                                "duplicate DataTable column {name}"
                            )));
                        }
                        cell = Some((index, String::new(), nil));
                    }
                    _ => {
                        return Err(DataTableXmlError::Invalid(
                            "unexpected nested DataTable XML element".into(),
                        ));
                    }
                }
            }
            Event::Empty(start) => {
                if namespace != ResolveResult::Unbound {
                    return Err(DataTableXmlError::Invalid(
                        "namespaced DataTable data is not supported".into(),
                    ));
                }
                let event_depth = depth + 1;
                let nil = validate_data_attributes(&reader, &start, event_depth == 3)?;
                let qname = start.name();
                let name = qname.as_ref();
                if event_depth == 1 && name == b"DocumentElement" {
                    roots += 1;
                } else if event_depth == 2 && decode_data_name(name) == table_name {
                    ensure_row_budget(rows.len(), columns.len())?;
                    budget.ensure_default_row(rows.len())?;
                    let row = DataRow {
                        values: columns
                            .iter()
                            .map(|column| {
                                if column.nullable {
                                    None
                                } else {
                                    column.default.clone().map(DataValue::into_row_value)
                                }
                            })
                            .collect(),
                    };
                    let row_bytes = row_allocation_bytes(&row).ok_or_else(import_budget_error)?;
                    finish_row(columns, &mut ids, &mut rows, &mut budget, row, row_bytes)?;
                } else if event_depth == 3
                    && let Some(row) = row.as_mut()
                {
                    let name = decode_data_name(name);
                    let lookup = name.clone().into();
                    let Some(&index) = column_indices.get(&lookup) else {
                        return Err(DataTableXmlError::Invalid(format!(
                            "unknown DataTable column {name}"
                        )));
                    };
                    if !row_seen.insert(index) {
                        return Err(DataTableXmlError::Invalid(format!(
                            "duplicate DataTable column {name}"
                        )));
                    }
                    let value = if nil {
                        None
                    } else {
                        Some(parse_value(
                            columns[index].kind,
                            "",
                            columns[index].date_time_mode,
                            timezone,
                        )?)
                    };
                    replace_row_value(row, &mut row_bytes, index, value)?;
                } else {
                    return Err(DataTableXmlError::Invalid(
                        "unexpected empty DataTable XML element".into(),
                    ));
                }
            }
            Event::Text(text) => {
                let value = text
                    .xml_content(XmlVersion::Implicit1_0)
                    .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?;
                if let Some((_, output, nil)) = cell.as_mut() {
                    if *nil {
                        if !value.trim().is_empty() {
                            return Err(DataTableXmlError::Invalid(
                                "xsi:nil cell contains text".into(),
                            ));
                        }
                    } else {
                        let scratch_bytes = output
                            .len()
                            .checked_add(value.len())
                            .and_then(|bytes| bytes.checked_mul(2))
                            .ok_or_else(|| {
                                DataTableXmlError::Invalid(
                                    "DataTable XML exceeds its allocation budget".into(),
                                )
                            })?;
                        budget.ensure_active_row(rows.len(), row_bytes, scratch_bytes)?;
                        output.push_str(&value);
                    }
                } else if !value.trim().is_empty() {
                    return Err(DataTableXmlError::Invalid(
                        "text is not allowed outside a DataTable cell".into(),
                    ));
                }
            }
            Event::CData(data) => {
                let value = data
                    .decode()
                    .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?;
                if let Some((_, output, nil)) = cell.as_mut() {
                    if *nil {
                        if !value.is_empty() {
                            return Err(DataTableXmlError::Invalid(
                                "xsi:nil cell contains CDATA".into(),
                            ));
                        }
                        continue;
                    }
                    let scratch_bytes = output
                        .len()
                        .checked_add(value.len())
                        .and_then(|bytes| bytes.checked_mul(2))
                        .ok_or_else(|| {
                            DataTableXmlError::Invalid(
                                "DataTable XML exceeds its allocation budget".into(),
                            )
                        })?;
                    budget.ensure_active_row(rows.len(), row_bytes, scratch_bytes)?;
                    output.push_str(&value);
                } else {
                    return Err(DataTableXmlError::Invalid(
                        "CDATA is not allowed outside a DataTable cell".into(),
                    ));
                }
            }
            Event::GeneralRef(reference) => {
                let value = resolve_reference(&reference)?;
                if let Some((_, output, nil)) = cell.as_mut() {
                    if *nil {
                        return Err(DataTableXmlError::Invalid(
                            "xsi:nil cell contains an entity reference".into(),
                        ));
                    }
                    let scratch_bytes = output
                        .len()
                        .checked_add(value.len_utf8())
                        .and_then(|bytes| bytes.checked_mul(2))
                        .ok_or_else(|| {
                            DataTableXmlError::Invalid(
                                "DataTable XML exceeds its allocation budget".into(),
                            )
                        })?;
                    budget.ensure_active_row(rows.len(), row_bytes, scratch_bytes)?;
                    output.push(value);
                } else {
                    return Err(DataTableXmlError::Invalid(
                        "entity is not allowed outside a DataTable cell".into(),
                    ));
                }
            }
            Event::End(end) => {
                if namespace != ResolveResult::Unbound || end.name().as_ref().contains(&b':') {
                    return Err(DataTableXmlError::Invalid(
                        "namespaced DataTable data is not supported".into(),
                    ));
                }
                if depth == 3
                    && let Some((index, value, nil)) = cell.take()
                    && let Some(row) = row.as_mut()
                {
                    budget.ensure_active_row(
                        rows.len(),
                        row_bytes,
                        value.len().checked_mul(2).ok_or_else(|| {
                            DataTableXmlError::Invalid(
                                "DataTable XML exceeds its allocation budget".into(),
                            )
                        })?,
                    )?;
                    let value = if nil {
                        None
                    } else {
                        Some(parse_value(
                            columns[index].kind,
                            &value,
                            columns[index].date_time_mode,
                            timezone,
                        )?)
                    };
                    replace_row_value(row, &mut row_bytes, index, value)?;
                    budget.ensure_active_row(rows.len(), row_bytes, 0)?;
                }
                if depth == 2
                    && let Some(row) = row.take()
                {
                    finish_row(
                        columns,
                        &mut ids,
                        &mut rows,
                        &mut budget,
                        row,
                        row_bytes.take().ok_or_else(import_budget_error)?,
                    )?;
                    row_seen.clear();
                }
                depth = depth.saturating_sub(1);
            }
            Event::DocType(_) => return Err(DataTableXmlError::UnsupportedDocumentType),
            Event::Decl(_) => {}
            Event::Eof => break,
            _ => {}
        }
    }
    if depth != 0 || roots != 1 || row.is_some() || cell.is_some() {
        return Err(DataTableXmlError::Invalid(
            "incomplete DataTable data XML".into(),
        ));
    }
    Ok(rows)
}

fn finish_row(
    columns: &[DataColumn],
    ids: &mut HashSet<i64>,
    rows: &mut Vec<DataRow>,
    budget: &mut ImportBudget<'_>,
    row: DataRow,
    row_bytes: usize,
) -> Result<(), DataTableXmlError> {
    ensure_row_budget(rows.len(), columns.len())?;
    budget.ensure_active_row(rows.len(), Some(row_bytes), 0)?;
    if columns
        .iter()
        .zip(&row.values)
        .any(|(column, value)| !column.nullable && value.is_none())
    {
        return Err(DataTableXmlError::Invalid(
            "row omits a non-null DataTable column".into(),
        ));
    }
    let Some(DataValue::Int(id)) = row.values.first().and_then(Option::as_ref) else {
        return Err(DataTableXmlError::Invalid(
            "row has no integer DataTable id".into(),
        ));
    };
    if !ids.insert(*id) {
        return Err(DataTableXmlError::Invalid(
            "duplicate DataTable row id".into(),
        ));
    }
    budget.append_row(rows.len(), row_bytes)?;
    rows.push(row);
    Ok(())
}

struct ImportBudget<'a> {
    xml_bytes: usize,
    table_bytes: usize,
    columns: &'a [DataColumn],
}

impl<'a> ImportBudget<'a> {
    fn new(
        xml_bytes: usize,
        timezone: &str,
        columns: &'a [DataColumn],
        constraints: &[UniqueConstraint],
    ) -> Result<Self, DataTableXmlError> {
        let table_bytes =
            DataTable::projected_allocation_bytes(timezone, columns, constraints, &[], None, 0)
                .ok_or_else(import_budget_error)?;
        let budget = Self {
            xml_bytes,
            table_bytes,
            columns,
        };
        budget.ensure_active_row(0, None, 0)?;
        Ok(budget)
    }

    fn ensure_default_row(&self, row_count: usize) -> Result<(), DataTableXmlError> {
        self.check(DataTable::projected_default_row_allocation_bytes_from_base(
            self.table_bytes,
            row_count,
            self.columns,
        ))?;
        Ok(())
    }

    fn ensure_active_row(
        &self,
        row_count: usize,
        row_bytes: Option<usize>,
        scratch_bytes: usize,
    ) -> Result<(), DataTableXmlError> {
        self.check(
            DataTable::projected_allocation_bytes_with_row_bytes_from_base(
                self.table_bytes,
                row_count,
                row_bytes,
                scratch_bytes,
            ),
        )?;
        Ok(())
    }

    fn append_row(&mut self, row_count: usize, row_bytes: usize) -> Result<(), DataTableXmlError> {
        self.table_bytes = self.check(
            DataTable::projected_allocation_bytes_with_row_bytes_from_base(
                self.table_bytes,
                row_count,
                Some(row_bytes),
                0,
            ),
        )?;
        Ok(())
    }

    fn check(&self, projected: Option<usize>) -> Result<usize, DataTableXmlError> {
        let projected = projected.ok_or_else(import_budget_error)?;
        if self
            .xml_bytes
            .checked_add(projected)
            .is_none_or(|bytes| bytes > MAX_DATA_TABLE_BYTES)
        {
            return Err(import_budget_error());
        }
        Ok(projected)
    }
}

fn replace_row_value(
    row: &mut DataRow,
    row_bytes: &mut Option<usize>,
    index: usize,
    value: Option<DataValue>,
) -> Result<(), DataTableXmlError> {
    let value = value.map(DataValue::into_row_value);
    let old_bytes =
        data_value_allocation_bytes(row.values[index].as_ref()).ok_or_else(import_budget_error)?;
    let new_bytes = data_value_allocation_bytes(value.as_ref()).ok_or_else(import_budget_error)?;
    *row_bytes = Some(
        row_bytes
            .ok_or_else(import_budget_error)?
            .checked_sub(old_bytes)
            .and_then(|bytes| bytes.checked_add(new_bytes))
            .ok_or_else(import_budget_error)?,
    );
    row.values[index] = value;
    Ok(())
}

fn import_budget_error() -> DataTableXmlError {
    DataTableXmlError::Invalid("DataTable XML exceeds its allocation budget".into())
}

fn ensure_row_budget(rows: usize, columns: usize) -> Result<(), DataTableXmlError> {
    if rows >= MAX_DATA_TABLE_ROWS
        || rows
            .checked_add(1)
            .and_then(|rows| rows.checked_mul(columns))
            .is_none_or(|cells| cells > MAX_DATA_TABLE_CELLS)
    {
        return Err(DataTableXmlError::Invalid(
            "DataTable XML exceeds its row or cell budget".into(),
        ));
    }
    Ok(())
}

fn column_index_map_budget_bytes(columns: &[DataColumn]) -> Option<usize> {
    const HASH_TABLE_OVERHEAD: usize = 64;
    let slots = columns
        .len()
        .checked_mul(2)?
        .checked_next_power_of_two()?
        .max(8);
    let mut bytes = size_of::<HashMap<brera_core::EraString, usize>>()
        .checked_add(HASH_TABLE_OVERHEAD)?
        .checked_add(slots.checked_mul(size_of::<(brera_core::EraString, usize)>() + 1)?)?;
    for column in columns {
        bytes = bytes.checked_add(era_string_allocation_bytes(&column.name)?)?;
    }
    Some(bytes)
}

fn decode_data_name(name: &[u8]) -> String {
    let encoded = String::from_utf8_lossy(name);
    match decode_name(&encoded) {
        Ok(decoded) => decoded,
        Err(_) => encoded.into_owned(),
    }
}

fn validate_data_attributes(
    reader: &NsReader<&[u8]>,
    start: &quick_xml::events::BytesStart<'_>,
    allow_nil: bool,
) -> Result<bool, DataTableXmlError> {
    let mut nil = None;
    for attribute in start.attributes() {
        let attribute = attribute.map_err(|error| DataTableXmlError::Invalid(error.to_string()))?;
        let name = attribute.key.as_ref();
        if name.starts_with(b"xmlns:") {
            continue;
        }
        if name == b"xmlns"
            && attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?
                .is_empty()
        {
            continue;
        }
        let (namespace, local) = reader.resolver().resolve_attribute(attribute.key);
        if namespace == ResolveResult::Bound(quick_xml::name::Namespace(XSI_NAMESPACE))
            && local.as_ref() == b"nil"
            && allow_nil
        {
            if nil.is_some() {
                return Err(DataTableXmlError::Invalid(
                    "duplicate xsi:nil attribute".into(),
                ));
            }
            nil = Some(parse_xml_bool(
                attribute
                    .normalized_value(XmlVersion::Implicit1_0)
                    .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?
                    .trim(),
            )?);
            continue;
        }
        return Err(DataTableXmlError::Invalid(
            "DataTable data element attributes are not supported".into(),
        ));
    }
    Ok(nil.unwrap_or(false))
}

#[derive(Debug)]
struct SchemaAttribute {
    namespace: Option<Vec<u8>>,
    name: Vec<u8>,
    value: String,
}

fn schema_attributes(
    reader: &NsReader<&[u8]>,
    start: &quick_xml::events::BytesStart<'_>,
) -> Result<Vec<SchemaAttribute>, DataTableXmlError> {
    start
        .attributes()
        .map(|attribute| {
            let attribute =
                attribute.map_err(|error| DataTableXmlError::Invalid(error.to_string()))?;
            let value = attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?;
            let key = attribute.key.as_ref();
            if key == b"xmlns" || key.starts_with(b"xmlns:") {
                return Ok(None);
            }
            let (namespace, name) = reader.resolver().resolve_attribute(attribute.key);
            let namespace = match namespace {
                ResolveResult::Unbound => None,
                ResolveResult::Bound(namespace) => Some(namespace.as_ref().to_vec()),
                ResolveResult::Unknown(prefix) => {
                    return Err(DataTableXmlError::Invalid(format!(
                        "unbound attribute prefix {}",
                        String::from_utf8_lossy(prefix.as_ref())
                    )));
                }
            };
            Ok(Some(SchemaAttribute {
                namespace,
                name: name.as_ref().to_vec(),
                value: value.into_owned(),
            }))
        })
        .collect::<Result<Vec<_>, _>>()
        .map(|attributes| attributes.into_iter().flatten().collect())
}

fn attribute<'a>(
    attributes: &'a [SchemaAttribute],
    namespace: Option<&[u8]>,
    name: &[u8],
) -> Option<&'a str> {
    attributes
        .iter()
        .find(|attribute| attribute.namespace.as_deref() == namespace && attribute.name == name)
        .map(|attribute| attribute.value.as_str())
}

fn validate_schema_attributes(
    element: &[u8],
    attributes: &[SchemaAttribute],
) -> Result<(), DataTableXmlError> {
    for attribute in attributes {
        let allowed = match attribute.namespace.as_deref() {
            None => match element {
                b"schema" => matches!(
                    attribute.name.as_slice(),
                    b"id" | b"targetNamespace" | b"elementFormDefault" | b"attributeFormDefault"
                ),
                b"element" => matches!(
                    attribute.name.as_slice(),
                    b"name"
                        | b"type"
                        | b"minOccurs"
                        | b"maxOccurs"
                        | b"default"
                        | b"fixed"
                        | b"nillable"
                        | b"ref"
                        | b"abstract"
                        | b"substitutionGroup"
                ),
                b"choice" | b"sequence" => {
                    matches!(attribute.name.as_slice(), b"minOccurs" | b"maxOccurs")
                }
                b"complexType" => attribute.name == b"mixed",
                b"unique" => attribute.name == b"name",
                b"selector" | b"field" => attribute.name == b"xpath",
                b"annotation" | b"documentation" => {
                    attribute.name == b"source" || attribute.name == b"lang"
                }
                _ => false,
            },
            Some(MSDATA_NAMESPACE) => matches!(
                attribute.name.as_slice(),
                b"IsDataSet"
                    | b"MainDataTable"
                    | b"CaseSensitive"
                    | b"UseCurrentLocale"
                    | b"PrimaryKey"
                    | b"DateTimeMode"
            ),
            Some(b"http://www.w3.org/XML/1998/namespace") if element == b"documentation" => {
                attribute.name == b"lang"
            }
            Some(_) => false,
        };
        if !allowed {
            return Err(DataTableXmlError::UnsupportedSchema(format!(
                "unsupported attribute {} on XML Schema element {}",
                String::from_utf8_lossy(&attribute.name),
                String::from_utf8_lossy(element)
            )));
        }
    }
    Ok(())
}

fn resolve_data_kind(reader: &NsReader<&[u8]>, value: &str) -> Result<DataKind, DataTableXmlError> {
    let value = value.trim();
    if value.is_empty() || value.bytes().any(|byte| byte.is_ascii_whitespace()) {
        return Err(DataTableXmlError::Invalid(format!(
            "invalid XML Schema type QName {value:?}"
        )));
    }
    let (namespace, local) = reader.resolver().resolve_element(QName(value.as_bytes()));
    match namespace {
        ResolveResult::Unknown(_) => {
            return Err(DataTableXmlError::Invalid(format!(
                "unbound XML Schema type {value:?}"
            )));
        }
        ResolveResult::Bound(namespace) if namespace.as_ref() == XSD_NAMESPACE => {}
        _ => {
            return Err(DataTableXmlError::UnsupportedSchema(format!(
                "custom XML Schema type {value:?}"
            )));
        }
    }
    if let Some(kind) = data_kind(local.as_ref()) {
        return Ok(kind);
    }
    let message = format!("unsupported XML Schema type {value:?}");
    Err(
        if matches!(
            local.as_ref(),
            b"anyType"
                | b"anySimpleType"
                | b"anyURI"
                | b"base64Binary"
                | b"date"
                | b"duration"
                | b"ENTITY"
                | b"ENTITIES"
                | b"gDay"
                | b"gMonth"
                | b"gMonthDay"
                | b"gYear"
                | b"gYearMonth"
                | b"hexBinary"
                | b"ID"
                | b"IDREF"
                | b"IDREFS"
                | b"integer"
                | b"language"
                | b"Name"
                | b"NCName"
                | b"negativeInteger"
                | b"NMTOKEN"
                | b"NMTOKENS"
                | b"nonNegativeInteger"
                | b"nonPositiveInteger"
                | b"normalizedString"
                | b"NOTATION"
                | b"positiveInteger"
                | b"QName"
                | b"time"
                | b"token"
                | b"unsignedByte"
                | b"unsignedInt"
                | b"unsignedLong"
                | b"unsignedShort"
        ) {
            DataTableXmlError::UnsupportedSchema(message)
        } else {
            DataTableXmlError::Invalid(message)
        },
    )
}

fn data_kind(local: &[u8]) -> Option<DataKind> {
    Some(match local {
        b"byte" => DataKind::Int8,
        b"short" => DataKind::Int16,
        b"int" => DataKind::Int32,
        b"long" => DataKind::Int64,
        b"string" => DataKind::String,
        b"boolean" => DataKind::Boolean,
        b"float" => DataKind::Single,
        b"double" => DataKind::Double,
        b"decimal" => DataKind::Decimal,
        b"dateTime" => DataKind::DateTime,
        _ => return None,
    })
}

fn parse_value(
    kind: DataKind,
    value: &str,
    date_time_mode: DateTimeMode,
    timezone: &jiff::tz::TimeZone,
) -> Result<DataValue, DataTableXmlError> {
    if kind == DataKind::String {
        return Ok(DataValue::String(value.to_owned().into()));
    }
    let value = if kind == DataKind::DateTime {
        value.trim()
    } else {
        let value = value.trim_matches([' ', '\t', '\n', '\r']);
        if value.trim() != value {
            return Err(DataTableXmlError::Invalid(
                "invalid whitespace in DataTable value".into(),
            ));
        }
        value
    };
    let parsed = match kind {
        DataKind::Int8 | DataKind::Int16 | DataKind::Int32 | DataKind::Int64 => {
            let value = value.parse::<i64>().map_err(|_| {
                DataTableXmlError::Invalid(format!("invalid integer DataTable value {value:?}"))
            })?;
            let in_range = match kind {
                DataKind::Int8 => (i64::from(i8::MIN)..=i64::from(i8::MAX)).contains(&value),
                DataKind::Int16 => (i64::from(i16::MIN)..=i64::from(i16::MAX)).contains(&value),
                DataKind::Int32 => (i64::from(i32::MIN)..=i64::from(i32::MAX)).contains(&value),
                DataKind::Int64 => true,
                _ => unreachable!(),
            };
            if !in_range {
                return Err(DataTableXmlError::Invalid(format!(
                    "integer DataTable value {value} is outside the {kind:?} range"
                )));
            }
            DataValue::Int(value)
        }
        DataKind::Boolean => match value {
            "true" | "1" => DataValue::Boolean(true),
            "false" | "0" => DataValue::Boolean(false),
            _ => {
                return Err(DataTableXmlError::Invalid(format!(
                    "invalid boolean DataTable value {value:?}"
                )));
            }
        },
        DataKind::Single => DataValue::Single(crate::data_table::Float32Value::new(
            parse_xml_float(value, f32::INFINITY, f32::NEG_INFINITY, f32::NAN)?,
        )),
        DataKind::Double => DataValue::Double(crate::data_table::Float64Value::new(
            parse_xml_float(value, f64::INFINITY, f64::NEG_INFINITY, f64::NAN)?,
        )),
        DataKind::Decimal => DataValue::Decimal(
            crate::data_table::DecimalValue::parse(value).ok_or_else(|| {
                DataTableXmlError::Invalid(format!("invalid decimal DataTable value {value:?}"))
            })?,
        ),
        DataKind::DateTime => DataValue::DateTime(
            crate::data_table::DateTimeValue::parse_xml_in_timezone(
                value,
                date_time_mode,
                timezone,
            )
            .ok_or_else(|| {
                DataTableXmlError::Invalid(format!("invalid dateTime DataTable value {value:?}"))
            })?,
        ),
        DataKind::String => unreachable!(),
    };
    kind.convert(&parsed)
        .map_err(|_| DataTableXmlError::Invalid("DataTable value type mismatch".into()))
}

fn data_value_string(value: &DataValue) -> String {
    match value {
        DataValue::Int(value) => value.to_string(),
        DataValue::String(value) => value.to_string_lossy(),
        DataValue::Boolean(value) => value.to_string(),
        DataValue::Single(value) => format_xml_single(value.get()),
        DataValue::Double(value) => format_xml_float(value.get()),
        DataValue::Decimal(value) => value.to_string(),
        DataValue::DateTime(value) => value.ticks().to_string(),
    }
}

fn data_value_string_for_column(
    value: &DataValue,
    column: &DataColumn,
    timezone: &jiff::tz::TimeZone,
) -> String {
    if let DataValue::DateTime(value) = value {
        value
            .to_xml_in_timezone(column.date_time_mode, timezone)
            .expect("validated DataTable DateTime values are XML-serializable")
    } else {
        data_value_string(value)
    }
}

fn parse_xml_float<T: std::str::FromStr>(
    value: &str,
    infinity: T,
    negative_infinity: T,
    nan: T,
) -> Result<T, DataTableXmlError> {
    let unsigned = value.strip_prefix(['+', '-']).unwrap_or(value);
    match value {
        "INF" => Ok(infinity),
        "-INF" => Ok(negative_infinity),
        _ if unsigned.eq_ignore_ascii_case("infinity") => Ok(if value.starts_with('-') {
            negative_infinity
        } else {
            infinity
        }),
        _ if unsigned.eq_ignore_ascii_case("nan") => Ok(nan),
        _ if value
            .bytes()
            .any(|byte| byte.is_ascii_alphabetic() && !matches!(byte, b'e' | b'E')) =>
        {
            Err(DataTableXmlError::Invalid(format!(
                "invalid floating-point DataTable value {value:?}"
            )))
        }
        _ => value.parse::<T>().map_err(|_| {
            DataTableXmlError::Invalid(format!("invalid floating-point DataTable value {value:?}"))
        }),
    }
}

fn format_xml_float(value: f64) -> String {
    if value == f64::INFINITY {
        "INF".into()
    } else if value == f64::NEG_INFINITY {
        "-INF".into()
    } else {
        crate::data_table::format_double(value)
    }
}

fn format_xml_single(value: f32) -> String {
    if value == f32::INFINITY {
        "INF".into()
    } else if value == f32::NEG_INFINITY {
        "-INF".into()
    } else {
        crate::data_table::format_single(value)
    }
}

fn data_kind_name(kind: DataKind) -> &'static str {
    match kind {
        DataKind::Int8 => "byte",
        DataKind::Int16 => "short",
        DataKind::Int32 => "int",
        DataKind::Int64 => "long",
        DataKind::String => "string",
        DataKind::Boolean => "boolean",
        DataKind::Single => "float",
        DataKind::Double => "double",
        DataKind::Decimal => "decimal",
        DataKind::DateTime => "dateTime",
    }
}

fn date_time_mode_name(mode: DateTimeMode) -> &'static str {
    match mode {
        DateTimeMode::Local => "Local",
        DateTimeMode::Unspecified => "Unspecified",
        DateTimeMode::UnspecifiedLocal => "UnspecifiedLocal",
        DateTimeMode::Utc => "Utc",
    }
}

fn parse_date_time_mode(value: &str) -> Result<DateTimeMode, DataTableXmlError> {
    match value {
        "Local" => Ok(DateTimeMode::Local),
        "Unspecified" => Ok(DateTimeMode::Unspecified),
        "UnspecifiedLocal" => Ok(DateTimeMode::UnspecifiedLocal),
        "Utc" | "UTC" => Ok(DateTimeMode::Utc),
        _ => Err(DataTableXmlError::Invalid(format!(
            "invalid msdata:DateTimeMode {value:?}"
        ))),
    }
}

fn parse_xml_bool(value: &str) -> Result<bool, DataTableXmlError> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" => Ok(true),
        "false" | "0" => Ok(false),
        _ => Err(DataTableXmlError::Invalid(format!(
            "invalid XML boolean {value:?}"
        ))),
    }
}

fn resolve_reference(
    reference: &quick_xml::events::BytesRef<'_>,
) -> Result<char, DataTableXmlError> {
    if let Some(value) = reference
        .resolve_char_ref()
        .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?
    {
        return Ok(value);
    }
    let name = reference
        .decode()
        .map_err(|error| DataTableXmlError::Invalid(error.to_string()))?;
    match name.as_ref() {
        "amp" => Ok('&'),
        "lt" => Ok('<'),
        "gt" => Ok('>'),
        "apos" => Ok('\''),
        "quot" => Ok('"'),
        _ => Err(DataTableXmlError::UnsupportedDocumentType),
    }
}

fn is_xml4_name_start(character: char) -> bool {
    matches!(character as u32,
    0x0041..=0x005A | 0x005F | 0x0061..=0x007A | 0x00C0..=0x00D6
                | 0x00D8..=0x00F6 | 0x00F8..=0x0131 | 0x0134..=0x013E | 0x0141..=0x0148
                | 0x014A..=0x017E | 0x0180..=0x01C3 | 0x01CD..=0x01F0 | 0x01F4..=0x01F5
                | 0x01FA..=0x0217 | 0x0250..=0x02A8 | 0x02BB..=0x02C1 | 0x0386
                | 0x0388..=0x038A | 0x038C | 0x038E..=0x03A1 | 0x03A3..=0x03CE
                | 0x03D0..=0x03D6 | 0x03DA | 0x03DC | 0x03DE
                | 0x03E0 | 0x03E2..=0x03F3 | 0x0401..=0x040C | 0x040E..=0x044F
                | 0x0451..=0x045C | 0x045E..=0x0481 | 0x0490..=0x04C4 | 0x04C7..=0x04C8
                | 0x04CB..=0x04CC | 0x04D0..=0x04EB | 0x04EE..=0x04F5 | 0x04F8..=0x04F9
                | 0x0531..=0x0556 | 0x0559 | 0x0561..=0x0586 | 0x05D0..=0x05EA
                | 0x05F0..=0x05F2 | 0x0621..=0x063A | 0x0641..=0x064A | 0x0671..=0x06B7
                | 0x06BA..=0x06BE | 0x06C0..=0x06CE | 0x06D0..=0x06D3 | 0x06D5
                | 0x06E5..=0x06E6 | 0x0905..=0x0939 | 0x093D | 0x0958..=0x0961
                | 0x0985..=0x098C | 0x098F..=0x0990 | 0x0993..=0x09A8 | 0x09AA..=0x09B0
                | 0x09B2 | 0x09B6..=0x09B9 | 0x09DC..=0x09DD | 0x09DF..=0x09E1
                | 0x09F0..=0x09F1 | 0x0A05..=0x0A0A | 0x0A0F..=0x0A10 | 0x0A13..=0x0A28
                | 0x0A2A..=0x0A30 | 0x0A32..=0x0A33 | 0x0A35..=0x0A36 | 0x0A38..=0x0A39
                | 0x0A59..=0x0A5C | 0x0A5E | 0x0A72..=0x0A74 | 0x0A85..=0x0A8B
                | 0x0A8D | 0x0A8F..=0x0A91 | 0x0A93..=0x0AA8 | 0x0AAA..=0x0AB0
                | 0x0AB2..=0x0AB3 | 0x0AB5..=0x0AB9 | 0x0ABD | 0x0AE0
                | 0x0B05..=0x0B0C | 0x0B0F..=0x0B10 | 0x0B13..=0x0B28 | 0x0B2A..=0x0B30
                | 0x0B32..=0x0B33 | 0x0B36..=0x0B39 | 0x0B3D | 0x0B5C..=0x0B5D
                | 0x0B5F..=0x0B61 | 0x0B85..=0x0B8A | 0x0B8E..=0x0B90 | 0x0B92..=0x0B95
                | 0x0B99..=0x0B9A | 0x0B9C | 0x0B9E..=0x0B9F | 0x0BA3..=0x0BA4
                | 0x0BA8..=0x0BAA | 0x0BAE..=0x0BB5 | 0x0BB7..=0x0BB9 | 0x0C05..=0x0C0C
                | 0x0C0E..=0x0C10 | 0x0C12..=0x0C28 | 0x0C2A..=0x0C33 | 0x0C35..=0x0C39
                | 0x0C60..=0x0C61 | 0x0C85..=0x0C8C | 0x0C8E..=0x0C90 | 0x0C92..=0x0CA8
                | 0x0CAA..=0x0CB3 | 0x0CB5..=0x0CB9 | 0x0CDE | 0x0CE0..=0x0CE1
                | 0x0D05..=0x0D0C | 0x0D0E..=0x0D10 | 0x0D12..=0x0D28 | 0x0D2A..=0x0D39
                | 0x0D60..=0x0D61 | 0x0E01..=0x0E2E | 0x0E30 | 0x0E32..=0x0E33
                | 0x0E40..=0x0E45 | 0x0E81..=0x0E82 | 0x0E84 | 0x0E87..=0x0E88
                | 0x0E8A | 0x0E8D | 0x0E94..=0x0E97 | 0x0E99..=0x0E9F
                | 0x0EA1..=0x0EA3 | 0x0EA5 | 0x0EA7 | 0x0EAA..=0x0EAB
                | 0x0EAD..=0x0EAE | 0x0EB0 | 0x0EB2..=0x0EB3 | 0x0EBD
                | 0x0EC0..=0x0EC4 | 0x0F40..=0x0F47 | 0x0F49..=0x0F69 | 0x10A0..=0x10C5
                | 0x10D0..=0x10F6 | 0x1100 | 0x1102..=0x1103 | 0x1105..=0x1107
                | 0x1109 | 0x110B..=0x110C | 0x110E..=0x1112 | 0x113C
                | 0x113E | 0x1140 | 0x114C | 0x114E
                | 0x1150 | 0x1154..=0x1155 | 0x1159 | 0x115F..=0x1161
                | 0x1163 | 0x1165 | 0x1167 | 0x1169
                | 0x116D..=0x116E | 0x1172..=0x1173 | 0x1175 | 0x119E
                | 0x11A8 | 0x11AB | 0x11AE..=0x11AF | 0x11B7..=0x11B8
                | 0x11BA | 0x11BC..=0x11C2 | 0x11EB | 0x11F0
                | 0x11F9 | 0x1E00..=0x1E9B | 0x1EA0..=0x1EF9 | 0x1F00..=0x1F15
                | 0x1F18..=0x1F1D | 0x1F20..=0x1F45 | 0x1F48..=0x1F4D | 0x1F50..=0x1F57
                | 0x1F59 | 0x1F5B | 0x1F5D | 0x1F5F..=0x1F7D
                | 0x1F80..=0x1FB4 | 0x1FB6..=0x1FBC | 0x1FBE | 0x1FC2..=0x1FC4
                | 0x1FC6..=0x1FCC | 0x1FD0..=0x1FD3 | 0x1FD6..=0x1FDB | 0x1FE0..=0x1FEC
                | 0x1FF2..=0x1FF4 | 0x1FF6..=0x1FFC | 0x2126 | 0x212A..=0x212B
                | 0x212E | 0x2180..=0x2182 | 0x3007 | 0x3021..=0x3029
                | 0x3041..=0x3094 | 0x30A1..=0x30FA | 0x3105..=0x312C | 0x4E00..=0x9FA5
                | 0xAC00..=0xD7A3
        )
}

fn is_xml4_name_extra(character: char) -> bool {
    matches!(character as u32,
    0x002D..=0x002E | 0x0030..=0x0039 | 0x00B7 | 0x02D0..=0x02D1
                | 0x0300..=0x0345 | 0x0360..=0x0361 | 0x0387 | 0x0483..=0x0486
                | 0x0591..=0x05A1 | 0x05A3..=0x05B9 | 0x05BB..=0x05BD | 0x05BF
                | 0x05C1..=0x05C2 | 0x05C4 | 0x0640 | 0x064B..=0x0652
                | 0x0660..=0x0669 | 0x0670 | 0x06D6..=0x06E4 | 0x06E7..=0x06E8
                | 0x06EA..=0x06ED | 0x06F0..=0x06F9 | 0x0901..=0x0903 | 0x093C
                | 0x093E..=0x094D | 0x0951..=0x0954 | 0x0962..=0x0963 | 0x0966..=0x096F
                | 0x0981..=0x0983 | 0x09BC | 0x09BE..=0x09C4 | 0x09C7..=0x09C8
                | 0x09CB..=0x09CD | 0x09D7 | 0x09E2..=0x09E3 | 0x09E6..=0x09EF
                | 0x0A02 | 0x0A3C | 0x0A3E..=0x0A42 | 0x0A47..=0x0A48
                | 0x0A4B..=0x0A4D | 0x0A66..=0x0A71 | 0x0A81..=0x0A83 | 0x0ABC
                | 0x0ABE..=0x0AC5 | 0x0AC7..=0x0AC9 | 0x0ACB..=0x0ACD | 0x0AE6..=0x0AEF
                | 0x0B01..=0x0B03 | 0x0B3C | 0x0B3E..=0x0B43 | 0x0B47..=0x0B48
                | 0x0B4B..=0x0B4D | 0x0B56..=0x0B57 | 0x0B66..=0x0B6F | 0x0B82..=0x0B83
                | 0x0BBE..=0x0BC2 | 0x0BC6..=0x0BC8 | 0x0BCA..=0x0BCD | 0x0BD7
                | 0x0BE7..=0x0BEF | 0x0C01..=0x0C03 | 0x0C3E..=0x0C44 | 0x0C46..=0x0C48
                | 0x0C4A..=0x0C4D | 0x0C55..=0x0C56 | 0x0C66..=0x0C6F | 0x0C82..=0x0C83
                | 0x0CBE..=0x0CC4 | 0x0CC6..=0x0CC8 | 0x0CCA..=0x0CCD | 0x0CD5..=0x0CD6
                | 0x0CE6..=0x0CEF | 0x0D02..=0x0D03 | 0x0D3E..=0x0D43 | 0x0D46..=0x0D48
                | 0x0D4A..=0x0D4D | 0x0D57 | 0x0D66..=0x0D6F | 0x0E31
                | 0x0E34..=0x0E3A | 0x0E46..=0x0E4E | 0x0E50..=0x0E59 | 0x0EB1
                | 0x0EB4..=0x0EB9 | 0x0EBB..=0x0EBC | 0x0EC6 | 0x0EC8..=0x0ECD
                | 0x0ED0..=0x0ED9 | 0x0F18..=0x0F19 | 0x0F20..=0x0F29 | 0x0F35
                | 0x0F37 | 0x0F39 | 0x0F3E..=0x0F3F | 0x0F71..=0x0F84
                | 0x0F86..=0x0F8B | 0x0F90..=0x0F95 | 0x0F97 | 0x0F99..=0x0FAD
                | 0x0FB1..=0x0FB7 | 0x0FB9 | 0x20D0..=0x20DC | 0x20E1
                | 0x3005 | 0x302A..=0x302F | 0x3031..=0x3035 | 0x3099..=0x309A
                | 0x309D..=0x309E | 0x30FC..=0x30FE
        )
}

fn encode_name(value: &str) -> String {
    let mut output = String::with_capacity(value.len());
    let characters = value.chars().collect::<Vec<_>>();
    for (index, &character) in characters.iter().enumerate() {
        let escaped_sequence = character == '_'
            && matches!(characters.get(index + 1), Some('x' | 'X'))
            && [4, 8].into_iter().any(|digits| {
                characters
                    .get(index + 2..index + 2 + digits)
                    .is_some_and(|range| range.iter().all(|digit| digit.is_ascii_hexdigit()))
                    && characters.get(index + 2 + digits) == Some(&'_')
            });
        let valid = !escaped_sequence
            && (is_xml4_name_start(character) || (index > 0 && is_xml4_name_extra(character)));
        if valid {
            output.push(character);
        } else if u32::from(character) > 0xFFFF {
            let _ = write!(output, "_x{:08X}_", u32::from(character));
        } else {
            let _ = write!(output, "_x{:04X}_", u32::from(character));
        }
    }
    output
}

fn decode_name(value: &str) -> Result<String, DataTableXmlError> {
    let bytes = value.as_bytes();
    let mut units = Vec::with_capacity(value.len());
    let mut position = 0;
    while position < bytes.len() {
        if bytes.get(position) == Some(&b'_')
            && matches!(bytes.get(position + 1), Some(b'x' | b'X'))
        {
            let encoded = [4, 8].into_iter().find_map(|digits| {
                if bytes.get(position + 2 + digits) != Some(&b'_') {
                    return None;
                }
                let hex = std::str::from_utf8(&bytes[position + 2..position + 2 + digits]).ok()?;
                u32::from_str_radix(hex, 16)
                    .ok()
                    .map(|scalar| (digits, scalar))
            });
            if let Some((digits, scalar)) = encoded {
                if scalar <= 0xFFFF {
                    units.push(scalar as u16);
                    position += digits + 3;
                    continue;
                }
                if let Some(character) = char::from_u32(scalar) {
                    let mut buffer = [0; 2];
                    units.extend(character.encode_utf16(&mut buffer).iter().copied());
                    position += digits + 3;
                    continue;
                }
            }
        }
        let character = value[position..]
            .chars()
            .next()
            .ok_or_else(|| DataTableXmlError::Invalid("invalid UTF-8 DataTable XML name".into()))?;
        let mut buffer = [0; 2];
        units.extend(character.encode_utf16(&mut buffer).iter().copied());
        position += character.len_utf8();
    }
    char::decode_utf16(units)
        .collect::<Result<String, _>>()
        .map_err(|_| DataTableXmlError::Invalid("invalid surrogate in XML name".into()))
}

fn escape_text(output: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '\r' => output.push_str("&#xD;"),
            '\n' => output.push_str("&#xA;"),
            '\t' => output.push_str("&#x9;"),
            _ => output.push(character),
        }
    }
}

fn escape_attribute(output: &mut String, value: &str) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&apos;"),
            '\r' => output.push_str("&#xD;"),
            '\n' => output.push_str("&#xA;"),
            '\t' => output.push_str("&#x9;"),
            _ => output.push(character),
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::data_table::{
        DataKind, DataTable, DataValue, DateTimeKind, DateTimeMode, DateTimeValue, UniqueConstraint,
    };

    use super::{
        decode_name, encode_name, from_xml, from_xml_with_timezone, to_xml, to_xml_with_limit,
    };

    fn import(schema: &str, data: &str) -> Result<DataTable, super::DataTableXmlError> {
        from_xml_with_timezone("db", schema, data, "Etc/UTC")
    }

    #[test]
    fn dotnet_xml_names_cover_literal_and_supplementary_escapes() {
        assert_eq!(encode_name("m²"), "m_x00B2_");
        assert_eq!(encode_name("😀"), "_x0001F600_");
        assert_eq!(encode_name("_x0001F600_"), "_x005F_x0001F600_");
        assert_eq!(encode_name("_X0020_"), "_x005F_X0020_");
        assert_eq!(decode_name("_x0001F600_").unwrap(), "😀");
        assert_eq!(decode_name("_xD83D__xDE00_").unwrap(), "😀");
        assert_eq!(decode_name("_x005F_x0001F600_").unwrap(), "_x0001F600_");
        assert_eq!(decode_name("_X0020_").unwrap(), " ");

        let mut table = DataTable::new();
        table.add_column("m²".into(), DataKind::String, true);
        table.add_column("😀".into(), DataKind::String, true);
        table.add_column("_x0001F600_".into(), DataKind::String, true);
        table
            .add_row(&[
                ("m²".into(), DataValue::String("ten".into())),
                ("😀".into(), DataValue::String("face".into())),
                ("_x0001F600_".into(), DataValue::String("literal".into())),
            ])
            .unwrap();
        let (schema, data) = to_xml("😀", &table).unwrap();
        assert!(data.contains("<m_x00B2_>ten</m_x00B2_>"));
        assert!(data.contains("<_x005F_x0001F600_>literal</_x005F_x0001F600_>"));
        assert_eq!(
            from_xml_with_timezone("😀", &schema, &data, "Etc/UTC").unwrap(),
            table
        );

        let legacy = |value: &str| {
            value
                .replace("_x005F_x0001F600_", "__protected_literal__")
                .replace("_x0001F600_", "_xD83D__xDE00_")
                .replace("__protected_literal__", "_x005F_x0001F600_")
        };
        let old_schema = legacy(&schema);
        let old_data = legacy(&data);
        assert_eq!(
            from_xml_with_timezone("😀", &old_schema, &old_data, "Etc/UTC").unwrap(),
            table
        );
    }

    #[test]
    fn posix_timezone_rules_survive_data_table_xml_roundtrip() {
        let rule = "POSIX:EST5EDT,M3.2.0,M11.1.0";
        let zone = crate::data_table::data_table_timezone(rule).unwrap();
        let winter = jiff::Timestamp::from_second(1_704_067_200).unwrap();
        let summer = jiff::Timestamp::from_second(1_720_051_200).unwrap();
        assert_eq!(zone.to_offset(winter).seconds(), -5 * 3600);
        assert_eq!(zone.to_offset(summer).seconds(), -4 * 3600);

        let mut table = DataTable::new();
        table.timezone = rule.into();
        table.add_column("when".into(), DataKind::DateTime, true);
        table.columns[1].date_time_mode = DateTimeMode::Local;
        for value in ["2024-01-02T03:04:05-05:00", "2024-07-02T03:04:05-04:00"] {
            let value = DateTimeValue::parse_xml(value, DateTimeMode::Local, rule).unwrap();
            table
                .add_row(&[("when".into(), DataValue::DateTime(value))])
                .unwrap();
        }
        let (schema, data) = to_xml("db", &table).unwrap();
        assert!(data.contains("2024-01-02T03:04:05-05:00"));
        assert!(data.contains("2024-07-02T03:04:05-04:00"));
        assert_eq!(
            from_xml_with_timezone("db", &schema, &data, rule).unwrap(),
            table
        );
    }

    #[test]
    fn unnamed_system_timezone_imports_tables_without_dates() {
        let zone = jiff::tz::TimeZone::fixed(jiff::tz::offset(3));
        let mut table = DataTable::new();
        table.add_column("score".into(), DataKind::Int64, true);
        let (schema, data) = to_xml("db", &table).unwrap();
        let timezone = super::serializable_system_timezone(&zone, None, &schema).unwrap();
        assert_eq!(timezone, "Etc/UTC");
        assert_eq!(
            from_xml_with_timezone("db", &schema, &data, &timezone).unwrap(),
            table
        );

        table.add_column("when".into(), DataKind::DateTime, true);
        let (schema, _) = to_xml("db", &table).unwrap();
        assert!(super::serializable_system_timezone(&zone, None, &schema).is_err());
    }

    #[test]
    fn incremental_import_budget_matches_full_projection() {
        let mut table = DataTable::new();
        assert!(table.add_column("required".into(), DataKind::String, false));
        assert!(table.add_column("optional".into(), DataKind::String, true));
        table
            .set_column_default("required", &DataValue::String("default".into()))
            .unwrap();
        table
            .set_column_default("optional", &DataValue::String("unused".into()))
            .unwrap();
        let mut budget =
            super::ImportBudget::new(0, &table.timezone, &table.columns, &table.constraints)
                .unwrap();

        for i in 0..3 {
            let defaults = super::DataRow {
                values: table
                    .columns
                    .iter()
                    .map(|column| column.default.clone())
                    .collect(),
            };
            let expected_default = DataTable::projected_allocation_bytes(
                &table.timezone,
                &table.columns,
                &table.constraints,
                &table.rows,
                Some(&defaults),
                0,
            )
            .unwrap();
            assert_eq!(
                DataTable::projected_default_row_allocation_bytes_from_base(
                    budget.table_bytes,
                    table.rows.len(),
                    &table.columns,
                ),
                Some(expected_default),
            );
            let mut row = super::DataRow {
                values: vec![
                    Some(DataValue::Int(i)),
                    Some(DataValue::String("default".into())),
                    None,
                ],
            };
            let mut row_bytes = Some(super::row_allocation_bytes(&row).unwrap());
            for value in [
                Some(DataValue::String("longer value".into())),
                None,
                Some(DataValue::String("x".into())),
            ] {
                super::replace_row_value(&mut row, &mut row_bytes, 2, value).unwrap();
                assert_eq!(row_bytes, super::row_allocation_bytes(&row));
                for scratch in [0, 128] {
                    let expected = DataTable::projected_allocation_bytes(
                        &table.timezone,
                        &table.columns,
                        &table.constraints,
                        &table.rows,
                        Some(&row),
                        scratch,
                    )
                    .unwrap();
                    assert_eq!(
                        budget
                            .check(
                                DataTable::projected_allocation_bytes_with_row_bytes_from_base(
                                    budget.table_bytes,
                                    table.rows.len(),
                                    row_bytes,
                                    scratch
                                )
                            )
                            .unwrap(),
                        expected
                    );
                }
            }
            let row_bytes = row_bytes.unwrap();
            let projected = DataTable::projected_allocation_bytes(
                &table.timezone,
                &table.columns,
                &table.constraints,
                &table.rows,
                Some(&row),
                128,
            )
            .unwrap();
            budget.xml_bytes = super::MAX_DATA_TABLE_BYTES - projected;
            assert!(
                budget
                    .ensure_active_row(table.rows.len(), Some(row_bytes), 128)
                    .is_ok()
            );
            budget.xml_bytes += 1;
            assert!(
                budget
                    .ensure_active_row(table.rows.len(), Some(row_bytes), 128)
                    .is_err()
            );
            budget.xml_bytes = 0;
            budget.append_row(table.rows.len(), row_bytes).unwrap();
            table.rows.push(row);
            assert_eq!(budget.table_bytes, table.allocation_bytes().unwrap());
        }
    }

    #[test]
    fn round_trips_dotnet_shaped_schema_and_data() {
        let mut table = DataTable::new();
        table.case_sensitive = false;
        table.add_column("display name".into(), DataKind::String, true);
        table.add_column("literal_x0020_ 😀".into(), DataKind::String, true);
        table.add_column("age".into(), DataKind::Int16, false);
        table
            .set_column_default("age", &DataValue::Int(18))
            .unwrap();
        table
            .add_row(&[
                ("display name".into(), DataValue::String("A&B <x>".into())),
                (
                    "literal_x0020_ 😀".into(),
                    DataValue::String("value".into()),
                ),
            ])
            .unwrap();
        let (schema, data) = to_xml("db", &table).unwrap();
        assert!(schema.contains("type=\"xs:short\" default=\"18\""));
        assert!(data.contains("<display_x0020_name>A&amp;B &lt;x&gt;</display_x0020_name>"));
        assert!(data.contains("<literal_x005F_x0020__x0020__x0001F600_>value"));
        assert_eq!(import(&schema, &data).unwrap(), table);
    }

    #[test]
    fn keeps_xml_datetime_parsing_strict() {
        let mut table = DataTable::new();
        table.add_column("when".into(), DataKind::DateTime, false);
        table.columns[1].date_time_mode = DateTimeMode::Unspecified;
        table
            .add_row(&[(
                "when".into(),
                DataValue::DateTime(DateTimeValue::parse("2024-03-01").unwrap()),
            )])
            .unwrap();
        let (schema, data) = to_xml("db", &table).unwrap();
        let invalid = data.replace("2024-03-01T00:00:00", "2024-03-01");
        assert!(import(&schema, &invalid).is_err());
    }

    #[test]
    fn rejects_foreign_or_malformed_tables() {
        let table = DataTable::new();
        let (schema, data) = to_xml("db", &table).unwrap();
        assert!(from_xml("other", &schema, &data).is_err());
        assert!(from_xml("db", "<xs:schema />", &data).is_err());
        assert!(from_xml("db", &schema, "<DocumentElement><db /></DocumentElement>").is_err());
        assert!(from_xml("db", &schema, "<DocumentElement />").is_ok());
        assert!(from_xml("db", "<!DOCTYPE x><x />", &data).is_err());
    }

    #[test]
    fn schema_documentation_allows_cdata() {
        let (schema, data) = to_xml("db", &DataTable::new()).unwrap();
        let schema = schema.replacen("<xs:complexType>", "<xs:annotation><xs:documentation><![CDATA[valid <text>]]></xs:documentation></xs:annotation><xs:complexType>", 1);
        assert!(schema.contains("<![CDATA[valid <text>]]>"));
        assert!(super::preflight_schema("db", &schema).is_ok());
        assert!(from_xml("db", &schema, &data).is_ok());
        let entities = schema.replace(
            "<![CDATA[valid <text>]]>",
            "a &amp; b &lt; c &gt; d &quot; e &apos; f",
        );
        assert!(from_xml("db", &entities, &data).is_ok());
        let unknown = schema.replace("<![CDATA[valid <text>]]>", "&unknown;");
        assert!(from_xml("db", &unknown, &data).is_err());
        let invalid = schema
            .replace(
                "<xs:documentation><![CDATA[",
                "<xs:documentation></xs:documentation><![CDATA[",
            )
            .replace("]]></xs:documentation>", "]]>");
        let error = super::parse_schema(&invalid, &jiff::tz::TimeZone::UTC).unwrap_err();
        assert!(
            matches!(error, super::DataTableXmlError::Invalid(_)),
            "{error:?}"
        );
    }

    #[test]
    fn xml_float_accepts_reference_infinity_spellings() {
        let mut table = DataTable::new();
        table.add_column("v".into(), DataKind::Single, true);
        let (schema, _) = to_xml("db", &table).unwrap();
        for kind in ["float", "double"] {
            let schema = schema.replace("xs:float", &format!("xs:{kind}"));
            for (value, valid) in [
                ("INF", true),
                ("-INF", true),
                ("NaN", true),
                ("+INF", false),
                ("Infinity", true),
                ("-Infinity", true),
                ("+Infinity", true),
                ("infinity", true),
                ("nan", true),
                ("+NaN", true),
                ("-NaN", true),
                ("NAN", true),
                ("++NaN", false),
            ] {
                let default = schema.replace(
                    &format!("type=\"xs:{kind}\""),
                    &format!("type=\"xs:{kind}\" default=\"{value}\""),
                );
                assert_eq!(
                    super::preflight_schema("db", &default).is_ok(),
                    valid,
                    "{kind} {value}"
                );
                let data =
                    format!("<DocumentElement><db><id>1</id><v>{value}</v></db></DocumentElement>");
                assert_eq!(
                    from_xml("db", &schema, &data).is_ok(),
                    valid,
                    "{kind} {value}"
                );
            }
        }
    }

    #[test]
    fn xml_single_parses_directly_without_double_rounding() {
        let value = "1.0000000596046447753906250000000001";
        let single =
            super::parse_xml_float(value, f32::INFINITY, f32::NEG_INFINITY, f32::NAN).unwrap();
        let double =
            super::parse_xml_float(value, f64::INFINITY, f64::NEG_INFINITY, f64::NAN).unwrap();
        assert_eq!(single.to_bits(), 0x3f80_0001);
        assert_eq!((double as f32).to_bits(), 0x3f80_0000);
    }

    #[test]
    fn xml_numeric_values_only_trim_xml_whitespace() {
        for (kind, text) in [
            (DataKind::Int64, "1"),
            (DataKind::Single, "1"),
            (DataKind::Double, "1"),
            (DataKind::Decimal, "1"),
            (DataKind::Boolean, "true"),
        ] {
            let mut table = DataTable::new();
            table.add_column("v".into(), kind, true);
            let (schema, _) = to_xml("db", &table).unwrap();
            for (value, valid) in [
                (format!(" {text} "), true),
                (format!("\u{a0}{text}\u{a0}"), false),
                (format!("\u{2009}{text}\u{2009}"), false),
            ] {
                let data =
                    format!("<DocumentElement><db><id>1</id><v>{value}</v></db></DocumentElement>");
                assert_eq!(
                    from_xml("db", &schema, &data).is_ok(),
                    valid,
                    "{kind:?} {value:?}"
                );
            }
        }
        let mut table = DataTable::new();
        table.add_column("v".into(), DataKind::Single, true);
        let (schema, _) = to_xml("db", &table).unwrap();
        for (value, valid) in [(" 1 ", true), ("\u{a0}1\u{a0}", false)] {
            let schema = schema.replace(
                "type=\"xs:float\"",
                &format!("type=\"xs:float\" default=\"{value}\""),
            );
            assert_eq!(
                super::preflight_schema("db", &schema).is_ok(),
                valid,
                "{value:?}"
            );
        }
        assert!(
            super::parse_value(
                DataKind::DateTime,
                "\u{a0}2024-03-01T13:02:03Z\u{a0}",
                DateTimeMode::Unspecified,
                &jiff::tz::TimeZone::UTC,
            )
            .is_ok()
        );
    }

    #[test]
    fn preserves_xml_whitespace_in_values_and_defaults() {
        let mut table = DataTable::new();
        table.add_column("default value".into(), DataKind::String, false);
        table.add_column("value".into(), DataKind::String, true);
        let default = "default\r\n\tvalue";
        let value = "cell\r\n\tvalue";
        table
            .set_column_default("default value", &DataValue::String(default.into()))
            .unwrap();
        table
            .add_row(&[("value".into(), DataValue::String(value.into()))])
            .unwrap();

        let (schema, data) = to_xml("db", &table).unwrap();
        assert!(schema.contains("default=\"default&#xD;&#xA;&#x9;value\""));
        assert!(data.contains("cell&#xD;&#xA;&#x9;value"));
        assert_eq!(import(&schema, &data).unwrap(), table);
    }

    #[test]
    fn bounded_xml_rejects_escape_expansion_before_publication() {
        let mut table = DataTable::new();
        table.add_column("value".into(), DataKind::String, true);
        table
            .add_row(&[(
                "value".into(),
                DataValue::String("&".repeat(4_000_000).into()),
            )])
            .unwrap();
        assert!(to_xml_with_limit("db", &table, Some(16 * 1024 * 1024)).is_err());
    }

    #[test]
    fn rejects_schema_declarations_after_content() {
        let table = DataTable::new();
        let (schema, data) = to_xml("db", &table).unwrap();
        let malformed = schema.replacen("</xs:schema>", "<?xml version=\"1.0\"?></xs:schema>", 1);
        assert!(from_xml("db", &malformed, &data).is_err());
    }

    #[test]
    fn reads_dotnet_writexml_output() {
        let schema = r#"<?xml version="1.0" encoding="utf-16"?>
<xs:schema id="NewDataSet" xmlns="" xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:msdata="urn:schemas-microsoft-com:xml-msdata">
  <xs:element name="NewDataSet" msdata:IsDataSet="true" msdata:MainDataTable="db" msdata:CaseSensitive="true" msdata:UseCurrentLocale="true">
    <xs:complexType><xs:choice minOccurs="0" maxOccurs="unbounded">
      <xs:element name="db" msdata:CaseSensitive="True"><xs:complexType><xs:sequence>
        <xs:element name="id" type="xs:long" />
        <xs:element name="i8" type="xs:byte" minOccurs="0" />
        <xs:element name="name" type="xs:string" default="unknown" minOccurs="0" />
      </xs:sequence></xs:complexType></xs:element>
    </xs:choice></xs:complexType>
    <xs:unique name="Constraint1" msdata:PrimaryKey="true"><xs:selector xpath=".//db" /><xs:field xpath="id" /></xs:unique>
  </xs:element>
</xs:schema>"#;
        let data = r#"<DocumentElement>
  <db><id>123</id><i8>-2</i8><name>A&amp;B</name></db>
</DocumentElement>"#;
        let table = from_xml("db", schema, data).unwrap();
        assert!(table.case_sensitive);
        assert_eq!(table.next_id, 124);
        assert_eq!(table.columns[1].kind, DataKind::Int8);
        assert_eq!(
            table.rows[0].values,
            vec![
                Some(DataValue::Int(123)),
                Some(DataValue::Int(-2)),
                Some(DataValue::String("A&B".into())),
            ]
        );
        assert!(import(schema, &data.replace("<i8>-2", "<i8>300")).is_err());
    }

    #[test]
    fn preserves_ordinally_distinct_xml_column_names() {
        let schema_for = |columns: &[&str], case_sensitive: bool| {
            let columns = columns
                .iter()
                .map(|name| {
                    format!(r#"<xs:element name="{name}" type="xs:string" minOccurs="0"/>"#)
                })
                .collect::<String>();
            format!(
                r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:msdata="urn:schemas-microsoft-com:xml-msdata">
  <xs:element name="set" msdata:MainDataTable="db" msdata:CaseSensitive="{case_sensitive}"><xs:complexType><xs:choice><xs:element name="db"><xs:complexType><xs:sequence>
    <xs:element name="id" type="xs:long"/>{columns}
  </xs:sequence></xs:complexType></xs:element></xs:choice></xs:complexType>
    <xs:unique name="id"><xs:selector xpath=".//db"/><xs:field xpath="id"/></xs:unique>
  </xs:element>
</xs:schema>"#
            )
        };

        let case_variant_schema = schema_for(&["Name", "name"], false);
        let case_variant_data = "<DocumentElement><db><id>1</id><Name>Upper</Name><name>Lower</name></db></DocumentElement>";
        let case_variant = import(&case_variant_schema, case_variant_data).unwrap();
        assert_eq!(case_variant.columns[1].name.as_str(), Some("Name"));
        assert_eq!(case_variant.columns[2].name.as_str(), Some("name"));
        let (schema, data) = to_xml("db", &case_variant).unwrap();
        assert_eq!(import(&schema, &data).unwrap(), case_variant);

        let unicode_schema = schema_for(&["é", "e\u{301}"], false);
        let unicode_data = "<DocumentElement><db><id>1</id><é>Upper</é><e\u{301}>Lower</e\u{301}></db></DocumentElement>";
        let unicode = import(&unicode_schema, unicode_data).unwrap();
        assert_eq!(
            unicode.columns[1].name.to_utf16(),
            "é".encode_utf16().collect::<Vec<_>>()
        );
        assert_eq!(
            unicode.columns[2].name.to_utf16(),
            "e\u{301}".encode_utf16().collect::<Vec<_>>()
        );
        let (schema, data) = to_xml("db", &unicode).unwrap();
        assert_eq!(import(&schema, &data).unwrap(), unicode);

        let unicode_sensitive_schema = schema_for(&["é", "e\u{301}"], true);
        assert!(import(&unicode_sensitive_schema, unicode_data).is_ok());

        let duplicate_schema = schema_for(&["Name", "Name"], true);
        assert!(import(&duplicate_schema, "<DocumentElement />").is_err());
    }

    #[test]
    fn omitted_nullable_cells_do_not_use_column_defaults() {
        let schema = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:msdata="urn:schemas-microsoft-com:xml-msdata">
  <xs:element name="set" msdata:MainDataTable="db"><xs:complexType><xs:choice><xs:element name="db"><xs:complexType><xs:sequence>
    <xs:element name="id" type="xs:long"/><xs:element name="value" type="xs:string" default="default" minOccurs="0"/><xs:element name="count" type="xs:int" default="7"/>
  </xs:sequence></xs:complexType></xs:element></xs:choice></xs:complexType>
    <xs:unique name="id"><xs:selector xpath=".//db"/><xs:field xpath="id"/></xs:unique>
  </xs:element>
</xs:schema>"#;
        let table = from_xml_with_timezone(
            "db",
            schema,
            "<DocumentElement><db><id>1</id></db></DocumentElement>",
            "Etc/UTC",
        )
        .unwrap();
        assert_eq!(
            table.rows[0].values,
            vec![Some(DataValue::Int(1)), None, Some(DataValue::Int(7)),]
        );
    }

    #[test]
    fn reads_cdata_and_mixed_string_content() {
        let schema = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:msdata="urn:schemas-microsoft-com:xml-msdata">
  <xs:element name="NewDataSet" msdata:IsDataSet="true" msdata:MainDataTable="db"><xs:complexType><xs:choice><xs:element name="db"><xs:complexType><xs:sequence>
    <xs:element name="id" type="xs:long"/><xs:element name="value" type="xs:string" minOccurs="0"/>
  </xs:sequence></xs:complexType></xs:element></xs:choice></xs:complexType>
    <xs:unique name="id"><xs:selector xpath=".//db"/><xs:field xpath="id"/></xs:unique>
  </xs:element>
</xs:schema>"#;
        let data = r#"<DocumentElement><db><id>1</id><value>before<![CDATA[<middle & raw>]]>after &amp; done</value></db></DocumentElement>"#;
        let table = from_xml("db", schema, data).unwrap();
        assert_eq!(
            table.rows[0].values[1],
            Some(DataValue::String("before<middle & raw>after & done".into()))
        );
        let nulls = r#"<DocumentElement xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><db><id>1</id><value xsi:nil="true"/></db></DocumentElement>"#;
        assert_eq!(import(schema, nulls).unwrap().rows[0].values[1], None);
        let empty_cdata = r#"<DocumentElement xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><db><id>1</id><value xsi:nil="true"><![CDATA[]]></value></db></DocumentElement>"#;
        assert_eq!(import(schema, empty_cdata).unwrap().rows[0].values[1], None);
        let nonempty_cdata = r#"<DocumentElement xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><db><id>1</id><value xsi:nil="true"><![CDATA[ignored]]></value></db></DocumentElement>"#;
        assert!(import(schema, nonempty_cdata).is_err());
    }

    #[test]
    fn accepts_schema_documentation_text() {
        let schema = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:msdata="urn:schemas-microsoft-com:xml-msdata">
  <xs:annotation><xs:documentation>table metadata</xs:documentation></xs:annotation>
  <xs:element name="NewDataSet" msdata:IsDataSet="true" msdata:MainDataTable="db"><xs:complexType><xs:choice><xs:element name="db"><xs:complexType><xs:sequence>
    <xs:element name="id" type="xs:long"/>
  </xs:sequence></xs:complexType></xs:element></xs:choice></xs:complexType>
    <xs:unique name="id"><xs:selector xpath=".//db"/><xs:field xpath="id"/></xs:unique>
  </xs:element>
</xs:schema>"#;
        let data = r#"<DocumentElement />"#;
        assert!(import(schema, data).is_ok());
    }

    #[test]
    fn accepts_numeric_xml_schema_booleans() {
        let schema = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:msdata="urn:schemas-microsoft-com:xml-msdata">
  <xs:element name="NewDataSet" msdata:IsDataSet="1" msdata:MainDataTable="db" msdata:CaseSensitive="0" msdata:UseCurrentLocale="1"><xs:complexType><xs:choice><xs:element name="db"><xs:complexType><xs:sequence>
    <xs:element name="id" type="xs:long" />
    <xs:element name="value" type="xs:string" nillable="1" />
  </xs:sequence></xs:complexType></xs:element></xs:choice></xs:complexType>
    <xs:unique name="id" msdata:PrimaryKey="1"><xs:selector xpath=".//db" /><xs:field xpath="id" /></xs:unique>
  </xs:element>
</xs:schema>"#;
        let data = r#"<DocumentElement xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance"><db><id>1</id><value xsi:nil="1" /></db></DocumentElement>"#;
        let table = import(schema, data).unwrap();
        assert_eq!(table.rows.len(), 1);
        assert_eq!(table.rows[0].values, vec![Some(DataValue::Int(1)), None]);
        let whitespace_schema = schema.replace("nillable=\"1\"", "nillable=\" 1 \"");
        let whitespace_data = data.replace("xsi:nil=\"1\"", "xsi:nil=\" true \"");
        assert_eq!(import(&whitespace_schema, &whitespace_data).unwrap(), table);
        assert!(
            import(
                &schema.replace("IsDataSet=\"1\"", "IsDataSet=\" 1 \""),
                data
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_duplicate_non_id_unique_values_including_null() {
        let mut table = DataTable::new();
        table.case_sensitive = false;
        table.add_column("name".into(), DataKind::String, true);
        table.constraints.push(UniqueConstraint {
            columns: vec![1],
            primary_key: false,
        });
        table
            .add_row(&[("name".into(), DataValue::String("same".into()))])
            .unwrap();
        let (schema, _) = to_xml("db", &table).unwrap();
        let duplicate = "<DocumentElement><db><id>1</id><name>same</name></db><db><id>2</id><name>same</name></db></DocumentElement>";
        assert!(from_xml("db", &schema, duplicate).is_err());
        let nulls = "<DocumentElement><db><id>1</id></db><db><id>2</id></db></DocumentElement>";
        assert!(from_xml("db", &schema, nulls).is_err());
        let different_case = "<DocumentElement><db><id>1</id><name>A</name></db><db><id>2</id><name>a</name></db></DocumentElement>";
        assert!(from_xml("db", &schema, different_case).is_err());
    }

    #[test]
    fn preserves_composite_unique_constraints_without_flattening_them() {
        let schema = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:msdata="urn:schemas-microsoft-com:xml-msdata">
  <xs:element name="set" msdata:MainDataTable="db"><xs:complexType><xs:choice><xs:element name="db"><xs:complexType><xs:sequence>
    <xs:element name="id" type="xs:long"/><xs:element name="a" type="xs:long"/><xs:element name="b" type="xs:long"/>
  </xs:sequence></xs:complexType></xs:element></xs:choice></xs:complexType>
    <xs:unique name="id"><xs:selector xpath=".//db"/><xs:field xpath="id"/></xs:unique>
    <xs:unique name="pair"><xs:selector xpath=".//db"/><xs:field xpath="a"/><xs:field xpath="b"/></xs:unique>
  </xs:element>
</xs:schema>"#;
        let data = "<DocumentElement><db><id>1</id><a>1</a><b>1</b></db><db><id>2</id><a>1</a><b>2</b></db></DocumentElement>";
        let table = from_xml("db", schema, data).unwrap();
        assert_eq!(table.constraints[1].columns, vec![1, 2]);
        let duplicate = "<DocumentElement><db><id>3</id><a>1</a><b>2</b></db><db><id>4</id><a>1</a><b>2</b></db></DocumentElement>";
        assert!(import(schema, duplicate).is_err());
    }

    #[test]
    fn floating_rows_normalize_negative_zero_without_changing_defaults() {
        use crate::data_table::{Float32Value, Float64Value};

        let mut table = DataTable::new();
        assert!(table.add_column("single".into(), DataKind::Single, false));
        assert!(table.add_column("double".into(), DataKind::Double, false));
        table
            .set_column_default("single", &DataValue::Single(Float32Value::new(-0.0)))
            .unwrap();
        table
            .set_column_default("double", &DataValue::Double(Float64Value::new(-0.0)))
            .unwrap();
        table.add_row(&[]).unwrap();
        table
            .set_cell(
                0,
                "single",
                Some(&DataValue::Single(Float32Value::new(-0.0))),
                false,
            )
            .unwrap();
        table
            .set_cell(
                0,
                "double",
                Some(&DataValue::Double(Float64Value::new(-0.0))),
                false,
            )
            .unwrap();
        assert!(
            matches!(&table.columns[1].default, Some(DataValue::Single(value)) if value.get().to_bits() == (-0.0_f32).to_bits())
        );
        assert!(
            matches!(&table.columns[2].default, Some(DataValue::Double(value)) if value.get().to_bits() == (-0.0_f64).to_bits())
        );
        assert!(
            matches!(&table.rows[0].values[1], Some(DataValue::Single(value)) if value.get().to_bits() == 0)
        );
        assert!(
            matches!(&table.rows[0].values[2], Some(DataValue::Double(value)) if value.get().to_bits() == 0)
        );
        let (schema, data) = to_xml("db", &table).unwrap();
        assert_eq!(schema.matches("default=\"-0\"").count(), 2);
        assert!(data.contains("<single>0</single>"));
        assert!(data.contains("<double>0</double>"));
        let negative_data = data
            .replace("<single>0</single>", "<single>-0</single>")
            .replace("<double>0</double>", "<double>-0</double>");
        let imported = from_xml("db", &schema, &negative_data).unwrap();
        assert!(
            matches!(&imported.columns[1].default, Some(DataValue::Single(value)) if value.get().to_bits() == (-0.0_f32).to_bits())
        );
        assert!(
            matches!(&imported.rows[0].values[1], Some(DataValue::Single(value)) if value.get().to_bits() == 0)
        );
        assert!(
            matches!(&imported.rows[0].values[2], Some(DataValue::Double(value)) if value.get().to_bits() == 0)
        );
    }

    #[test]
    fn single_xml_import_and_string_filters_match_dotnet_rounding() {
        let mut schema_table = DataTable::new();
        assert!(schema_table.add_column("single".into(), DataKind::Single, true));
        let (schema, _) = to_xml("db", &schema_table).unwrap();
        let data = "<DocumentElement><db><id>1</id><single>1.0000000596046448</single></db><db><id>2</id><single>2190254.25</single></db></DocumentElement>";
        let table = from_xml("db", &schema, data).unwrap();
        let Some(DataValue::Single(value)) = table.rows[0].values[1].as_ref() else {
            panic!("expected Single")
        };
        assert_eq!(value.get().to_bits(), 0x3f80_0001);
        assert_eq!(
            table.select_ids(Some("single > 1"), None).unwrap(),
            vec![1, 2]
        );
        assert_eq!(
            table
                .select_ids(Some("CONVERT(single, 'System.String') = '2190254.2'"), None)
                .unwrap(),
            vec![2]
        );
        let (_, data) = to_xml("db", &table).unwrap();
        assert!(data.contains("<single>2190254.2</single>"));
    }

    #[test]
    fn round_trips_imported_dotnet_scalar_types_and_local_fold() {
        let schema = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:msdata="urn:schemas-microsoft-com:xml-msdata">
  <xs:element name="set" msdata:MainDataTable="db"><xs:complexType><xs:choice><xs:element name="db"><xs:complexType><xs:sequence>
    <xs:element name="id" type="xs:long"/><xs:element name="flag" type="xs:boolean"/><xs:element name="single" type="xs:float"/>
    <xs:element name="double" type="xs:double"/><xs:element name="amount" type="xs:decimal"/><xs:element name="when" type="xs:dateTime" msdata:DateTimeMode="Local"/>
  </xs:sequence></xs:complexType></xs:element></xs:choice></xs:complexType>
    <xs:unique name="id" msdata:PrimaryKey="true"><xs:selector xpath=".//db"/><xs:field xpath="id"/></xs:unique>
  </xs:element>
</xs:schema>"#;
        let data = r#"<DocumentElement><db><id>1</id><flag>1</flag><single>INF</single><double>NaN</double><amount>1.2300</amount><when>2024-11-03T01:30:00-05:00</when></db></DocumentElement>"#;
        let table = from_xml_with_timezone("db", schema, data, "America/New_York").unwrap();
        let Some(DataValue::DateTime(when)) = table.rows[0].values[5].as_ref() else {
            panic!("expected a dateTime value")
        };
        assert_eq!(when.kind(), DateTimeKind::Local);
        assert_eq!(when.fold(), Some(crate::data_table::DateTimeFold::Standard));
        assert_eq!(table.columns[5].date_time_mode, DateTimeMode::Local);
        let (schema, data) = to_xml("db", &table).unwrap();
        assert!(schema.contains("type=\"xs:decimal\""));
        assert!(data.contains("<amount>1.2300</amount>"));
        assert!(data.contains("<when>2024-11-03T01:30:00-05:00</when>"));
        assert_eq!(
            from_xml_with_timezone("db", &schema, &data, "America/New_York").unwrap(),
            table
        );
    }

    #[test]
    fn rejects_unbound_and_unknown_schema_type_qnames_atomically() {
        let schema = r#"<xs:schema xmlns:xs="http://www.w3.org/2001/XMLSchema" xmlns:msdata="urn:schemas-microsoft-com:xml-msdata">
  <xs:element name="set" msdata:MainDataTable="db"><xs:complexType><xs:choice><xs:element name="db"><xs:complexType><xs:sequence>
    <xs:element name="id" type="xs:long"/><xs:element name="bad" type="fake:long"/>
  </xs:sequence></xs:complexType></xs:element></xs:choice></xs:complexType>
  </xs:element>
</xs:schema>"#;
        assert!(
            import(
                schema,
                "<DocumentElement><db><id>1</id></db></DocumentElement>"
            )
            .is_err()
        );
    }
}
