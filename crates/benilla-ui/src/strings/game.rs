//! Presentation only: the host supplies numbers and IDs. Read the live VM's
//! templates on each build so a locale change or UI reload cannot reuse old text.
use super::{fill, global, Arg};

type Lookup<'a> = dyn Fn(&str) -> Option<String> + 'a;

/// Resolve an optional template. An empty translation is equivalent to a missing key.
pub fn keyed(get: &Lookup<'_>, key: &str, args: &[Arg<'_>]) -> Option<String> {
    let text = fill(&get(key)?, args);
    (!text.is_empty()).then_some(text)
}

/// Keep the installed locale's punctuation between items, forms and requirements.
pub fn list<T: AsRef<str>>(get: &Lookup<'_>, parts: &[T]) -> String {
    let sep = get("PLAYER_LIST_DELIMITER")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ", ".into());
    let mut result = String::new();
    for (i, part) in parts.iter().enumerate() {
        if i != 0 {
            result.push_str(&sep);
        }
        result.push_str(part.as_ref());
    }
    result
}

/// Range is a string argument even when there is only one endpoint.
pub fn spell_range(get: &Lookup<'_>, min: f32, max: f32) -> Option<String> {
    if max <= 0.0 {
        return None;
    }
    let yd = |v: f32| f64::from(v).round_ties_even() as i64;
    let yards = if min > 0.0 {
        format!("{}-{}", yd(min), yd(max))
    } else {
        yd(max).to_string()
    };
    let template = get("SPELL_RANGE").filter(|s| !s.is_empty());
    // A partial language pack may omit the range key or retain the base English template.
    let fmt = match (crate::locale::script_name(), template.as_deref()) {
        ("zhCN", None | Some("%s yd range")) => "%s码射程",
        ("zhTW", None | Some("%s yd range")) => "%s碼距離",
        (_, Some(value)) => value,
        _ => "%s yd range",
    };
    Some(fill(fmt, &[Arg::S(&yards)]))
}

/// Cost values arrive in display units. A custom PowerDisplay noun takes priority.
pub fn spell_cost(
    get: &Lookup<'_>,
    power: u32,
    base: u32,
    per_second: Option<u32>,
    display: Option<&str>,
) -> Option<String> {
    if base == 0 && per_second.is_none() {
        return None;
    }
    let (key, fallback) = match power {
        0 => ("MANA", "Mana"),
        1 => ("RAGE", "Rage"),
        2 => ("FOCUS", "Focus"),
        3 => ("ENERGY", "Energy"),
        4 => ("HAPPINESS", "Happiness"),
        5 => ("RUNES", "Runes"),
        6 => ("RUNIC_POWER", "Runic Power"),
        _ => ("HEALTH", "Health"),
    };
    let suffix = if per_second.is_some() {
        "_COST_PER_TIME"
    } else {
        "_COST"
    };
    let amount = Arg::from(base);
    let rate = Arg::from(per_second.unwrap_or(0));
    if display.is_none() {
        if let Some(s) = keyed(get, &format!("{key}{suffix}"), &[amount, rate]) {
            return Some(s);
        }
    }
    let localized = if display.is_none() { get(key) } else { None };
    let noun = display.or(localized.as_deref()).unwrap_or(fallback);
    keyed(
        get,
        &format!("POWER_DISPLAY{suffix}"),
        &[amount, Arg::S(noun), rate],
    )
    .or_else(|| {
        Some(match per_second {
            Some(n) => format!("{base} {noun}, plus {n} per sec"),
            None => format!("{base} {noun}"),
        })
    })
}

/// Attack and passive avoidance tooltips use the locale's percent placement.
pub fn chance(get: &Lookup<'_>, label: &str, percent: f32) -> Option<String> {
    let key = format!("CHANCE_TO_{}", label.to_ascii_uppercase());
    keyed(get, &key, &[Arg::F(f64::from(percent))])
        .or_else(|| Some(format!("{percent:.2}% chance to {label}")))
}

/// Prefixes may include a line break (|n) or a trailing space.
pub fn reagents(get: &Lookup<'_>, parts: &[String]) -> Option<String> {
    if parts.is_empty() {
        return None;
    }
    let prefix = get("SPELL_REAGENTS").unwrap_or_else(|| "Reagents: ".into());
    Some(format!("{prefix}{}", list(get, parts)))
}

