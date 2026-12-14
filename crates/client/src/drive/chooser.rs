//! The racer menu of each local player: Select on a pad (or the "Racer menu" key, C for the first
//! player and B for the keyboard's second set) opens a grid of portraits (`icon_grid`, Pick mode)
//! in that player's part of the window, with the pick's profile beside it. The portraits shrink
//! to fit the part ([`fit`]): with 2 or 4 players a part is only 120 of the 240 lines tall.
//!
//! However it is opened (its key, Select, the pause menu's Character select, `/character`, the
//! page's button), it is the same menu, and it pauses what the pause menu does (`pause::Hold`).
//! In a lobby's race, which goes on, the player's kart gets a neutral pad instead (`drive_tick`):
//! it coasts, as the first player's does while the pause menu is open.
//!
//! The first player's pick goes the way `/character` does (the lobby may refuse it, and says so).
//! The others' karts are swapped here, offline only (the change is not in the rollback's
//! snapshots). In a lobby that is not racing a pick goes to the session instead, and the kart
//! changes when the host's roster says so (`sync`): the host may have fixed the racers. The picks
//! are kept ([`Chosen`]), so that a new level or `/players` gives the players the racers they
//! picked.

use bevy::prelude::*;
use race::KartSpec;
use render::font::{Font, Gradient};
use vehicle::stats::{CHARACTER_ENGINES, Stats};

use super::input::{Consume, Controller};
use super::Drive;
use crate::command::Action;
use crate::font::{CtrText, Fonts, TexelSize};
use crate::icon_grid::{self, HasIconGrid, Icons, Mode, SheetId, Steered};
use crate::lobby::Lobby;
use crate::pause::{BORDER, HoldSound, PANEL, Panel, PauseMenu};
use crate::props::Sim;
use crate::sound::{MENU_BACK_SFX, MENU_MOVE_SFX, MENU_TAKE_SFX, Sounds};
use crate::CHARACTERS;

/// The panel's padding, in texels.
const PADDING: usize = 6;
const COLUMNS: usize = 4;
/// Between the grid and the profile.
const GAP: usize = 8;
/// Largest first; [`fit`] takes the first that fits. The sheet is drawn stretched, so the smaller
/// ones are only blurrier, not cropped.
const PORTRAIT_SIZES: [UVec2; 3] = [UVec2::new(43, 25), UVec2::new(32, 19), UVec2::new(22, 13)];
const BAR: usize = 40;
const BAR_HEIGHT: usize = 4;
/// The fill of the weakest class: an empty bar would read as "none at all".
const BAR_FLOOR: f32 = 0.3;
const BAR_FILL: Color = Color::srgb(1.0, 0.6, 0.1);
const BAR_TRACK: Color = Color::srgba(0.0, 0.0, 0.0, 0.6);

/// What one local player's menu keeps.
#[derive(Default)]
pub(crate) struct Chooser {
    pub open: bool,
    /// The racer under the cursor; a grid index too, as the grid's cells are the racers in order.
    pick: usize,
    /// The racer driven when it opened, framed as Pick mode's pick.
    current: usize,
    /// Which way the left stick was pushed the last frame, to tap with it.
    stick: IVec2,
}

impl Chooser {
    fn open_on(&mut self, current: usize) {
        self.open = true;
        self.pick = current;
        self.current = current;
    }

    /// `way` in screen order (+y down). Off the top or the bottom it wraps to the other end of the
    /// column: the grid is all there is in this menu.
    fn step(&mut self, way: IVec2) -> bool {
        let len = CHARACTERS.len();
        match icon_grid::steer(&mut self.pick, len, COLUMNS, way) {
            Steered::Moved => true,
            Steered::Stayed => false,
            Steered::Off(from) => {
                let column = self.pick % COLUMNS;
                let top = icon_grid::entered(len, COLUMNS, from);
                self.pick = (top + column).min(len - 1);
                true
            }
        }
    }
}

/// Pointer picks, from the grids' observers (which can't reach `Drive`'s views); `input` takes
/// them. A grid's id is its view.
#[derive(Resource, Default)]
pub(super) struct ChooserPointer {
    pointed: Option<(usize, usize)>,
    taken: Option<(usize, usize)>,
}

