//! A kart on screen. The one being driven and the other players' are the same thing here, and
//! [`KartBuilder::spawn`] is the one place that makes either: a root entity with the model's parts
//! and wheels, which [`KartMotion`] poses from the sim's kart of its [`KartSlot`], and the
//! effects that go with it (flames, exhaust, sparks, masks). Those are entities of their own
//! that follow the kart they are [`Attached`] to, and every system that draws one reads the
//! kart's slot from there. (Shadows and tire marks are one mesh for all karts: `shadow.rs`,
//! `skid.rs`.) Where a kart differs is only its render layer.
//! What of it is its racer's own (the [`Body`]) is its sim driver's racer: [`follow_racer`].

use bevy::ecs::system::SystemParam;
use std::sync::Arc;
use std::time::Duration;

use bevy::camera::visibility::RenderLayers;
use bevy::prelude::*;
use loader::icons::Icon;
use loader::model::{Frame, ModelHeader};
use loader::vram::Vram;
use render::mesh::{self, PARTS, SCALE};
use vehicle::shadow::{GroundShadow, ground_shadow};

use crate::assets::Kit;
use crate::drive::{Kart, Pose, animation_pose, pose_of};
use crate::subtract::SubtractMaterial;

/// The slot in the race of the kart a root entity draws. (Ours follows `Sim::own`.)
#[derive(Component, Clone, Copy)]
pub struct KartSlot(pub usize);

/// Ties an effect to the kart entity it belongs to: it is despawned with it (by [`reap`]).
#[derive(Component, Clone, Copy)]
pub struct Attached(pub Entity);

/// Despawns the effects of karts that are gone.
pub fn reap(
    attached: Query<(Entity, &Attached)>,
    karts: Query<(), With<KartSlot>>,
    mut commands: Commands,
) {
    for (entity, Attached(kart)) in &attached {
        if !karts.contains(*kart) {
            commands.entity(entity).try_despawn();
        }
    }
}

/// How far a kart is drawn from where the sim has it, the turn of it and the squash and stretch:
/// what a rollback moved the kart by, which fades away in the ticks after instead of showing as a
/// jump.
#[derive(Clone, Copy)]
struct Offset {
    translation: Vec3,
    rotation: Quat,
    /// A factor on the scale (a landing's squash that the sim had and no longer has, say).
    scale: Vec3,
}

/// The most a rollback's offset scales a kart by, either way: a kart squished flat has a scale of
/// next to nothing, which is no factor to ease from.
const OFFSET_SCALE_MAX: f32 = 4.0;

impl Offset {
    const NONE: Offset = Offset {
        translation: Vec3::ZERO,
        rotation: Quat::IDENTITY,
        scale: Vec3::ONE,
    };

    /// The offset a tick later, `ease` of it being left.
    fn faded(self, ease: f32) -> Offset {
        Offset {
            translation: self.translation * ease,
            rotation: Quat::IDENTITY.slerp(self.rotation, ease),
            scale: Vec3::ONE.lerp(self.scale, ease),
        }
    }
}

/// How the offset of a rollback fades (`/net smoothing`): the time until a tenth of it is left.
/// It is for the drawing only, and every client sets its own.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq)]
pub enum Smoothing {
    /// Follows the round trip to the kart's player: the later their pads, the bigger the
    /// correction, and the longer it takes to fade.
    #[default]
    Ping,
    /// Follows how many ticks the rollbacks of the kart replayed lately, which is how late its
    /// pads really are (the tick and the clocks count, not only the network). The rollback does
    /// not say whose pad it was, so every remote kart gets the same figure from it.
    Replay,
    Fixed(Duration),
}

impl std::fmt::Display for Smoothing {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            Smoothing::Ping => write!(f, "ping"),
            Smoothing::Replay => write!(f, "replay"),
            Smoothing::Fixed(d) => write!(f, "{} ms", d.as_millis()),
        }
    }
}

/// How the fade by ping follows the round trip: that many round trips, within the bounds, and
/// what a player with no ping yet gets.
const PING_ROUND_TRIPS: f32 = 1.5;
const PING_MIN: Duration = Duration::from_millis(100);
const PING_MAX: Duration = Duration::from_millis(330);
const PING_UNKNOWN: Duration = Duration::from_millis(200);

/// The fade by replays: the ticks replayed on average, and one more, within the bounds. The
/// average moves this much towards each new rollback, and starts at `REPLAY_START` ticks.
const REPLAY_MIN: Duration = Duration::from_millis(66);
const REPLAY_MAX: Duration = Duration::from_millis(330);
const REPLAY_WEIGHT: f32 = 0.3;
const REPLAY_START: f32 = 2.0;

/// What is left of an offset when its fade is over.
const EASE_LEFT: f32 = 0.1;

