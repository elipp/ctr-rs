//! The client: the race on the keyboard, see `drive.rs`, and, with `/debug viewer`, a fly-through
//! viewer for a track's geometry (textured). There are no command line options: the level is 0
//! and the racer the one driven last time (`config.rs`); `/track` and `/character` (or the menus)
//! change them. The
//! disc image is `CTR_BIN`, the `iso` of the config, or `assets/ctr-u.bin`
//! in a debug build; without one a file dialog asks for it (see `disc.rs`).
//!
//! The viewer: a collision probe from the camera is drawn and described on screen (see
//! `probe.rs` for its keys), and so are the bot paths (`nav.rs`). Hold the right mouse button to
//! look, WASD to move, Space/Shift up/down, Ctrl to go fast.

// Bevy systems take their parameters and `Query` filters as types, so both lints fire on them.
#![allow(clippy::too_many_arguments, clippy::type_complexity)]

/// Like `eprintln!`, which in a browser goes nowhere: there it goes to the console.
macro_rules! tell {
    ($($arg:tt)*) => {{
        #[cfg(not(target_arch = "wasm32"))]
        eprintln!($($arg)*);
        #[cfg(target_arch = "wasm32")]
        crate::web::console_warn(&format!($($arg)*));
    }};
}

/// `tell!` for a step of making the files from the disc, which on Android
/// `PrepareActivity.java` also shows: the only thing on screen while it takes.
macro_rules! progress {
    ($($arg:tt)*) => {{
        let text = format!($($arg)*);
        tell!("{text}");
        #[cfg(target_os = "android")]
        crate::android_prepare::show(text);
    }};
}

mod about;
#[cfg(target_os = "android")]
mod android_activity;
#[cfg(target_os = "android")]
mod android_clipboard;
#[cfg(target_os = "android")]
pub mod android_disc;
#[cfg(target_os = "android")]
pub mod android_keyboard;
#[cfg(target_os = "android")]
mod android_output;
#[cfg(target_os = "android")]
pub mod android_pad;
#[cfg(target_os = "android")]
pub mod android_prepare;
#[cfg(target_os = "android")]
mod android_lobby;
#[cfg(target_os = "android")]
mod touch_pad;
mod accordion;
mod animation;
mod assets;
mod banner;
mod bands;
mod baked;
mod blink;
mod bodies;
mod between;
mod billboard;
mod command;
mod confetti;
mod config;
mod console;
mod controls;
mod crash;
mod bots_menu;
mod clipboard;
mod cup_wizard;
mod disc;
mod drop_map;
mod drive;
mod exhaust;
mod explosion;
mod fire;
mod flame;
mod flash;
mod fly;
mod font;
mod pixel;
mod pause_dim;
mod frame;
mod fx;
mod ghost;
mod clock;
mod heat;
mod help;
mod hud;
mod hud_view;
mod icon_grid;
mod icons;
mod kart;
mod key_hints;
mod laps;
mod last_input;
mod learned;
mod leaderboard;
mod lights;
mod loading;
mod lobby;
mod lobby_list;
mod maps;
mod match_found;
mod mask;
mod mesh_stats;
mod mesh_write;
mod minimap;
mod names;
mod nav;
mod nav_edit;
mod ordered;
mod pad_glyph;
mod paths;
mod pause;
mod place;
mod podium;
mod portrait_row;
mod probe;
mod prompt;
mod projectile;

mod pb;
mod recordings;
mod player;
mod props;
mod quick_ready;
mod race_on;
mod replay;
mod public_lobbies;
mod rain;
mod rect_menu;
mod remote;
mod resources;
mod scene;
mod scores;
mod world_record;
mod scoreboard;
mod screenshot;
mod shadow;
mod shield;
mod situation;
mod skid;
mod sky;
mod slide_meter;
mod solo_end;
mod sound;
#[cfg(all(target_arch = "wasm32", feature = "wasm-debug"))]
mod startup_trace;
mod speedometer;
mod spider;
mod submerge;
mod subtract;
mod suggest;
mod text_field;
mod timebox;
mod tint;
mod toast;
mod track_badges;
mod track_picture;
mod tracker;
mod unlit;
mod version;
mod video_menu;
mod weapon;
mod weapons_menu;
mod weather;
#[cfg(target_arch = "wasm32")]
mod web;
mod wheels;
#[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
mod window_icon;
mod wrong_way;
mod wumpa_icon;

use bevy::prelude::*;
use loader::level::LevelId;
use subtract::SubtractMaterial;

pub(crate) use animation::*;
pub(crate) use assets::*;
use fly::*;
use frame::*;
pub(crate) use resources::*;
pub(crate) use scene::*;

