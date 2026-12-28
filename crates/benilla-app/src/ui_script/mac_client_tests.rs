//! The stock interface loaded as the Mac build of the client, on whatever OS the tests run: its Mac
//! arms (`IsMacClient()` true) and the `platform="mac"` binding rows.

use benilla_ui::script::{ClientOs, UiScript};

/// The whole production interface in a VM answering as the Mac build, with the Mac build's CVars.
fn mac_ui() -> UiScript {
    let mut s = UiScript::new_on(ClientOs::Mac).unwrap();
    s.set_screen_size(1024.0, 768.0);
    s.register_cvars(
        crate::cvars::REGISTERED_MAC
            .iter()
            .map(|r| (r.name, r.default)),
    );
    super::test_ui::load_stock_ui(&mut s);
    s.resolve();
    assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    s
}

/// The Mac menu retains its stock height and button order (GameMenuFrame.xml:109-118).
#[test]
fn the_stock_interface_loads_as_the_mac_client() {
    benilla_formats::wow_data_or_skip!();
    let s = mac_ui();
    assert!(s
        .eval::<bool>(
            "return GameMenuButtonMacOptions:IsShown() == 1 \
             and math.abs(GameMenuFrame:GetHeight() - 266) < 0.01 \
             and select(2, GameMenuButtonMacOptions:GetPoint()) == GameMenuButtonSoundOptions \
             and select(2, GameMenuButtonUIOptions:GetPoint()) == GameMenuButtonMacOptions"
        )
        .unwrap());
    for key in ["PRINTSCREEN", "BACKSPACE", "ENTER", "NUMLOCK"] {
        assert!(
            s.eval::<bool>(&format!(
                "return GetBindingText('{key}', 'KEY_') == KEY_{key}_MAC \
                 and KEY_{key}_MAC ~= KEY_{key}"
            ))
            .unwrap(),
            "{key}"
        );
    }
    // A key with no Mac name keeps the shared one.
    assert!(s
        .eval::<bool>(
            "return KEY_ESCAPE_MAC == nil and GetBindingText('ESCAPE', 'KEY_') == KEY_ESCAPE"
        )
        .unwrap());
}

#[test]
fn mac_menu_opens_the_display_panel_and_returns_to_the_menu() {
    benilla_formats::wow_data_or_skip!();
    let s = benilla_ui::locale::with_test_locale(4, mac_ui); // zhCN
    s.run(
        r#"
        local p = BenillaMacPanel
        assert(p.name == "macOS 设置")
        local function open()
            ShowUIPanel(GameMenuFrame)
            assert(GameMenuButtonMacOptions:IsVisible())
            assert(GameMenuButtonMacOptions:GetText() == p.name)
            GameMenuButtonMacOptions:Click()
            assert(p:IsVisible() and not MacOptionsFrame:IsShown())
            assert(not InterfaceOptionsFrame:IsVisible() and not GameMenuFrame:IsVisible())
            assert(p.okayButton:IsVisible() and p.cancelButton:IsVisible())
        end
        open()
        local hint, strokes = nil, 0
        for _, region in ipairs({p:GetRegions()}) do
            if region:GetObjectType() == "FontString" then
                local text = region:GetText() or ""
                assert(not text:find("⌘", 1, true))
                if text:find("Cmd+C 复制", 1, true) then hint = region end
            elseif region:GetObjectType() == "Texture" and region:IsVisible() then
                strokes = strokes + 1
            end
        end
        assert(hint and hint:IsVisible() and strokes > 0)
        assert(hint:GetRight() < p:GetRight() and hint:GetBottom() > p:GetBottom())
        local before = GetCVar("benillaDynamic")
        p.benillaDynamic:Click()
        p.cancelButton:Click()
        assert(GameMenuFrame:IsVisible() and GetCVar("benillaDynamic") == before)
        open()
        p.benillaDynamic:Click()
        ToggleGameMenu()
        assert(not p:IsShown() and GameMenuFrame:IsVisible() and GetCVar("benillaDynamic") == before)
        GameMenuButtonUIOptions:Click()
        assert(InterfaceOptionsFrame:IsVisible() and not p:IsVisible())
        InterfaceOptionsFrame_OpenToCategory(p.name)
        assert(InterfaceOptionsFramePanelContainer.displayedPanel ~= p)
        for _,button in ipairs(InterfaceOptionsFrameCategories.buttons) do
            assert(button.element ~= p)
        end
        InterfaceOptionsFrameCancel:Click()
        open()
        p.benillaDynamic:Click()
        p.okayButton:Click()
        assert(GameMenuFrame:IsVisible() and GetCVar("benillaDynamic") ~= before)
        "#,
    )
    .unwrap();
    assert!(s.errors().is_empty(), "{:?}", s.errors());
}

