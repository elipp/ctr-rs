//! The other local players of a split screen (`/players`): their karts on the grid, and the
//! views and devices that drive and follow them. The first player is ours, as ever.

use bevy::camera::visibility::RenderLayers;
use bevy::camera::{ClearColorConfig, Viewport};
use bevy::prelude::*;
use race::KartSpec;
use serde::{Deserialize, Serialize};

use super::input::Device;
use super::local::LocalView;
use super::{ChaseCamera, Drive, Extra, LocalPlayers, MainView, Pads, ViewOf};
use crate::pixel::RenderSize;
use crate::sky::SkyCamera;
use crate::{OverlayCamera, Track, player_layer};
use crate::controls::Controls;
use crate::kart::{KartBuilder, KartSlot};
use crate::toast::Toast;

/// The camera that draws the HUD of local player `.0`, in the player's part of the window (a UI
/// that has it as its `UiTargetCamera` is laid out there). Ours is the scene's, the others' come
/// and go with them.
#[derive(Component)]
pub struct HudCamera(pub usize);

/// The camera of local player `.0` that draws what goes under the figures of the HUD: the same
/// part of the window as [`HudCamera`]'s (`hud_view::Top::under`).
#[derive(Component)]
pub struct UnderCamera(pub usize);

/// Makes the players on the screen as many as `/players` says: the others' karts and views, and
/// what each drives with. A pad if there is one that no player has, else (for the second player)
/// the keyboard's second set of keys. Not before the level is up. In an online race the players
/// are the ones the roster gave us (`CurrentRace::locals`): the views follow those slots, and the
/// karts are the characters the host said.
pub(super) fn sync(
    wanted: Res<LocalPlayers>,
    chosen: Res<super::Chosen>,
    race_on: Res<crate::race_on::RaceOn>,
    track: Res<Track>,
    loading: Option<Res<crate::loading::Loading>>,
    mut drive: ResMut<Drive>,
    extras: Query<Entity, With<Extra>>,
    karts: Query<&KartSlot, With<Extra>>,
    main: Query<(&Projection, &Camera), (With<ChaseCamera>, With<MainView>)>,
    skies: Query<(&ViewOf, &Projection, &Camera), With<SkyCamera>>,
    pads: Pads,
    config: Res<crate::config::Config>,
    mut builder: KartBuilder,
    mut toasts: MessageWriter<Toast>,
) {
    if loading.is_some() {
        return;
    }
    // The slot of each local player (the first is ours) and the character it drives.
    let (slots, characters): (Vec<usize>, Vec<usize>) = match race_on.get() {
        // (Once `remote::build` has put the others on the grid. A spectator has no view of its own.)
        Some(online) if online.phase < crate::race_on::Phase::Spawned || online.spectating() => {
            return;
        }
        Some(online) => online
            .locals
            .iter()
            .map(|&slot| (slot, online.characters[slot] as usize))
            .unzip(),
        None => (0..wanted.0.clamp(1, super::MAX_PLAYERS))
            .map(|slot| (slot, chosen.character(slot, drive.character)))
            .unzip(),
    };
    let n = slots.len();
    // Both are there, as they should be: a new level takes the karts with the rest of the scene
    // (and starts a `Drive` of one view), a change of count leaves a mismatch.
    let slots_right = (1..n).all(|view| karts.iter().any(|k| k.0 == slots[view]))
        && drive.views.iter().zip(&slots).skip(1).all(|(view, &slot)| view.slot == slot);
    if drive.views.len() == n && karts.iter().count() == n - 1 && slots_right {
        return;
    }
    // The cameras of ours are the pattern of the others'. (Not up yet: the next frame.)
    let Some((projection, camera)) = main.iter().next() else {
        return;
    };
    let sky = skies
        .iter()
        .find(|(view, _, _)| view.0 == 0)
        .map(|(_, projection, camera)| (projection, camera.clear_color));
    for entity in &extras {
        builder.commands.entity(entity).try_despawn();
    }
    drive.views.truncate(1);
    let mut free: Vec<Entity> = pads.entities().map(|(entity, _)| entity).collect();
    free.reverse();
    // The HUD's cameras of the others (ours is the scene's, `scene::setup`), and the ones that go
    // under the figures of each, when there are several.
    if n > 1 {
        for view in 0..n {
            builder.commands.spawn((
                Extra,
                UnderCamera(view),
                crate::pixel::OwnTarget,
                Camera2d,
                Camera {
                    order: crate::pixel::UNDER_ORDER + view as isize,
                    clear_color: ClearColorConfig::None,
                    ..default()
                },
                config.msaa(),
                // UI only: on layer 0 it would run the visibility check over the whole world.
                RenderLayers::none(),
            ));
        }
        let gaps = SplitLayout::ALL.map(|layout| Grid::new(n, layout).gap_count());
        for gap in 0..gaps.into_iter().max().unwrap_or(0) {
            builder.commands.spawn((
                Extra,
                Gap(gap),
                Node {
                    position_type: PositionType::Absolute,
                    ..default()
                },
                BackgroundColor(Color::BLACK),
                GlobalZIndex(i32::MIN),
                Pickable::IGNORE,
            ));
        }
        for view in 1..n {
            builder.commands.spawn((
                Extra,
                HudCamera(view),
                crate::pixel::OwnTarget,
                Camera2d,
                Camera {
                    order: crate::pixel::HUD_ORDER + view as isize,
                    clear_color: ClearColorConfig::None,
                    ..default()
                },
                config.msaa(),
                RenderLayers::none(),
            ));
        }
    }
    for view in 1..n {
        let (slot, character) = (slots[view], characters[view]);
        let kit = builder.kit(character);
        let spec = KartSpec {
            character,
            anim_num_frames: kit.anim_num_frames(),
            bot: false,
            line: None,
        };
        let birth = race::Kart::birth(&track.0, slot, &spec);
        let device = match free.pop() {
            Some(pad) => Device::Pad(pad),
            None if view == 1 => Device::Keys(Box::new(Controls::second())),
            None => {
                toasts.write(Toast::new(
                    format!("Player {} has no pad: connect one, then /players again", view + 1),
                    4000,
                ));
                Device::Keys(Box::new(Controls::none()))
            }
        };
        let kart = builder.spawn_in(
            &kit,
            Transform::default(),
            false,
            player_layer(view),
            Some((slot, &birth)),
        );
        builder.commands.entity(kart).insert(Extra);
        spawn_cameras(
            &mut builder.commands,
            view,
            projection,
            camera.clear_color,
            sky,
        );
        let mut view = LocalView::new(&track, &birth.driver, slot, device);
        view.spec = Some(spec);
        drive.views.push(view);
    }
}

