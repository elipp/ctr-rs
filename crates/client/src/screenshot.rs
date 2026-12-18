//! `/screenshot` (or F12): the window as a PNG, without the HUD. For the one frame that is captured,
//! every root UI node is hidden (the HUD, the name plates, the console, the menus) and so is the
//! camera of the HUD's 3D figures. The next frame puts them back as they were.

use bevy::camera::visibility::VisibilitySystems;
use bevy::prelude::*;
use bevy::render::view::screenshot::{Screenshot, save_to_disk};

use crate::command::Action;
use crate::console::console;

/// The camera of the HUD's figures (the fruit and the tracker), which are not UI (`scene.rs`).
#[derive(Component)]
pub(crate) struct FiguresCamera;

pub struct ScreenshotPlugin;

impl Plugin for ScreenshotPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Shot>()
            .add_systems(First, restore)
            .add_systems(Update, (key, ask).chain())
            .add_systems(PostUpdate, take.before(VisibilitySystems::VisibilityPropagate));
    }
}

#[derive(Resource, Default)]
struct Shot {
    asked: bool,
    /// What `take` hid, and how it was.
    hidden: Vec<(Entity, Visibility)>,
    cameras: Vec<Entity>,
}

fn key(keys: Res<ButtonInput<KeyCode>>, mut actions: MessageWriter<Action>) {
    if keys.just_pressed(KeyCode::F12) {
        actions.write(Action::Screenshot);
    }
}

fn ask(mut actions: MessageReader<Action>, mut shot: ResMut<Shot>) {
    for action in actions.read() {
        if matches!(action, Action::Screenshot) {
            shot.asked = true;
        }
    }
}

/// After every system that sets a node's visibility, so that nothing shows it again this frame.
fn take(
    mut shot: ResMut<Shot>,
    mut nodes: Query<(Entity, &mut Visibility, Option<&ChildOf>), With<Node>>,
    is_node: Query<(), With<Node>>,
    mut cameras: Query<(Entity, &mut Camera), With<FiguresCamera>>,
    mut commands: Commands,
) {
    if !std::mem::take(&mut shot.asked) {
        return;
    }
    // (A node under something that is not UI, like a level's root, is a root of the UI too.)
    for (entity, mut visibility, parent) in &mut nodes {
        let root = parent.is_none_or(|p| !is_node.contains(p.parent()));
        if root && *visibility != Visibility::Hidden {
            shot.hidden.push((entity, *visibility));
            *visibility = Visibility::Hidden;
        }
    }
    for (entity, mut camera) in &mut cameras {
        if camera.is_active {
            camera.is_active = false;
            shot.cameras.push(entity);
        }
    }
    let Some(path) = next_path() else {
        return;
    };
    commands.spawn(Screenshot::primary_window()).observe(save_to_disk(path.clone())).observe(
        move |_: On<bevy::render::view::screenshot::ScreenshotCaptured>| {
            // (`save_to_disk`'s own errors are in the console already.)
            #[cfg(not(target_arch = "wasm32"))]
            if path.exists() {
                console!("Saved {}", path.display());
            }
        },
    );
}

/// A file name not taken yet. (The browser downloads it, under its name alone.)
fn next_path() -> Option<std::path::PathBuf> {
    #[cfg(target_arch = "wasm32")]
    {
        Some("ctr-rs.png".into())
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let dir = crate::paths::screenshots();
        if let Err(why) = std::fs::create_dir_all(&dir) {
            error!("Can't make {}: {why}", dir.display());
            return None;
        }
        (1..).map(|n| dir.join(format!("{n:04}.png"))).find(|path| !path.exists())
    }
}

/// Puts back what `take` hid, unless something changed it since.
fn restore(
    mut shot: ResMut<Shot>,
    mut nodes: Query<&mut Visibility, With<Node>>,
    mut cameras: Query<&mut Camera, With<FiguresCamera>>,
) {
    for (entity, was) in std::mem::take(&mut shot.hidden) {
        if let Ok(mut visibility) = nodes.get_mut(entity)
            && *visibility == Visibility::Hidden
        {
            *visibility = was;
        }
    }
    for entity in std::mem::take(&mut shot.cameras) {
        if let Ok(mut camera) = cameras.get_mut(entity) {
            camera.is_active = true;
        }
    }
}