impl HasIconGrid for ChooserPointer {
    fn point_icon(&mut self, grid: usize, icon: usize) {
        self.pointed = Some((grid, icon));
    }

    fn take_icon(&mut self, grid: usize, icon: usize) {
        self.taken = Some((grid, icon));
    }
}

/// The racers the local players picked, by view (the first is picked by `/character`, and is
/// [`Drive::character`]). A player that never picked has the one that follows the first's.
#[derive(Resource, Default)]
pub struct Chosen(Vec<Option<usize>>, Vec<Option<usize>>);

impl Chosen {
    fn set(&mut self, view: usize, character: usize) {
        if self.0.len() <= view {
            self.0.resize(view + 1, None);
        }
        self.0[view] = Some(character);
    }

    /// Picked in a lobby and sent, but not yet the host's word (it is in the roster once it is).
    fn want(&mut self, view: usize, character: usize) {
        if self.1.len() <= view {
            self.1.resize(view + 1, None);
        }
        self.1[view] = Some(character);
    }

    fn wanted(&self, view: usize) -> Option<usize> {
        self.1.get(view).copied().flatten()
    }

    /// The racer of local player `view`, when the first drives `first`.
    pub fn character(&self, view: usize, first: usize) -> usize {
        self.0
            .get(view)
            .copied()
            .flatten()
            .unwrap_or((first + view) % CHARACTERS.len())
    }
}

/// `/character` alone: our first player's racer menu opens, as
/// its key would open it.
#[derive(Resource, Default)]
pub(crate) struct RacerMenuAsked(bool);

pub(super) fn ask(mut actions: MessageReader<Action>, mut asked: ResMut<RacerMenuAsked>) {
    asked.0 |= actions.read().any(|a| matches!(a, Action::RacerMenu));
}

