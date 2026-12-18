use super::*;

impl Vm {
    pub(super) fn print_text(
        &self,
        text: brera_core::EraString,
        kana: bool,
    ) -> brera_core::EraString {
        if kana {
            convert_kana_era(&text, self.kana_mode)
        } else {
            text
        }
    }

    fn column_cells(&self) -> usize {
        self.program
            .project_config
            .print_c_length
            .clamp(0, MAX_TEXT_WIDTH as i64) as usize
    }

    pub(super) fn print_c_era_text(
        &self,
        text: brera_core::EraString,
        right: bool,
    ) -> brera_core::EraString {
        let cells = self.column_cells();
        if text.is_empty() || cells == 0 {
            return text;
        }
        let encoded =
            crate::text::encoded_length(&text, brera_core::EastAsianLanguage::Japanese) as usize;
        let padding = (cells + usize::from(!right)).saturating_sub(encoded);
        if padding == 0 {
            return text;
        }
        let width = match &text {
            brera_core::EraString::Utf8(s) => crate::text::column_display_width(s),
            brera_core::EraString::Utf16(_) => {
                crate::text::column_display_width(&text.to_string_lossy())
            }
        };
        let spaces =
            brera_core::EraString::from(" ".repeat(padding.min(cells.saturating_sub(width))));
        if right {
            spaces.concat(&text)
        } else {
            text.concat(&spaces)
        }
    }

    pub(super) fn finish_status_print(
        &mut self,
        kind: StatusPrint,
        character: Option<i64>,
        span: Span,
    ) -> Result<(), VmEvent> {
        match kind {
            StatusPrint::Ability
            | StatusPrint::Talent
            | StatusPrint::Mark
            | StatusPrint::Experience => {
                let character = character.ok_or_else(|| {
                    self.fault(
                        "E_PRINT_STATUS_STATE",
                        "character status output requires a character slot",
                        span,
                    )
                })?;
                self.validate_character(character, span)?;
                let (variable_name, level, brackets) = match kind {
                    StatusPrint::Ability => ("ABL", true, false),
                    StatusPrint::Talent => ("TALENT", false, true),
                    StatusPrint::Mark => ("MARK", true, false),
                    StatusPrint::Experience => ("EXP", false, false),
                    _ => unreachable!(),
                };
                let variable = self.status_variable(variable_name, span)?;
                let length = self.status_length(variable);
                let mut text = String::new();
                for index in 0..length {
                    let value = self.get(variable, &[character, index]).as_int();
                    let Some(name) = (value != 0)
                        .then(|| self.status_name(variable, index))
                        .flatten()
                        .filter(|name| !name.is_empty())
                    else {
                        continue;
                    };
                    if brackets {
                        text.push('[');
                        text.push_str(name);
                        text.push(']');
                    } else {
                        text.push_str(name);
                        if level {
                            text.push_str("LV");
                        }
                        text.push_str(&value.to_string());
                        text.push(' ');
                    }
                }
                self.output.push(OutputOp::Text { text: text.into() });
                self.output.push(OutputOp::Newline);
            }
            StatusPrint::Parameter => {
                let character = character.ok_or_else(|| {
                    self.fault(
                        "E_PRINT_STATUS_STATE",
                        "parameter output requires a character slot",
                        span,
                    )
                })?;
                self.validate_character(character, span)?;
                let variable = self.status_variable("PALAM", span)?;
                let levels = self.status_variable("PALAMLV", span)?;
                let length = self.status_length(variable).min(100);
                let mut count = 0_i64;
                for index in 0..length {
                    let value = self.get(variable, &[character, index]).as_int();
                    let name = self.status_name(variable, index).unwrap_or_default();
                    if value == 0 && name.is_empty() {
                        continue;
                    }
                    let mut marker = '-';
                    let mut border = self.get(levels, &[1]).as_int();
                    for (next, candidate) in [(2, '='), (3, '>'), (4, '*')] {
                        if value < border {
                            break;
                        }
                        marker = candidate;
                        border = self.get(levels, &[next]).as_int();
                    }
                    let bar = if border <= 0 || border <= value {
                        marker.to_string().repeat(10)
                    } else if value <= 0 {
                        ".".repeat(10)
                    } else {
                        let filled =
                            ((i128::from(value) * 10 / i128::from(border)).clamp(0, 10)) as usize;
                        format!(
                            "{}{}",
                            marker.to_string().repeat(filled),
                            ".".repeat(10 - filled)
                        )
                    };
                    self.push_status_column(format!("{name}[{bar}]{value:>6}"), true);
                    count += 1;
                    if self.program.project_config.print_c_per_line > 0
                        && count % self.program.project_config.print_c_per_line == 0
                    {
                        self.output.push(OutputOp::Newline);
                    }
                }
                if !self.output.line_is_empty() {
                    self.output.push(OutputOp::Newline);
                }
            }
            StatusPrint::Item => {
                let item = self.status_variable("ITEM", span)?;
                let mut text = String::from("所持アイテム：");
                let mut count = 0;
                for index in 0..self.status_length(item) {
                    let value = self.get(item, &[index]).as_int();
                    if value == 0 {
                        continue;
                    }
                    count += 1;
                    if let Some(name) = self.status_name(item, index) {
                        text.push_str(name);
                    }
                    text.push('(');
                    text.push_str(&value.to_string());
                    text.push_str(") ");
                }
                if count == 0 {
                    text.push_str("なし");
                }
                self.output.push(OutputOp::Text { text: text.into() });
                self.output.push(OutputOp::Newline);
            }
            StatusPrint::ShopItem => {
                let sales = self.status_variable("ITEMSALES", span)?;
                let prices = self.status_variable("ITEMPRICE", span)?;
                let length = self.status_length(sales).min(self.status_length(prices));
                let item_name_variable = self.variable_ids.get("ITEMNAME").copied();
                let mut count = 0_i64;
                for index in 0..length {
                    if self.get(sales, &[index]).as_int() == 0 {
                        continue;
                    }
                    let Some(name) = item_name_variable
                        .and_then(|variable| self.initial_string_at(variable, index))
                        .or_else(|| self.status_name(sales, index))
                    else {
                        continue;
                    };
                    let price = self.get(prices, &[index]).as_int();
                    let money = if self.program.project_config.money_first {
                        format!("{}{price}", self.program.project_config.money_label)
                    } else {
                        format!("{price}{}", self.program.project_config.money_label)
                    };
                    self.push_status_column(format!("[{index}] {name}({money})"), false);
                    count += 1;
                    if self.program.project_config.print_c_per_line > 0
                        && count % self.program.project_config.print_c_per_line == 0
                    {
                        self.output.push(OutputOp::Newline);
                    }
                }
                if !self.output.line_is_empty() {
                    self.output.push(OutputOp::Newline);
                }
            }
        }
        Ok(())
    }