/// The PC build takes the other arm of the same files.
#[test]
fn the_pc_build_keeps_the_pc_key_names() {
    benilla_formats::wow_data_or_skip!();
    let mut s = UiScript::new_on(ClientOs::Pc).unwrap();
    s.set_screen_size(1024.0, 768.0);
    super::test_ui::load_stock_ui(&mut s);
    assert!(s
        .eval::<bool>(
            "return GetBindingText('PRINTSCREEN', 'KEY_') == KEY_PRINTSCREEN \
             and not GameMenuButtonMacOptions:IsShown() and not BenillaMacPanel \
             and math.abs(GameMenuFrame:GetHeight() - 240) < 0.01 \
             and select(2, GameMenuButtonUIOptions:GetPoint()) == GameMenuButtonSoundOptions"
        )
        .unwrap());
    let names: Vec<String> = s.keybind_snapshot().into_iter().map(|(n, _)| n).collect();
    assert!(!names.iter().any(|n| n.starts_with("ITUNES_")), "{names:?}");
}

/// The nine `platform="mac"` rows are commands under their two headers, and each body runs.
#[test]
fn the_mac_binding_rows_register_and_run() {
    benilla_formats::wow_data_or_skip!();
    let s = mac_ui();
    let names: Vec<String> = s.keybind_snapshot().into_iter().map(|(n, _)| n).collect();
    let mac_rows = [
        "ITUNES_PLAYPAUSE",
        "ITUNES_NEXTTRACK",
        "ITUNES_BACKTRACK",
        "ITUNES_VOLUMEUP",
        "ITUNES_VOLUMEDOWN",
        "MOVIE_RECORDING_STARTSTOP",
        "MOVIE_RECORDING_CANCEL",
        "MOVIE_RECORDING_COMPRESS",
        "MOVIE_RECORDING_GUI",
    ];
    s.run(
        "local f = CreateFrame('Frame') f:RegisterEvent('UI_ERROR_MESSAGE')          f:SetScript('OnEvent', function(_, _, text) mac_warning = text end)",
    )
    .unwrap();
    for row in mac_rows {
        assert!(names.iter().any(|n| n == row), "{row}: {names:?}");
        // The GUI key's verb adds its system line inside the call, with a host lent.
        let ran = super::test_live::lending(&mut super::test_live::View, || {
            s.execute_binding(row, true).unwrap()
        });
        assert!(ran, "{row} ran nothing");
    }
    assert!(s.errors().is_empty(), "script errors: {:?}", s.errors());
    // The recording key showed the requirements warning; the GUI key flipped its CVar.
    assert!(s
        .eval::<bool>("return mac_warning == MOVIE_RECORDING_WARNING_REQUIREMENTS")
        .unwrap());
    assert_eq!(s.cvar("MovieRecordingGUI").as_deref(), Some("0"));
}