/// The cameras that draw the picture of local player `view`: the sky, the main camera (which the
/// view moves, `follow::chase_extra`) and, over it, the one that draws the kart in a layer of its
/// own, with only the depth buffer cleared. Their orders are in between the first player's and
/// the ones of the window's, one set of three for each player.
fn spawn_cameras(
    commands: &mut Commands,
    view: usize,
    projection: &Projection,
    clear: ClearColorConfig,
    sky: Option<(&Projection, ClearColorConfig)>,
) {
    // After the first player's cameras: the first camera to draw into the picture clears all of
    // it, which wipes what an earlier one drew in its part. Under the present camera and the HUD's
    // (`pixel::PRESENT_ORDER`).
    let order = 10 * view as isize;
    if let Some((projection, clear)) = sky {
        commands.spawn((
            Extra,
            crate::sky::camera(view, order - 1, clear, projection.clone()),
        ));
    }
    commands
        .spawn((
            Extra,
            // (Not the one the world's systems follow: see `OverlayCamera`.)
            OverlayCamera,
            MainView(view),
            ViewOf(view),
            Camera3d::default(),
            Camera {
                order,
                clear_color: clear,
                ..default()
            },
            projection.clone(),
            Transform::default(),
            RenderLayers::layer(0),
        ))
        .with_child((
            OverlayCamera,
            ViewOf(view),
            // Its own trail of the clock (`clock.rs`).
            crate::clock::ClockTrail::default(),
            Camera3d::default(),
            Camera {
                order: order + 1,
                clear_color: ClearColorConfig::None,
                ..default()
            },
            projection.clone(),
            Transform::default(),
            crate::overlay_layers(view),
        ));
}

