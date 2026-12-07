//! While the pause menu or a player's racer menu (`drive/chooser.rs`) is open, whatever is under it (the world and every player's HUD) is drawn
//! grey and dim, so the menu stands out.
//!
//! A pass on the camera that Bevy's UI goes to (`pixel::follow` picks it), after that camera's own
//! drawing and before its UI: the cameras of a window share its picture, so the pass sees what the
//! ones before it drew. That is why the HUD has cameras of its own (`drive::HudCamera`), under the
//! window's UI camera, even with one player: on the UI's camera it would be drawn after the pass.

use std::collections::HashMap;

use bevy::asset::embedded_asset;
use bevy::core_pipeline::schedule::{Core2d, Core3d};
use bevy::core_pipeline::tonemapping::tonemapping;
use bevy::core_pipeline::{Core2dSystems, Core3dSystems, FullscreenShader};
use bevy::prelude::*;
use bevy::render::extract_component::{
    ComponentUniforms, DynamicUniformIndex, ExtractComponent, ExtractComponentPlugin,
    UniformComponentPlugin,
};
use bevy::render::render_resource::binding_types::{sampler, texture_2d, uniform_buffer};
use bevy::render::render_resource::{
    BindGroupEntries, BindGroupLayoutDescriptor, BindGroupLayoutEntries, CachedRenderPipelineId,
    ColorTargetState, ColorWrites, FragmentState, Operations, PipelineCache,
    RenderPassColorAttachment, RenderPassDescriptor, RenderPipelineDescriptor, Sampler,
    SamplerBindingType, SamplerDescriptor, ShaderStages, ShaderType, TextureFormat,
    TextureSampleType,
};
use bevy::render::renderer::{RenderContext, RenderDevice, ViewQuery};
use bevy::render::view::ViewTarget;
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};

use crate::pause::PauseMenu;

/// How long the dimming takes to come in or go.
const FADE_SECS: f32 = 0.075;
/// How much of the colour is taken away, fully in.
const DESATURATE: f32 = 0.85;
/// What the brightness is multiplied by, fully in.
const DIM: f32 = 0.55;

/// The pass on the camera of the UI, while it is not 0.
#[derive(Component, ExtractComponent, Clone, Copy, ShaderType, Default)]
#[extract_app(RenderApp)]
pub struct PauseDim {
    desaturate: f32,
    dim: f32,
    // WebGL2's uniforms are at least 16 bytes.
    _pad: Vec2,
}

pub struct PauseDimPlugin;

impl Plugin for PauseDimPlugin {
    fn build(&self, app: &mut App) {
        embedded_asset!(app, "pause_dim.wgsl");
        app.add_plugins((
            ExtractComponentPlugin::<PauseDim>::default(),
            UniformComponentPlugin::<PauseDim>::default(),
        ))
        .add_systems(PostUpdate, update);
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            return;
        };
        render_app
            .add_systems(RenderStartup, init_pipeline)
            .add_systems(Render, prepare_pipelines.in_set(RenderSystems::Prepare))
            .add_systems(Core2d, pass.in_set(Core2dSystems::PostProcess).after(tonemapping))
            .add_systems(Core3d, pass.in_set(Core3dSystems::PostProcess).after(tonemapping));
    }
}

/// Fades the dimming towards the menu's state, and keeps it on the camera of the UI only.
fn update(
    menu: Res<PauseMenu>,
    drive: Option<Res<crate::drive::Drive>>,
    real: Res<Time<Real>>,
    mut commands: Commands,
    ui: Query<Entity, With<IsDefaultUiCamera>>,
    mut dimmed: Query<(Entity, &mut PauseDim)>,
    mut amount: Local<f32>,
) {
    let step = real.delta_secs() / FADE_SECS;
    let racers = (drive.iter()).any(|d| d.views().iter().any(|v| v.chooser.open));
    *amount = if menu.open || racers { *amount + step } else { *amount - step }.clamp(0.0, 1.0);
    let wanted = PauseDim {
        desaturate: DESATURATE * *amount,
        dim: 1.0 - (1.0 - DIM) * *amount,
        _pad: Vec2::ZERO,
    };
    let camera = ui.iter().next().filter(|_| *amount > 0.0);
    for (entity, mut dim) in &mut dimmed {
        if Some(entity) == camera {
            *dim = wanted;
        } else {
            commands.entity(entity).try_remove::<PauseDim>();
        }
    }
    if let Some(entity) = camera
        && !dimmed.contains(entity)
    {
        commands.entity(entity).try_insert(wanted);
    }
}