/// Only built-in containers have UI labels. Equipped bags keep their item names.
pub(crate) fn bag_name(lua: &mlua::Lua, bag: i64, name: String) -> String {
    let key = match bag {
        0 => "BACKPACK_TOOLTIP",
        -1 => "BANK",
        -2 => "KEYRING",
        _ => return name,
    };
    global(lua, key).unwrap_or_else(|| match (bag, crate::locale::script_name()) {
        (-1, "zhCN") => "银行".into(),
        (-1, "zhTW") => "銀行".into(),
        _ => name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script::{ContainerState, SpellBookState, SpellTabView, UiScript};

    #[test]
    fn spell_cells_follow_the_template_including_argument_order() {
        let get = |k: &str| {
            Some(
                match k {
                    "MANA_COST" => "%d法力值",
                    "HEALTH_COST_PER_TIME" => "每秒%2$d，初始%1$d生命值",
                    "RUNIC_POWER_COST" => "%d符文能量",
                    "POWER_DISPLAY_COST" => "%2$s×%1$d",
                    "SPELL_RANGE" => "Portée : %s m",
                    "CHANCE_TO_BLOCK" => "Blocage %.2f%%",
                    "SPELL_REAGENTS" => "材料：|n",
                    "PLAYER_LIST_DELIMITER" => "，",
                    _ => return None,
                }
                .to_owned(),
            )
        };
        assert_eq!(
            spell_cost(&get, 0, 30, None, None).as_deref(),
            Some("30法力值")
        );
        assert_eq!(
            spell_cost(&get, u32::MAX - 1, 11, Some(5), None).as_deref(),
            Some("每秒5，初始11生命值")
        );
        assert_eq!(
            spell_cost(&get, 6, 20, None, None).as_deref(),
            Some("20符文能量")
        );
        assert_eq!(
            spell_cost(&get, 0, 25, None, Some("燃料")).as_deref(),
            Some("燃料×25")
        );
        assert_eq!(spell_cost(&get, 0, 0, None, None), None);
        assert_eq!(
            spell_range(&get, 8., 25.).as_deref(),
            Some("Portée : 8-25 m")
        );
        assert_eq!(spell_range(&get, 0., 0.), None);
        assert_eq!(chance(&get, "block", 3.5).as_deref(), Some("Blocage 3.50%"));
        assert_eq!(
            reagents(&get, &["羽毛".into(), "|cffff2020粉末|r".into()]).as_deref(),
            Some("材料：|n羽毛，|cffff2020粉末|r")
        );
    }

    #[test]
    fn partial_range_packs_keep_the_active_locale_and_rounding() {
        let base = |_: &str| Some("%s yd range".to_owned());
        crate::locale::with_test_locale(4, || {
            assert_eq!(spell_range(&base, 0., 30.5).as_deref(), Some("30码射程"));
            assert_eq!(
                spell_range(&|_| None, 8., 25.).as_deref(),
                Some("8-25码射程")
            );
        });
        crate::locale::with_test_locale(0, || {
            assert_eq!(spell_range(&base, 0., 35.).as_deref(), Some("35 yd range"));
            assert_eq!(
                spell_cost(&|_| None, 0, 30, None, None).as_deref(),
                Some("30 Mana")
            );
        });
    }

    #[test]
    fn only_builtin_container_and_spell_tab_names_use_globals() {
        let mut s = UiScript::new().unwrap();
        s.run(r#"BACKPACK_TOOLTIP="行囊" KEYRING="钥匙链" GENERAL_SPELLS="综合""#)
            .unwrap();
        assert!(s.eval::<bool>("return GetBagName(0)==nil").unwrap());
        for (n, name) in [
            (0, "Backpack"),
            (-1, "Bank"),
            (-2, "Keyring"),
            (1, "旅行背包"),
        ] {
            s.set_container(
                n,
                Some(ContainerState {
                    name: Some(name.into()),
                    ..Default::default()
                }),
            );
        }
        crate::locale::with_test_locale(4, || {
            let labels: (String, String, String, String) = s
                .eval("return GetBagName(0),GetBagName(-1),GetBagName(-2),GetBagName(1)")
                .unwrap();
            assert_eq!(
                labels,
                (
                    "行囊".into(),
                    "银行".into(),
                    "钥匙链".into(),
                    "旅行背包".into()
                )
            );
        });
        s.run("BACKPACK_TOOLTIP=''").unwrap();
        assert_eq!(
            s.eval::<String>("return GetBagName(0)").unwrap(),
            "Backpack"
        );
        s.set_spellbook(SpellBookState {
            tabs: ["General", "冰霜"]
                .map(|name| SpellTabView {
                    name: name.into(),
                    ..Default::default()
                })
                .to_vec(),
            ..Default::default()
        });
        assert_eq!(
            s.eval::<String>("return (GetSpellTabInfo(1))").unwrap(),
            "综合"
        );
        assert_eq!(
            s.eval::<String>("return (GetSpellTabInfo(2))").unwrap(),
            "冰霜"
        );
    }
}