/// How much of the picture goes between the players' parts: a quarter of retail's on its 512 by
/// 216 screen (4 lines between the rows, 6 pixels between the columns), which looked too thick.
/// At least a pixel of the picture each.
const ROW_GAP: f32 = 1.0 / 216.0;
const COLUMN_GAP: f32 = 1.5 / 512.0;

/// How the views share the window where their count leaves a choice: two players, and seven or
/// eight (`Config::split_layout`, the pause menu's Layout).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum SplitLayout {
    /// Two one above the other, seven or eight in 3 by 3: views of about the window's shape.
    #[default]
    Wide,
    /// Two side by side, seven or eight in 4 by 2.
    Tall,
}

impl SplitLayout {
    pub const ALL: [SplitLayout; 2] = [SplitLayout::Wide, SplitLayout::Tall];
}

/// The parts of the window of `n` local players: columns and rows, filled a row at a time, the
/// cells past the last player left black.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grid {
    n: u32,
    columns: u32,
    rows: u32,
}

impl Grid {
    pub fn new(n: usize, layout: SplitLayout) -> Grid {
        use SplitLayout::*;
        let (columns, rows) = match (n, layout) {
            (0 | 1, _) => (1, 1),
            (2, Wide) => (1, 2),
            (2, Tall) => (2, 1),
            (3 | 4, _) => (2, 2),
            (5 | 6, _) => (3, 2),
            (7 | 8, Tall) => (4, 2),
            _ => (3, 3),
        };
        Grid {
            n: n.max(1) as u32,
            columns,
            rows,
        }
    }

    pub fn split(self) -> bool {
        self.n > 1
    }

    pub fn cells(self) -> u32 {
        self.columns * self.rows
    }

    /// The column and the row of `view`.
    fn cell(self, view: usize) -> UVec2 {
        UVec2::new(view as u32 % self.columns, view as u32 / self.columns)
    }

    /// The [`Gap`]s: a bar between each two rows and each two columns, and the empty cells.
    fn gap_count(self) -> usize {
        (self.columns - 1 + self.rows - 1 + self.cells() - self.n) as usize
    }
}

/// A black part of the window between the players' parts, the `.0`th of [`gaps`]. On the
/// window's UI, under its menus; the HUD's are in the parts, so never under these. As many as the
/// layout with the most needs: the others' spare ones are left empty.
#[derive(Component, Clone, Copy)]
pub(super) struct Gap(usize);

/// Where `cell` of `grid` is on a picture of `size`: a part of it, as its position and size.
fn rect(cell: UVec2, grid: Grid, size: UVec2) -> (UVec2, UVec2) {
    let gap = |share: f32, of: u32, length: u32| {
        if of > 1 { ((length as f32 * share).round() as u32).max(1) } else { 0 }
    };
    let gaps = UVec2::new(
        gap(COLUMN_GAP, grid.columns, size.x),
        gap(ROW_GAP, grid.rows, size.y),
    );
    // The start and the end of part `i` of `of` along a `length` with `gap` between the parts.
    let span = |i: u32, of: u32, length: u32, gap: u32| {
        let inner = length.saturating_sub(gap * (of - 1));
        (i * inner / of + i * gap, (i + 1) * inner / of + i * gap)
    };
    let (x0, x1) = span(cell.x, grid.columns, size.x, gaps.x);
    let (y0, y1) = span(cell.y, grid.rows, size.y, gaps.y);
    let from = UVec2::new(x0, y0);
    (from, (UVec2::new(x1, y1) - from).max(UVec2::ONE))
}