impl Smoothing {
    /// How much of an offset is left after a tick, for a kart whose player is `ping` away and
    /// whose rollbacks replayed `replayed` ticks on average. Under a tick of fade it is gone in
    /// one: the old jump, spread over the tick.
    pub fn ease(self, ping: Option<Duration>, replayed: f32) -> f32 {
        let tick = Duration::from_secs_f64(1.0 / crate::GAME_TICK_HZ);
        let duration = match self {
            Smoothing::Fixed(d) => d,
            Smoothing::Ping => ping.map_or(PING_UNKNOWN, |rtt| {
                rtt.mul_f32(PING_ROUND_TRIPS).clamp(PING_MIN, PING_MAX)
            }),
            Smoothing::Replay => tick.mul_f32(replayed + 1.0).clamp(REPLAY_MIN, REPLAY_MAX),
        };
        let ticks = duration.as_secs_f32() * crate::GAME_TICK_HZ as f32;
        if ticks < 1.0 {
            0.0
        } else {
            EASE_LEFT.powf(1.0 / ticks)
        }
    }
}

/// A rollback moves a kart at least this far (render units) before it is taken for a jump of
/// the kart itself (a mask grab, a respawn) and not a late pad; the more ticks it replays and the
/// faster the kart goes, the further a late pad can move it.
const EASE_MIN_DISTANCE: f32 = 4.0;
const EASE_TRAVEL_FACTOR: f32 = 3.0;

/// What the drawing of a kart takes from its sim, pushed once per game tick.
#[derive(Component, Clone)]
pub struct KartMotion {
    previous: Pose,
    current: Pose,
    /// What was added to each of the two poses to draw them.
    previous_offset: Offset,
    offset: Offset,
    /// How much of the offset is left after a tick (see [`Smoothing::ease`]).
    ease: f32,
    /// The ticks that the rollbacks of the kart replayed, on average.
    replayed_average: f32,
    /// `Driver::wheelRotation`: the front wheels' steering.
    pub wheel_rotation: i16,
    /// `Driver::hazardTimer`: the wheels wobble with it.
    pub hazard_timer: i16,
    /// The instance scale: the squash and stretch the wheels follow.
    pub inst_scale: [i32; 3],
    /// `Driver::animIndex` and `animFrame`: which pose of the model to show.
    animation: (u8, i16),
    /// The same one tick earlier, to blend from.
    previous_animation: (u8, i16),
    /// The frame a rollback took away (the one shown before it), faded out over the next ticks
    /// as the offset is.
    held: Option<HeldFrame>,
    /// The ground shadow at the last two ticks.
    shadow_previous: Option<GroundShadow>,
    shadow_current: Option<GroundShadow>,
    /// The kart is not drawn: a plant has eaten it (`HIDE_MODEL`).
    hidden: bool,
    /// The kart is burnt (`Driver::burnTimer`): its body and driver are black.
    pub(crate) burnt: bool,
}

/// The frame shown before a rollback changed the animation, and how much of it is drawn over
/// the sim's: at the last tick and at the latest.
#[derive(Clone, Copy)]
struct HeldFrame {
    frame: (u8, i16),
    previous_weight: f32,
    weight: f32,
}

/// A held frame weighs less than this and is dropped; one weighs more than this and a new
/// rollback does not take its place (what is drawn is mostly the held frame still).
const HELD_DROP: f32 = 0.01;
const HELD_KEEP: f32 = 0.5;

/// What [`KartMotion::blend`] says to draw: two frames of the sim and how far between them, and a
/// frame a rollback took away with how much of it goes over those.
pub(crate) struct Blend {
    pub(crate) from: (u8, i16),
    pub(crate) to: (u8, i16),
    pub(crate) t: f32,
    pub(crate) held: Option<((u8, i16), f32)>,
}

/// The furthest apart two ticks' frames of an animation can be and still be blended: an
/// animation plays on a frame or two a tick, so more is a jump (a new animation, a wrap round
/// to the first frame) that must not be blended through.
const MAX_BLEND_FRAMES: i16 = 4;

impl KartMotion {
    pub fn new(kart: &race::Kart) -> KartMotion {
        let pose = pose_of(&kart.driver);
        KartMotion {
            previous: pose,
            current: pose,
            previous_offset: Offset::NONE,
            offset: Offset::NONE,
            ease: 0.0,
            replayed_average: REPLAY_START,
            wheel_rotation: 0,
            hazard_timer: 0,
            inst_scale: [0; 3],
            animation: (0, 0),
            previous_animation: (0, 0),
            held: None,
            shadow_previous: None,
            shadow_current: None,
            hidden: false,
            burnt: false,
        }
        .pushed(kart)
        .settled()
    }