/// The Mac Options window opens with the recorder's controls greyed and the music player's two
/// live, and its Defaults and Okay run to the end.
#[test]
fn the_mac_options_window_opens_and_saves() {
    benilla_formats::wow_data_or_skip!();
    let mut s = mac_ui();
    s.run("ShowUIPanel(MacOptionsFrame)").unwrap();
    s.resolve();
    assert!(s.errors().is_empty(), "on show: {:?}", s.errors());
    assert!(s
        .eval::<bool>(
            "for i = 1, 6 do \
                 if _G['MacOptionsFrameCheckButton' .. i]:IsEnabled() == 1 then return false end \
             end \
             return MacOptionsFrame:IsShown() == 1 \
                 and MacOptionsFrameCheckButton7:IsEnabled() == 1 \
                 and MacOptionsFrameCheckButton8:IsEnabled() == 1 \
                 and MacOptionsFrameCheckButton7:GetChecked() == 1 \
                 and MacOptionsFrameCheckButton8:GetChecked() == nil \
                 and MacOptionsButtonCompress:IsEnabled() == 0 \
                 and UIDropDownMenu_GetSelectedValue(MacOptionsFrameResolutionDropDown) == '640x480' \
                 and UIDropDownMenu_GetSelectedValue(MacOptionsFrameFramerateDropDown) == '29.97' \
                 and MacOptionsFrameText2:GetText() == '0:00:00' \
                 and MacOptionsFrameText4:GetText() == '13.170 MB/s'"
        )
        .unwrap());
    s.run(
        "MacOptionsFrameCheckButton8:SetChecked(1) \
         MacOptionsFrameDefaults:Click() \
         MacOptionsFrameCheckButton8:SetChecked(1) \
         MacOptionsFrameOkay:Click()",
    )
    .unwrap();
    assert!(s.errors().is_empty(), "defaults and okay: {:?}", s.errors());
    assert!(s
        .eval::<bool>("return not MacOptionsFrame:IsShown()")
        .unwrap());
    assert_eq!(s.cvar("iTunesTrackDisplay").as_deref(), Some("1"));
    assert_eq!(s.cvar("MovieRecordingWidth").as_deref(), Some("640"));
}

#[test]
fn mac_display_preferences_apply_and_cancel_without_addons() {
    benilla_formats::wow_data_or_skip!();
    let s = mac_ui();
    s.run(
        r#"
        local p = BenillaMacPanel
        assert(p and not BenillaConvenience)
        p.benillaDynamic:Click()
        p:cancel()
        p:okay()
        assert(GetCVar("benillaDynamic") == "0")
        p.benillaDynamic:Click()
        p.benillaHUD:Click()
        p:okay()
        assert(GetCVar("benillaDynamic") == "30" and GetCVar("benillaHUD") == "1")
        p:default()
        p:okay()
        assert(GetCVar("benillaDynamic") == "0" and GetCVar("benillaHUD") == "0")
    "#,
    )
    .unwrap();
    assert!(s.errors().is_empty(), "{:?}", s.errors());
}

/// Exercise an explicitly selected local add-on with the production manifest walker.
/// Keep the client project independent of the add-on repository.
#[test]
#[ignore = "requires BENILLA_TEST_ADDON pointing at a local addon folder"]
fn mac_external_addon_smoke() {
    benilla_formats::wow_data_or_skip!();
    let root = std::path::PathBuf::from(std::env::var_os("BENILLA_TEST_ADDON").unwrap());
    let name = root.file_name().unwrap().to_str().unwrap();
    let mut s = mac_ui();
    // Exercise selected sibling addons together, without reading any installed user settings.
    let peers = std::env::var("BENILLA_TEST_PEERS").unwrap_or_default();
    let mut names = vec![name];
    for peer in peers.split(',').filter(|s| !s.is_empty()) {
        assert_eq!(std::path::Path::new(peer).file_name(), Some(peer.as_ref()));
        names.push(peer);
    }
    let failures = super::addons::load_folder(&mut s, root.parent().unwrap(), &names);
    assert!(failures.is_empty(), "{failures:?}");
    s.fire_event("PLAYER_LOGIN", vec![]);
    s.fire_event("PLAYER_ENTERING_WORLD", vec![]);
    s.tick(1.0);
    s.resolve();
    for name in names {
        assert!(
            s.eval::<bool>(&format!("return not not IsAddOnLoaded({name:?})"))
                .unwrap(),
            "addon {name} did not load"
        );
    }
    if let Some(path) = std::env::var_os("BENILLA_TEST_SCRIPT") {
        s.run(&std::fs::read_to_string(path).unwrap()).unwrap();
        s.tick(1.0);
        s.resolve();
    }
    assert!(s.errors().is_empty(), "{:?}", s.errors());
}
