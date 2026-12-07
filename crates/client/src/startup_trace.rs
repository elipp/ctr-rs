//! Stages (`scene::stage`) for what happens after `app.run()`, to find where a browser start
//! stalls: the main app's slow frames, and the render app's pipeline compiles. Only in a
//! `wasm-debug` build.
//!
//! On wasm, `PipelineCache` compiles each pipeline (naga_oil composing, naga to GLSL, the WebGL
//! link) synchronously inside `process_queue`. We call `process_queue` ourselves just before
//! `render_system` to time it on its own. Bevy's call right after that finds nothing new to do. Only
//! the batch total can be timed, not each pipeline, because the compiles happen inside one call.

use bevy::platform::time::Instant;
use bevy::prelude::*;
use bevy::render::render_resource::{CachedPipelineState, PipelineCache, PipelineDescriptor};
use bevy::render::renderer::render_system;
use bevy::render::{Render, RenderApp, RenderStartup, RenderSystems};
use bevy::shader::Shader;

use crate::scene::stage;

/// A frame (main or render) longer than this is reported.
const SLOW_MS: f32 = 50.0;

/// The first frames of each app are reported however long they take.
const FIRST_FRAMES: u32 = 5;

pub struct StartupTracePlugin;

impl Plugin for StartupTracePlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(First, main_frame);
        let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
            stage("trace: no render app");
            return;
        };
        render_app
            .init_resource::<RenderTrace>()
            .add_systems(RenderStartup, || stage("render: startup schedule running"))
            .add_systems(
                Render,
                (
                    render_frame_start.in_set(RenderSystems::ExtractCommands),
                    compile_pipelines
                        .in_set(RenderSystems::Render)
                        .before(render_system),
                    render_frame_end.in_set(RenderSystems::Cleanup),
                ),
            );
    }
}

fn main_frame(mut frames: Local<u32>, mut last: Local<Option<Instant>>) {
    let now = Instant::now();
    let gap = last.map(|t| (now - t).as_secs_f32() * 1000.0);
    *last = Some(now);
    *frames += 1;
    match gap {
        None => stage("main: first frame"),
        Some(ms) if *frames <= FIRST_FRAMES || ms > SLOW_MS => {
            stage(format_args!("main: frame {} began {ms:.0} ms after the last", *frames))
        }
        _ => {}
    }
}

#[derive(Resource, Default)]
struct RenderTrace {
    frames: u32,
    start: Option<Instant>,
    compile_ms: f32,
    compiled: usize,
    render_start: Option<Instant>,
}

fn render_frame_start(mut trace: ResMut<RenderTrace>) {
    trace.frames += 1;
    if trace.frames == 1 {
        stage("render: first frame");
    }
    trace.start = Some(Instant::now());
}

fn compile_pipelines(mut cache: ResMut<PipelineCache>, mut trace: ResMut<RenderTrace>) {
    let before: Vec<bool> = cache.pipelines().map(|p| ready(&p.state)).collect();
    let waiting = cache.waiting_pipelines().count();
    let start = Instant::now();
    cache.process_queue();
    let ms = start.elapsed().as_secs_f32() * 1000.0;

    let mut done = Vec::new();
    let mut still_waiting = 0;
    for (i, pipeline) in cache.pipelines().enumerate() {
        let was_ready = before.get(i).copied().unwrap_or(false);
        if ready(&pipeline.state) {
            if !was_ready {
                done.push(describe(&pipeline.descriptor));
            }
        } else {
            still_waiting += 1;
        }
    }
    trace.compile_ms = ms;
    trace.compiled = done.len();
    trace.render_start = Some(Instant::now());
    if done.is_empty() && ms <= SLOW_MS {
        return;
    }
    stage(format_args!(
        "render frame {}: {} pipelines compiled in {ms:.0} ms ({waiting} were waiting, \
         {still_waiting} still not ready, {} in all): {}",
        trace.frames,
        done.len(),
        cache.pipelines().count(),
        done.join("; "),
    ));
}

/// `render_system` is timed as well: a browser may put off the real GLSL compile until the first
/// draw with the program.
fn render_frame_end(trace: Res<RenderTrace>) {
    let (Some(start), Some(render_start)) = (trace.start, trace.render_start) else {
        return;
    };
    let total = start.elapsed().as_secs_f32() * 1000.0;
    let render = render_start.elapsed().as_secs_f32() * 1000.0;
    if trace.frames <= FIRST_FRAMES || trace.compiled > 0 || total > SLOW_MS {
        stage(format_args!(
            "render frame {}: {total:.0} ms in all, {:.0} ms compiling pipelines, \
             {render:.0} ms render_system and cleanup, {:.0} ms the rest (extract to prepare)",
            trace.frames,
            trace.compile_ms,
            total - trace.compile_ms - render,
        ));
    }
}

fn ready(state: &CachedPipelineState) -> bool {
    matches!(state, CachedPipelineState::Ok(_))
}

/// The pipeline's label, its shader (the fragment one if there is one, since materials share the
/// vertex shader), and the number of shader defs.
fn describe(descriptor: &PipelineDescriptor) -> String {
    let (label, stage) = match descriptor {
        PipelineDescriptor::RenderPipelineDescriptor(d) => (
            &d.label,
            d.fragment
                .as_ref()
                .map(|f| (&f.shader, f.shader_defs.len()))
                .unwrap_or((&d.vertex.shader, d.vertex.shader_defs.len())),
        ),
        PipelineDescriptor::ComputePipelineDescriptor(d) => {
            (&d.label, (&d.shader, d.shader_defs.len()))
        }
        PipelineDescriptor::MeshPipelineDescriptor(d) => (
            &d.label,
            d.fragment
                .as_ref()
                .map(|f| (&f.shader, f.shader_defs.len()))
                .unwrap_or((&d.mesh.shader, d.mesh.shader_defs.len())),
        ),
    };
    let (shader, defs) = stage;
    format!(
        "{} [{}, {defs} defs]",
        label.as_deref().unwrap_or("unlabelled"),
        shader_name(shader),
    )
}

fn shader_name(shader: &Handle<Shader>) -> String {
    shader
        .path()
        .map(|p| p.to_string())
        .unwrap_or_else(|| format!("{:?}", shader.id()))
}