/// Opens and closes the menus, moves the picks, and takes them.
#[allow(clippy::too_many_arguments)]
pub(super) fn input(
    // The controller reads the keys, which a pick's Enter and a back's Triangle are then
    // cleared from.
    mut input: ParamSet<(Controller, Consume)>,
    mut drive: ResMut<Drive>,
    mut sim: ResMut<Sim>,
    mut chosen: ResMut<Chosen>,
    lobby: Res<Lobby>,
    race_on: Res<crate::race_on::RaceOn>,
    pause: Res<PauseMenu>,
    sounds: Option<Res<Sounds>>,
    mut hold_sound: MessageWriter<HoldSound>,
    mut pointer: ResMut<ChooserPointer>,
    mut menu_asked: ResMut<RacerMenuAsked>,
    mut kits: ResMut<crate::Kits>,
    mut actions: MessageWriter<Action>,
) {
    // The pause menu has the controls (and the pads' buttons are its own then). Opened over the
    // racer menus (Escape), it takes their place.
    if pause.open {
        for view in &mut drive.views {
            view.chooser.open = false;
        }
    }
    if pause.open || pause.takes_keys() {
        *pointer = ChooserPointer::default();
        return;
    }
    let sound = |id| {
        if let Some(sounds) = &sounds {
            sounds.menu(id);
        }
    };
    let locked = race_on.is_on() || lobby.characters_locked();
    let pointed = pointer.pointed.take();
    let pointer_taken = pointer.taken.take();
    // (Taken even when it is open already: left set, it would open it again once closed.)
    let asked = std::mem::take(&mut menu_asked.0);
    // Opening and closing one may start or end the pause, which plays these: `pause::Hold`.
    let mut hold_sound = |id| {
        hold_sound.write(HoldSound(id));
    };
    let mut picked = Vec::new();
    let mut entered = false;
    let mut backed = Vec::new();
    let controller = input.p0();
    for view in 0..drive.views.len() {
        let device = drive.views[view].device.clone();
        let mut stick = drive.views[view].chooser.stick;
        let taps = controller.menu(&device, &mut stick);
        let current = if view == 0 {
            drive.character
        } else {
            drive.views[view].spec.map_or(0, |spec| spec.character)
        };
        let chooser = &mut drive.views[view].chooser;
        chooser.stick = stick;
        let toggle = taps.toggle || (view == 0 && asked);
        if !chooser.open {
            // (No menu in a race or a cup: the racers are fixed then.)
            if !toggle || locked {
                continue;
            }
            chooser.open_on(current);
            hold_sound(MENU_TAKE_SFX);
            continue;
        }
        let way = IVec2::new(
            taps.right as i32 - taps.left as i32,
            taps.down as i32 - taps.up as i32,
        );
        let mut moved = way != IVec2::ZERO && chooser.step(way);
        if let Some((_, icon)) = pointed.filter(|&(v, icon)| v == view && icon != chooser.pick) {
            chooser.pick = icon;
            moved = true;
        }
        if moved {
            sound(MENU_MOVE_SFX);
        }
        let clicked = pointer_taken.filter(|&(v, _)| v == view);
        if let Some((_, icon)) = clicked {
            chooser.pick = icon;
        }
        if taps.take || clicked.is_some() {
            entered |= taps.take && matches!(device, super::Device::Primary);
            chooser.open = false;
            picked.push((view, chooser.pick));
            hold_sound(MENU_TAKE_SFX);
        } else if taps.back || taps.triangle || toggle {
            if taps.triangle {
                backed.push(device);
            }
            chooser.open = false;
            hold_sound(MENU_BACK_SFX);
        }
    }
    // (Or the command line opens too: `command::open`.)
    if entered {
        input.p1().key(KeyCode::Enter);
        input.p1().key(KeyCode::NumpadEnter);
    }
    for device in backed {
        input.p1().tap(&device, crate::controls::Control::Speedometer, GamepadButton::North);
    }
    for (view, character) in picked {
        if view == 0 {
            if character != drive.character {
                actions.write(Action::Character(character as u32));
            }
            continue;
        }
        if lobby.is_open() {
            // The kart changes when the host says so (`sync`): it may have fixed the racers.
            chosen.want(view, character);
            let acked = lobby.own_extras().unwrap_or_default();
            let extras: Vec<u8> = (1..drive.views.len())
                .map(|v| {
                    chosen
                        .wanted(v)
                        .or_else(|| acked.get(v - 1).map(|&c| c as usize))
                        .unwrap_or_else(|| chosen.character(v, drive.character))
                        as u8
                })
                .collect();
            lobby.set_extras(&extras);
        } else {
            chosen.set(view, character);
            swap(view, character, &mut drive, &mut sim, &mut kits);
        }
    }
}

/// Takes the host's word on our extras' racers: in a lobby, their karts follow the roster (our
/// entry of it), not the picks, which the host may have turned down.
pub(super) fn sync(
    mut drive: ResMut<Drive>,
    mut sim: ResMut<Sim>,
    mut chosen: ResMut<Chosen>,
    lobby: Res<Lobby>,
    race_on: Res<crate::race_on::RaceOn>,
    mut kits: ResMut<crate::Kits>,
) {
    if !lobby.is_open() || lobby.characters_locked() {
        // (A pick that never came back is dropped.)
        chosen.1.clear();
        return;
    }
    // (The race has its own karts, from the start.)
    if race_on.is_on() {
        return;
    }
    let Some(acked) = lobby.own_extras() else {
        return;
    };
    for view in 1..drive.views.len() {
        let Some(&character) = acked.get(view - 1) else {
            continue;
        };
        let character = character as usize;
        if chosen.wanted(view) == Some(character) {
            chosen.1[view] = None;
        }
        if drive.views[view].spec.is_some_and(|s| s.character != character) {
            chosen.set(view, character);
            swap(view, character, &mut drive, &mut sim, &mut kits);
        }
    }
}

/// The kart of `view` is `character` from now on.
fn swap(view: usize, character: usize, drive: &mut Drive, sim: &mut Sim, kits: &mut crate::Kits) {
    let slot = drive.views[view].slot;
    if drive.views[view].spec.is_some_and(|s| s.character == character)
        || slot >= sim.race.karts.len()
    {
        return;
    }
    let kit = kits.get(character);
    sim.set_racer(slot, &kit);
    drive.views[view].spec = Some(KartSpec {
        character,
        anim_num_frames: kit.anim_num_frames(),
        bot: false,
        line: None,
    });
}


