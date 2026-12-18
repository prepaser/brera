use serde::{Deserialize, Serialize};

use crate::{OutputOp, Value};

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputSnapshot {
    pub ops: Vec<OutputOp>,
    pub history_buttons: Vec<Vec<Value>>,
    pub open_buttons: Vec<Value>,
    pub open_empty: bool,
    #[serde(default)]
    pub open_auto_text: String,
    #[serde(default)]
    pub last_line_temporary: bool,
    #[serde(default = "default_true")]
    pub temporary_empty: bool,
    #[serde(default)]
    pub batch_start_temporary: bool,
    #[serde(default = "default_redraw")]
    pub redraw: bool,
}

impl OutputSnapshot {
    pub(crate) fn within_snapshot_budget(
        &self,
        max_ops: usize,
        max_button_values: usize,
        max_text_bytes: usize,
    ) -> bool {
        within_snapshot_budget(
            &self.ops,
            &self.history_buttons,
            &self.open_buttons,
            &self.open_auto_text,
            max_ops,
            max_button_values,
            max_text_bytes,
        )
    }
}

fn within_snapshot_budget(
    ops: &[OutputOp],
    history_buttons: &[Vec<Value>],
    open_buttons: &[Value],
    open_auto_text: &str,
    max_ops: usize,
    max_button_values: usize,
    max_text_bytes: usize,
) -> bool {
    let mut budget = OutputBudget {
        ops: 0,
        button_values: 0,
        text_bytes: 0,
        max_ops,
        max_button_values,
        max_text_bytes,
    };
    ops.iter().all(|op| budget.add_op(op))
        && history_buttons
            .iter()
            .flatten()
            .all(|value| budget.add_button_value(value))
        && open_buttons
            .iter()
            .all(|value| budget.add_button_value(value))
        && budget.add_text_bytes(open_auto_text.len())
}

struct OutputBudget {
    ops: usize,
    button_values: usize,
    text_bytes: usize,
    max_ops: usize,
    max_button_values: usize,
    max_text_bytes: usize,
}

impl OutputBudget {
    fn add_op(&mut self, op: &OutputOp) -> bool {
        if self.ops == self.max_ops {
            return false;
        }
        self.ops += 1;
        match op {
            OutputOp::Text { text }
            | OutputOp::PlainText { text }
            | OutputOp::DebugText { text }
            | OutputOp::SingleLine { text }
            | OutputOp::Reuse { text } => self.add_era_text(text),
            OutputOp::Rule { pattern } => self.add_optional_text(pattern.as_deref()),
            OutputOp::Button { label, value } => {
                self.add_era_text(label) && self.add_button_value(value)
            }
            OutputOp::ButtonGroup { value } => value
                .as_ref()
                .is_none_or(|value| self.add_button_value(value)),
            OutputOp::Image {
                source,
                button_source,
                mapping_source,
                alt,
                value,
                ..
            } => {
                self.add_text(source)
                    && self.add_optional_text(button_source.as_deref())
                    && self.add_optional_text(mapping_source.as_deref())
                    && self.add_text(alt)
                    && value
                        .as_ref()
                        .is_none_or(|value| self.add_button_value(value))
            }
            OutputOp::Rectangle { alt, value, .. } => {
                self.add_text(alt)
                    && value
                        .as_ref()
                        .is_none_or(|value| self.add_button_value(value))
            }
            OutputOp::Division { head, ops, .. } => {
                self.add_text(head) && ops.iter().all(|op| self.add_op(op))
            }
            OutputOp::HtmlIsland { ops } => ops.iter().all(|op| self.add_op(op)),
            OutputOp::Font { name } => self.add_optional_text(name.as_deref()),
            OutputOp::Alignment { value } => self.add_text(value),
            OutputOp::Tooltip { content, font, .. } => {
                self.add_optional_text(content.as_deref()) && self.add_text(font)
            }
            _ => true,
        }
    }

    fn add_button_value(&mut self, value: &Value) -> bool {
        if self.button_values == self.max_button_values {
            return false;
        }
        self.button_values += 1;
        match value {
            Value::Text(text) => self.add_era_text(text),
            Value::Empty | Value::Int(_) => true,
        }
    }

    fn add_era_text(&mut self, text: &brera_core::EraString) -> bool {
        text.utf16_len()
            .checked_mul(2)
            .is_some_and(|bytes| self.add_text_bytes(bytes))
    }

    fn add_optional_text(&mut self, text: Option<&str>) -> bool {
        text.is_none_or(|text| self.add_text(text))
    }

