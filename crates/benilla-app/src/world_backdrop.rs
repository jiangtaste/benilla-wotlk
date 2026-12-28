//! The world as the UI's backdrop: the world's final pass, the FFXGlow combine ([`FfxBackdrop`]),
//! is the first draw of the UI camera's main pass, straight into the UI's byte target.
//!
//! The reference's fixed-function device blends in gamma bytes. The world lane emits gamma bytes,
//! and the UI lane blends in an `Rgba8UnormSrgb` target, so every UI blend is arithmetic on the
//! gamma value (`alphaMode="ADD"` is `dst + texel·α`, clamped, as EGxBlend 3). Drawing the world
//! inside that target keeps the UI-over-world blend in bytes too; composited through the sRGB
//! swapchain it would run in linear and lighten every translucent UI pixel over the world (a docked
//! chat tab, black at α 102/255, must leave the scene at 60 %; a linear blend leaves 77.5 %).
//!
//! The world lies in the world frame's own laid-out rect ([`WorldViewRect`], `[frame+0x320]`): the
//! lens, the picks, the overlays and the draw read that one rect. The world camera's own target is
//! a size-carrier: a one-byte image at the window's render size that nothing writes, kept because
//! Bevy sizes a view's main texture from its target and the camera's logical viewport rides it
//! ([`retarget_world_camera`]). The rect is the camera's viewport in it (`0x4f905a`), so an addon
//! that moves the world frame makes no texture, and the effect covers the window (`0x4f9281`).
//!
//! Borderless fullscreen uses the chosen `gxResolution` for the world while the UI stays native.
//! [`RenderScale`] then scales the world. At exactly 2.0 relative to the window
//! the combine's bilinear read is a 2×2 box average, so supersampling needs no filter of its own.
//! The camera's logical viewport must not move with it ([`render_target_for`]).

use bevy::asset::RenderAssetUsages;
use bevy::camera::primitives::Frustum;
use bevy::camera::{RenderTarget, RenderTargetInfo};
use bevy::prelude::*;
use bevy::render::camera::MipBias;
use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat, TextureUsages};
use bevy::window::PrimaryWindow;

use crate::ui_pass::PlayerUiCamera;
use benilla_world::camera_step::{keep_world_camera, FullWindowView, WorldViewRect};
use benilla_world::ffx_glow::FfxBackdrop;
use benilla_world::view::WorldCamera;

pub(crate) mod world_frame;

/// The render scale, the `renderScale` CVar, not a 1.12 CVar: it scales the 3D and keeps the
/// interface native. At 1.0 borderless uses the picked resolution, other modes use the window.
#[derive(Resource, Clone, Copy, PartialEq, Debug)]
pub(crate) struct RenderScale(pub(crate) f32);

/// The settable range of [`RenderScale`], shared by the CVar and `$WOW_RENDER_SCALE`. Past 2 on
/// purpose: supersampling prices a pixel on a machine whose present is railed at vsync.
pub(crate) const RENDER_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.25..=4.0;

/// The per-axis ceiling in physical px, `wgpu::Limits::default()`'s `max_texture_dimension_2d`,
/// applied to the ratio ([`render_target_for`]) so the picture shrinks rather than reshapes.
const MAX_RENDER_AXIS: u32 = 8192;

impl Default for RenderScale {
    /// `$WOW_RENDER_SCALE` overrides the default for the session only, never into `Config.wtf`.
    fn default() -> Self {
        let scale = std::env::var("WOW_RENDER_SCALE")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|v| v.is_finite())
            .map_or(1.0, |v| {
                v.clamp(*RENDER_SCALE_RANGE.start(), *RENDER_SCALE_RANGE.end())
            });
        Self(scale)
    }
}

/// The backdrop's size and the world camera's target scale factor, for a window of `px` physical
/// pixels at `window_factor`, rendered at `scale` relative to the selected mode if present.
///
/// 1. The ratio, never one axis, clamps to [`MAX_RENDER_AXIS`], so the image keeps the window's
///    aspect.
/// 2. `size.x / factor`, the target's logical width, is the window's at any `scale`: the factor
///    derives from the size built, after the `round()`, since every pick ray is denominated in it.
///
/// Without a pick at `scale == 1.0` the window's own numbers come back bit for bit.
fn render_target_for(
    px: UVec2,
    window_factor: f32,
    scale: f32,
    picked: Option<UVec2>,
) -> (UVec2, f32) {
    let px = px.max(UVec2::ONE);
    let ceiling = |axis: u32| MAX_RENDER_AXIS as f32 / axis as f32;
    // A single camera factor serves both axes. Fit the display aspect inside a
    // mismatched mode so projection, pointer rays and nameplates stay aligned.
    // Clamp only the user's multiplier: e.g. 1280x720 on an 8K display is legal.
    let base = picked.map_or(1.0, |size| (size.as_vec2() / px.as_vec2()).min_element());
    let scale = (base * scale.clamp(*RENDER_SCALE_RANGE.start(), *RENDER_SCALE_RANGE.end()))
        .min(ceiling(px.x))
        .min(ceiling(px.y));
    let size = (px.as_vec2() * scale)
        .round()
        .as_uvec2()
        .clamp(UVec2::ONE, UVec2::splat(MAX_RENDER_AXIS));
    (size, window_factor * size.x as f32 / px.x as f32)
}

