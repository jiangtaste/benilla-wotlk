//! Supplemental labels for untranslated entries in the simplified Chinese UI tables.
//! Run once per table load, before dependent widgets copy their text. The two VMs
//! use different templates for the same key, so keep their dictionaries separate.
use mlua::Lua;

#[derive(Clone, Copy)]
pub enum Table {
    Game,
    Login,
}

const COMMON: &[(&str, &str)] = &[
    ("GAMMA", "伽马值"),
    ("HIT", "命中"),
    ("RUSSIAN_DECLENSION", "俄语变格"),
    ("RUSSIAN_DECLENSION_1", "属格"),
    ("RUSSIAN_DECLENSION_2", "与格"),
    ("RUSSIAN_DECLENSION_3", "宾格"),
    ("RUSSIAN_DECLENSION_4", "工具格"),
    ("RUSSIAN_DECLENSION_5", "前置格"),
];

const LOGIN: &[(&str, &str)] = &[
    ("BLOCK", "格挡 %.2f"),
    ("CRIT", "爆击"),
    ("DEFENSE", "防御 %d"),
    ("DODGE", "闪躲 %.2f"),
    ("MELEE_CRIT", "爆击 %.2f"),
    ("PARRY", "招架 %.2f"),
    ("PENETRATION", "穿透 %d"),
    ("POWER", "强度"),
    ("REGEN", "回复 %.0f"),
    ("RESILIENCE", "韧性 %d"),
    ("SOUL_SHARD", "灵魂碎片 %d"),
    ("SPD", "速度 %d"),
    ("SPEED", "速度"),
    ("CHAR_DECLINE_FAILED", "角色名变格失败。"),
    (
        "CHAR_NAME_DECLENSION_DOESNT_MATCH_BASE_NAME",
        "变格必须与原角色名一致，请重新输入。",
    ),
];

const GAME: &[(&str, &str)] = &[
    ("STR", "力量"),
    ("AGI", "敏捷"),
    ("STA", "耐力"),
    ("INT", "智力"),
    ("SPI", "精神"),
    ("BONUS_DAMAGE_ABBR", "伤害加成"),
    ("BONUS_HEALING_ABBR", "治疗加成"),
    ("CRIT_ABBR", "爆击"),
    ("DEFENSE_ABBR", "防御"),
    ("DMG", "伤害"),
    ("DURABILITY_ABBR", "耐久"),
    ("EXPERTISE_ABBR", "精准"),
    ("MANA_REGEN_ABBR", "回蓝"),
    ("POWER_ABBR", "强度"),
    ("RESILIENCE_ABBR", "韧性"),
    ("SPEED_ABBR", "速度"),
    ("SPELL_HASTE_ABBR", "急速"),
    ("SHARDS", "灵魂碎片"),
    (
        "CHAT_HELP_TEXT_LINE3",
        "/chat, /chathelp - 显示聊天命令帮助",
    ),
    (
        "CHAT_HELP_TEXT_LINE5",
        "/leave, /chatleave, /chatexit [频道] - 离开指定频道或所有频道",
    ),
    (
        "CHAT_HELP_TEXT_LINE13",
        "/ban, /unban <频道> <玩家> - 禁止或允许玩家加入频道",
    ),
    ("GUILD_HELP_TEXT_LINE10", "/gquit - 退出当前公会"),
    ("TICKET_TYPE4", "游戏错误"),
    ("GM_SURVEY_NOT_APPLICABLE", "不适用"),
    (
        "ERR_NAME_DECLENSION_DOESNT_MATCH_BASE_NAME",
        "变格必须与原角色名一致，请重新输入。",
    ),
    (
        "ERR_NAME_RUSSIAN_CONSECUTIVE_SILENT_CHARACTERS",
        "名字中不能有连续的不发音字符，请重新取名。",
    ),
    (
        "MOVIE_RECORDING_AIC_TOOLTIP",
        "Apple Intermediate 是 macOS 专用的编码格式，压缩速度最快。",
    ),
    (
        "MOVIE_RECORDING_COMPRESS_TOOLTIP",
        "查找尚未压缩的录像，然后选择压缩、删除或忽略。",
    ),
    (
        "MOVIE_RECORDING_ENABLE_COMPRESSION_TOOLTIP",
        "勾选后，停止录制时会自动压缩录像。否则请点击压缩按钮完成处理。",
    ),
    (
        "MOVIE_RECORDING_DV_TOOLTIP",
        "DV 是许多摄像机和 iMovie 使用的编码格式。",
    ),
    (
        "MOVIE_RECORDING_H264_TOOLTIP",
        "iPod、iPhone 和 Apple TV 等设备可直接播放 H.264 录像。相同画质下文件较小，压缩耗时最长。",
    ),
    (
        "MOVIE_RECORDING_MJPEG_TOOLTIP",
        "压缩速度比 H.264 快，但生成的文件较大。",
    ),
    (
        "MOVIE_RECORDING_MPEG4_TOOLTIP",
        "许多数码相机和 iMovie 都支持 MPEG-4。",
    ),
];