/// The profile's stats: the engine class's numbers that differ by class and that a player feels.
const STATS: [(&str, fn(&Stats) -> i32); 3] = [
    ("Speed", |s| s.speed_class_stat as i32),
    ("Accel", |s| s.accel_class_stat as i32),
    ("Turn", |s| s.turn_rate as i32),
];

/// `character`'s bars, each from [`BAR_FLOOR`] (the weakest class) to 1 (the strongest).
fn profile(character: usize) -> [f32; 3] {
    let stats = |c: usize| Stats::for_class(CHARACTER_ENGINES[c]);
    let ours = stats(character);
    STATS.map(|(_, stat)| {
        let all = (0..CHARACTER_ENGINES.len()).map(|c| stat(&stats(c)));
        let (low, high) = all.fold((i32::MAX, i32::MIN), |(l, h), v| (l.min(v), h.max(v)));
        let at = if high > low {
            (stat(&ours) - low) as f32 / (high - low) as f32
        } else {
            1.0
        };
        BAR_FLOOR + (1.0 - BAR_FLOOR) * at
    })
}

/// The top node of player `.0`'s menu. On the window's UI, over the pause's dimming (which it
/// brings on, `pause_dim`), in the player's part of the window: on the player's HUD camera it
/// would be dimmed with the rest.
#[derive(Component)]
pub(super) struct ChooserUi {
    view: usize,
    /// What it was fit to (`fit`): another takes it down, to be fit again.
    grid: super::Grid,
}

#[derive(Component)]
pub(super) struct ChooserName(usize);

/// The button that takes the pick, under the profile of view `.0`'s menu.
#[derive(Component)]
pub(super) struct ChooserHint(usize);

/// Above [`ChooserHint`], in texels.
const HINT_GAP: usize = 6;

/// What takes the pick on `device` (`Controller::menu`'s `take`): Enter on the keyboard, a second
/// set of keys' hop, Cross.
fn take_prompt(device: &super::Device) -> crate::prompt::Prompt {
    use crate::pad_glyph::PadGlyph;
    use crate::prompt::Prompt;
    match device {
        super::Device::Keys(controls) => {
            Prompt::bound(PadGlyph::Cross, controls.keys(crate::controls::Control::Hop), "select")
        }
        _ => Prompt::new(PadGlyph::Cross, KeyCode::Enter, "select"),
    }
}

/// The fill of stat `stat` (of [`STATS`]) of view `view`'s profile.
#[derive(Component)]
pub(super) struct ChooserBar {
    view: usize,
    stat: usize,
}

/// How the menu is laid out, in texels.
struct Layout {
    portrait: UVec2,
    profile: usize,
    /// The panel is drawn this much as big, about its middle: below 1 where even the smallest
    /// portraits' panel does not fit (eight players).
    scale: f32,
}

/// The largest portraits whose panel fits `area`, or the smallest, shrunk to fit. `label`: the
/// widest stat label; `name`: the widest racer name.
fn fit(area: Vec2, label: usize, name: usize) -> Layout {
    let profile = name.max(label + 4 + BAR);
    let line = Font::Middle.line_height();
    // The name, the stats, and the hint, whose keycap is a little taller than a line.
    let profile_height = line + 3 + STATS.len() * (line + 3) + HINT_GAP + line + 3;
    let panel = |portrait| {
        let grid = icon_grid::extent(CHARACTERS.len(), COLUMNS, portrait, true);
        let wide = 2 * PADDING + 2 + grid.x as usize + GAP + profile;
        let tall = 2 * PADDING + 2 + line + 3 + (grid.y as usize).max(profile_height);
        Vec2::new(wide as f32, tall as f32)
    };
    let layout = |portrait, scale| Layout { portrait, profile, scale };
    for portrait in PORTRAIT_SIZES {
        if panel(portrait).cmple(area).all() {
            return layout(portrait, 1.0);
        }
    }
    let smallest = PORTRAIT_SIZES[PORTRAIT_SIZES.len() - 1];
    let fits = area / panel(smallest);
    layout(smallest, fits.min_element().min(1.0))
}