    fn pushed(mut self, kart: &race::Kart) -> KartMotion {
        let d = &kart.driver;
        self.shadow_current = ground_shadow(d, &mut kart.coll.gte.clone());
        self.wheel_rotation = d.wheel_rotation;
        self.hazard_timer = d.hazard_timer;
        self.inst_scale = [d.inst_scale_x, d.inst_scale_y, d.inst_scale_z].map(i32::from);
        self.animation = (d.anim_index, d.anim_frame);
        self.hidden = d.phys_state == vehicle::PhysState::PlantEaten || vehicle::bot::hidden(d);
        self.burnt = d.burn_timer != 0;
        self
    }

    /// The kart is not drawn (a plant has eaten it).
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    /// No animation or shadow to blend from.
    fn settled(mut self) -> KartMotion {
        self.previous_animation = self.animation;
        self.shadow_previous = self.shadow_current;
        self
    }

    /// The kart after a tick.
    pub fn push(&mut self, kart: &race::Kart) {
        let previous = self.current;
        *self = KartMotion {
            previous,
            current: pose_of(&kart.driver),
            previous_offset: self.offset,
            offset: self.offset.faded(self.ease),
            previous_animation: self.animation,
            held: self
                .held
                .map(|h| HeldFrame {
                    previous_weight: h.weight,
                    weight: h.weight * self.ease,
                    ..h
                })
                .filter(|h| h.previous_weight >= HELD_DROP),
            shadow_previous: self.shadow_current,
            ..*self
        }
        .pushed(kart);
    }

    /// The kart was put somewhere else: it does not travel there.
    pub fn reset(&mut self, kart: &race::Kart) {
        *self = KartMotion::new(kart);
    }

    /// The ticks that the rollbacks of the kart replayed, on average.
    pub fn replayed_average(&self) -> f32 {
        self.replayed_average
    }

    /// How the offsets of the next ticks fade (see [`Smoothing::ease`]).
    pub fn set_ease(&mut self, ease: f32) {
        self.ease = ease;
    }

    /// A rollback of `replayed` ticks put the kart right: it was at `predicted` (the pose of the
    /// tick the sim was at) and the sim has it elsewhere now, as `kart` says. The drawing stays
    /// where it was and eases to the new place over the next ticks, unless the kart was moved too
    /// far for that.
    pub fn absorb(&mut self, predicted: &Pose, kart: &race::Kart, replayed: u32) {
        self.replayed_average += (replayed as f32 - self.replayed_average) * REPLAY_WEIGHT;
        let now = pose_of(&kart.driver);
        let per_tick = self.current.translation.distance(self.previous.translation);
        let furthest = EASE_MIN_DISTANCE.max(EASE_TRAVEL_FACTOR * per_tick * replayed as f32);
        if predicted.translation.distance(now.translation) > furthest {
            let average = self.replayed_average;
            self.reset(kart);
            self.replayed_average = average;
            return;
        }
        let ratio = (predicted.scale / now.scale)
            .clamp(Vec3::splat(1.0 / OFFSET_SCALE_MAX), Vec3::splat(OFFSET_SCALE_MAX));
        self.offset = Offset {
            translation: self.offset.translation + predicted.translation - now.translation,
            rotation: self.offset.rotation * predicted.rotation * now.rotation.inverse(),
            scale: (self.offset.scale * ratio)
                .clamp(Vec3::splat(1.0 / OFFSET_SCALE_MAX), Vec3::splat(OFFSET_SCALE_MAX)),
        };
        // The frame that was shown goes on showing, and fades to the sim's. (The next push makes
        // the sim's frames far apart, which are not blended: the held frame covers that.)
        let corrected = (kart.driver.anim_index, kart.driver.anim_frame);
        if corrected != self.animation && self.held.is_none_or(|h| h.weight < HELD_KEEP) {
            self.held = Some(HeldFrame {
                frame: self.animation,
                previous_weight: 1.0,
                weight: 1.0,
            });
        }
    }

    /// How far a rollback's offset moves the drawing from where the sim has the kart, `t` of the
    /// way through the tick: what [`KartMotion::pose`] adds to the translation.
    pub fn eased_offset(&self, t: f32) -> Vec3 {
        self.previous_offset
            .translation
            .lerp(self.offset.translation, t)
    }

    /// Between the last two ticks, `t` of the way to the latest.
    pub fn pose(&self, t: f32) -> Pose {
        let (from, to) = (&self.previous_offset, &self.offset);
        Pose {
            translation: (self.previous.translation + from.translation)
                .lerp(self.current.translation + to.translation, t),
            rotation: (from.rotation * self.previous.rotation)
                .slerp(to.rotation * self.current.rotation, t),
            scale: (self.previous.scale * from.scale).lerp(self.current.scale * to.scale, t),
        }
    }
}

