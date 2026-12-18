use brera_core::{
    EastAsianLanguage, ProjectConfig, ProjectConfigDefault, ProjectConfigValue, project_config_spec,
};

pub type RuntimeConfigValue = ProjectConfigValue;

pub fn get(config: &ProjectConfig, key: &str) -> Option<RuntimeConfigValue> {
    let requested = project_config_spec(key)?;
    let spec = if requested.code.eq_ignore_ascii_case("CompatiDRAWLINE") {
        project_config_spec("CompatiLinefeedAs1739").expect("canonical compatibility setting")
    } else {
        requested
    };
    let key = spec.code.to_uppercase();
    let int = |value| Some(RuntimeConfigValue::Int(value));
    let string = |value: String| Some(RuntimeConfigValue::String(value));
    if let Some(value) = config.runtime_values.get(spec.code) {
        return Some(value.clone());
    }
    if requested.code != spec.code
        && let Some(value) = config.runtime_values.get(requested.code)
    {
        return Some(value.clone());
    }
    match key.as_str() {
        "FORECOLOR" | "文字色" | "TEXT COLOR" => int(i64::from(config.foreground_color)),
        "BACKCOLOR" | "背景色" | "BACKGROUND COLOR" => int(i64::from(config.background_color)),
        "FOCUSCOLOR" | "選択中文字色" | "HIGHLIGHT COLOR" => {
            int(i64::from(config.focus_color))
        }
        "FONTNAME" | "フォント名" | "FONT NAME" => string(config.font_name.clone()),
        "USERENAMEFILE" | "_RENAME.CSVを利用する" | "USE _RENAME.CSV FILE" => {
            int(i64::from(config.use_rename))
        }
        "USEREPLACEFILE" | "_REPLACE.CSVを利用する" | "USE _REPLACE.CSV FILE" => {
            int(i64::from(config.use_replace))
        }
        "COMPATISPCHARA" | "SPキャラを使用する" | "ALLOW SP CHARACTERS" => {
            int(i64::from(config.sp_characters))
        }
        "USEERD" | "ERD機能を利用する" | "USE ERD" => int(i64::from(config.use_erd)),
        "VARSIZEDIMCONFIG"
        | "VARSIZEの次元指定をERD機能に合わせる"
        | "IMITATE ERD TO VARSIZE DIMENSION SPECIFICATION" => int(i64::from(config.varsize_erd)),
        "SAVEDATANOS" | "表示するセーブデータ数" | "SAVE DATA COUNT PER PAGE" => {
            int(config.save_data_count)
        }
        "AUTOSAVE" | "オートセーブを行なう" | "MAKE AUTOSAVES" => {
            int(i64::from(config.auto_save))
        }
        "USESAVEFOLDER" | "セーブデータをSAVフォルダ内に作成する" | "USE SAV FOLDER" => {
            int(i64::from(config.use_save_folder))
        }
        "VALIDEXTENSION"
        | "LOADTEXTとSAVETEXTで使える拡張子"
        | "VALID EXTENSIONS FOR LOADTEXT AND SAVETEXT" => string(config.valid_extensions.join(",")),
        "PRINTCPERLINE" | "PRINTCを並べる数" | "ITEMS PER LINE FOR PRINTC" => {
            int(config.print_c_per_line)
        }
        "PRINTCLENGTH" | "PRINTCの文字数" | "NUMBER OF ITEM CHARACTERS FOR PRINTC" => {
            int(config.print_c_length)
        }
        "FORBIDUPDATECHECK" | "UPDATECHECKを許可しない" | "DISALLOW UPDATECHECK" => {
            int(i64::from(config.forbid_update_check))
        }
        "ALLOWLONGINPUTBYMOUSE"
        | "ONEINPUT系命令でマウスによる2文字以上の入力を許可する"
        | "ALLOW LONG INPUT BY MOUSE FOR ONEINPUT" => {
            int(i64::from(config.allow_long_input_by_mouse))
        }
        "MONEYLABEL" | "お金の単位" => string(config.money_label.clone()),
        "MONEYFIRST" | "単位の位置" => int(i64::from(config.money_first)),
        "LOADLABEL" | "起動時簡略表示" => string(config.load_label.clone()),
        "DRAWLINESTRING" | "DRAWLINE文字" => string(config.draw_line_string.clone()),
        "BARCHAR1" | "BAR文字1" => string(config.bar_char1.to_string()),
        "BARCHAR2" | "BAR文字2" => string(config.bar_char2.to_string()),
        "TIMEUPLABEL" | "時間切れ表示" => string(config.timeup_label.clone()),
        "MAXSHOPITEM" | "販売アイテム数" => int(config.max_shop_item),
        "TITLEMENUSTRING0" | "システムメニュー0" => {
            string(config.title_menu_string0.clone())
        }
        "TITLEMENUSTRING1" | "システムメニュー1" => {
            string(config.title_menu_string1.clone())
        }
        "COMABLEDEFAULT" | "COM_ABLE初期値" => int(config.com_able_default),
        "EXPLVDEF" | "EXPLVの初期値" => string(join_ints(&config.exp_levels)),
        "PALAMLVDEF" | "PALAMLVの初期値" => string(join_ints(&config.palam_levels)),
        "PBANDDEF" | "PBANDの初期値" => int(config.pband_default),
        "RELATIONDEF" | "RELATIONの初期値" => int(config.relation_default),
        "STAINDEFAULT" | "汚れの初期値" => string(join_ints(&config.stain_default)),
        "USELANGUAGE" | "内部で使用する東アジア言語" | "DEFAULT ANSI ENCODING" => {
            string(
                match config.east_asian_language {
                    EastAsianLanguage::Japanese => "JAPANESE",
                    EastAsianLanguage::Korean => "KOREAN",
                    EastAsianLanguage::ChineseHans => "CHINESE_HANS",
                    EastAsianLanguage::ChineseHant => "CHINESE_HANT",
                }
                .into(),
            )
        }
        _ => config.runtime_values.get(spec.code).cloned().or_else(|| {
            Some(match spec.default {
                ProjectConfigDefault::Int(value) => RuntimeConfigValue::Int(value),
                ProjectConfigDefault::String(value) => RuntimeConfigValue::String(value.into()),
            })
        }),
    }
}