/// The texture LOD bias a render at `effective` scale owes its mipmapped textures: `log2(scale)`,
/// clamped at 0 so supersampling keeps its sharper mips.
///
/// WebGPU samplers carry no LOD bias, so it rides [`MipBias`] into the view uniform, which the PBR
/// lane applies and our own shaders must too (`terrain.wgsl`, `static_gx.wgsl`, `liquid.wgsl`, the
/// coverage re-sample in `wow_model.wgsl`).
fn mip_bias(effective: f32) -> f32 {
    effective.log2().min(0.0)
}

/// The world camera's size-carrier. The combine resamples it to the native UI target.
#[derive(Resource)]
pub(crate) struct WorldBackdrop {
    /// The image the world camera targets. Nothing writes or samples it (the camera's final pass
    /// is the UI camera's, [`FfxBackdrop`]); it gives the view its size and logical viewport.
    pub(crate) image: Handle<Image>,
    /// The size the image was last built at, in physical px: the resize gate.
    size: UVec2,
    /// The image and scale factor the camera was last stamped with. Both gate the re-stamp: a
    /// rebuilt backdrop is a new asset ([`track_render_size`]). `None` until the first stamp.
    stamped: Option<(AssetId<Image>, f32)>,
}

impl WorldBackdrop {
    /// The world's render size in physical px, after the rounding and the axis ceiling.
    pub(crate) fn render_size(&self) -> UVec2 {
        self.size
    }
}