impl KartMotion {
    /// The ground shadow between the last two ticks (`t` of the way to the latest): its centre,
    /// orientation and the height that scales it.
    pub fn shadow(&self, t: f32) -> Option<(Vec3, Mat3, f32)> {
        let now = self.shadow_current?;
        let before = self.shadow_previous.unwrap_or(now);
        let place = |s: &GroundShadow| Vec3::new(s.x as f32, s.y as f32, s.z as f32) * SCALE;
        let orient = |s: &GroundShadow| {
            let column = |c: usize| {
                Vec3::new(
                    s.axes.m[0][c] as f32,
                    s.axes.m[1][c] as f32,
                    s.axes.m[2][c] as f32,
                ) / 4096.0
            };
            let (up, forward) = (column(1).normalize_or_zero(), column(2).normalize_or_zero());
            Quat::from_mat3(&Mat3::from_cols(up.cross(forward), up, forward))
        };
        // (The ground does not move with a rollback's offset, but where the kart is drawn does.)
        let eased = self.eased_offset(t);
        Some((
            place(&before).lerp(place(&now), t) + Vec3::new(eased.x, 0.0, eased.z),
            Mat3::from_quat(orient(&before).slerp(orient(&now), t)),
            before.height as f32 + (now.height - before.height) as f32 * t,
        ))
    }

    /// The frames to show and how far from the first to the second, `t` of the way through the
    /// tick. Frames of different animations, or far apart, are not blended: the latest shows.
    /// Over them goes the frame a rollback took away, if it has not faded yet.
    pub(crate) fn blend(&self, t: f32) -> Blend {
        let (from, to) = (self.previous_animation, self.animation);
        let (from, t_frames) =
            if from.0 == to.0 && (to.1 - from.1).abs() <= MAX_BLEND_FRAMES && from != to {
                (from, t)
            } else {
                (to, 0.0)
            };
        let held = self.held.and_then(|h| {
            let weight = h.previous_weight + (h.weight - h.previous_weight) * t;
            (h.frame != to || from != to).then_some((h.frame, weight))
        });
        Blend {
            from,
            to,
            t: t_frames,
            held,
        }
    }

    /// The instance's squash and stretch as drawn (the wheels follow it): the sim's, with what is
    /// left of a rollback's offset.
    pub fn drawn_inst_scale(&self) -> [i32; 3] {
        let factor = self.offset.scale.to_array();
        std::array::from_fn(|a| (self.inst_scale[a] as f32 * factor[a]).round() as i32)
    }
}

/// The kart model's faces, to pose as [`KartMotion`] says: steering plays a frame that matches
/// the wheel, a jump or a spin-out others. Only where the GPU can't do it (`bodies.rs`).
#[derive(Component)]
pub struct KartRig {
    header: ModelHeader,
    pub(crate) parts: [Option<Handle<Mesh>>; PARTS],
    /// The blend on the mesh: two frames and the bits of how far between them, and the held
    /// frame with the bits of its weight.
    shown: Option<((u8, i16), (u8, i16), u32, Option<((u8, i16), u32)>)>,
    /// Whether the vertex colours are the burnt black ones.
    burnt: bool,
    /// A ghost's: its colours are greyed whenever they are written.
    fade: Option<crate::ghost::Fade>,
}

/// What of a kart is its racer's own (the model's parts, the wheels), which [`rebody`] puts
/// another racer's in place of, and the layer they are in.
///
/// [`rebody`]: KartBuilder::rebody
#[derive(Component)]
pub(crate) struct Body {
    pub(crate) character: usize,
    pub(crate) layer: usize,
}

/// The instance scale a body's mesh is made at.
pub(crate) const BODY_SCALE: [i16; 3] = [render::wheels::DRIVER_INSTANCE_SCALE as i16; 3];

/// The pose of a model that nothing animates.
pub(crate) fn rest_frame(header: &ModelHeader) -> &Frame {
    header
        .animations
        .first()
        .map(|a| &a.frames[a.frames.len() / 2])
        .or(header.static_frame.as_ref())
        .expect("racer model has a pose")
}

/// The mesh of a body at rest, greyed for a ghost.
pub(crate) fn body_mesh(
    header: &ModelHeader,
    vram: &Vram,
    fade: Option<crate::ghost::Fade>,
) -> mesh::ModelMesh {
    let mut data = mesh::model_mesh(header, rest_frame(header), vram, BODY_SCALE);
    if let Some(fade) = fade {
        fade.rgba(&mut data.atlas.rgba);
        for part in &mut data.parts {
            part.colors.iter_mut().for_each(|c| *c = fade.color(*c));
        }
    }
    data
}

/// The alpha mode of a ghost's depth-only twins.
pub(crate) const GHOST_TWIN: AlphaMode = AlphaMode::Mask(0.5);

/// The alpha mode of the occluders. Opaque, not masked like the bodies: a phase is binned by
/// pipeline, not sorted by depth, so a masked twin could come after the body it should hide, which
/// it cannot unpaint. The opaque phase goes first.
pub(crate) const OCCLUDER: AlphaMode = AlphaMode::Opaque;

