//! The Aku Aku or Uka Uka mask of a mask grab as Bevy entities. How it moves, when it shows and
//! how big it is, is `vehicle::stuck` (`Driver::mask`): it floats round the kart turning, with a
//! beam of light in it, comes down from above the kart while the grab holds it, and shrinks away
//! after. The models are `render::mask`'s.
//!
//! Both masks and both beams are made for each kart (hidden); the one that the driver's mask is, shows.
//! The head stays in the first pose of its animation, as in the game: only the beam animates.

use bevy::prelude::*;
use loader::model::{Model, ModelHeader};
use render::mask::Masks;
use render::mesh::{self, PARTS, SCALE};
use vehicle::stuck::{MaskHead, MaskShown, Placed};

use crate::drive::{animation_pose, rotation_of};
use crate::kart::{Attached, KartMotion, KartSlot};
use crate::subtract::SubtractMaterial;

/// `alphaScale` at which the beam is gone.
const ALPHA_GONE: f32 = 0x1000 as f32;

/// The masks, from the racer pack.
#[derive(Resource)]
pub struct MaskModels(pub Option<Masks>);

/// Where one of the mask's instances is, at a tick.
#[derive(Clone, Copy)]
struct Placement {
    /// From the kart, or from `base` in the world.
    offset: Vec3,
    /// On top of the kart's rotation, or in the world.
    rotation: Quat,
    scale: f32,
    base: Vec3,
    world: bool,
}

impl Placement {
    fn new(mask: &MaskHead, shown: &MaskShown, placed: &Placed) -> Placement {
        let at = |v: [i16; 3]| Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32) * SCALE;
        Placement {
            offset: at(placed.offset),
            rotation: placed
                .rot_y
                .map_or(Quat::IDENTITY, |y| rotation_of(&MaskHead::rotation(y))),
            scale: placed.scale.max(0) as f32 / 4096.0,
            base: at(mask.pos),
            world: shown.world_space,
        }
    }

    /// The transform in the world, given the kart's.
    fn transform(&self, kart: &Transform) -> Transform {
        let (translation, rotation) = if self.world {
            (self.base + self.offset, self.rotation)
        } else {
            (
                kart.translation + kart.rotation * self.offset,
                kart.rotation * self.rotation,
            )
        };
        Transform {
            translation,
            rotation,
            scale: Vec3::splat(self.scale),
        }
    }
}

/// One instance of a mask: its head or its beam.
#[derive(Component)]
pub struct MaskPart {
    good_guy: bool,
    beam: bool,
    header: ModelHeader,
    /// Only a beam's are its own; a head's are shared (`baked.rs`).
    parts: [Option<Handle<Mesh>>; PARTS],
    /// The frame of the animation the mesh has, and the alpha of its materials.
    frame: i16,
    alpha: u16,
    /// The tick the placements are of, and the placement at it and the one before.
    tick: u32,
    previous: Option<Placement>,
    current: Option<Placement>,
}

/// Makes the four instances of `kart`'s masks, hidden.
pub fn spawn(
    masks: &Masks,
    textures: &Res<crate::Textures>,
    baked: &mut crate::baked::Baked,
    kart: Entity,
    layer: usize,
    commands: &mut Commands,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    subtract_materials: &mut Assets<SubtractMaterial>,
) {
    for good_guy in [true, false] {
        let mask = masks.of(good_guy);
        for (beam, model) in [(false, &mask.head), (true, &mask.beam)] {
            spawn_part(
                good_guy,
                beam,
                model,
                textures,
                baked,
                kart,
                layer,
                commands,
                images,
                meshes,
                materials,
                subtract_materials,
            );
        }
    }
}

fn spawn_part(
    good_guy: bool,
    beam: bool,
    model: &Model,
    textures: &Res<crate::Textures>,
    baked: &mut crate::baked::Baked,
    kart: Entity,
    layer: usize,
    commands: &mut Commands,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    subtract_materials: &mut Assets<SubtractMaterial>,
) {
    let header = &model.headers[0];
    // (Unscaled: the mask's own size is set on the entity.)
    let pose = || animation_pose(header, 0, 0);
    let Some(baked) = baked.model(model, pose, textures, images, meshes) else {
        return;
    };
    let base = baked.material();
    let mut parts = baked.meshes;
    // `update` writes each beam's frame to its mesh.
    if beam {
        for handle in parts.iter_mut().flatten() {
            let own = meshes.get(&*handle).expect("the cache holds it").clone();
            *handle = meshes.add(own);
        }
    }
    let group = commands
        .spawn((Transform::default(), Visibility::Hidden))
        .id();
    crate::spawn_meshes(
        &parts,
        &base,
        group,
        commands,
        materials,
        subtract_materials,
        layer,
    );
    commands.entity(group).insert((
        Attached(kart),
        MaskPart {
            good_guy,
            beam,
            header: header.clone(),
            parts,
            frame: 0,
            alpha: 0,
            tick: 0,
            previous: None,
            current: None,
        },
    ));
}