    fn add_text(&mut self, text: &str) -> bool {
        self.add_text_bytes(text.len())
    }

    fn add_text_bytes(&mut self, bytes: usize) -> bool {
        let Some(total) = self.text_bytes.checked_add(bytes) else {
            return false;
        };
        if total > self.max_text_bytes {
            return false;
        }
        self.text_bytes = total;
        true
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OutputTransaction {
    ops: Vec<OutputOp>,
    history_buttons: Vec<Vec<Value>>,
    open_buttons: Vec<Value>,
    open_empty: bool,
    open_auto_text: String,
    last_line_temporary: bool,
    temporary_empty: bool,
    batch_start_temporary: bool,
    redraw: bool,
}

const fn default_redraw() -> bool {
    true
}

const fn default_true() -> bool {
    true
}

impl Default for OutputTransaction {
    fn default() -> Self {
        Self {
            ops: Vec::new(),
            history_buttons: Vec::new(),
            open_buttons: Vec::new(),
            open_empty: true,
            open_auto_text: String::new(),
            last_line_temporary: false,
            temporary_empty: true,
            batch_start_temporary: false,
            redraw: true,
        }
    }
}

impl OutputTransaction {
    pub(crate) fn within_snapshot_budget(
        &self,
        max_ops: usize,
        max_button_values: usize,
        max_text_bytes: usize,
    ) -> bool {
        within_snapshot_budget(
            &self.ops,
            &self.history_buttons,
            &self.open_buttons,
            &self.open_auto_text,
            max_ops,
            max_button_values,
            max_text_bytes,
        )
    }

    pub fn restore(snapshot: OutputSnapshot) -> Self {
        Self {
            ops: snapshot.ops,
            history_buttons: snapshot.history_buttons,
            open_buttons: snapshot.open_buttons,
            open_empty: snapshot.open_empty,
            open_auto_text: snapshot.open_auto_text,
            last_line_temporary: snapshot.last_line_temporary,
            temporary_empty: snapshot.temporary_empty,
            batch_start_temporary: snapshot.batch_start_temporary,
            redraw: snapshot.redraw,
        }
    }

    pub fn push(&mut self, op: OutputOp) {
        if matches!(
            &op,
            OutputOp::Reuse { text } | OutputOp::SingleLine { text } if text.is_empty()
        ) {
            return;
        }
        if matches!(&op, OutputOp::Reuse { .. }) && !self.line_is_empty() {
            self.push(OutputOp::Newline);
        }
        self.track(&op);
        self.ops.push(op);
    }

    pub fn extend(&mut self, ops: impl IntoIterator<Item = OutputOp>) {
        for op in ops {
            self.push(op);
        }
    }

    pub fn len(&self) -> usize {
        self.ops.len()
    }

    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    pub fn redraw(&self) -> bool {
        self.redraw
    }

    pub fn line_is_empty(&self) -> bool {
        self.open_empty
    }

    pub fn last_line_is_temporary(&self) -> bool {
        self.last_line_temporary
    }

    pub fn last_line_is_empty(&self) -> bool {
        self.last_line_temporary && self.temporary_empty
    }

    pub fn snapshot(&self) -> OutputSnapshot {
        OutputSnapshot {
            ops: self.ops.clone(),
            history_buttons: self.history_buttons.clone(),
            open_buttons: self.open_buttons.clone(),
            open_empty: self.open_empty,
            open_auto_text: self.open_auto_text.clone(),
            last_line_temporary: self.last_line_temporary,
            temporary_empty: self.temporary_empty,
            batch_start_temporary: self.batch_start_temporary,
            redraw: self.redraw,
        }
    }

    pub fn take(&mut self) -> Vec<OutputOp> {
        let ops = std::mem::take(&mut self.ops);
        self.batch_start_temporary = self.last_line_temporary;
        ops
    }

    pub fn projected_line_count(&self, mut count: i64) -> i64 {
        let mut temporary = self.batch_start_temporary;
        for op in &self.ops {
            match op {
                OutputOp::Text { text } => {
                    for unit in text.to_utf16() {
                        if unit != b'\n' as u16 {
                            continue;
                        }
                        if temporary {
                            count = count.saturating_sub(1);
                        }
                        count += 1;
                        temporary = false;
                    }
                }
                OutputOp::PlainText { .. } => {}
                OutputOp::SingleLine { text } if text.is_empty() => {}
                OutputOp::SingleLine { .. } | OutputOp::Newline | OutputOp::Rule { .. } => {
                    if temporary {
                        count = count.saturating_sub(1);
                        temporary = false;
                    }
                    count += 1;
                }
                OutputOp::Clear { lines } => {
                    count = count.saturating_sub(i64::from(*lines));
                    if *lines > 0 {
                        temporary = false;
                    }
                }
                OutputOp::Reuse { text } if text.is_empty() => {}
                OutputOp::Reuse { .. } => {
                    if temporary {
                        count = count.saturating_sub(1);
                    }
                    count += 1;
                    temporary = true;
                }
                _ => {}
            }
        }
        count
    }

    pub fn visible_buttons(&self) -> Vec<Value> {
        let mut values = self
            .history_buttons
            .iter()
            .flatten()
            .chain(&self.open_buttons)
            .cloned()
            .collect::<Vec<_>>();
        values.extend(
            crate::text::split_print_c_buttons(&self.open_auto_text)
                .into_iter()
                .filter_map(|(_, input)| input.map(Value::Int)),
        );
        values.dedup();
        values
    }

    pub fn clear_button_generation(&mut self) {
        self.history_buttons.clear();
        self.open_buttons.clear();
        self.open_auto_text.clear();
    }

    fn track(&mut self, op: &OutputOp) {
        match op {
            OutputOp::Text { text } => {
                if let Some(text) = text.as_str() {
                    self.track_text(text);
                } else {
                    let text = text.to_string_lossy();
                    self.track_text(&text);
                }
            }
            OutputOp::PlainText { text } => {
                self.commit_auto_buttons();
                if !text.is_empty() {
                    self.open_empty = false;
                }
            }
            OutputOp::SingleLine { text } => {
                self.discard_temporary();
                if !text.is_empty() {
                    self.open_buttons.clear();
                    self.open_auto_text.clear();
                    self.open_auto_text.push_str(&text.to_string_lossy());
                    self.commit_auto_buttons();
                    self.commit_buttons();
                }
                self.open_empty = true;
            }
            OutputOp::Button { value, .. } => {
                self.commit_auto_buttons();
                self.open_empty = false;
                if !self.open_buttons.contains(value) {
                    self.open_buttons.push(value.clone());
                }
            }
            OutputOp::Image { value, .. } | OutputOp::Rectangle { value, .. } => {
                self.commit_auto_buttons();
                self.open_empty = false;
                if let Some(value) = value
                    && !self.open_buttons.contains(value)
                {
                    self.open_buttons.push(value.clone());
                }
            }
            OutputOp::Space { .. } => {
                self.commit_auto_buttons();
                self.open_empty = false;
            }
            OutputOp::Division { ops, .. } => {
                self.commit_auto_buttons();
                self.open_empty = false;
                for value in nested_buttons(ops) {
                    if !self.open_buttons.contains(&value) {
                        self.open_buttons.push(value);
                    }
                }
            }
            OutputOp::Newline | OutputOp::Rule { .. } => self.commit_line(),
            OutputOp::Clear { lines } => {
                let count = *lines as usize;
                self.history_buttons
                    .truncate(self.history_buttons.len().saturating_sub(count));
                if *lines > 0 {
                    self.last_line_temporary = false;
                    self.temporary_empty = true;
                }
            }
            OutputOp::Redraw { mode } => {
                self.redraw = mode & 1 != 0;
            }
            OutputOp::Reuse { text } => {
                self.open_buttons.clear();
                self.open_auto_text.clear();
                self.open_empty = true;
                self.discard_temporary();
                self.open_auto_text.push_str(&text.to_string_lossy());
                self.commit_auto_buttons();
                self.commit_buttons();
                self.last_line_temporary = true;
                self.temporary_empty = text.to_string_lossy().trim().is_empty();
            }
            _ => {}
        }
    }

    fn track_text(&mut self, text: &str) {
        let mut start = 0;
        for (end, _) in text.match_indices('\n') {
            if end > start {
                self.open_empty = false;
                self.open_auto_text.push_str(&text[start..end]);
            }
            self.commit_line();
            start = end + 1;
        }
        if start < text.len() {
            self.open_empty = false;
            self.open_auto_text.push_str(&text[start..]);
        }
    }

    fn commit_line(&mut self) {
        self.discard_temporary();
        self.commit_auto_buttons();
        self.commit_buttons();
        self.open_empty = true;
    }

    fn commit_buttons(&mut self) {
        let line = std::mem::take(&mut self.open_buttons);
        self.history_buttons.push(line);
    }

    fn commit_auto_buttons(&mut self) {
        for (_, input) in crate::text::split_print_c_buttons(&self.open_auto_text) {
            let Some(input) = input.map(Value::Int) else {
                continue;
            };
            if !self.open_buttons.contains(&input) {
                self.open_buttons.push(input);
            }
        }
        self.open_auto_text.clear();
    }

    fn discard_temporary(&mut self) {
        if self.last_line_temporary {
            self.history_buttons.pop();
            self.last_line_temporary = false;
            self.temporary_empty = true;
        }
    }
}

fn nested_buttons(ops: &[OutputOp]) -> Vec<Value> {
    let mut values = Vec::new();
    let mut automatic = String::new();
    let flush = |automatic: &mut String, values: &mut Vec<Value>| {
        for (_, input) in crate::text::split_print_c_buttons(automatic) {
            if let Some(value) = input.map(Value::Int)
                && !values.contains(&value)
            {
                values.push(value);
            }
        }
        automatic.clear();
    };
    for op in ops {
        match op {
            OutputOp::Text { text } => automatic.push_str(&text.to_string_lossy()),
            OutputOp::Button { value, .. } => {
                flush(&mut automatic, &mut values);
                if !values.contains(value) {
                    values.push(value.clone());
                }
            }
            OutputOp::Image { value, .. } | OutputOp::Rectangle { value, .. } => {
                flush(&mut automatic, &mut values);
                if let Some(value) = value
                    && !values.contains(value)
                {
                    values.push(value.clone());
                }
            }
            OutputOp::Division { ops, .. } => {
                flush(&mut automatic, &mut values);
                for value in nested_buttons(ops) {
                    if !values.contains(&value) {
                        values.push(value);
                    }
                }
            }
            OutputOp::Newline | OutputOp::PlainText { .. } | OutputOp::Space { .. } => {
                flush(&mut automatic, &mut values);
            }
            _ => {}
        }
    }
    flush(&mut automatic, &mut values);
    values
}

#[cfg(test)]
mod tests {
    use crate::{OutputOp, Value};

    use super::{OutputSnapshot, OutputTransaction};

    #[test]
    fn projects_lines_and_drains_one_batch() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Text {
            text: "a\nb".into(),
        });
        output.push(OutputOp::Newline);
        assert_eq!(output.projected_line_count(2), 4);
        assert_eq!(output.take().len(), 2);
        assert!(output.is_empty());
    }