/// What the depth-only twins of a body are made from ([`KartBuilder::depth_twins`]).
enum BodyParts {
    /// The GPU poses it (`bodies.rs`).
    Posed(crate::bodies::Spawned),
    /// It has meshes of its own.
    Own([Option<Handle<Mesh>>; PARTS], StandardMaterial),
}

/// Everything that makes a kart: the assets of its pieces and the means to spawn them.
#[derive(SystemParam)]
pub struct KartBuilder<'w, 's> {
    pub commands: Commands<'w, 's>,
    bodies: crate::bodies::Bodies<'w>,
    images: ResMut<'w, Assets<Image>>,
    meshes: ResMut<'w, Assets<Mesh>>,
    materials: ResMut<'w, Assets<StandardMaterial>>,
    subtract_materials: ResMut<'w, Assets<SubtractMaterial>>,
    wheel_materials: ResMut<'w, Assets<crate::wheels::WheelMaterial>>,
    depth_materials: ResMut<'w, Assets<crate::ghost::DepthOnlyMaterial>>,
    billboard_materials: ResMut<'w, Assets<crate::billboard::BillboardMaterial>>,
    billboard_subtract_materials: ResMut<'w, Assets<crate::billboard::BillboardSubtractMaterial>>,
    textures: Res<'w, crate::Textures>,
    parts: Res<'w, crate::KartParts>,
    kits: ResMut<'w, crate::Kits>,
    masks: Res<'w, crate::mask::MaskModels>,
    shields: Res<'w, crate::shield::ShieldModels>,
}

impl KartBuilder<'_, '_> {
    /// The kit of `character`'s karts.
    pub fn kit(&mut self, character: usize) -> Arc<Kit> {
        self.kits.get(character)
    }