/// Where the black goes between the parts of the window, in its logical pixels: the bars across
/// between the rows and down between the columns, then the empty cells, each out to the window's
/// edges where it is at them.
fn gaps(grid: Grid, size: &RenderSize) -> Vec<Rect> {
    let all = size.window;
    let cell = |column: u32, row: u32| window_cell(UVec2::new(column, row), grid, size);
    let across = (1..grid.rows)
        .map(|row| Rect::new(0.0, cell(0, row - 1).max.y, all.x, cell(0, row).min.y));
    let down = (1..grid.columns)
        .map(|column| Rect::new(cell(column - 1, 0).max.x, 0.0, cell(column, 0).min.x, all.y));
    let empty = (grid.n..grid.cells()).map(|i| {
        let at = grid.cell(i as usize);
        let part = cell(at.x, at.y);
        let x = if at.x + 1 == grid.columns { all.x } else { part.max.x };
        let y = if at.y + 1 == grid.rows { all.y } else { part.max.y };
        Rect::new(part.min.x, part.min.y, x, y)
    });
    across.chain(down).chain(empty).collect()
}

/// Puts each camera of a player in the player's part of the picture, and has the main cameras draw
/// the others' karts (which are in layers of their own).
pub(super) fn layout(
    drive: Res<Drive>,
    size: Res<RenderSize>,
    mut cameras: Query<(
        Entity,
        &ViewOf,
        &mut Camera,
        Option<&MainView>,
        Option<&RenderLayers>,
    ), (Without<HudCamera>, Without<UnderCamera>)>,
    mut huds: Query<(Option<&HudCamera>, Option<&UnderCamera>, &mut Camera), Or<(With<HudCamera>, With<UnderCamera>)>>,
    windows: Query<&Window, With<bevy::window::PrimaryWindow>>,
    mut black: Query<(&Gap, &mut Node)>,
    ui: Res<UiScale>,
    config: Res<crate::config::Config>,
    mut commands: Commands,
) {
    let n = drive.views.len();
    let grid = Grid::new(n, config.split_layout);
    for (entity, view, mut camera, main, layers) in &mut cameras {
        if view.0 >= n {
            continue;
        }
        let wanted = grid.split().then(|| rect(grid.cell(view.0), grid, size.physical));
        let have = (camera.viewport.as_ref()).map(|v| (v.physical_position, v.physical_size));
        if have != wanted {
            camera.viewport = wanted.map(|(position, size)| Viewport {
                physical_position: position,
                physical_size: size,
                ..default()
            });
        }
        if main.is_some() {
            let mut wanted = vec![0];
            wanted.extend((0..n).filter(|&other| other != view.0).map(player_layer));
            let wanted = RenderLayers::from_layers(&wanted);
            if layers != Some(&wanted) {
                commands.entity(entity).insert(wanted);
            }
        }
    }
    // The HUD's cameras draw on the window, which is not the picture's size (the picture may be
    // pixelated, `pixel.rs`): the same parts, as the picture is shown on it.
    let Ok(window) = windows.single() else {
        return;
    };
    let on_window = |view: usize| {
        let rect = window_rect(view, grid, &size);
        let scale = window.scale_factor();
        let from = (rect.min * scale).round().as_uvec2();
        let to = (rect.max * scale).round().as_uvec2().min(window.physical_size());
        (from, (to.saturating_sub(from)).max(UVec2::ONE))
    };
    for (hud, under, mut camera) in &mut huds {
        let Some(view) = hud.map(|h| h.0).or(under.map(|u| u.0)) else {
            continue;
        };
        if view >= n {
            continue;
        }
        let (position, size) = on_window(view);
        let have = (camera.viewport.as_ref()).map(|v| (v.physical_position, v.physical_size));
        if have != Some((position, size)) {
            camera.viewport = Some(Viewport {
                physical_position: position,
                physical_size: size,
                ..default()
            });
        }
    }
    if n <= 1 {
        return;
    }
    let gaps = gaps(grid, &size);
    for (gap, mut node) in &mut black {
        let rect = gaps.get(gap.0).copied().unwrap_or_default();
        let px = |v: f32| Val::Px(v / ui.0);
        let (left, top, width, height) =
            (px(rect.min.x), px(rect.min.y), px(rect.width()), px(rect.height()));
        if (node.left, node.top, node.width, node.height) != (left, top, width, height) {
            (node.left, node.top, node.width, node.height) = (left, top, width, height);
        }
    }
}