#[derive(Resource)]
struct DimPipeline {
    layout: BindGroupLayoutDescriptor,
    sampler: Sampler,
    shader: Handle<Shader>,
    vertex: FullscreenShader,
    /// By the format of the picture.
    pipelines: HashMap<TextureFormat, CachedRenderPipelineId>,
}

fn init_pipeline(
    mut commands: Commands,
    render_device: Res<RenderDevice>,
    asset_server: Res<AssetServer>,
    fullscreen_shader: Res<FullscreenShader>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "pause_dim_bind_group_layout",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::FRAGMENT,
            (
                texture_2d(TextureSampleType::Float { filterable: true }),
                sampler(SamplerBindingType::Filtering),
                uniform_buffer::<PauseDim>(true),
            ),
        ),
    );
    commands.insert_resource(DimPipeline {
        layout,
        sampler: render_device.create_sampler(&SamplerDescriptor::default()),
        shader: asset_server.load(concat!(
            "embedded://",
            env!("CARGO_PKG_NAME"),
            "/pause_dim.wgsl"
        )),
        vertex: fullscreen_shader.clone(),
        pipelines: HashMap::new(),
    });
}

fn prepare_pipelines(
    mut pipeline: ResMut<DimPipeline>,
    pipeline_cache: Res<PipelineCache>,
    views: Query<&ViewTarget, With<PauseDim>>,
) {
    for target in &views {
        let format = target.main_texture_format();
        let DimPipeline {
            layout,
            shader,
            vertex,
            pipelines,
            ..
        } = &mut *pipeline;
        pipelines.entry(format).or_insert_with(|| {
            pipeline_cache.queue_render_pipeline(RenderPipelineDescriptor {
                label: Some("pause_dim_pipeline".into()),
                layout: vec![layout.clone()],
                vertex: vertex.to_vertex_state(),
                fragment: Some(FragmentState {
                    shader: shader.clone(),
                    targets: vec![Some(ColorTargetState {
                        format,
                        blend: None,
                        write_mask: ColorWrites::ALL,
                    })],
                    ..default()
                }),
                ..default()
            })
        });
    }
}

fn pass(
    view: ViewQuery<(&ViewTarget, &DynamicUniformIndex<PauseDim>), With<PauseDim>>,
    pipeline: Res<DimPipeline>,
    pipeline_cache: Res<PipelineCache>,
    uniforms: Res<ComponentUniforms<PauseDim>>,
    render_device: Res<RenderDevice>,
    mut ctx: RenderContext,
) {
    let (target, index) = view.into_inner();
    let Some(render_pipeline) = pipeline
        .pipelines
        .get(&target.main_texture_format())
        .and_then(|&id| pipeline_cache.get_render_pipeline(id))
    else {
        return;
    };
    let Some(binding) = uniforms.uniforms().binding() else {
        return;
    };
    let post_process = target.post_process_write();
    let bind_group = render_device.create_bind_group(
        "pause_dim_bind_group",
        &pipeline_cache.get_bind_group_layout(&pipeline.layout),
        &BindGroupEntries::sequential((post_process.source, &pipeline.sampler, binding)),
    );
    let mut render_pass = ctx
        .command_encoder()
        .begin_render_pass(&RenderPassDescriptor {
            label: Some("pause_dim_pass"),
            color_attachments: &[Some(RenderPassColorAttachment {
                view: post_process.destination,
                depth_slice: None,
                resolve_target: None,
                ops: Operations::default(),
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
    render_pass.set_pipeline(render_pipeline);
    render_pass.set_bind_group(0, &bind_group, &[index.index()]);
    render_pass.draw(0..3, 0..1);
}
