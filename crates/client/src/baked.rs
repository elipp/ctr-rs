//! What every kart's effects (flames, masks, shields, wheels) are made of, made once: each kart
//! took 24 atlas decodes of its own, 6000 at the start of a race of 255.

use bevy::ecs::change_detection::Tick;
use bevy::prelude::*;
use loader::icons::Icon;
use loader::model::{Frame, Model};
use render::mesh::{self, PARTS};

use crate::Textures;
use crate::ghost::Fade;

/// A model of the racer pack in one pose, unscaled.
#[derive(Clone)]
pub(crate) struct BakedModel {
    /// Shared by all karts: one that writes to its mesh needs a copy.
    pub(crate) meshes: [Option<Handle<Mesh>>; PARTS],
    pub(crate) atlas: Handle<Image>,
}

impl BakedModel {
    /// The unlit material of its parts.
    pub(crate) fn material(&self) -> StandardMaterial {
        StandardMaterial {
            base_color: Color::WHITE,
            base_color_texture: Some(self.atlas.clone()),
            unlit: true,
            cull_mode: None,
            double_sided: true,
            ..default()
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct Baked {
    /// When the [`Textures`] these are from were put in. Not `is_changed`: that is relative to
    /// the asking system's last run, and several systems spawn karts.
    textures: Option<Tick>,
    /// By `Model::id`, which is unique in the pack. An effect bakes one pose only.
    models: Vec<(i16, BakedModel)>,
    wheels: Vec<(Option<Fade>, Handle<Image>)>,
}

impl Baked {
    fn follow(&mut self, textures: &Res<Textures>) {
        let now = Some(textures.last_changed());
        if self.textures != now {
            *self = Baked {
                textures: now,
                ..default()
            };
        }
    }

    /// `model` in `pose`, which only the first call for it reads.
    pub(crate) fn model(
        &mut self,
        model: &Model,
        pose: impl FnOnce() -> Option<Frame>,
        textures: &Res<Textures>,
        images: &mut Assets<Image>,
        meshes: &mut Assets<Mesh>,
    ) -> Option<BakedModel> {
        self.follow(textures);
        if let Some((_, baked)) = self.models.iter().find(|(id, _)| *id == model.id) {
            return Some(baked.clone());
        }
        let data = mesh::model_mesh(model.headers.first()?, &pose()?, &textures.vram, [0x1000; 3]);
        let baked = BakedModel {
            meshes: data.parts.map(|part| {
                (!part.indices.is_empty()).then(|| meshes.add(crate::part_mesh(part)))
            }),
            atlas: crate::hud::atlas_image(data.atlas, images),
        };
        self.models.push((model.id, baked.clone()));
        Some(baked)
    }

    /// The atlas of the wheel sprites. `icons` are the same for every kart that has wheels.
    pub(crate) fn wheels(
        &mut self,
        icons: &[Icon],
        fade: Option<Fade>,
        textures: &Res<Textures>,
        images: &mut Assets<Image>,
    ) -> Handle<Image> {
        self.follow(textures);
        if let Some((_, image)) = self.wheels.iter().find(|(faded, _)| *faded == fade) {
            return image.clone();
        }
        let (mut atlas, _) = render::wheels::sprite_atlas(icons, &textures.vram);
        if let Some(fade) = fade {
            fade.rgba(&mut atlas.rgba);
        }
        let image = crate::hud::atlas_image(atlas, images);
        self.wheels.push((fade, image.clone()));
        image
    }
}
