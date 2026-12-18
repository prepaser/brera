use brera_core::Span;
use serde::{Deserialize, Serialize};

use super::{OutputOp, RuntimePhase, Value, Vm, VmEvent};

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopTask {
    pub stage: ShopStage,
    pub auto_save: bool,
    pub span: Span,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ShopStage {
    EventShop,
    WaitEventShop,
    AutoSave,
    WaitSystemAutoSave,
    AutoSaveClock,
    AutoSaveSaveInfo,
    WaitAutoSaveSaveInfo,
    AutoSaveWrite,
    WaitPostLoad,
    ShowShop,
    WaitShowShop,
    Input,
    DispatchInput,
    WaitEventBuy,
    WaitUserShop,
}

impl Vm {
    pub(super) fn event_shop_callback_running(&self) -> bool {
        self.shop_task
            .as_ref()
            .is_some_and(|task| task.stage == ShopStage::WaitEventShop)
    }

    pub(super) fn begin_shop(&mut self, span: Span, auto_save: bool) {
        self.reset_system_execution(RuntimePhase::Shop);
        self.shop_task = Some(ShopTask {
            stage: ShopStage::EventShop,
            auto_save,
            span,
        });
    }

    pub(super) fn advance_shop(&mut self) -> Option<VmEvent> {
        loop {
            let task = self.shop_task.as_ref()?;
            let stage = task.stage;
            let span = task.span;
            match stage {
                ShopStage::EventShop => {
                    self.set_shop_stage(ShopStage::WaitEventShop);
                    match self.start_system_function("EVENTSHOP", false, true, span) {
                        Ok(true) => return None,
                        Ok(false) => self.set_shop_stage(ShopStage::AutoSave),
                        Err(event) => return Some(event),
                    }
                }
                ShopStage::WaitEventShop => {
                    if self.system_callback_running() {
                        return None;
                    }
                    if let Some(begin) = self.pending_begin.take() {
                        return self.apply_begin(begin);
                    }
                    self.set_shop_stage(ShopStage::AutoSave);
                }
                ShopStage::AutoSave => {
                    if !self.program.project_config.auto_save
                        || !self.shop_task.as_ref().is_some_and(|task| task.auto_save)
                    {
                        self.set_shop_stage(ShopStage::ShowShop);
                        continue;
                    }
                    self.set_shop_stage(ShopStage::WaitSystemAutoSave);
                    match self.start_system_function("SYSTEM_AUTOSAVE", false, false, span) {
                        Ok(true) => return None,
                        Ok(false) => self.set_shop_stage(ShopStage::AutoSaveClock),
                        Err(event) => return Some(event),
                    }
                }
                ShopStage::WaitSystemAutoSave => {
                    if self.system_callback_running() {
                        return None;
                    }
                    self.set_shop_stage(ShopStage::ShowShop);
                }
                ShopStage::AutoSaveClock => {
                    match self.suspend_host_with(
                        crate::HostRequest::Clock,
                        super::HostContinuation::ShopAutoSaveClock,
                        span,
                    ) {
                        Ok(event) => return Some(event),
                        Err(fault) => return Some(VmEvent::Fault { fault }),
                    }
                }
                ShopStage::AutoSaveSaveInfo => {
                    self.set_shop_stage(ShopStage::WaitAutoSaveSaveInfo);
                    match self.start_system_function("SAVEINFO", false, false, span) {
                        Ok(true) => return None,
                        Ok(false) => self.set_shop_stage(ShopStage::AutoSaveWrite),
                        Err(event) => return Some(event),
                    }
                }
                ShopStage::WaitAutoSaveSaveInfo => {
                    if self.system_callback_running() {
                        return None;
                    }
                    self.set_shop_stage(ShopStage::AutoSaveWrite);
                }
                ShopStage::AutoSaveWrite => {
                    let description = self.string_variable("SAVEDATA_TEXT");
                    let document = match self.save_document(description) {
                        Ok(document) => document,
                        Err(error) => {
                            return Some(VmEvent::Fault {
                                fault: self.runtime_fault("E_SAVE_DATA", &error.to_string(), span),
                            });
                        }
                    };
                    let request = crate::HostRequest::WriteSaveData {
                        path: self.save_file_path("save99.sav"),
                        document: std::sync::Arc::new(document),
                        binary: self.program.project_config.system_save_in_binary,
                        compressed: self.binary_save_compressed(),
                        utf8: self.text_save_uses_utf8(),
                    };
                    match self.suspend_host_with(
                        request,
                        super::HostContinuation::ShopAutoSaveWrite,
                        span,
                    ) {
                        Ok(event) => return Some(event),
                        Err(fault) => return Some(VmEvent::Fault { fault }),
                    }
                }
                ShopStage::WaitPostLoad => {
                    if self.system_callback_running() {
                        return None;
                    }
                    self.system_phase = RuntimePhase::Shop;
                    self.set_shop_stage(ShopStage::ShowShop);
                }
                ShopStage::ShowShop => {
                    if let Some(begin) = self.pending_begin.take() {
                        return self.apply_begin(begin);
                    }
                    self.set_shop_stage(ShopStage::WaitShowShop);
                    match self.start_system_function("SHOW_SHOP", true, false, span) {
                        Ok(true) => return None,
                        Ok(false) => unreachable!("required shop function was not started"),
                        Err(event) => return Some(event),
                    }
                }
                ShopStage::WaitShowShop => {
                    if self.system_callback_running() {
                        return None;
                    }
                    self.set_shop_stage(ShopStage::Input);
                }
                ShopStage::Input => {
                    self.set_shop_stage(ShopStage::DispatchInput);
                    return Some(self.suspend_open_system_input("system:shop-select"));
                }
                ShopStage::DispatchInput => {
                    let input = self.result;
                    if (0..self.program.project_config.max_shop_item).contains(&input) {
                        match self.buy_shop_item(input) {
                            ShopPurchase::Bought => {
                                self.set_shop_stage(ShopStage::WaitEventBuy);
                                match self.start_system_function("EVENTBUY", false, true, span) {
                                    Ok(true) => return None,
                                    Ok(false) => self.set_shop_stage(ShopStage::ShowShop),
                                    Err(event) => return Some(event),
                                }
                            }
                            ShopPurchase::NotEnoughMoney => {
                                self.replace_system_input_line("お金が足りません");
                                self.set_shop_stage(ShopStage::Input);
                            }
                            ShopPurchase::Unavailable => {
                                self.replace_system_input_line("売っていません");
                                self.set_shop_stage(ShopStage::Input);
                            }
                        }
                    } else {
                        self.result = input;
                        self.set_named_internal("RESULT", Value::Int(input));
                        self.set_shop_stage(ShopStage::WaitUserShop);
                        match self.start_system_function("USERSHOP", true, false, span) {
                            Ok(true) => return None,
                            Ok(false) => unreachable!("required shop function was not started"),
                            Err(event) => return Some(event),
                        }
                    }
                }
                ShopStage::WaitEventBuy | ShopStage::WaitUserShop => {
                    if self.system_callback_running() {
                        return None;
                    }
                    if self.output.last_line_is_temporary() {
                        if self.output.last_line_is_empty() {
                            self.output.push(OutputOp::Clear { lines: 2 });
                            self.output.push(OutputOp::Reuse {
                                text: "無効な値です".into(),
                            });
                        }
                        self.set_shop_stage(ShopStage::Input);
                    } else {
                        self.set_shop_stage(ShopStage::ShowShop);
                    }
                }
            }
        }
    }

    fn buy_shop_item(&mut self, index: i64) -> ShopPurchase {
        let Some(sales) = self.variable_ids.get("ITEMSALES").copied() else {
            return ShopPurchase::Unavailable;
        };
        let Some(price) = self.variable_ids.get("ITEMPRICE").copied() else {
            return ShopPurchase::Unavailable;
        };
        let Some(item) = self.variable_ids.get("ITEM").copied() else {
            return ShopPurchase::Unavailable;
        };
        if index < 0
            || index >= self.status_length(sales)
            || index >= self.status_length(price)
            || index >= self.status_length(item)
        {
            return ShopPurchase::Unavailable;
        }
        if self.get(sales, &[index]).as_int() == 0 {
            return ShopPurchase::Unavailable;
        }
        let cost = self.get(price, &[index]).as_int();
        let money = self.integer_variable("MONEY");
        if money < cost {
            return ShopPurchase::NotEnoughMoney;
        }
        self.set_named_internal("MONEY", Value::Int(money - cost));
        let count = self.get(item, &[index]).as_int();
        self.set_internal(item, vec![index], Value::Int(count.saturating_add(1)));
        self.set_named_internal("BOUGHT", Value::Int(index));
        ShopPurchase::Bought
    }

    fn set_shop_stage(&mut self, stage: ShopStage) {
        if let Some(task) = &mut self.shop_task {
            task.stage = stage;
        }
    }

    fn replace_system_input_line(&mut self, text: &str) {
        self.output.push(OutputOp::Clear { lines: 1 });
        self.output.push(OutputOp::Reuse { text: text.into() });
    }
}

enum ShopPurchase {
    Bought,
    NotEnoughMoney,
    Unavailable,
}