/// Puts each open menu up (in the player's part of the window, which `hud_view::target` sees to)
/// and takes it down when it closes, and has the cursor, the name and the bars follow the pick.
#[allow(clippy::too_many_arguments)]
pub(super) fn show(
    mut commands: Commands,
    drive: Res<Drive>,
    size: Res<TexelSize>,
    fonts: Res<Fonts>,
    render: Res<crate::pixel::RenderSize>,
    mut sheets: ResMut<icon_grid::Sheets>,
    textures: Res<crate::Textures>,
    mut images: ResMut<Assets<Image>>,
    ui: Res<UiScale>,
    mut roots: Query<(Entity, &ChooserUi, &mut Node)>,
    mut names: Query<
        (&ChooserName, &mut CtrText),
        (Without<icon_grid::GridCaption<ChooserPointer>>, Without<ChooserHint>),
    >,
    mut bars: Query<(&ChooserBar, &mut Node), Without<ChooserUi>>,
    (last, config, mut hints): (
        Res<crate::last_input::LastInput>,
        Res<crate::config::Config>,
        Query<
            (&ChooserHint, &mut CtrText),
            (Without<ChooserName>, Without<icon_grid::GridCaption<ChooserPointer>>),
        >,
    ),
    mut frames: icon_grid::Frames<ChooserPointer>,
    mut captions: icon_grid::Captions<ChooserPointer>,
) {
    let views = drive.views();
    let grid = super::Grid::new(views.len(), config.split_layout);
    let mut have = Vec::new();
    // The player's part of the window, in UI units: it moves with `/players` and the window.
    let place = |view: usize, node: &mut Node| {
        let rect = super::window_rect(view, grid, &render);
        let px = |v: f32| Val::Px(v / ui.0);
        let wanted = (px(rect.min.x), px(rect.min.y), px(rect.width()), px(rect.height()));
        if (node.left, node.top, node.width, node.height) != wanted {
            (node.left, node.top, node.width, node.height) = wanted;
        }
    };
    for (entity, root, mut node) in &mut roots {
        let view = root.view;
        let open = views.get(view).is_some_and(|v| v.chooser.open);
        if !open || size.is_changed() || root.grid != grid {
            commands.entity(entity).despawn();
        } else {
            place(view, &mut node);
            have.push(view);
        }
    }
    if !size.is_changed() {
        for (view, local) in views.iter().enumerate() {
            if !local.chooser.open || have.contains(&view) {
                continue;
            }
            let atlas = fonts.atlas(Font::Middle);
            let widest = |texts: &mut dyn Iterator<Item = &str>| {
                texts.map(|t| atlas.layout(t).width).max().unwrap_or(0)
            };
            // (`TexelSize` is in UI units: `UiScale` logical pixels.)
            let area = super::window_rect(view, grid, &render).size() / ui.0 / size.0;
            let layout = fit(
                area,
                widest(&mut STATS.iter().map(|(label, _)| *label)),
                widest(&mut CHARACTERS.iter().copied()),
            );
            let sheet = sheets.get(SheetId::Portraits, &textures.vram, &mut images);
            let mut node = Node {
                position_type: PositionType::Absolute,
                justify_content: JustifyContent::Center,
                align_items: AlignItems::Center,
                ..default()
            };
            place(view, &mut node);
            let rect = super::window_rect(view, grid, &render);
            info!(
                "chooser {view}: window {:?} logical, {:?} physical (x{}), ui scale {}, texel {:?} | view {:?} logical, area {:?} texels (with ui scale: {:?}) | fit: portrait {:?}, scale {}",
                render.window,
                render.physical,
                render.scale_factor,
                ui.0,
                size.0,
                rect.size(),
                area,
                rect.size() / ui.0 / size.0,
                layout.portrait,
                layout.scale,
            );
            spawn(&mut commands, ChooserUi { view, grid }, node, &local.chooser, &size, &layout, sheet);
        }
    }
    let pick = |view: usize| views.get(view).filter(|v| v.chooser.open).map(|v| v.chooser.pick);
    for (name, mut text) in &mut names {
        let Some(pick) = pick(name.0) else {
            continue;
        };
        if text.text != CHARACTERS[pick] {
            text.text = CHARACTERS[pick].to_string();
        }
    }
    for (hint, mut text) in &mut hints {
        let Some(local) = views.get(hint.0).filter(|v| v.chooser.open) else {
            continue;
        };
        let wanted = take_prompt(&local.device).text(last.pad_of(&local.device));
        if text.text != wanted {
            text.text = wanted;
        }
    }
    for (bar, mut node) in &mut bars {
        let Some(pick) = pick(bar.view) else {
            continue;
        };
        let width = Val::Percent(100.0 * profile(pick)[bar.stat]);
        if node.width != width {
            node.width = width;
        }
    }
    icon_grid::update(pick, &mut frames, &mut captions);
}