    fn status_variable(&self, name: &str, span: Span) -> Result<VariableId, VmEvent> {
        self.variable_ids.get(name).copied().ok_or_else(|| {
            self.fault(
                "E_PRINT_STATUS_VARIABLE",
                &format!("{name} is unavailable"),
                span,
            )
        })
    }

    pub(super) fn status_length(&self, variable: VariableId) -> i64 {
        self.program
            .variable_layouts
            .get(variable as usize)
            .and_then(|layout| layout.dimensions.last())
            .copied()
            .map_or(0, i64::from)
    }

    pub(super) fn initial_string_at(&self, variable: VariableId, index: i64) -> Option<&str> {
        self.program
            .initial_variables
            .iter()
            .rev()
            .find(|initial| initial.variable == variable && initial.indices == [index])
            .and_then(|initial| match &initial.value {
                InitialValue::String(value) => Some(value.as_str()),
                InitialValue::Int(_) => None,
            })
    }

    pub(super) fn status_name(&self, variable: VariableId, index: i64) -> Option<&str> {
        let variable = self
            .program
            .variables
            .get(variable as usize)
            .filter(|name| matches!(name.as_str(), "ITEMSALES" | "ITEMPRICE"))
            .and_then(|_| self.variable_ids.get("ITEM").copied())
            .unwrap_or(variable);
        let dimension = u32::from(
            self.program
                .variable_layouts
                .get(variable as usize)
                .is_some_and(|layout| layout.character),
        );
        self.program
            .index_names
            .iter()
            .find(|entry| {
                entry.variable == variable && entry.dimension == dimension && entry.index == index
            })
            .map(|entry| entry.name.as_str())
    }

    pub(super) fn push_status_column(&mut self, text: String, right: bool) {
        self.push_column(text.into(), right, None);
    }

    pub(super) fn push_column(
        &mut self,
        text: brera_core::EraString,
        right: bool,
        button: Option<Value>,
    ) {
        let content = text.utf16_len();
        if content == 0 {
            return;
        }
        let text = self.print_c_era_text(text, right);
        let cells = self.column_cells() as u32;
        let length = text.utf16_len();
        let multiline = match &text {
            brera_core::EraString::Utf8(s) => s.contains('\n'),
            brera_core::EraString::Utf16(s) => s.contains(&10),
        };
        if cells > 0 && length <= MAX_TEXT_WIDTH && !multiline {
            self.output.push(OutputOp::Column {
                cells,
                length: length as u32,
                padding: (length - content) as u32,
                right,
            });
        }
        if let Some(value) = button {
            self.output.push(OutputOp::Button { label: text, value });
            return;
        }
        for (label, input) in split_print_c_buttons_era(&text) {
            if let Some(value) = input {
                self.output.push(OutputOp::Button {
                    label,
                    value: Value::Int(value),
                });
            } else {
                self.output.push(OutputOp::Text { text: label });
            }
        }
    }

    pub(super) fn begin_default_color(&mut self, enabled: bool) -> bool {
        let default = self.program.project_config.foreground_color;
        let changed = enabled && self.foreground_color != default;
        if changed {
            self.output.push(OutputOp::Color { rgb: Some(default) });
        }
        changed
    }

    pub(super) fn end_default_color(&mut self, restore: bool) {
        if restore {
            self.output.push(OutputOp::Color {
                rgb: Some(self.foreground_color),
            });
        }
    }
}