/// A fresh size-carrier at `size` physical px: one byte a pixel, a render attachment only, its CPU
/// copy dropped once the render world has it.
fn new_world_target(size: UVec2) -> Image {
    let mut image = Image::new_fill(
        Extent3d {
            width: size.x.max(1),
            height: size.y.max(1),
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        &[0],
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.texture_descriptor.usage = TextureUsages::RENDER_ATTACHMENT;
    image
}

fn window_physical_size(window: &Window) -> UVec2 {
    UVec2::new(
        window.physical_width().max(1),
        window.physical_height().max(1),
    )
}

/// Transient 3D-only multiplier. Never write it back to the chosen resolution.
#[derive(Resource)]
struct AdaptiveScale {
    factor: f32,
    seconds: f32,
    frames: u32,
    pressure: i32,
    target: u32,
}

impl Default for AdaptiveScale {
    fn default() -> Self {
        Self {
            factor: 1.0,
            seconds: 0.0,
            frames: 0,
            pressure: 0,
            target: 0,
        }
    }
}

impl AdaptiveScale {
    fn sample(&mut self, dt: f32, target: u32, focused: bool) {
        if self.target != target {
            *self = Self {
                target,
                ..Default::default()
            };
        }
        if !focused || target == 0 || !(0.0..0.2).contains(&dt) {
            self.seconds = 0.0;
            self.frames = 0;
            self.pressure = 0;
            return;
        }
        self.seconds += dt;
        self.frames += 1;
        if self.seconds < 1.0 {
            return;
        }
        let ratio = self.frames as f32 / self.seconds / target as f32;
        self.seconds = 0.0;
        self.frames = 0;
        self.pressure = if ratio < 0.88 {
            self.pressure.min(0) - 1
        } else if ratio > 0.97 {
            self.pressure.max(0) + 1
        } else {
            0
        };
        if self.pressure <= -2 {
            self.factor = (self.factor - 0.05).max(0.70);
            self.pressure = 0;
        } else if self.pressure >= 6 {
            self.factor = (self.factor + 0.05).min(1.0);
            self.pressure = 0;
        }
    }
}

#[cfg(target_os = "macos")]
#[derive(Default)]
pub(crate) struct MacDisplay {
    frame: Option<MacFrame>,
    memo: crate::ui_script::VmMemo<MacDisplayState>,
}

#[cfg(target_os = "macos")]
struct MacFrame {
    entity: Entity,
    focused: bool,
    remember: bool,
    notify: bool,
    pixels: Option<UVec2>,
}

#[cfg(target_os = "macos")]
#[derive(Default)]
struct MacDisplayState {
    elapsed: f32,
    focused: Option<bool>,
    last_notice: Option<std::time::Instant>,
}

#[cfg(target_os = "macos")]
impl MacDisplay {
    // Sample the same primary window as the UI pass, even between VMs.
    pub(crate) fn sample(
        &mut self,
        world: &mut World,
        window: Option<(Entity, bool)>,
        active: bool,
    ) {
        self.frame = None;
        let (Some((entity, focused)), Some(c)) =
            (window, world.get_resource::<crate::cvars::Cvars>())
        else {
            return;
        };
        let target = c.num("benillaDynamic").unwrap_or(0.0).clamp(0.0, 120.0) as u32;
        let cap = c.num("maxFPS").unwrap_or(0.0) as u32;
        self.frame = Some(MacFrame {
            entity,
            focused,
            remember: c.flag("benillaRemember").unwrap_or(false),
            notify: c.flag("benillaNotify").unwrap_or(false),
            pixels: world
                .get_resource::<WorldBackdrop>()
                .map(WorldBackdrop::render_size),
        });
        let dt = world.resource::<Time<bevy::time::Real>>().delta_secs();
        if let Some(mut scale) = world.get_resource_mut::<AdaptiveScale>() {
            scale.sample(
                dt,
                if cap == 0 { target } else { target.min(cap) },
                focused && active,
            );
        }
    }

    // FrameXMLFixes reads the display in OnUpdate. Publish a fresh VM and
    // focus changes immediately, leaving monitor queries on the slower poll.
    pub(crate) fn publish(
        &mut self,
        script: &benilla_ui::script::UiScript,
        physical: UVec2,
        dt: f32,
    ) {
        let Some(frame) = &self.frame else { return };
        let state = self.memo.get(script);
        state.elapsed += dt;
        if state.focused == Some(frame.focused) && state.elapsed < 0.4 {
            return;
        }
        state.elapsed = 0.0;
        state.focused = Some(frame.focused);
        let display = frame.remember.then(|| {
            // Key by monitor and physical viewport. A move between two same-sized displays
            // must not reuse the old monitor's layout.
            let monitor = bevy::winit::WINIT_WINDOWS.with_borrow(|all| {
                all.get_window(frame.entity)
                    .and_then(|v| v.current_monitor())
                    .map(|m| {
                        use std::hash::{Hash, Hasher};
                        let mut hash = std::collections::hash_map::DefaultHasher::new();
                        m.name().hash(&mut hash);
                        m.position().hash(&mut hash);
                        hash.finish()
                    })
                    .unwrap_or_default()
            });
            format!("{monitor:x}-{}x{}", physical.x, physical.y)
        });
        let g = script.lua().globals();
        let _ = g.raw_set("BenillaMacBackground", !frame.focused);
        if let Some(size) = frame.pixels {
            let _ = g.raw_set("BenillaMacPixels", format!("{}×{}", size.x, size.y));
        }
        let _ = g.raw_set("BenillaMacDisplay", display);
    }

    // Take the tick's request even when suppressed, so it cannot replay on focus loss.
    pub(crate) fn drain_notice(&mut self, script: &benilla_ui::script::UiScript) {
        let Some(frame) = &self.frame else { return };
        let g = script.lua().globals();
        let Ok(mlua::Value::Integer(kind)) = g.raw_get::<mlua::Value>("BenillaMacNotice") else {
            return;
        };
        let _ = g.raw_set("BenillaMacNotice", mlua::Value::Nil);
        let state = self.memo.get(script);
        if frame.focused
            || !frame.notify
            || state.last_notice.is_some_and(|t| t.elapsed().as_secs() < 8)
        {
            return;
        }
        // Only fixed messages cross this boundary. No chat text, names or addon input.
        let message = match kind {
            1 => "收到新密语",
            2 => "收到组队邀请",
            3 => "队列已就绪",
            _ => return,
        };
        state.last_notice = Some(std::time::Instant::now());
        let _ = std::thread::Builder::new()
            .name("mac-notice".into())
            .spawn(move || {
                let _ = std::process::Command::new("/usr/bin/osascript")
                    .arg("-e")
                    .arg(format!(
                        r#"display notification "{message}" with title "巫妖王之怒""#
                    ))
                    .output();
            });
    }
}

#[test]
fn adaptive_scale_ignores_spikes_and_restores_the_selected_mode() {
    let mut scale = AdaptiveScale::default();
    for _ in 0..48 {
        scale.sample(1.0 / 30.0, 60, true);
    }
    assert_eq!(scale.factor, 1.0);
    for _ in 0..600 {
        scale.sample(1.0 / 30.0, 60, true);
    }
    assert_eq!(scale.factor, 0.70);
    for _ in 0..480 {
        scale.sample(1.0 / 60.0, 60, false);
    }
    assert_eq!(scale.factor, 0.70);
    for _ in 0..480 {
        scale.sample(1.0 / 60.0, 60, true);
    }
    assert!(scale.factor > 0.70);
    scale.sample(0.016, 0, true);
    assert_eq!(scale.factor, 1.0);
}

/// Both bootstrap and live Apply read the committed device mode, never the
/// dropdown's pending selection. The OS owns the swapchain in borderless mode.
#[derive(bevy::ecs::system::SystemParam)]
struct WorldDisplay<'w, 's> {
    windows: Query<'w, 's, (Entity, &'static Window), With<PrimaryWindow>>,
    video: Option<Res<'w, crate::video::VideoConfig>>,
    scale: Res<'w, RenderScale>,
    adaptive: Option<Res<'w, AdaptiveScale>>,
    #[cfg(target_os = "macos")]
    _main: bevy::ecs::system::NonSendMarker,
}

impl WorldDisplay<'_, '_> {
    fn effective_scale(&self) -> f32 {
        self.scale.0 * self.adaptive.as_ref().map_or(1.0, |a| a.factor)
    }

    fn sizes(&self, frame: Option<RenderTargetInfo>) -> Option<(UVec2, UVec2)> {
        let (_entity, window) = self.windows.single().ok()?;
        // Startup has no world frame yet. Later use the same window snapshot as the lens.
        let (px, factor) = match frame {
            Some(info) => (info.physical_size, info.scale_factor),
            None => (
                window_physical_size(window),
                window.resolution.scale_factor(),
            ),
        };
        let picked = self.video.as_ref().and_then(|v| v.resolution).filter(|_| {
            let borderless = matches!(
                window.mode,
                bevy::window::WindowMode::BorderlessFullscreen(_)
            );
            // The green button can enter and leave macOS fullscreen without
            // changing Bevy's requested mode. Winit tracks both transitions.
            #[cfg(target_os = "macos")]
            let borderless = bevy::winit::WINIT_WINDOWS.with_borrow(|windows| {
                windows
                    .get_window(_entity)
                    .map_or(borderless, |w| w.fullscreen().is_some())
            });
            borderless
        });
        let (size, _) = render_target_for(px, factor, self.effective_scale(), picked);
        Some((size, px))
    }

    fn log(&self, size: UVec2, px: UVec2) {
        info!(
            "render scale {:.3}: world renders at {}x{} into a {}x{} window",
            self.effective_scale(),
            size.x,
            size.y,
            px.x,
            px.y
        );
    }
}

fn setup_backdrop(
    mut commands: Commands,
    mut images: ResMut<Assets<Image>>,
    display: WorldDisplay,
) {
    let fallback = UVec2::new(1280, 720);
    let (size, px) = display.sizes(None).unwrap_or((fallback, fallback));
    display.log(size, px);
    let image = images.add(new_world_target(size));
    commands.insert_resource(WorldBackdrop {
        image,
        size,
        // Nothing stamped yet, so `retarget_world_camera`'s first run always fires.
        stamped: None,
    });
}

/// Re-evaluate even without a window resize: a fullscreen mode change can
/// affect the world alone. Run before the stamp, whose factor must pair with this size.
/// An empty world frame retains the last target until it draws again.
///
/// A rebuild publishes a new asset and removes the old one, never writing through the old handle:
/// `AssetId<Image>` names a GPU texture, and anything keyed on it would keep the retired texture.
fn track_render_size(
    mut backdrop: ResMut<WorldBackdrop>,
    mut images: ResMut<Assets<Image>>,
    view: Res<WorldViewRect>,
    display: WorldDisplay,
) {
    let Some(rect) = view.0.filter(|r| !r.is_empty()) else {
        return;
    };
    let Some((size, px)) = display.sizes(Some(rect.window_info())) else {
        return;
    };
    if size == backdrop.size {
        return;
    }
    let retired = std::mem::replace(&mut backdrop.image, images.add(new_world_target(size)));
    images.remove(&retired);
    backdrop.size = size;
    display.log(size, px);
}

/// Point the world camera at the backdrop instead of the swapchain, carrying the window's scale
/// factor. A system, as the camera has two spawn sites; `benilla-worldview` keeps the swapchain.
///
/// `From<Handle<Image>>` stamps `scale_factor: 1.0`, which on a physical-px image makes the logical
/// viewport the physical size and throws every pick ray and `world_to_viewport` off by the display
/// scale. With the window's factor the target's logical size stays the window's, and render scale
/// moves size and factor together, so projection and picking never see it. Re-stamped when the image
/// or the factor changes, with the [`MipBias`] ([`mip_bias`]) inserted on every stamp. The camera's
/// target size and its viewport, the rect's part of the target, follow each frame where the world
/// render sets its viewport (`0x681f60` at `0x4f905a`), ahead of the scene and of Bevy's frusta and
/// visibility; the lens stays on the rect the viewport's pixels round.
#[allow(clippy::type_complexity)] // the camera and what its step sets
fn retarget_world_camera(
    mut commands: Commands,
    mut backdrop: ResMut<WorldBackdrop>,
    view: Res<WorldViewRect>,
    added: Query<(), Added<WorldCamera>>,
    mut cameras: Query<(Entity, &mut RenderTarget), With<WorldCamera>>,
    mut views: Query<
        (&mut Camera, &mut Projection, &GlobalTransform, &mut Frustum),
        (With<WorldCamera>, Without<FullWindowView>),
    >,
) {
    let Some(rect) = view.0.filter(|r| !r.is_empty()) else {
        // Nothing is drawn: a camera spawned meanwhile takes its stamp with the next rect.
        if !added.is_empty() {
            backdrop.stamped = None;
        }
        return;
    };
    let window = rect.window_info();
    let window_factor = window.scale_factor;
    // The built size, not the requested one: `track_render_size` may have clamped.
    let scale_factor = window_factor * backdrop.size.x as f32 / window.physical_size.x as f32;
    // The image as well as the factor: a pure window resize rebuilds without moving the factor.
    let want = (backdrop.image.id(), scale_factor);
    for (mut camera, mut lens, global, mut frustum) in &mut views {
        let info = RenderTargetInfo {
            physical_size: backdrop.size,
            scale_factor,
        };
        keep_world_camera(&mut camera, &mut lens, global, &mut frustum, info, &rect);
    }
    let moved = backdrop.stamped != Some(want);
    if !moved && added.is_empty() {
        return;
    }
    backdrop.stamped = Some(want);
    let bias = MipBias(mip_bias(scale_factor / window_factor));
    for (entity, mut current) in &mut cameras {
        *current = RenderTarget::Image(bevy::camera::ImageRenderTarget {
            handle: backdrop.image.clone(),
            scale_factor,
        });
        commands.entity(entity).insert(bias.clone());
    }
}

/// A camera that grounds the UI pass while no world camera draws: the glue scene, the FFX model
/// frame (`0x4e6190`), which clears the screen and draws its scene under the GlueXML frames.
#[derive(Component, Clone, Copy, Default)]
pub(crate) struct SceneBackdrop;

/// Point the player-UI camera's ground pass ([`FfxBackdrop`]) at the active world camera, else at
/// the [`SceneBackdrop`]; with neither it is `None`, and the UI camera clears to transparent rather
/// than show a stale frame. The scene is named whether or not it draws: the ground takes a source
/// only on a frame it rendered, so its gate may run after this; so is, in world, the camera an
/// empty rect switched off, whose switch comes back on after this in the frame the rect does.
fn claim_backdrop(
    state: Res<State<crate::char_select::ClientState>>,
    view: Res<WorldViewRect>,
    mut dark: Local<bool>,
    cameras: Query<(Entity, &Camera), With<WorldCamera>>,
    scenes: Query<Entity, (With<SceneBackdrop>, Without<WorldCamera>)>,
    mut ui: Query<&mut FfxBackdrop, With<PlayerUiCamera>>,
) {
    let was_dark = std::mem::replace(&mut *dark, view.0.is_some_and(|r| r.is_empty()));
    let back = was_dark && !*dark && *state.get() == crate::char_select::ClientState::InWorld;
    let world = cameras
        .iter()
        .find_map(|(entity, camera)| (camera.is_active || back).then_some(entity));
    let source = world.or_else(|| scenes.iter().next());
    for mut backdrop in &mut ui {
        // Compare first: a write would trip change detection for nothing.
        if backdrop.source != source {
            backdrop.source = source;
        }
    }
}

/// Owns the world's rect, the world camera's target (the size-carrier) and the UI camera's claim on
/// the world.
pub(crate) struct WorldBackdropPlugin;

/// Render scale's change callback, clamped to [`RENDER_SCALE_RANGE`]; the backdrop and the
/// camera's factor follow together on the next frame.
pub(crate) fn on_cvar(ev: On<crate::cvars::CvarChanged>, mut scale: ResMut<RenderScale>) {
    if ev.is("renderScale") {
        scale.0 = ev
            .num()
            .clamp(*RENDER_SCALE_RANGE.start(), *RENDER_SCALE_RANGE.end());
    }
}

impl Plugin for WorldBackdropPlugin {
    fn build(&self, app: &mut App) {
        #[cfg(target_os = "macos")]
        app.init_resource::<AdaptiveScale>();
        app.add_observer(on_cvar);
        app.init_resource::<RenderScale>()
            .init_resource::<world_frame::WorldFrameSeat>()
            .add_systems(Startup, setup_backdrop.after(crate::cvars::CvarLoad))
            .add_systems(
                Update,
                // The frame's size is on the camera as it changes (`0x607c90` at `0x4f5b66`), so
                // ahead of the camera's own trace as well as of the lens.
                world_frame::size_world_view
                    .in_set(crate::game_loop::WorldStep::Camera)
                    .before(crate::player::CameraSeatSet),
            )
            // The hit test sets the lens again to the rect the drain ahead of the walk left
            // (`0x4f9e6f`), so it is read again there.
            .add_systems(
                crate::game_loop::WorldFrameWork,
                world_frame::size_world_view.before(crate::target::WorldPick),
            )
            .add_systems(
                PostUpdate,
                // The world's target, where the world render sets its viewport (`0x681f60` at
                // `0x4f905a`), ahead of its scene (`0x4f909f`).
                (track_render_size, retarget_world_camera)
                    .chain()
                    .in_set(bevy::camera::CameraUpdateSystems),
            )
            .add_systems(
                PostUpdate,
                // The ground the UI's pass draws the world on: ahead of the names (`0x4fb036`) and
                // of what the world render plays and draws.
                claim_backdrop
                    .in_set(crate::game_loop::RenderStep::World)
                    .before(crate::nameplates::NameSeat)
                    .before(benilla_world::schedule::WorldStage::Present)
                    .before(benilla_world::schedule::WorldWork::Render),
            );
    }
}

#[cfg(test)]
mod world_frame_input_tests;

#[cfg(test)]
mod world_frame_tests;

#[cfg(test)]
mod tests {
    use super::world_frame::{size_world_view, WorldFrameSeat};
    use super::*;
    use bevy::image::TextureFormatPixelInfo as _;

    /// One byte a pixel, a render attachment, never sampled.
    #[test]
    fn the_world_target_is_a_size_carrier_only() {
        let image = new_world_target(UVec2::new(320, 200));
        assert_eq!(image.texture_descriptor.format, TextureFormat::R8Unorm);
        let usage = image.texture_descriptor.usage;
        assert!(usage.contains(TextureUsages::RENDER_ATTACHMENT));
        assert!(
            !usage.contains(TextureUsages::TEXTURE_BINDING),
            "nothing samples the world's target: the UI camera's ground pass reads the view's \
             main texture, not this image"
        );
        assert_eq!(
            image.asset_usage,
            RenderAssetUsages::RENDER_WORLD,
            "the CPU copy of a texture nothing reads is dropped once the render world has it"
        );
    }

    #[test]
    fn the_ui_camera_claims_the_drawing_world_camera() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<WorldViewRect>()
            .insert_resource(State::new(crate::char_select::ClientState::InWorld))
            .add_systems(Update, claim_backdrop);
        let ui = app
            .world_mut()
            .spawn((PlayerUiCamera, FfxBackdrop::default()))
            .id();
        let world_cam = app
            .world_mut()
            .spawn((
                WorldCamera,
                Camera {
                    is_active: true,
                    ..default()
                },
            ))
            .id();
        let source = |app: &mut App| app.world().get::<FfxBackdrop>(ui).unwrap().source;
        app.update();
        assert_eq!(source(&mut app), Some(world_cam), "active: claimed");
        app.world_mut()
            .get_mut::<Camera>(world_cam)
            .unwrap()
            .is_active = false;
        app.update();
        assert_eq!(source(&mut app), None, "gated: the claim goes with it");
    }

    /// The glue scene grounds the pass while no world camera draws, and yields to one that does.
    #[test]
    fn the_scene_grounds_the_pass_until_a_world_camera_draws() {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .init_resource::<WorldViewRect>()
            .insert_resource(State::new(crate::char_select::ClientState::InWorld))
            .add_systems(Update, claim_backdrop);
        let ui = app
            .world_mut()
            .spawn((PlayerUiCamera, FfxBackdrop::default()))
            .id();
        let scene = app
            .world_mut()
            .spawn((SceneBackdrop, Camera::default()))
            .id();
        let source = |app: &mut App| app.world().get::<FfxBackdrop>(ui).unwrap().source;
        app.update();
        assert_eq!(
            source(&mut app),
            Some(scene),
            "no world: the scene is the ground"
        );
        let world_cam = app
            .world_mut()
            .spawn((
                WorldCamera,
                Camera {
                    is_active: true,
                    ..default()
                },
            ))
            .id();
        app.update();
        assert_eq!(source(&mut app), Some(world_cam), "a drawing world wins");
    }

    /// The window's factor, not `1.0`, re-stamped when the window moves to another display.
    #[test]
    fn the_world_cameras_target_carries_the_windows_scale_factor() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
            .init_asset::<Image>();
        let window = |sf: f32| {
            let mut w = Window::default();
            w.resolution.set_scale_factor(sf);
            w
        };
        app.world_mut().spawn((window(2.0), PrimaryWindow));
        app.init_resource::<RenderScale>()
            .add_systems(Startup, setup_backdrop)
            // Chained as the plugin chains them: the stamp reads the size the resize pass settled.
            .init_resource::<WorldViewRect>()
            .init_resource::<WorldFrameSeat>()
            .add_systems(
                Update,
                (size_world_view, track_render_size, retarget_world_camera).chain(),
            );
        let cam = app
            .world_mut()
            .spawn((WorldCamera, RenderTarget::default()))
            .id();
        app.update();

        let stamped = |app: &App, e: Entity| match app.world().entity(e).get::<RenderTarget>() {
            Some(RenderTarget::Image(t)) => t.scale_factor,
            _ => panic!("the world camera must target the backdrop image"),
        };
        assert_eq!(
            stamped(&app, cam),
            2.0,
            "a 2× display: the target must report the window's scale factor, or every logical \
             cursor position is read as a physical one and the pick ray misses by 2×"
        );
        // …and it follows the window across displays.
        let mut w = app.world_mut().query::<&mut Window>();
        w.single_mut(app.world_mut())
            .unwrap()
            .resolution
            .set_scale_factor(1.0);
        app.update();
        assert_eq!(
            stamped(&app, cam),
            1.0,
            "moving to a 1× display re-stamps: a stale factor is the same defect, inverted"
        );
    }

    /// A zero-size window (minimised on some platforms) still builds a legal texture.
    #[test]
    fn a_degenerate_size_still_builds_a_legal_texture() {
        let image = new_world_target(UVec2::ZERO);
        assert_eq!(image.texture_descriptor.size.width, 1);
        assert_eq!(image.texture_descriptor.size.height, 1);
        assert_eq!(
            image.data.as_ref().map(Vec::len),
            TextureFormat::R8Unorm.pixel_size().ok()
        );
    }

    /// Scale 1.0 gives the window's own numbers exactly, which every visual golden rests on.
    #[test]
    fn scale_one_reproduces_the_windows_own_numbers_exactly() {
        for px in [
            UVec2::new(1280, 720),
            UVec2::new(3200, 1800),
            UVec2::new(1601, 901), // odd on both axes, the case a `/ 2` would round
        ] {
            for sf in [1.0, 1.5, 2.0] {
                assert_eq!(
                    render_target_for(px, sf, 1.0, None),
                    (px, sf),
                    "{px} at {sf}×"
                );
            }
        }
    }

    /// `logical = image_size / scale_factor` (`bevy_camera`'s `to_logical`) stays the window's at
    /// every scale: x exact, y within one `round()`.
    #[test]
    fn every_scale_keeps_the_logical_viewport_the_windows_own() {
        for px in [UVec2::new(1280, 720), UVec2::new(3200, 1800)] {
            for sf in [1.0, 2.0] {
                let want = px.as_vec2() / sf;
                for scale in [0.25, 0.5, 0.6667, 0.75, 1.0, 1.25, 2.0, 4.0] {
                    let (size, factor) = render_target_for(px, sf, scale, None);
                    let logical = size.as_vec2() / factor;
                    assert!(
                        (logical.x - want.x).abs() < 0.001,
                        "{px} at {sf}× scaled {scale}: logical width {logical:?}, want {want:?}"
                    );
                    assert!(
                        (logical.y - want.y).abs() < 1.0,
                        "{px} at {sf}× scaled {scale}: logical height {logical:?}, want {want:?}"
                    );
                }
            }
        }
    }

    /// The ceiling clamps the ratio, keeping the aspect, and binds on a huge window at 1.0 too.
    #[test]
    fn the_axis_ceiling_shrinks_the_picture_it_does_not_reshape_it() {
        let px = UVec2::new(3840, 2160);
        let (size, _) = render_target_for(px, 1.0, 4.0, None);
        assert_eq!(size.x, MAX_RENDER_AXIS);
        let aspect = |v: UVec2| v.x as f32 / v.y as f32;
        assert!(
            (aspect(size) - aspect(px)).abs() < 0.001,
            "aspect kept: {size}"
        );
        // …and the clamp is not render scale's alone.
        let huge = UVec2::new(10240, 4320);
        let (size, _) = render_target_for(huge, 1.0, 1.0, None);
        assert!(
            size.x <= MAX_RENDER_AXIS && size.y <= MAX_RENDER_AXIS,
            "{size}"
        );
        assert!(
            (aspect(size) - aspect(huge)).abs() < 0.001,
            "aspect kept: {size}"
        );
    }

    #[test]
    fn the_mip_bias_is_log2_below_one_and_nothing_above_it() {
        assert!((mip_bias(0.5) - -1.0).abs() < 1e-6);
        assert!((mip_bias(0.25) - -2.0).abs() < 1e-6);
        assert_eq!(
            mip_bias(1.0),
            0.0,
            "off must be exactly off — 0.0, not -0.0's cousin"
        );
        assert_eq!(mip_bias(2.0), 0.0);
        assert_eq!(mip_bias(4.0), 0.0);
    }

    /// The id moves, the old asset is removed, and the camera is re-stamped onto the new image.
    #[test]
    fn a_rebuilt_backdrop_is_a_new_asset_and_the_camera_follows_it() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
            .init_asset::<Image>();
        let mut w = Window::default();
        w.resolution.set_scale_factor(2.0);
        app.world_mut().spawn((w, PrimaryWindow));
        app.insert_resource(RenderScale(1.0))
            .add_systems(Startup, setup_backdrop)
            .init_resource::<WorldViewRect>()
            .init_resource::<WorldFrameSeat>()
            .add_systems(
                Update,
                (size_world_view, track_render_size, retarget_world_camera).chain(),
            );
        let cam = app
            .world_mut()
            .spawn((WorldCamera, RenderTarget::default()))
            .id();
        app.update();
        let first = app.world().resource::<WorldBackdrop>().image.id();

        // Move the render scale while the world is up.
        app.insert_resource(RenderScale(0.5));
        app.update();

        let second = app.world().resource::<WorldBackdrop>().image.id();
        assert_ne!(
            first, second,
            "a rebuilt backdrop is a NEW GPU texture, so it must be a new AssetId — \
             the same id hands `ui_pass` back a bind group pointing at the retired texture"
        );
        assert!(
            !app.world().resource::<Assets<Image>>().contains(first),
            "the retired image must be removed, not merely dropped: a cached material still \
             holds a strong handle to it"
        );
        match app.world().entity(cam).get::<RenderTarget>() {
            Some(RenderTarget::Image(t)) => assert_eq!(
                t.handle.id(),
                second,
                "the camera must be re-stamped onto the new image"
            ),
            _ => panic!("the world camera must target the backdrop image"),
        }
    }

    /// A pure window resize moves the image without moving the scale factor.
    #[test]
    fn a_window_resize_restamps_the_camera_even_though_the_factor_does_not_move() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
            .init_asset::<Image>();
        let mut w = Window::default();
        w.resolution.set_scale_factor(2.0);
        let win = app.world_mut().spawn((w, PrimaryWindow)).id();
        app.insert_resource(RenderScale(1.0))
            .add_systems(Startup, setup_backdrop)
            .init_resource::<WorldViewRect>()
            .init_resource::<WorldFrameSeat>()
            .add_systems(
                Update,
                (size_world_view, track_render_size, retarget_world_camera).chain(),
            );
        let cam = app
            .world_mut()
            .spawn((WorldCamera, RenderTarget::default()))
            .id();
        app.update();
        let before = match app.world().entity(cam).get::<RenderTarget>() {
            Some(RenderTarget::Image(t)) => (t.handle.id(), t.scale_factor),
            _ => panic!("the world camera must target the backdrop image"),
        };

        app.world_mut()
            .entity_mut(win)
            .get_mut::<Window>()
            .expect("the primary window")
            .resolution
            .set(640.0, 400.0);
        app.update();

        let after = match app.world().entity(cam).get::<RenderTarget>() {
            Some(RenderTarget::Image(t)) => (t.handle.id(), t.scale_factor),
            _ => panic!("the world camera must target the backdrop image"),
        };
        assert_ne!(before.0, after.0, "the resize must re-point the camera");
        assert!(
            (before.1 - after.1).abs() < 1e-6,
            "at scale 1.0 the factor is the window's own and does not move on a resize — \
             which is exactly why the re-stamp cannot be gated on it alone: {} vs {}",
            before.1,
            after.1
        );
        assert!(
            app.world().resource::<Assets<Image>>().contains(after.0),
            "the camera must point at an image that still exists"
        );
    }

    /// A half-scale world on a 2× display: a half-size image, a factor of 1.0, `MipBias(-1)`.
    #[test]
    fn a_half_scale_world_halves_the_image_the_factor_and_the_mip() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
            .init_asset::<Image>();
        let mut w = Window::default();
        w.resolution.set_scale_factor(2.0);
        let px = window_physical_size(&w);
        app.world_mut().spawn((w, PrimaryWindow));
        app.insert_resource(RenderScale(0.5))
            .add_systems(Startup, setup_backdrop)
            .init_resource::<WorldViewRect>()
            .init_resource::<WorldFrameSeat>()
            .add_systems(
                Update,
                (size_world_view, track_render_size, retarget_world_camera).chain(),
            );
        let cam = app
            .world_mut()
            .spawn((WorldCamera, RenderTarget::default()))
            .id();
        app.update();

        let backdrop = app.world().resource::<WorldBackdrop>();
        assert_eq!(backdrop.size, UVec2::new(px.x / 2, px.y / 2));
        match app.world().entity(cam).get::<RenderTarget>() {
            Some(RenderTarget::Image(t)) => assert!(
                (t.scale_factor - 1.0).abs() < 1e-6,
                "half the pixels at half the factor is the same logical viewport: {}",
                t.scale_factor
            ),
            _ => panic!("the world camera must target the backdrop image"),
        }
        let bias = app.world().entity(cam).get::<MipBias>().expect("a bias");
        assert!(
            (bias.0 - -1.0).abs() < 1e-6,
            "half scale owes one mip level: {}",
            bias.0
        );
    }
    #[test]
    fn fullscreen_preserves_projection_at_other_aspects_and_small_modes() {
        let px = UVec2::new(5120, 2880);
        let (size, factor) = render_target_for(px, 2., 1., Some(UVec2::new(1024, 768)));
        assert_eq!(size, UVec2::new(1024, 576));
        assert_eq!(size.as_vec2() / factor, px.as_vec2() / 2.);
        let low = UVec2::new(1280, 720);
        assert_eq!(
            render_target_for(UVec2::new(7680, 4320), 2., 1., Some(low)).0,
            low
        );
        assert_eq!(
            render_target_for(px, 2., 4., Some(px)).0,
            UVec2::new(8192, 4608)
        );
    }

    #[test]
    fn fullscreen_uses_the_selected_world_pixels_and_keeps_retina_picking() {
        use crate::video::VideoConfig;
        use bevy::window::{MonitorSelection, WindowMode};
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, bevy::asset::AssetPlugin::default()))
            .init_asset::<Image>();
        let mut window = Window {
            mode: WindowMode::BorderlessFullscreen(MonitorSelection::Primary),
            ..default()
        };
        window.resolution.set_scale_factor(2.);
        window.resolution.set_physical_resolution(5120, 2880);
        let win = app.world_mut().spawn((window, PrimaryWindow)).id();
        let camera = app
            .world_mut()
            .spawn((WorldCamera, RenderTarget::default()))
            .id();
        let four_k = UVec2::new(3840, 2160);
        app.insert_resource(VideoConfig {
            resolution: Some(four_k),
            ..default()
        })
        .insert_resource(RenderScale(1.0))
        .add_systems(Startup, setup_backdrop)
        .init_resource::<WorldViewRect>()
        .init_resource::<WorldFrameSeat>()
        .add_systems(
            Update,
            (size_world_view, track_render_size, retarget_world_camera).chain(),
        );
        let check = |app: &mut App, expected: UVec2| {
            app.update();
            let world = app.world();
            let w = world.get::<Window>(win).unwrap();
            let backdrop = world.resource::<WorldBackdrop>();
            assert_eq!(backdrop.size, expected);
            let RenderTarget::Image(t) = world.get::<RenderTarget>(camera).unwrap() else {
                panic!()
            };
            assert_eq!(t.handle.id(), backdrop.image.id());
            assert_eq!(
                world
                    .resource::<Assets<Image>>()
                    .get(&t.handle)
                    .unwrap()
                    .size(),
                expected
            );
            assert_eq!(expected.as_vec2() / t.scale_factor, w.resolution.size());
            assert_eq!(window_physical_size(w), UVec2::new(5120, 2880));
        };
        check(&mut app, four_k);
        assert_eq!(
            app.world().get::<MipBias>(camera).unwrap().0,
            0.75_f32.log2()
        );
        // The OS window never resizes when Apply only changes the selected mode.
        app.world_mut().resource_mut::<VideoConfig>().resolution = Some(UVec2::new(2560, 1440));
        check(&mut app, UVec2::new(2560, 1440));
        app.insert_resource(RenderScale(0.5));
        check(&mut app, UVec2::new(1280, 720));
        app.insert_resource(RenderScale(1.0));
        app.world_mut().resource_mut::<VideoConfig>().resolution = None;
        check(&mut app, UVec2::new(5120, 2880));
        app.world_mut().resource_mut::<VideoConfig>().resolution = Some(four_k);
        app.world_mut().get_mut::<Window>(win).unwrap().mode = WindowMode::Windowed;
        check(&mut app, UVec2::new(5120, 2880));
        app.world_mut().get_mut::<Window>(win).unwrap().mode =
            WindowMode::BorderlessFullscreen(MonitorSelection::Current);
        check(&mut app, four_k);
    }
}