    /// `kit`'s wheel sprites: the shared ones, if it has wheels.
    fn wheels<'a>(parts: &'a crate::KartParts, kit: &Kit) -> &'a [Icon] {
        if kit.wheels { &parts.wheels } else { &[] }
    }

    /// The body of a kart of `kit` on `root`: the model's parts and the wheels, in render layer
    /// `layer`. The model faces along +Z, like a driver's heading. `rigged`, a [`KartMotion`]
    /// poses it.
    fn body_on(
        &mut self,
        root: Entity,
        kit: &Kit,
        layer: usize,
        rigged: bool,
        fade: Option<crate::ghost::Fade>,
    ) -> BodyParts {
        let vram = &self.textures.vram;
        let wheel_icons = Self::wheels(&self.parts, kit);
        if !wheel_icons.is_empty() {
            crate::wheels::spawn(
                &mut self.commands,
                &mut self.images,
                &mut self.meshes,
                &mut self.wheel_materials,
                wheel_icons,
                vram,
                root,
                layer,
                fade,
            );
        }
        let posed = if rigged {
            self.bodies.spawn(
                root,
                kit,
                fade,
                vram,
                layer,
                &mut self.commands,
                &mut self.images,
                &mut self.meshes,
            )
        } else {
            None
        };
        let beside = crate::bodies::cpu_beside();
        let posed = match posed {
            Some(spawned) if !beside => return BodyParts::Posed(spawned),
            posed => posed,
        };
        let header = &kit.model.headers[0];
        let data = body_mesh(header, vram, fade);
        let base = crate::kart_material(data.atlas, &mut self.images);
        let corners = data.parts.iter().flat_map(|part| &part.positions);
        let half_width = corners.map(|p| p[0].abs()).fold(0.0, f32::max);
        let aside = if posed.is_some() { 2.2 * half_width } else { 0.0 };
        let parts = crate::spawn_faded_parts(
            data.parts,
            &base,
            Transform::from_xyz(aside, 0.0, 0.0),
            Some(root),
            &mut self.commands,
            &mut self.meshes,
            &mut self.materials,
            &mut self.subtract_materials,
            layer,
            fade.map(|f| f.alpha),
        );
        if rigged {
            self.commands.entity(root).insert(KartRig {
                header: header.clone(),
                parts: parts.clone(),
                shown: None,
                burnt: false,
                fade,
            });
        }
        match posed {
            Some(spawned) => BodyParts::Posed(spawned),
            None => BodyParts::Own(parts, base),
        }
    }

    /// A kart of `kit` at `placement`. With a `sim` (the slot it draws and that slot's kart) it
    /// is driven, and has its effects; without, it is the model alone. Ours and the others' go
    /// through here alike. `ours` is the one difference: our kart is the [`Kart`], and so it
    /// is drawn over the track (in [`crate::KART_LAYER`]), while the others' are in the world's
    /// layer, where the walls hide them.
    pub fn spawn(
        &mut self,
        kit: &Kit,
        placement: Transform,
        ours: bool,
        sim: Option<(usize, &race::Kart)>,
    ) -> Entity {
        let layer = if ours { crate::KART_LAYER } else { 0 };
        self.spawn_in(kit, placement, ours, layer, sim)
    }

    /// [`spawn`](Self::spawn) with the kart (and what goes with it) in `layer`: the kart of a
    /// local player that is not the first is in a layer of its own (`crate::player_layer`), which
    /// the camera over that player's picture draws, and the other players' main cameras as well.
    pub fn spawn_in(
        &mut self,
        kit: &Kit,
        placement: Transform,
        ours: bool,
        layer: usize,
        sim: Option<(usize, &race::Kart)>,
    ) -> Entity {
        let kart = self.commands.spawn((placement, Visibility::default())).id();
        if let Some((_, sim)) = sim {
            self.commands.entity(kart).insert(KartMotion::new(sim));
        }
        let parts = self.body_on(kart, kit, layer, sim.is_some(), None);
        self.commands.entity(kart).insert(Body {
            character: kit.character,
            layer,
        });
        self.occluders(kart, layer, parts);
        let vram = &self.textures.vram;
        if ours {
            self.commands.entity(kart).insert(Kart);
        }
        let Some((slot, _)) = sim else {
            return kart;
        };
        self.commands.entity(kart).insert(KartSlot(slot));
        crate::flame::spawn(
            &mut self.commands,
            &mut self.images,
            &mut self.meshes,
            &mut self.materials,
            &mut self.subtract_materials,
            &self.parts.flames,
            vram,
            kart,
            layer,
        );
        // (The karts in the world's layer share theirs, `exhaust::spawn_shared`.)
        if layer != 0
            && let Some(icon) = &self.parts.smoke
        {
            let water = crate::exhaust::water_icons(&self.textures.dram);
            crate::exhaust::spawn(
                &mut self.commands,
                &mut self.images,
                &mut self.meshes,
                &mut self.billboard_materials,
                &mut self.billboard_subtract_materials,
                icon,
                &water,
                vram,
                kart,
                layer,
            );
        }
        if let Some(masks) = &self.masks.0 {
            crate::mask::spawn(
                masks,
                vram,
                kart,
                layer,
                &mut self.commands,
                &mut self.images,
                &mut self.meshes,
                &mut self.materials,
                &mut self.subtract_materials,
            );
        }
        if let Some(shields) = &self.shields.0 {
            crate::shield::spawn(
                shields,
                vram,
                kart,
                layer,
                &mut self.commands,
                &mut self.images,
                &mut self.meshes,
                &mut self.materials,
                &mut self.subtract_materials,
            );
        }
        kart
    }

    /// The kart of a solo run's ghost (`ghost.rs`) where `kart` is: see-through and greyed, in
    /// the world's layer, driven by its [`KartMotion`] but in no [`KartSlot`], and with none of
    /// the effects (they all go by the slot).
    pub fn spawn_ghost(
        &mut self,
        kit: &Kit,
        kart: &race::Kart,
        fade: crate::ghost::Fade,
    ) -> Entity {
        let root = self
            .commands
            .spawn((Transform::default(), Visibility::default(), KartMotion::new(kart)))
            .id();
        let parts = self.body_on(root, kit, 0, true, Some(fade));
        // (Add and subtract parts are glows: they stay see-through to the rest of the ghost.)
        self.depth_twins(root, parts, GHOST_TWIN, RenderLayers::layer(0));
        root
    }

    /// Depth-only twins of the solid parts of the body on `root`, in `layers`. They share the
    /// parts' meshes, so [`follow_racer`] takes them for parts and replaces them with the body.
    fn depth_twins(
        &mut self,
        root: Entity,
        parts: BodyParts,
        alpha_mode: AlphaMode,
        layers: RenderLayers,
    ) {
        let (parts, base) = match parts {
            // (`bodies.rs` picked the same `alpha_mode`, by whether it is a ghost's.)
            BodyParts::Posed(spawned) => {
                spawned.spawn_twins(root, &layers, &mut self.commands);
                return;
            }
            BodyParts::Own(parts, base) => (parts, base),
        };
        let material = self.depth_materials.add(crate::ghost::DepthOnlyMaterial {
            base: StandardMaterial {
                alpha_mode,
                ..base
            },
            extension: crate::ghost::DepthOnly {},
        });
        for part in [mesh::Part::Opaque, mesh::Part::Average] {
            if let Some(handle) = &parts[part as usize] {
                self.commands.spawn((
                    Mesh3d(handle.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::default(),
                    layers.clone(),
                    ChildOf(root),
                ));
            }
        }
    }

    /// The twins of a body in `layer` that hide the local players' karts it is in front of: on
    /// the overlay camera of every local player but the one whose kart it is.
    fn occluders(&mut self, root: Entity, layer: usize, parts: BodyParts) {
        let layers: Vec<usize> = (0..crate::drive::MAX_PLAYERS)
            .filter(|&view| crate::player_layer(view) != layer)
            .map(crate::occluder_layer)
            .collect();
        self.depth_twins(root, parts, OCCLUDER, RenderLayers::from_layers(&layers));
    }

    /// Puts `kit`'s body on the kart `root` in place of its own, `old` (the model's parts and
    /// the wheels): its slot, its markers and its effects stay.
    fn rebody(&mut self, root: Entity, layer: usize, kit: &Kit, old: Vec<Entity>) {
        for entity in old {
            self.commands.entity(entity).try_despawn();
        }
        let parts = self.body_on(root, kit, layer, true, None);
        self.commands
            .entity(root)
            .remove::<crate::submerge::Submerged>()
            .insert(Body {
                character: kit.character,
                layer,
            });
        self.occluders(root, layer, parts);
    }
}

