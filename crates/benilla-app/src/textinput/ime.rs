//! macOS input methods. AppKit owns candidate selection and consumes the keystroke that
//! confirms a candidate. Only marked text and the resulting commit cross into the game.
use benilla_ui::script::UiScript;
use benilla_ui::widget::FrameHandle;
use bevy::prelude::*;
use bevy::window::{Ime, PrimaryWindow};

#[derive(Resource, Default, Clone, Copy)]
pub(crate) struct ImeFocus(Option<(Entity, u64, FrameHandle)>);

/// Run after the UI resolves, before bevy_winit copies window changes in Last.
pub(crate) fn sync(
    mut windows: Query<(Entity, &mut Window), With<PrimaryWindow>>,
    script: Option<NonSend<UiScript>>,
    cover: Option<Res<crate::loading_screen::LoadingScreen>>,
    mut focus: ResMut<ImeFocus>,
) {
    let Ok((id, mut window)) = windows.single_mut() else {
        focus.0 = None;
        return;
    };
    // The cover also swallows AppKit's cancellation. Discard the old composition here
    // so it cannot keep consuming keys after the same box regains input.
    let covered = cover.is_some_and(|screen| screen.covering());
    if covered && focus.0.is_some() {
        if let Some(s) = script.as_deref() {
            s.share().ime_preedit("");
        }
    }
    let target = script
        .as_deref()
        .filter(|_| window.focused && !covered)
        .and_then(|s| s.ime_target().map(|h| (id, s.session(), h)));
    // Changing directly between fields must discard AppKit's marked text, too.
    // Re-enable on the next frame so winit observes the intervening disable.
    let reset = focus.0.is_some() && target.is_some() && focus.0 != target;
    focus.0 = if reset { None } else { target };
    let enabled = focus.0.is_some();
    if window.ime_enabled != enabled {
        window.ime_enabled = enabled;
    }
    if enabled {
        if let Some((x, y)) = script.as_deref().and_then(UiScript::ime_anchor) {
            // Window::ime_position is in logical points on Retina as well.
            let scale = crate::ui_script::seam_scale(window.height());
            let pos =
                Vec2::new(x * scale, window.height() - y * scale).clamp(Vec2::ZERO, window.size());
            if pos != window.ime_position {
                window.ime_position = pos;
            }
        }
    }
}

impl ImeFocus {
    pub(crate) fn dispatch(&self, s: &mut UiScript, event: &Ime) {
        let Some((id, session, target)) = self.0 else {
            return;
        };
        if s.session() != session || s.ime_target() != Some(target) {
            return;
        }
        match event {
            Ime::Preedit { window, value, .. } if *window == id => s.ime_preedit(value),
            Ime::Commit { window, value } if *window == id => s.ime_commit(target, value),
            Ime::Disabled { window } if *window == id => s.ime_preedit(""),
            _ => {}
        }
    }
}