/// What is logged. In a browser (WebGL2) Bevy says at the start which of its plugins the GPU
/// cannot run, none of which the game uses: that is not for the console. Everywhere, our shaders
/// are queued before Bevy's `mesh_bindings` module exists (it is added when the plugins finish),
/// which the shader cache warns of once each and then resolves by itself: a shader that really
/// fails to compile is still an error.
pub(crate) fn log_filter() -> String {
    let filter = format!("{},bevy_shader::shader_cache=error", bevy::log::DEFAULT_FILTER);
    if cfg!(target_arch = "wasm32") {
        format!(
            "{filter},bevy_core_pipeline::oit=error,\
             bevy_core_pipeline::prepass::background_motion_vectors=error,\
             bevy_pbr::ssao=error,bevy_pbr::atmosphere=error"
        )
    } else if cfg!(target_os = "android") {
        // A "TODO" warning for each lifecycle callback winit doesn't pass on (start, stop, save
        // state, insets), none of which the game needs.
        // (And every file read and written, `loader::fs`: the output log is all a player can
        // send us.)
        format!(
            "{filter},winit::platform_impl::android=error,{}=debug",
            loader::fs::TARGET
        )
    } else {
        filter
    }
}

/// The whole program: `main.rs` on the desktop and in a browser, `crates/android` on Android.
pub fn run() {
    #[cfg(target_os = "android")]
    android_output::redirect();
    // (This thread's only: it runs the app, whose `LogPlugin` takes over from it.)
    #[cfg(target_os = "android")]
    let early_log =
        bevy::log::tracing::subscriber::set_default(android_output::early_logger());
    crash::install();
    scene::stage("main: start");
    #[cfg(target_arch = "wasm32")]
    {
        web::take_kept();
        scene::stage("main: kept store taken");
        web::take_disc_image();
    }
    let track_id = 0;
    let mut config = config::Config::load();
    disc::locate(&mut config);
    scene::stage("main: disc located");
    disc::prepare();
    scene::stage("main: disc prepared");
    let remade = maps::make_builtins();
    scene::stage("main: builtin maps made");
    maps::load();
    scene::stage("main: maps loaded");
    // (Before the disc goes: a replay loads the kart's model.)
    pb::moved_maps(&remade);
    #[cfg(target_arch = "wasm32")]
    web::release_disc();
    // The character driven last time.
    let racer = config
        .character
        .filter(|&c| (c as usize) < CHARACTERS.len())
        .unwrap_or(0);
    let options = Options { racer };
    let LevelData { level, dram, vram } = load_level(track_id, instance::lev_init::LevMode::Arcade);
    scene::stage("main: level loaded");
    let Shared {
        kart_parts,
        crate_explosion,
        masks,
        shields,
        projectiles,
        fruit_display,
        relic,
        fonts,
        digits,
    } = load_shared();
    scene::stage("main: shared loaded");
    let loaded = Track(level, LevelId(track_id), instance::lev_init::LevMode::Arcade);
    let textures = Textures { dram, vram };

    // See the executor below: without a render thread, `CTR_EXECUTOR=multi` keeps the defaults.
    let single_threaded = std::env::var("CTR_EXECUTOR").as_deref() != Ok("multi");
    #[cfg(target_os = "android")]
    drop(early_log);
    let mut app = App::new();
    let plugins = DefaultPlugins
        .set(bevy::log::LogPlugin {
            custom_layer: console::layer,
            // Android's stderr is the output log: no colour codes in it.
            #[cfg(target_os = "android")]
            fmt_layer: |_| {
                Some(Box::new(
                    bevy::log::tracing_subscriber::fmt::Layer::default()
                        .with_ansi(false)
                        .with_writer(std::io::stderr),
                ))
            },
            filter: log_filter(),
            ..default()
        })
        .set(WindowPlugin {
            primary_window: Some(Window {
                title: format!(
                    "ctr-rs: {}, {}",
                    maps::name(track_id),
                    CHARACTERS[racer as usize]
                ),
                present_mode: config.present_mode(),
                mode: config.window_mode(),
                // Square corners and no title bar on macOS, for recording: `CTR_BORDERLESS=1`.
                decorations: std::env::var("CTR_BORDERLESS").as_deref() != Ok("1"),
                // In a browser, the page's canvas (`web/play.html`), as big as the page.
                canvas: cfg!(target_arch = "wasm32").then(|| "#ctr".into()),
                fit_canvas_to_parent: true,
                ..default()
            }),
            ..default()
        });
    #[cfg(target_os = "macos")]
    let plugins = if single_threaded {
        // The render thread would run the single-threaded schedules off the main thread, which
        // Metal's window surface does not allow.
        plugins.disable::<bevy::render::pipelined_rendering::PipelinedRenderingPlugin>()
    } else {
        plugins
    };
    // In a browser, `crash.rs`'s panic hook stays: bevy's would put one that only tells the
    // console in its place.
    #[cfg(target_arch = "wasm32")]
    let plugins = plugins.disable::<bevy::app::PanicHandlerPlugin>();
    app.add_plugins(plugins);
    // No indirect drawing for any camera, everywhere: on an Adreno 750 (newer than Bevy's
    // blocklist) the transparent pass drew nothing with it. The scene is far too small to gain
    // from it, and one path on every platform is one that desktop play tests.
    app.add_observer(
        |add: On<Add<Camera>>, mut commands: Commands| {
            commands
                .entity(add.entity)
                .insert(bevy::render::view::NoIndirectDrawing);
        },
    );
    #[cfg(target_os = "android")]
    app.add_plugins((
        android_pad::AndroidPadPlugin,
        android_lobby::AndroidLobbyPlugin,
        touch_pad::TouchPadPlugin,
    ));
    scene::stage("main: default plugins added");
    app.world_mut()
        .resource_mut::<bevy::app::MainScheduleOrder>()
        .insert_after(StateTransition, LevelChange);
    // The page keeps the last of these for when the browser ends it without a word.
    #[cfg(all(target_arch = "wasm32", feature = "wasm-debug"))]
    app.add_systems(Last, web::beat);
    #[cfg(not(any(target_arch = "wasm32", target_os = "android")))]
    app.add_plugins(window_icon::WindowIconPlugin);
    // Bevy's own font has no ä or ö: this one takes its place as the default.
    app.world_mut()
        .resource_mut::<Assets<Font>>()
        .insert(
            AssetId::default(),
            Font::from_bytes(font::REGULAR_TTF.to_vec()),
        )
        .expect("the default font can be replaced");
    font::register(&mut app.world_mut().resource_mut());
    icons::register(&mut app.world_mut().resource_mut());
    app.add_observer(icons::hover).add_observer(icons::unhover);
    pad_glyph::register(&mut app.world_mut().resource_mut());
    let digits = place::BigDigits::new(digits, &mut app.world_mut().resource_mut());
    app.insert_resource(digits);
    app.insert_resource(ClearColor(Color::srgb(0.05, 0.06, 0.1)))
        .insert_resource(loaded)
        .insert_resource(textures)
        .insert_resource(explosion::CrateExplosion::new(crate_explosion))
        .insert_resource(mask::MaskModels(Some(masks)))
        .insert_resource(shield::ShieldModels(Some(shields)))
        .insert_resource(wumpa_icon::FruitDisplay(fruit_display))
        .insert_resource(solo_end::RelicModel(relic))
        .insert_resource(projectile::ProjectileModels::new(projectiles))
        .insert_resource(fonts)
        .add_plugins(font::FontPlugin)
        .add_plugins(pixel::PixelPlugin)
        .insert_resource(options)
        .init_resource::<MeshOptions>()
        .init_resource::<CrateBias>()
        .insert_resource(LevelNumber(track_id))
        .add_systems(Update, log_draws)
        // Before the frame's systems, with the commands of the last all applied: a system that
        // queued a command on an entity of the scene (the lap rows, the glyphs of a text) would
        // find it despawned by the change, and Bevy panics on that. (A race that starts on
        // another level is such a change.) After all of `PreUpdate`, the input and the command
        // line's capture of the keys (`command.rs`) included, which clears them while it is
        // open. And after `StateTransition`: the next race's start leaves the podium
        // (`podium::from_lobby`, in `PreUpdate`), whose `OnExit` puts the level to go back to in
        // place, and the race's track loads over that, not the other way round.
        .init_schedule(LevelChange)
        .add_systems(LevelChange, (switch_level, scene::rebuild_asked).chain())
        .add_plugins(frame::PacePlugin)
        // After the cameras and karts have moved this frame, before their transforms propagate.
        .add_systems(
            PostUpdate,
            wheels::update.before(TransformSystems::Propagate),
        )
        .add_systems(
            PostUpdate,
            (props::face_camera, props::follow_reflections)
                .chain()
                .before(TransformSystems::Propagate),
        )
        .add_systems(
            PostUpdate,
            kart::hide_parts
                .before(bevy::camera::visibility::VisibilitySystems::VisibilityPropagate),
        )
        .add_plugins(bevy::diagnostic::FrameTimeDiagnosticsPlugin::default())
        .add_plugins(sky::SkyPlugin)
        .add_plugins(drop_map::DropMapPlugin)
        .add_plugins(MaterialPlugin::<SubtractMaterial>::default())
        .add_plugins(unlit::UnlitPlugin)
        .add_plugins(between::BetweenPlugin)
        .add_plugins(last_input::LastInputPlugin)
        .insert_resource(Time::<Fixed>::from_hz(GAME_TICK_HZ))
        .add_systems(
            FixedUpdate,
            (
                animate,
                animate_water,
                animate_scenery,
                props::animate,
                // Driving ticks the objects with the karts (`drive_tick`).
                props::tick_objects.run_if(not(drive::driving)),
                props::pose_hazards,
                props::hide_fruit,
                props::pose_crates,
                explosion::spawn,
                explosion::animate,
                fire::tick,
                advance_tick,
            )
                .chain(),
        )
        .add_systems(
            Update,
            (
                props::roll,
                props::spin_fruit,
                props::set_crate_bias,
                props::place_hazards,
                fire::update,
                banner::wave_cloths,
                banner::announce,
            )
                .chain(),
        );
    app.insert_resource(kart_parts).init_resource::<Kits>();
    app.init_resource::<baked::Baked>();
    app.insert_resource(config);
    let world = app.world_mut();
    let scene_systems = SceneSystems {
        common: vec![
            world.register_system(setup),
            world.register_system(spawn_kart),
            world.register_system(console::spawn),
        ],
        race: vec![
            world.register_system(shadow::spawn),
            world.register_system(skid::spawn),
            world.register_system(exhaust::spawn_sparks),
            world.register_system(exhaust::spawn_shared),
            world.register_system(drive::spawn_hud),
            world.register_system(lobby::spawn_waiting),
            world.register_system(nav::spawn_race_text),
        ],
        viewer: vec![
            world.register_system(probe::spawn_text),
            world.register_system(nav::spawn_text),
        ],
    };
    app.init_state::<Mode>()
        .add_systems(OnEnter(Mode::Drive), scene::enter_mode)
        .add_systems(OnEnter(Mode::Viewer), scene::enter_mode)
        .add_systems(OnExit(Mode::Drive), scene::exit_drive)
        .add_systems(
            OnTransition {
                exited: Mode::Drive,
                entered: Mode::Viewer,
            },
            scene::keep_viewer_start,
        );
    scene::stage("main: before sounds");
    app.insert_resource(sound::Sounds::load(disc::source()));
    scene::stage("main: sounds loaded");
    app.add_plugins((
        drive::DrivePlugin,
        sound::SoundPlugin,
        lobby::LobbyPlugin,
        loading::LoadingPlugin,
        console::ConsolePlugin,
        command::CommandPlugin,
        pause::PausePlugin,
        fx::FxPlugin,
        hud::HudPlugins,
        config::ConfigPlugin,
        probe::ProbePlugin,
        nav::NavPlugin,
        billboard::BillboardPlugin,
        skid::SkidPlugin,
        nav_edit::NavEditPlugin,
    ));
    app.add_plugins((
        wheels::WheelsPlugin,
        bodies::BodiesPlugin,
        banner::BannerPlugin,
        podium::PodiumPlugin,
        ordered::OrderedPlugin,
    ));
    app.add_plugins((
        track_picture::TrackPicturePlugin,
        track_badges::TrackBadgesPlugin,
        mesh_stats::MeshStatsPlugin,
        crash::CrashPlugin,
        screenshot::ScreenshotPlugin,
    ));
    app.add_systems(Update, fly.run_if(in_state(Mode::Viewer)))
        .init_resource::<scene::Picked>()
        .init_resource::<scene::RebuildAsked>()
        .add_systems(Update, (
                switch_mode,
                scene::keep_picks,
            ),);
    app.insert_resource(scene_systems);
    // The multi-threaded executor spawns and wakes a task per system; for a frame this light
    // those hand-offs cost more than the systems. `CTR_EXECUTOR=multi` brings it back.
    if single_threaded {
        use bevy::ecs::schedule::SingleThreadedExecutor;
        let single = |schedules: &mut Schedules| {
            for (_, schedule) in schedules.iter_mut() {
                schedule.set_executor(SingleThreadedExecutor::new());
            }
        };
        single(&mut app.world_mut().resource_mut::<Schedules>());
        if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
            single(&mut render.world_mut().resource_mut::<Schedules>());
        }
    }
    #[cfg(all(target_arch = "wasm32", feature = "wasm-debug"))]
    app.add_plugins(startup_trace::StartupTracePlugin);
    scene::stage("main: app built, running");
    let exit = app.run();
    // Android keeps the process for a while, and GameActivity calls `android_main` in it again on
    // the next start: every `OnceLock` (the disc, the paths) is set once a process.
    #[cfg(target_os = "android")]
    std::process::exit(if exit.is_success() { 0 } else { 1 });
    #[cfg(not(target_os = "android"))]
    let _ = exit;
}