/// A kart's body is its sim driver's racer: the sim is the truth (`/character`, the racer menu,
/// a race's or a replay's racers all change it there), and the body follows it here, a frame
/// later at most.
pub fn follow_racer(
    sim: Res<crate::props::Sim>,
    karts: Query<(
        Entity,
        &KartSlot,
        &Body,
        AnyOf<(&KartRig, &crate::bodies::PosedRig)>,
        &Children,
        Option<&crate::submerge::Submerged>,
    )>,
    meshes: Query<&Mesh3d>,
    wheels: Query<(Entity, &crate::wheels::Wheels)>,
    mut builder: KartBuilder,
) {
    for (root, slot, body, (rig, posed), children, submerged) in &karts {
        let Some(kart) = sim.race.karts.get(slot.0) else {
            continue;
        };
        let character = kart.driver.character as usize;
        if character == body.character {
            continue;
        }
        let is_part = |entity: Entity| {
            meshes.get(entity).is_ok_and(|mesh| {
                posed.is_some_and(|posed| posed.has(mesh))
                    || rig.is_some_and(|rig| {
                        rig.parts.iter().flatten().any(|part| part.id() == mesh.0.id())
                    })
            })
        };
        let parts = children.iter().filter(|&child| is_part(child));
        let old_wheels = (wheels.iter())
            .filter(|(_, wheels)| wheels.kart == root)
            .map(|(entity, _)| entity);
        // (The old body's halves in the water, which are made again from the new one's parts.)
        let halves = submerged.into_iter().flat_map(|submerged| submerged.halves());
        let old = parts.chain(old_wheels).chain(halves).collect();
        let kit = builder.kit(character);
        builder.rebody(root, body.layer, &kit, old);
    }
}

/// Puts every kart where its sim has it, between the last two ticks.
pub fn show(
    between: crate::between::Between,
    race_on: Res<crate::race_on::RaceOn>,
    config: Res<crate::config::Config>,
    practice: Res<crate::drive::Practice>,
    mut karts: Query<(
        &mut Transform,
        &mut Visibility,
        &KartMotion,
        Has<Kart>,
        Option<&crate::ghost::GhostKart>,
        Has<crate::drive::RunUpKart>,
    )>,
) {
    let t = between.fraction();
    // A spectator has no kart of its own: the others' are all drawn, and ours is not.
    let spectating = race_on.get().is_some_and(|race| race.spectating());
    let ghosts = race_on.get().map(|race| race.ghosts.shown(config.ghosts));
    let running_up = practice.running_up();
    for (mut transform, mut visibility, motion, ours, ghost, stand_in) in &mut karts {
        let hidden_ghost =
            ghost.is_some_and(|g| ghosts.is_none_or(|shown| !shown.has(g.source)));
        let swapped = if running_up { ours } else { stand_in };
        let want = if motion.hidden || (ours && spectating) || hidden_ghost || swapped {
            Visibility::Hidden
        } else {
            Visibility::Inherited
        };
        if *visibility != want {
            *visibility = want;
        }
        let pose = motion.pose(t);
        transform.translation = pose.translation;
        transform.rotation = pose.rotation;
        transform.scale = pose.scale;
    }
}

/// What marks a part that [`hide_parts`] hid with its kart.
#[derive(Component)]
pub struct HiddenWithKart;

