//! The fire of a boost as Bevy entities. How it burns and fades is
//! `vehicle::turbo`; each pipe shows one of eight models (`turbo` .. `turbo7`)
//! of the racer's pack, the second pipe mirrored.

use std::io;

use bevy::prelude::*;
use loader::dram::DramFile;
use loader::model::{Model, parse_pack_models};
use loader::vram::Vram;
use render::mesh::{self, SCALE};
use vehicle::turbo::{self, ANIM_FRAMES};

use crate::kart::{KartMotion, KartSlot};
use crate::subtract::SubtractMaterial;

/// `STATIC_TURBO_EFFECT`: the model id of the first frame.
const FIRST_MODEL_ID: i16 = 44;

/// `alphaScale` at which the fire is gone.
const ALPHA_GONE: f32 = 0x1000 as f32;

/// The eight frames of the racer pack, in order.
pub fn models(pack: &DramFile) -> io::Result<Vec<Model>> {
    let mut models: Vec<_> = parse_pack_models(pack)?
        .into_iter()
        .filter(|m| (FIRST_MODEL_ID..FIRST_MODEL_ID + ANIM_FRAMES).contains(&m.id))
        .collect();
    models.sort_by_key(|m| m.id);
    if models.len() != ANIM_FRAMES as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} turbo models", models.len()),
        ));
    }
    Ok(models)
}

/// One frame of one pipe's fire; only the one the turbo shows is visible.
#[derive(Component)]
pub struct Flame {
    frame: usize,
    pipe: usize,
}

pub fn spawn(
    commands: &mut Commands,
    images: &mut Assets<Image>,
    meshes: &mut Assets<Mesh>,
    materials: &mut Assets<StandardMaterial>,
    subtract_materials: &mut Assets<SubtractMaterial>,
    models: &[Model],
    vram: &Vram,
    kart: Entity,
    layer: usize,
) {
    for (frame, model) in models.iter().enumerate() {
        let header = &model.headers[0];
        let Some(pose) = header
            .static_frame
            .as_ref()
            .or_else(|| header.animations.first().and_then(|a| a.frames.first()))
        else {
            continue;
        };
        for pipe in 0..2 {
            // Unscaled: the fire's own size is set every frame.
            let data = mesh::model_mesh(header, pose, vram, [0x1000; 3]);
            let atlas = crate::hud::atlas_image(data.atlas, images);
            let base = StandardMaterial {
                base_color: Color::WHITE,
                base_color_texture: Some(atlas),
                unlit: true,
                cull_mode: None,
                double_sided: true,
                ..default()
            };
            let group = commands
                .spawn((
                    Flame { frame, pipe },
                    Transform::default(),
                    Visibility::Hidden,
                    ChildOf(kart),
                ))
                .id();
            crate::spawn_parts(
                data.parts,
                &base,
                Transform::default(),
                Some(group),
                commands,
                meshes,
                materials,
                subtract_materials,
                layer,
            );
        }
    }
}

/// Shows the frames each kart's turbo is on, at its size, at the pipes, dimmed as it
/// fades out.
pub fn update(
    sim: Res<crate::props::Sim>,
    between: crate::between::Between,
    karts: Query<(&KartSlot, &KartMotion)>,
    mut flames: Query<(&Flame, &ChildOf, &mut Transform, &mut Visibility, &Children)>,
    parts: Query<(
        Option<&MeshMaterial3d<StandardMaterial>>,
        Option<&MeshMaterial3d<SubtractMaterial>>,
    )>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut subtract_materials: ResMut<Assets<SubtractMaterial>>,
) {
    let t = between.fraction();
    for (flame, parent, mut transform, mut visibility, children) in &mut flames {
        let Ok((slot, motion)) = karts.get(parent.parent()) else {
            continue;
        };
        let Some(kart) = sim.race.karts.get(slot.0) else {
            *visibility = Visibility::Hidden;
            continue;
        };
        let driver = &kart.driver;
        let turbo = driver.turbo.filter(|t| !t.hidden);
        let offsets = turbo::pipe_offsets(
            [
                driver.inst_scale_x,
                driver.inst_scale_y,
                driver.inst_scale_z,
            ]
            .map(i32::from),
        );
        // The fire is a child of the kart, whose squash and stretch it must not inherit (the
        // offsets already have the instance scale in them): undo the kart's scale.
        let inherited = motion.pose(t).scale.recip();
        let shown = turbo.filter(|t| t.frames()[flame.pipe] == flame.frame);
        *visibility = if shown.is_some() {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        };
        let Some(turbo) = shown else { continue };
        let size = turbo.scale();
        // The second pipe's fire is the first one's mirror image.
        let mirror = if flame.pipe == 0 { 1.0 } else { -1.0 };
        transform.translation =
            Vec3::from_array(offsets[flame.pipe].map(|v| v as f32)) * SCALE * inherited;
        transform.scale = Vec3::new(size * mirror, size, size) * inherited;

        // Fading in the colour, and in the alpha of the blended parts.
        let fade = (1.0 - turbo.alpha_scale as f32 / ALPHA_GONE).clamp(0.0, 1.0);
        let dimmed = |m: &StandardMaterial| {
            let masked = matches!(m.alpha_mode, AlphaMode::Mask(_));
            Color::linear_rgba(fade, fade, fade, if masked { 1.0 } else { fade })
        };
        // (Only when it differs: `get_mut` alone has the render world prepare the material and its
        // bind group again, which for a field of karts on turbo is milliseconds a frame.)
        let stale = |m: &StandardMaterial| m.base_color != dimmed(m);
        for child in children {
            let Ok((standard, subtract)) = parts.get(*child) else {
                continue;
            };
            if let Some(h) = standard
                && materials.get(&h.0).is_some_and(stale)
                && let Some(mut m) = materials.get_mut(&h.0)
            {
                m.base_color = dimmed(&m);
            }
            if let Some(h) = subtract
                && subtract_materials.get(&h.0).is_some_and(|m| stale(&m.base))
                && let Some(mut m) = subtract_materials.get_mut(&h.0)
            {
                m.base.base_color = dimmed(&m.base);
            }
        }
    }
}