/// Where local player `view` of `grid` is on the window, in its logical pixels: all of it for
/// one. The part of the picture that the view's cameras draw, as the picture is shown on the
/// window (cut to the window, which the picture may stick out of a little).
pub(crate) fn window_rect(view: usize, grid: Grid, size: &RenderSize) -> Rect {
    window_cell(grid.cell(view), grid, size)
}

fn window_cell(cell: UVec2, grid: Grid, size: &RenderSize) -> Rect {
    let window = Rect::from_corners(Vec2::ZERO, size.window);
    if !grid.split() {
        return window;
    }
    let (position, part) = rect(cell, grid, size.physical);
    let corner = |at: UVec2| size.to_window(at.as_vec2() / size.scale_factor);
    Rect::from_corners(corner(position), corner(position + part)).intersect(window)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(n: usize, layout: SplitLayout, size: UVec2) -> Vec<(UVec2, UVec2)> {
        let grid = Grid::new(n, layout);
        (0..n).map(|view| rect(grid.cell(view), grid, size)).collect()
    }

    #[test]
    fn two_players_are_one_above_the_other_with_a_gap() {
        // A line of 216: 5 of 1080.
        let size = UVec2::new(1920, 1080);
        let parts = parts(2, SplitLayout::Wide, size);
        assert_eq!(parts[0], (UVec2::new(0, 0), UVec2::new(1920, 537)));
        assert_eq!(parts[1], (UVec2::new(0, 542), UVec2::new(1920, 538)));
    }

    #[test]
    fn tall_two_players_are_side_by_side() {
        let parts = parts(2, SplitLayout::Tall, UVec2::new(1920, 1080));
        assert_eq!(parts[0].1.y, 1080);
        assert!(parts[0].0.x + parts[0].1.x < parts[1].0.x);
        assert_eq!(parts[1].0.x + parts[1].1.x, 1920);
    }

    #[test]
    fn grids_have_gaps_between_and_reach_the_edges() {
        for size in [UVec2::new(1001, 601), UVec2::new(160, 90)] {
            for n in 3..=crate::drive::MAX_PLAYERS {
                for layout in SplitLayout::ALL {
                    let grid = Grid::new(n, layout);
                    assert!(n as u32 <= grid.cells());
                    let parts = parts(n, layout, size);
                    for &(position, part) in &parts {
                        assert!(position.x + part.x <= size.x && position.y + part.y <= size.y);
                    }
                    let columns = grid.columns as usize;
                    // At least a pixel between the columns and between the rows.
                    assert!(parts[0].0.x + parts[0].1.x < parts[1].0.x);
                    assert!(parts[0].0.y + parts[0].1.y < parts[columns].0.y);
                    // The outer edges are the picture's.
                    let right = parts[columns - 1];
                    assert_eq!(right.0.x + right.1.x, size.x);
                    let bottom = parts[n - 1];
                    assert_eq!(bottom.0.y + bottom.1.y, size.y);
                }
            }
        }
    }
}