/// A kart that is not drawn (a plant ate it, or it is a spectator's own) takes everything that
/// belongs to it along: its wheels, smoke, mask and shield, and its shadow and tire marks (which
/// go by [`takes_parts_along`]). The parts only decide when they show otherwise. When the kart is
/// back the parts show as they would (each decides that again on its next update).
pub fn hide_parts(
    mut commands: Commands,
    practice: Res<crate::drive::Practice>,
    // (Not a part's: the parts' visibilities are written below.)
    karts: Query<
        (&KartMotion, &Visibility, Has<Kart>),
        (Without<Attached>, Without<crate::wheels::Wheels>),
    >,
    mut attached: Query<
        (Entity, &Attached, &mut Visibility, Has<HiddenWithKart>),
        Without<crate::wheels::Wheels>,
    >,
    mut wheels: Query<(
        Entity,
        &crate::wheels::Wheels,
        &mut Visibility,
        Has<HiddenWithKart>,
    )>,
) {
    let running_up = practice.running_up();
    let mut hide = |entity: Entity, kart: Entity, visibility: &mut Visibility, hidden: bool, wheels: bool| {
        let Ok((motion, shown, ours)) = karts.get(kart) else {
            return;
        };
        if takes_parts_along(motion, shown, ours, running_up, wheels) {
            *visibility = Visibility::Hidden;
            if !hidden {
                commands.entity(entity).insert(HiddenWithKart);
            }
        } else if hidden {
            *visibility = Visibility::Inherited;
            commands.entity(entity).remove::<HiddenWithKart>();
        }
    };
    for (entity, Attached(kart), mut visibility, hidden) in &mut attached {
        hide(entity, *kart, &mut visibility, hidden, false);
    }
    // (The wheels belong to a kart that need not be a driven one, so they are not `Attached`,
    // which the despawning goes by.)
    for (entity, wheels, mut visibility, hidden) in &mut wheels {
        hide(entity, wheels.kart(), &mut visibility, hidden, true);
    }
}

/// Whether a kart hides its parts with it ([`hide_parts`]); the parts that all karts share a mesh
/// of (shadows, tire marks) leave such a kart out by this.
pub fn takes_parts_along(
    motion: &KartMotion,
    shown: &Visibility,
    ours: bool,
    running_up: bool,
    wheels: bool,
) -> bool {
    // A run-up swaps only our body and its wheels for the stand-in's (`drive/practice.rs`),
    // which has no effects of its own.
    let body_only = ours && running_up && !wheels;
    // Hidden as `show` hides the body: eaten, or a spectator's own kart, which follows the
    // kart it watches and would draw its wheels over that kart's (in `KART_LAYER`).
    motion.is_hidden() || (*shown == Visibility::Hidden && !body_only)
}

/// Poses the models as the sims' animations say: the frame of the last tick and the one before
/// it, blended by how far the render is through the tick, so that the 30 Hz animation moves
/// smoothly at any frame rate. The GPU does it for the bodies of `bodies.rs`.
pub fn animate(
    between: crate::between::Between,
    mut karts: Query<(&KartMotion, &mut KartRig)>,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let t = between.fraction();
    for (motion, mut rig) in &mut karts {
        if rig.burnt != motion.burnt
            && let Some(frame) = animation_pose(&rig.header, motion.animation.0, motion.animation.1)
        {
            // The colours are the same in every pose; a burnt kart has none.
            let colors = mesh::model_vertices(
                &rig.header,
                &frame,
                BODY_SCALE,
            );
            for (handle, (_, colors)) in rig.parts.iter().zip(colors) {
                let Some(mut mesh) = handle.as_ref().and_then(|h| meshes.get_mut(h)) else {
                    continue;
                };
                let colors = if motion.burnt {
                    vec![[0.0, 0.0, 0.0, 1.0]; colors.len()]
                } else if let Some(fade) = rig.fade {
                    colors.into_iter().map(|c| fade.color(c)).collect()
                } else {
                    colors
                };
                mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, colors);
            }
            rig.burnt = motion.burnt;
        }
        let Blend { from, to, t, held } = motion.blend(t);
        let key = (from, to, t.to_bits(), held.map(|(f, w)| (f, w.to_bits())));
        if rig.shown == Some(key) {
            continue;
        }
        let pose = |frame: (u8, i16)| {
            animation_pose(&rig.header, frame.0, frame.1).map(|frame| {
                mesh::model_positions(
                    &rig.header,
                    &frame,
                    BODY_SCALE,
                )
            })
        };
        let Some(mut positions) = pose(to) else {
            continue;
        };
        let mix = |positions: &mut [Vec<[f32; 3]>], other: &[Vec<[f32; 3]>], w: f32| {
            for (now, other) in positions.iter_mut().zip(other) {
                for (now, other) in now.iter_mut().zip(other) {
                    *now = std::array::from_fn(|a| other[a] + (now[a] - other[a]) * w);
                }
            }
        };
        if from != to
            && let Some(before) = pose(from)
        {
            mix(&mut positions, &before, t);
        }
        if let Some((frame, weight)) = held
            && let Some(held) = pose(frame)
        {
            mix(&mut positions, &held, 1.0 - weight);
        }
        rig.shown = Some(key);
        for (handle, positions) in rig.parts.iter().zip(positions) {
            let Some(mut mesh) = handle.as_ref().and_then(|h| meshes.get_mut(h)) else {
                continue;
            };
            mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
        }
    }
}