    #[test]
    fn tracks_only_visible_button_values() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Button {
            label: "old".into(),
            value: Value::Int(1),
        });
        output.push(OutputOp::Newline);
        output.push(OutputOp::Clear { lines: 1 });
        output.push(OutputOp::Redraw { mode: 0 });
        output.push(OutputOp::Button {
            label: "deferred".into(),
            value: Value::Int(2),
        });
        output.push(OutputOp::Newline);
        assert_eq!(output.visible_buttons(), vec![Value::Int(2)]);
        output.push(OutputOp::Redraw { mode: 1 });
        assert_eq!(output.visible_buttons(), vec![Value::Int(2)]);
    }

    #[test]
    fn tracks_buttons_inside_html_divisions() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Division {
            x: 0,
            x_px: false,
            y: 0,
            y_px: false,
            width: 100,
            width_px: false,
            height: 100,
            height_px: false,
            depth: 0,
            color: None,
            relative: true,
            margin: Vec::new(),
            margin_px: Vec::new(),
            padding: Vec::new(),
            padding_px: Vec::new(),
            border: Vec::new(),
            border_px: Vec::new(),
            radius: Vec::new(),
            radius_px: Vec::new(),
            border_colors: Vec::new(),
            head: "<div width='100' height='100'>".into(),
            ops: vec![OutputOp::Button {
                label: "choice".into(),
                value: Value::Int(7),
            }],
        });
        assert_eq!(output.visible_buttons(), vec![Value::Int(7)]);
    }

    #[test]
    fn tracks_graphic_buttons_and_pending_geometry() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Rectangle {
            x: 0,
            x_px: false,
            y: 0,
            y_px: false,
            width: 10,
            width_px: false,
            height: 10,
            height_px: false,
            color: 0,
            button_color: 0,
            alt: String::new(),
            value: Some(Value::Int(7)),
        });
        assert!(!output.line_is_empty());
        assert_eq!(output.visible_buttons(), vec![Value::Int(7)]);

        output.push(OutputOp::Newline);
        output.push(OutputOp::Space {
            width: 0,
            width_px: false,
        });
        assert!(!output.line_is_empty());
    }

    #[test]
    fn tracks_graphic_buttons_in_nested_divisions_but_not_islands() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Division {
            x: 0,
            x_px: false,
            y: 0,
            y_px: false,
            width: 100,
            width_px: false,
            height: 100,
            height_px: false,
            depth: 0,
            color: None,
            relative: true,
            margin: Vec::new(),
            margin_px: Vec::new(),
            padding: Vec::new(),
            padding_px: Vec::new(),
            border: Vec::new(),
            border_px: Vec::new(),
            radius: Vec::new(),
            radius_px: Vec::new(),
            border_colors: Vec::new(),
            head: String::new(),
            ops: vec![OutputOp::Division {
                x: 0,
                x_px: false,
                y: 0,
                y_px: false,
                width: 50,
                width_px: false,
                height: 50,
                height_px: false,
                depth: 0,
                color: None,
                relative: true,
                margin: Vec::new(),
                margin_px: Vec::new(),
                padding: Vec::new(),
                padding_px: Vec::new(),
                border: Vec::new(),
                border_px: Vec::new(),
                radius: Vec::new(),
                radius_px: Vec::new(),
                border_colors: Vec::new(),
                head: String::new(),
                ops: vec![OutputOp::Image {
                    source: "image".into(),
                    button_source: None,
                    mapping_source: None,
                    height: 0,
                    height_px: false,
                    width: 0,
                    width_px: false,
                    y: 0,
                    y_px: false,
                    alt: String::new(),
                    value: Some(Value::Int(8)),
                }],
            }],
        });
        assert!(!output.line_is_empty());
        assert_eq!(output.visible_buttons(), vec![Value::Int(8)]);

        let mut island = OutputTransaction::default();
        island.push(OutputOp::HtmlIsland {
            ops: vec![OutputOp::Button {
                label: "island".into(),
                value: Value::Int(9),
            }],
        });
        assert!(island.line_is_empty());
        assert!(island.visible_buttons().is_empty());
    }

    #[test]
    fn snapshots_the_open_line_state() {
        let mut output = OutputTransaction::default();
        assert!(output.line_is_empty());
        output.push(OutputOp::Text {
            text: "pending".into(),
        });
        output.push(OutputOp::Redraw { mode: 0 });
        assert!(!output.line_is_empty());
        let mut restored = OutputTransaction::restore(output.snapshot());
        assert!(!restored.line_is_empty());
        assert!(!restored.redraw());
        restored.push(OutputOp::Newline);
        assert!(restored.line_is_empty());
    }

    #[test]
    fn temporary_lines_replace_each_other_and_expire_on_commit() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Text {
            text: "permanent".into(),
        });
        output.push(OutputOp::Newline);
        output.push(OutputOp::Reuse {
            text: "temporary".into(),
        });
        assert_eq!(output.projected_line_count(0), 2);
        assert!(output.last_line_is_temporary());
        assert!(!output.last_line_is_empty());
        output.push(OutputOp::Reuse {
            text: String::new().into(),
        });
        assert_eq!(output.projected_line_count(0), 2);
        assert!(output.last_line_is_temporary());
        assert!(!output.last_line_is_empty());
        output.push(OutputOp::Text {
            text: "next".into(),
        });
        output.push(OutputOp::Newline);
        assert_eq!(output.projected_line_count(0), 2);
        assert!(!output.last_line_is_temporary());
        assert_eq!(output.visible_buttons(), Vec::<Value>::new());
    }

    #[test]
    fn plain_text_newlines_do_not_advance_line_count() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::PlainText {
            text: "A\nB".into(),
        });
        assert_eq!(output.projected_line_count(0), 0);
        output.push(OutputOp::Newline);
        assert_eq!(output.projected_line_count(0), 1);
    }

    #[test]
    fn text_newline_commits_a_temporary_line_in_projection() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Reuse {
            text: "temporary".into(),
        });
        output.push(OutputOp::Text {
            text: "A\nB".into(),
        });
        assert_eq!(output.projected_line_count(0), 1);
    }

    #[test]
    fn reuse_flushes_an_open_line_before_creating_a_temporary_line() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Text {
            text: "pending".into(),
        });
        output.push(OutputOp::Reuse {
            text: "temporary".into(),
        });
        assert_eq!(
            output.snapshot().ops,
            vec![
                OutputOp::Text {
                    text: "pending".into(),
                },
                OutputOp::Newline,
                OutputOp::Reuse {
                    text: "temporary".into(),
                },
            ]
        );
        assert_eq!(output.projected_line_count(0), 2);
    }

    #[test]
    fn clear_keeps_an_open_line() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Text {
            text: "history".into(),
        });
        output.push(OutputOp::Newline);
        output.push(OutputOp::Text {
            text: "pending".into(),
        });
        output.push(OutputOp::Clear { lines: 1 });
        assert!(!output.line_is_empty());
        output.push(OutputOp::Newline);
        assert_eq!(output.visible_buttons(), Vec::<Value>::new());
        assert_eq!(output.projected_line_count(0), 1);
    }

    #[test]
    fn clear_keeps_open_choices() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Text {
            text: "history".into(),
        });
        output.push(OutputOp::Newline);
        output.push(OutputOp::Text {
            text: "[7] pending".into(),
        });
        output.push(OutputOp::Clear { lines: 1 });
        assert_eq!(output.visible_buttons(), vec![Value::Int(7)]);
    }

    #[test]
    fn empty_single_line_and_reuse_are_no_ops() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::SingleLine {
            text: String::new().into(),
        });
        output.push(OutputOp::Reuse {
            text: String::new().into(),
        });
        assert!(output.is_empty());
        assert_eq!(output.projected_line_count(7), 7);
        assert!(!output.last_line_is_temporary());
    }

    #[test]
    fn recognizes_numeric_buttons_on_open_and_committed_lines() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Text {
            text: "[1] First  [2] Second".into(),
        });
        assert_eq!(output.visible_buttons(), vec![Value::Int(1), Value::Int(2)]);
        output.push(OutputOp::Newline);
        assert_eq!(output.visible_buttons(), vec![Value::Int(1), Value::Int(2)]);
    }

    #[test]
    fn embedded_newlines_keep_each_button_line_separate() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Text {
            text: "A [1]\nB [2]".into(),
        });
        output.push(OutputOp::Newline);
        output.push(OutputOp::Clear { lines: 1 });
        assert_eq!(output.visible_buttons(), vec![Value::Int(1)]);
    }

    #[test]
    fn plain_text_and_explicit_buttons_bound_automatic_recognition() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Text {
            text: "[1] automatic".into(),
        });
        output.push(OutputOp::PlainText {
            text: "[2] plain".into(),
        });
        output.push(OutputOp::Button {
            label: "explicit".into(),
            value: Value::Int(3),
        });
        output.push(OutputOp::Text {
            text: "[4] automatic".into(),
        });
        assert_eq!(
            output.visible_buttons(),
            vec![Value::Int(1), Value::Int(3), Value::Int(4)]
        );
    }

    #[test]
    fn snapshots_open_automatic_choice_text() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Text {
            text: "[7] pending".into(),
        });
        assert_eq!(
            serde_json::to_vec(&output).unwrap(),
            serde_json::to_vec(&output.snapshot()).unwrap(),
        );
        let restored = OutputTransaction::restore(output.snapshot());
        assert_eq!(restored.visible_buttons(), vec![Value::Int(7)]);
    }

    #[test]
    fn snapshot_budget_counts_nested_output_and_text() {
        let snapshot = OutputSnapshot {
            ops: vec![OutputOp::HtmlIsland {
                ops: vec![OutputOp::Text {
                    text: "nested".into(),
                }],
            }],
            ..OutputSnapshot::default()
        };
        let output = OutputTransaction::restore(snapshot.clone());
        for (ops, bytes, accepted) in [(1, 64, false), (2, 4, false), (2, 64, true)] {
            assert_eq!(snapshot.within_snapshot_budget(ops, 1, bytes), accepted);
            assert_eq!(output.within_snapshot_budget(ops, 1, bytes), accepted);
        }
    }

    #[test]
    fn replaces_temporary_automatic_choices() {
        let mut output = OutputTransaction::default();
        output.push(OutputOp::Reuse {
            text: "[1] first".into(),
        });
        assert_eq!(output.visible_buttons(), vec![Value::Int(1)]);
        output.push(OutputOp::Reuse {
            text: "[2] second".into(),
        });
        assert_eq!(output.visible_buttons(), vec![Value::Int(2)]);
        assert_eq!(
            serde_json::to_vec(&output).unwrap(),
            serde_json::to_vec(&output.snapshot()).unwrap(),
        );
        output.push(OutputOp::Text {
            text: "permanent".into(),
        });
        output.push(OutputOp::Newline);
        assert!(output.visible_buttons().is_empty());
    }
}