/// Prints the open menus' sizes as laid out, when they change.
pub(super) fn debug_sizes(
    roots: Query<(&ChooserUi, &ComputedNode, &Children)>,
    panels: Query<(&ComputedNode, &UiGlobalTransform), With<Panel>>,
    mut printed: Local<Vec<(usize, Vec2, Vec2, Vec2)>>,
) {
    for (root, computed, children) in &roots {
        let Some((panel, transform)) = children.iter().find_map(|c| panels.get(c).ok()) else {
            continue;
        };
        let view_size = computed.size() * computed.inverse_scale_factor();
        let panel_size = panel.size() * panel.inverse_scale_factor();
        let (scale, _, _) = transform.to_scale_angle_translation();
        let now = (root.view, view_size, panel_size, scale);
        if printed.contains(&now) {
            continue;
        }
        printed.retain(|p| p.0 != root.view);
        printed.push(now);
        info!(
            "chooser {}: laid out: view {:?}, panel {:?} unscaled, drawn x{:?} = {:?} (UI units)",
            root.view,
            view_size,
            panel_size,
            scale,
            panel_size * scale,
        );
    }
}

/// The menu of player `view`: a panel in the middle of the player's part, with its title, the
/// grid and the profile. `node` is the part.
fn spawn(
    commands: &mut Commands,
    root: ChooserUi,
    node: Node,
    chooser: &Chooser,
    size: &TexelSize,
    layout: &Layout,
    sheet: &icon_grid::Sheet,
) -> Entity {
    let view = root.view;
    // Under the pause menu.
    let root = commands
        .spawn((
            root,
            node,
            GlobalZIndex(i32::MAX - 2),
            Pickable::IGNORE,
        ))
        .id();
    let panel = commands
        .spawn((
            ChildOf(root),
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                padding: UiRect::axes(size.x(PADDING), size.y(PADDING)),
                border: UiRect::axes(size.x(1), size.y(1)),
                ..default()
            },
            UiTransform::from_scale(Vec2::splat(layout.scale)),
            Panel,
            BackgroundColor(PANEL),
            BorderColor::all(BORDER),
        ))
        .id();
    commands.spawn((
        ChildOf(panel),
        CtrText::new(format!("Player {}", view + 1), Font::Middle, Gradient::ORANGE),
        Node {
            margin: UiRect::bottom(size.y(3)),
            ..default()
        },
    ));
    let body = commands
        .spawn((
            ChildOf(panel),
            Node {
                column_gap: size.x(GAP),
                align_items: AlignItems::Center,
                ..default()
            },
        ))
        .id();
    let icons = Icons {
        sheet: SheetId::Portraits,
        cells: (0..CHARACTERS.len()).collect(),
        // The profile has the name.
        names: Vec::new(),
        columns: COLUMNS,
        size: layout.portrait,
        mode: Mode::Pick(Some(chooser.current)),
    };
    icon_grid::spawn::<ChooserPointer>(commands, body, view, &icons, sheet, size, true);
    let column = commands
        .spawn((
            ChildOf(body),
            Node {
                flex_direction: FlexDirection::Column,
                // As wide as the widest name, so that it does not jump as the names go by.
                width: size.x(layout.profile),
                row_gap: size.y(3),
                ..default()
            },
        ))
        .id();
    commands.spawn((
        ChildOf(column),
        ChooserName(view),
        CtrText::new(CHARACTERS[chooser.pick], Font::Middle, Gradient::WHITE),
    ));
    let bars = profile(chooser.pick);
    // A grid, not rows with a sized label: `font::lay_out` overwrites a `CtrText`'s width.
    let table = commands
        .spawn((
            ChildOf(column),
            Node {
                display: Display::Grid,
                grid_template_columns: vec![RepeatedGridTrack::auto(2)],
                column_gap: size.x(4),
                row_gap: size.y(3),
                align_items: AlignItems::Center,
                ..default()
            },
        ))
        .id();
    for (stat, (label, _)) in STATS.iter().enumerate() {
        commands.spawn((
            ChildOf(table),
            CtrText::new(*label, Font::Middle, Gradient::ORANGE),
        ));
        let track = commands
            .spawn((
                ChildOf(table),
                Node {
                    width: size.x(BAR),
                    height: size.y(BAR_HEIGHT),
                    ..default()
                },
                BackgroundColor(BAR_TRACK),
            ))
            .id();
        commands.spawn((
            ChildOf(track),
            ChooserBar { view, stat },
            Node {
                width: Val::Percent(100.0 * bars[stat]),
                height: Val::Percent(100.0),
                ..default()
            },
            BackgroundColor(BAR_FILL),
        ));
    }
    // (Its text follows the last input: `show`.)
    commands.spawn((
        ChildOf(column),
        ChooserHint(view),
        CtrText::new("", Font::Middle, crate::toast::gradient(crate::portrait_row::DIM)),
        Node {
            margin: UiRect::top(size.y(HINT_GAP)),
            ..default()
        },
    ));
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use vehicle::stats::EngineClass;

    #[test]
    fn the_cursor_wraps_round_the_columns() {
        let mut chooser = Chooser::default();
        chooser.open_on(1);
        assert!(chooser.step(IVec2::new(0, -1)));
        assert_eq!(chooser.pick, 13);
        assert!(chooser.step(IVec2::new(0, 1)));
        assert_eq!(chooser.pick, 1);
        assert!(chooser.step(IVec2::new(-1, 0)));
        assert!(!chooser.step(IVec2::new(-1, 0)));
        assert_eq!(chooser.pick, 0);
    }

    #[test]
    fn the_portraits_shrink_to_fit_a_part_of_the_window() {
        // 240 lines; 16:9 is 640 texels across, 4:3 is 480 (`hud::PIXEL` is 2:3).
        let (label, name) = (35, 60);
        assert_eq!(fit(Vec2::new(480.0, 240.0), label, name).portrait, PORTRAIT_SIZES[0]);
        assert_eq!(fit(Vec2::new(640.0, 120.0), label, name).portrait, PORTRAIT_SIZES[1]);
        assert_eq!(fit(Vec2::new(240.0, 120.0), label, name).portrait, PORTRAIT_SIZES[2]);
        // Eight players in 3 by 3: shrunk, not spilling into the neighbours' parts.
        let tiny = fit(Vec2::new(160.0, 80.0), label, name);
        assert_eq!(tiny.portrait, PORTRAIT_SIZES[2]);
        assert!(tiny.scale < 1.0);
    }

    #[test]
    fn a_class_has_the_fullest_bar_of_its_own_stat() {
        let of = |class| CHARACTER_ENGINES.iter().position(|&c| c == class).unwrap();
        assert_eq!(profile(of(EngineClass::Speed))[0], 1.0);
        assert_eq!(profile(of(EngineClass::Accel))[1], 1.0);
        assert_eq!(profile(of(EngineClass::Turn))[2], 1.0);
        for bar in (0..CHARACTERS.len()).flat_map(profile) {
            assert!((BAR_FLOOR..=1.0).contains(&bar));
        }
    }
}