fn join_ints(values: &[i64]) -> String {
    values
        .iter()
        .map(i64::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

#[cfg(test)]
mod tests {
    use super::{RuntimeConfigValue, get};
    use brera_core::{PROJECT_CONFIG, ProjectConfig, ProjectConfigDefault};

    #[test]
    fn resolves_names_labels_and_value_types() {
        let config = ProjectConfig {
            foreground_color: 0x010203,
            font_name: "Brera Mono".into(),
            use_replace: false,
            auto_save: false,
            use_save_folder: true,
            valid_extensions: vec!["txt".into(), "json".into()],
            ..ProjectConfig::default()
        };
        assert_eq!(
            get(&config, "Text color"),
            Some(RuntimeConfigValue::Int(0x010203))
        );
        assert_eq!(
            get(&config, "フォント名"),
            Some(RuntimeConfigValue::String("Brera Mono".into()))
        );
        assert_eq!(
            get(&config, "Use _Replace.csv file"),
            Some(RuntimeConfigValue::Int(0))
        );
        assert_eq!(get(&config, "AUTOSAVE"), Some(RuntimeConfigValue::Int(0)));
        assert_eq!(
            get(&config, "Use sav folder"),
            Some(RuntimeConfigValue::Int(1))
        );
        assert_eq!(
            get(&config, "ValidExtension"),
            Some(RuntimeConfigValue::String("txt,json".into()))
        );
        assert_eq!(
            get(&config, "AllowLongInputByMouse"),
            Some(RuntimeConfigValue::Int(0))
        );
        assert_eq!(
            get(&config, "Window height"),
            Some(RuntimeConfigValue::Int(480))
        );
        assert_eq!(
            get(&config, "drawing interface"),
            Some(RuntimeConfigValue::String("TEXTRENDERER".into()))
        );
        assert_eq!(
            get(&config, "DebugWindowWidth"),
            Some(RuntimeConfigValue::Int(400))
        );
        assert_eq!(get(&config, "missing"), None);
    }

    #[test]
    fn typed_defaults_match_the_canonical_registry() {
        let config = ProjectConfig::default();
        for spec in PROJECT_CONFIG {
            let expected = match spec.default {
                ProjectConfigDefault::Int(value) => RuntimeConfigValue::Int(value),
                ProjectConfigDefault::String(value) => RuntimeConfigValue::String(value.into()),
            };
            assert_eq!(get(&config, spec.code), Some(expected), "{}", spec.code);
        }
    }

    #[test]
    fn legacy_drawline_alias_reads_the_canonical_setting() {
        let mut config = ProjectConfig::default();
        config
            .runtime_values
            .insert("CompatiLinefeedAs1739".into(), RuntimeConfigValue::Int(1));
        assert_eq!(
            get(&config, "CompatiDRAWLINE"),
            Some(RuntimeConfigValue::Int(1))
        );

        config.runtime_values.remove("CompatiLinefeedAs1739");
        config
            .runtime_values
            .insert("CompatiDRAWLINE".into(), RuntimeConfigValue::Int(1));
        assert_eq!(
            get(&config, "CompatiDRAWLINE"),
            Some(RuntimeConfigValue::Int(1))
        );
    }
}