/// Shows each driver's mask where the sim has it, between the last two ticks, and the beam in the
/// frame of its animation.
pub fn update(
    sim: Res<crate::props::Sim>,
    between: crate::between::Between,
    karts: Query<(&KartSlot, &KartMotion)>,
    mut instances: Query<(
        &mut MaskPart,
        &Attached,
        &mut Transform,
        &mut Visibility,
        &Children,
    )>,
    parts: Query<(
        Option<&MeshMaterial3d<StandardMaterial>>,
        Option<&MeshMaterial3d<SubtractMaterial>>,
    )>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut subtract_materials: ResMut<Assets<SubtractMaterial>>,
) {
    let t = between.fraction();

    for (mut part, attached, mut transform, mut visibility, children) in &mut instances {
        let Ok((slot, motion)) = karts.get(attached.0) else {
            continue;
        };
        let mask = sim.race.karts.get(slot.0).and_then(|k| k.driver.mask);
        let kart = {
            let pose = motion.pose(t);
            Transform {
                translation: pose.translation,
                rotation: pose.rotation,
                scale: Vec3::ONE,
            }
        };
        let shown = mask
            .and_then(|m| Some((m, m.shown?)))
            .filter(|(m, _)| m.good_guy == part.good_guy);
        let Some((mask, shown)) = shown else {
            *visibility = Visibility::Hidden;
            part.previous = None;
            part.current = None;
            continue;
        };

        // A new tick: what was current is previous.
        if part.tick != sim.race.tick || part.current.is_none() {
            let placement = Placement::new(
                &mask,
                &shown,
                if part.beam { &shown.beam } else { &shown.head },
            );
            part.previous = Some(part.current.unwrap_or(placement));
            part.current = Some(placement);
            part.tick = sim.race.tick;
        }
        let (Some(before), Some(now)) = (part.previous, part.current) else {
            continue;
        };
        let (a, b) = (before.transform(&kart), now.transform(&kart));
        transform.translation = a.translation.lerp(b.translation, t);
        transform.rotation = a.rotation.slerp(b.rotation, t);
        transform.scale = a.scale.lerp(b.scale, t);
        *visibility = if now.scale > 0.0 {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };

        if !part.beam {
            continue;
        }

        // The beam turns through its animation.
        let frame = shown.beam_frame as i16;
        if part.frame != frame {
            part.frame = frame;
            if let Some(pose) = animation_pose(&part.header, 0, frame) {
                let positions = mesh::model_positions(&part.header, &pose, [0x1000; 3]);
                for (handle, positions) in part.parts.iter().zip(positions) {
                    let Some(mut mesh) = handle.as_ref().and_then(|h| meshes.get_mut(h)) else {
                        continue;
                    };
                    mesh.insert_attribute(Mesh::ATTRIBUTE_POSITION, positions);
                }
            }
        }

        // And fades out with the mask: in the colour, and in the alpha of the blended parts.
        if part.alpha != shown.beam_alpha {
            part.alpha = shown.beam_alpha;
            let fade = (1.0 - part.alpha as f32 / ALPHA_GONE).clamp(0.0, 1.0);
            let dim = |m: &mut StandardMaterial| {
                let masked = matches!(m.alpha_mode, AlphaMode::Mask(_));
                m.base_color =
                    Color::linear_rgba(fade, fade, fade, if masked { 1.0 } else { fade });
            };
            for child in children {
                let Ok((standard, subtract)) = parts.get(*child) else {
                    continue;
                };
                if let Some(mut m) = standard.and_then(|h| materials.get_mut(&h.0)) {
                    dim(&mut m);
                }
                if let Some(mut m) = subtract.and_then(|h| subtract_materials.get_mut(&h.0)) {
                    dim(&mut m.base);
                }
            }
        }
    }
}