/// Fill untranslated labels without inventing globals in partial interfaces.
/// Keep the pack's formatting arguments and all unrelated translated text.
pub fn supplement(lua: &Lua, table: Table) -> mlua::Result<()> {
    if crate::locale::script_name() != "zhCN" {
        return Ok(());
    }
    let labels = match table {
        Table::Game => GAME,
        Table::Login => LOGIN,
    };
    let globals = lua.globals();
    for &(key, text) in COMMON.iter().chain(labels) {
        let mlua::Value::String(original) = globals.raw_get(key)? else {
            continue;
        };
        let Ok(original) = original.to_str() else {
            continue;
        };
        if !original.is_empty()
            && original.is_ascii()
            && original.split('%').skip(1).eq(text.split('%').skip(1))
        {
            globals.raw_set(key, text)?;
        }
    }
    // Both UI packs mix the desktop gamma term into otherwise localized sentences.
    // Preserve the pack's paragraphs and avoid duplicating the Chinese suffix.
    for key in [
        "DESKTOP_GAMMA",
        "OPTION_TOOLTIP_DESKTOP_GAMMA",
        "OPTION_TOOLTIP_WINDOWED_MODE",
    ] {
        if let Some(text) = super::global(lua, key).filter(|s| s.contains("Gamma")) {
            let localized = text.replace("Gamma值", "伽马值").replace("Gamma", "伽马值");
            globals.raw_set(key, localized)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        locale::with_test_locale,
        script::UiScript,
        strings::{fill, global},
    };

    #[test]
    fn gamma_help_keeps_the_paragraphs_and_only_one_suffix() {
        for kind in [Table::Login, Table::Game] {
            let vm = UiScript::new().unwrap();
            let lua = vm.lua();
            vm.run(r#"DESKTOP_GAMMA="桌面Gamma" OPTION_TOOLTIP_WINDOWED_MODE="窗口模式|n桌面Gamma值，调整Gamma值" OTHER="桌面Gamma""#).unwrap();
            with_test_locale(4, || {
                supplement(lua, kind).unwrap();
                supplement(lua, kind).unwrap();
            });
            assert_eq!(global(lua, "DESKTOP_GAMMA").as_deref(), Some("桌面伽马值"));
            assert_eq!(
                global(lua, "OPTION_TOOLTIP_WINDOWED_MODE").as_deref(),
                Some("窗口模式|n桌面伽马值，调整伽马值")
            );
            assert_eq!(global(lua, "OTHER").as_deref(), Some("桌面Gamma"));
        }
    }

    #[test]
    fn tables_respect_locale_custom_translations_and_argument_shapes() {
        let vm = UiScript::new().unwrap();
        let lua = vm.lua();
        vm.run(
            r#"STR="Str" AGI="自定义" HIT="Hit" DEFENSE="DEF %d" BLOCK="BLOCK %s"
                  DELETE_CONFIRM_STRING="DELETE" CHAT_HELP_TEXT_LINE3="/chat - help""#,
        )
        .unwrap();
        let value = |key| global(lua, key).unwrap();
        for id in [0, 2, 5] {
            with_test_locale(id, || supplement(lua, Table::Game).unwrap());
            assert_eq!(value("STR"), "Str");
        }
        with_test_locale(4, || {
            supplement(lua, Table::Login).unwrap();
            assert_eq!(value("STR"), "Str");
            assert_eq!(value("BLOCK"), "BLOCK %s");
            assert_eq!(fill(&value("DEFENSE"), &[12.into()]), "防御 12");
            for _ in 0..2 {
                supplement(lua, Table::Game).unwrap();
            }
            assert_eq!(value("STR"), "力量");
            assert_eq!(value("AGI"), "自定义");
            assert_eq!(value("HIT"), "命中");
            assert_eq!(value("DELETE_CONFIRM_STRING"), "DELETE");
            assert!(value("CHAT_HELP_TEXT_LINE3").contains("聊天"));
            assert!(global(lua, "CHAT_HELP_TEXT_LINE5").is_none());
        });
    }
}
