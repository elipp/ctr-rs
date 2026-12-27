//! The lobby's scoreboard: a table in the middle of the screen while [`Control::Scoreboard`] (Tab
//! by default) is held, and after a cup's standings come in: until the countdown to the next race
//! (shown in the table) runs out, or for [`STANDINGS_SECONDS`] without one. A row
//! for each kart of the race (or each player of the lobby between races) and each driver the cup
//! has scored who is gone since: the place, the character's portrait, the name, and in a cup the
//! points of the last race and of the cup, else the ping ("BOT" for a bot; with the debug HUD,
//! the way to the player after it: a green "D" for direct, a yellow "R" for a relay). A cup's
//! standings come in in the order of the race just run, the totals before it with its points
//! beside them ("14 +9"); then the points count in and the rows slide to their places by the
//! totals, as the race's ranking does (`leaderboard.rs`).
//! (Not retail.)
//!
//! A score server board (`/score top`, [`TopBoard`]) goes up in the same table: while it loads,
//! then for [`TOP_SECONDS`] or until it is dismissed. The last one comes back while the key is
//! held outside a lobby.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use render::font::Font;
use render::portraits::{HEIGHT, WIDTH};

use crate::controls::Control;
use crate::font::{CtrText, TexelSize};
use crate::lobby::Lobby;
use crate::lobby::cup::Who;
use crate::portrait_row::{DIRECT, HIGHLIGHT, Portraits, portrait_rect, portraits};
use crate::tint::Tint;

/// How long the scoreboard shows by itself when a cup's standings come in, if no countdown to its
/// next race keeps it up instead (the final standings; a paused cup).
const STANDINGS_SECONDS: f32 = 10.0;

/// The pad's [`Control::Scoreboard`], in a lobby only: outside one it is the practice's run-up
/// (`drive/practice.rs`).
const SCOREBOARD_BUTTON: GamepadButton = GamepadButton::RightThumb;

/// Whether holding [`Control::Scoreboard`] shows a board: not in a split screen, where it would
/// cover every player's view. (The key hints go by it too.)
pub(crate) fn bound(drive: &crate::drive::Drive) -> bool {
    drive.views().len() == 1
}

/// [`Control::Scoreboard`]'s keys and buttons.
#[derive(SystemParam)]
struct ScoreboardKey<'w, 's> {
    keys: Res<'w, ButtonInput<KeyCode>>,
    pads: Query<'w, 's, &'static Gamepad>,
    config: Res<'w, crate::config::Config>,
    drive: Res<'w, crate::drive::Drive>,
}

impl ScoreboardKey<'_, '_> {
    fn held(&self, lobby: &Lobby) -> bool {
        bound(&self.drive)
            && (self.config.controls.held(Control::Scoreboard, &self.keys)
                || (lobby.is_open() && self.pads.iter().any(|p| p.pressed(SCOREBOARD_BUTTON))))
    }
}

/// The sizes of the title and of the rest.
const TITLE_SIZE: f32 = 24.0;
const FONT_SIZE: f32 = 18.0;

/// The space over the title (the table's edge) and under it, in pixels.
const TITLE_ABOVE: f32 = 8.0;
const TITLE_BELOW: f32 = 12.0;

/// How long a cup's standings show the race's points beside the totals before it, and then the new
/// totals before the rows slide.
const POINTS_HOLD_SECONDS: f32 = 4.0;
const REORDER_DELAY_SECONDS: f32 = 0.3;

/// As `leaderboard.rs`'s, a bit slower: how fast a line closes in on its place (per second), how
/// far one that gained places sticks out at first (in pixels), and how fast that goes (per second).
const SLIDE_RATE: f32 = 8.0;
const POP_DISTANCE: f32 = 16.0;
const POP_DECAY: f32 = 1.75;

/// The height of a line (the portrait's) and the gap between two: fixed, as a sliding line moves
/// by whole lines.
const LINE_HEIGHT: f32 =
    PORTRAIT_WIDTH * HEIGHT as f32 * crate::hud::PIXEL.y / (WIDTH as f32 * crate::hud::PIXEL.x);
const LINE_GAP: f32 = 4.0;
/// The lines that fit the window's height under the title: a longer table shrinks to theirs.
const FULL_SIZE_LINES: usize = 10;

/// The width of a [`POINTS`] cell's total, right-aligned in it so the race's "+N" all line up.
const TOTAL_WIDTH: f32 = 64.0;

/// The first of `dismiss`'s keys and buttons.
const DISMISS: crate::prompt::Prompt =
    crate::prompt::Prompt::new(crate::pad_glyph::PadGlyph::Triangle, KeyCode::Space, "dismiss");

/// How long a board from the score server shows by itself when it comes in.
const TOP_SECONDS: f32 = 15.0;

/// How wide the place and the portrait are, in pixels.
const PLACE_WIDTH: f32 = 32.0;
const PORTRAIT_WIDTH: f32 = 48.0;

/// The columns after the portrait, with their widths in pixels. A column is told by its value
/// (`*column == POINTS`): no two can be alike.
const NAME: Column = Column {
    width: 240.0,
    dim: false,
};
const POINTS: Column = Column {
    width: 112.0,
    dim: false,
};
const PING: Column = Column {
    width: 72.0,
    dim: true,
};
const TIME: Column = Column {
    width: 96.0,
    dim: false,
};
const DATE: Column = Column {
    width: 112.0,
    dim: true,
};
const NOTE: Column = Column {
    width: 80.0,
    dim: true,
};

/// The colour of the dim columns, the footer and the hint.
const DIM: Color = Color::srgb(0.6, 0.6, 0.6);

/// What the table is on: nearly opaque, as the race and the HUDs of a split screen are under it.
const BACKGROUND: Color = Color::srgba(0.05, 0.05, 0.05, 0.97);

/// The table, which is built anew whenever what it shows changes.
#[derive(Component)]
struct Scoreboard;

/// What the table shows.
#[derive(Clone, PartialEq)]
struct Table {
    title: String,
    columns: Vec<Column>,
    lines: Vec<Line>,
    /// Under the table.
    footer: Option<String>,
    /// The countdown to the cup's next race, over the table in the footer's stead (`lobby::spawn_starting`).
    countdown: bool,
    /// How to take it down, in the bottom right corner.
    hint: Option<String>,
}

#[derive(Clone, Copy, PartialEq)]
struct Column {
    width: f32,
    /// Grey rather than white (or [`HIGHLIGHT`] on our line).
    dim: bool,
}

/// A row of the table: a cell per column.
#[derive(Clone, PartialEq)]
struct Line {
    place: u32,
    /// None for a place nobody has taken: no portrait.
    character: Option<u8>,
    cells: Vec<String>,
    /// After the [`PING`] cell: whether the way to the player is a relay (see the module's).
    route: Option<bool>,
    /// In the [`POINTS`] cell (`count_points`).
    points: Option<Points>,
    /// The line it slides to once the race's points are in; its own if it stays.
    to: usize,
    you: bool,
}

/// A driver's points in a cup: the total, of which the last race's, and when (`Time<Real>`) the
/// standings with them came in.
#[derive(Clone, Copy, PartialEq)]
struct Points {
    total: u32,
    gained: u32,
    at: f32,
}

impl Points {
    fn texts(self, now: f32) -> (String, Option<String>) {
        if now >= counted_at(self.at) || self.gained == 0 {
            (self.total.to_string(), None)
        } else {
            let before = self.total.saturating_sub(self.gained);
            (before.to_string(), Some(format!("+{}", self.gained)))
        }
    }
}

/// When the race's points of standings that came in at `arrived` count in.
fn counted_at(arrived: f32) -> f32 {
    arrived + POINTS_HOLD_SECONDS
}

/// What of a line moves (all but its place) from line `from` to `to` at `at`.
#[derive(Component)]
struct Slide {
    from: usize,
    to: usize,
    at: f32,
    /// Where it is, in lines.
    y: f32,
    /// 1 right as it gained places, down to 0: how far it sticks out.
    pop: f32,
    moved: bool,
    /// The table's [`scale`].
    scale: f32,
}

/// A place's number, in the colour of the line on it before and after the [`Slide`]s.
#[derive(Component)]
struct PlaceColor {
    before: Color,
    after: Color,
    at: f32,
}

/// The two texts of a [`POINTS`] cell.
#[derive(Component)]
enum PointsText {
    Total(Points),
    Gained(Points),
}

/// The last board of the score server (`/score top`), and until when it is up by itself.
#[derive(Resource, Default)]
pub(crate) struct TopBoard {
    table: Option<Table>,
    /// Infinite while it loads; past once dismissed.
    until: f32,
}

impl TopBoard {
    pub(crate) fn loading(&mut self, title: String) {
        self.table = Some(Table {
            title,
            columns: Vec::new(),
            lines: Vec::new(),
            footer: Some("Loading leaderboard...".into()),
            countdown: false,
            hint: None,
        });
        self.until = f32::INFINITY;
    }

    /// Up for [`TOP_SECONDS`] from now, unless it was dismissed while loading.
    pub(crate) fn loaded(&mut self, title: String, entries: &[score::Entry], now: f32) {
        self.table = Some(top_table(title, entries));
        if self.until == f32::INFINITY {
            self.until = now + TOP_SECONDS;
        }
    }

    /// The error is the toast's to tell.
    pub(crate) fn failed(&mut self) {
        *self = TopBoard::default();
    }

    fn up(&self, now: f32) -> bool {
        self.table.is_some() && now < self.until
    }
}

/// A driver of the race or the lobby.
struct Driver {
    who: Who,
    character: u8,
    name: String,
    /// The short key its ping is kept by; none for a bot.
    key: Option<String>,
    you: bool,
}

pub struct ScoreboardPlugin;

impl Plugin for ScoreboardPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<TopBoard>()
            .add_systems(
                PreUpdate,
                dismiss
                    .after(bevy::input::InputSystems)
                    .before(crate::pause::input)
                    .run_if(crate::drive::driving),
            )
            .add_systems(
                Update,
                (show, count_points, slide).chain().run_if(crate::drive::driving),
            );
    }
}

/// What `show` keeps from one frame to the next.
#[derive(Default)]
struct Shown {
    table: Option<Table>,
    /// The standings last seen, and until when they keep the table up.
    standings: Option<net::Standings>,
    /// When they came in.
    arrived: f32,
    until: f32,
    /// Whether the countdown to the cup's next race was on: its end takes the standings down.
    counting: bool,
    /// The [`scale`] it was built at, shrunk to fit.
    scale: f32,
}

/// How much bigger than its sizes in pixels the table is drawn: they are for a window whose 2D art
/// has the HUD's texels ([`crate::hud::PIXEL`]), and it grows with the window as the menus do.
fn scale(size: &TexelSize) -> f32 {
    size.0.y / crate::hud::PIXEL.y
}

/// Space or Back (Escape, Backspace; Triangle or Circle) takes a board that is up down, and is used
/// up: it doesn't open the menu, hop or fire an item too.
fn dismiss(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut pads: Query<&mut Gamepad>,
    menu: Res<crate::pause::PauseMenu>,
    time: Res<Time<Real>>,
    sounds: Option<Res<crate::sound::Sounds>>,
    mut top: ResMut<TopBoard>,
) {
    const KEYS: [KeyCode; 3] = [KeyCode::Space, KeyCode::Escape, KeyCode::Backspace];
    const BUTTONS: [GamepadButton; 2] = [GamepadButton::North, GamepadButton::East];
    if menu.open || !top.up(time.elapsed_secs()) {
        return;
    }
    let key = KEYS.iter().any(|k| keys.just_pressed(*k));
    let pad = (pads.iter()).any(|p| BUTTONS.iter().any(|b| p.just_pressed(*b)));
    if !key && !pad {
        return;
    }
    top.until = 0.0;
    for k in KEYS {
        keys.clear_just_pressed(k);
    }
    for mut p in &mut pads {
        for b in BUTTONS {
            p.digital_mut().clear_just_pressed(b);
        }
    }
    if let Some(sounds) = sounds {
        sounds.menu(crate::sound::MENU_BACK_SFX);
    }
}

#[allow(clippy::too_many_arguments)]
fn show(
    mut commands: Commands,
    key: ScoreboardKey,
    menu: Res<crate::pause::PauseMenu>,
    top: Res<TopBoard>,
    last: Res<crate::last_input::LastInput>,
    lobby: Res<Lobby>,
    race_on: Res<crate::race_on::RaceOn>,
    time: Res<Time<Real>>,
    textures: Res<crate::Textures>,
    mut images: ResMut<Assets<Image>>,
    loaded: Option<Res<Portraits>>,
    size: Res<TexelSize>,
    boards: Query<Entity, With<Scoreboard>>,
    mut shown: Local<Shown>,
) {
    let now = time.elapsed_secs();
    if lobby.standings != shown.standings {
        shown.standings = lobby.standings.clone();
        shown.arrived = now;
        if shown.standings.is_some() {
            shown.until = now + STANDINGS_SECONDS;
        }
    }
    let counting = counting_to_next(&lobby, now);
    if shown.counting && !counting {
        shown.until = 0.0;
    }
    shown.counting = counting;
    // A finished cup's standings only show while they are up by themselves: after that the key
    // shows the lobby, not the last cup's results.
    let finished = (lobby.standings.as_ref()).is_some_and(|s| s.stopped || s.next.is_none());
    let standings = (lobby.standings.as_ref()).filter(|_| !finished || now < shown.until);
    let held = key.held(&lobby);
    let routes = key.config.debug_hud.full();
    // Holding the key in a lobby asks for the lobby's table, so it wins over a board.
    let table = if menu.open {
        None
    } else if held && lobby.is_open() {
        Some(table(&lobby, standings, &race_on, routes, counting, shown.arrived))
    } else if held || top.up(now) {
        // Back only dismisses a board that is up by itself.
        let hint = top.up(now).then(|| DISMISS.text(last.pad()));
        (top.table.clone()).map(|table| Table { hint, ..table })
    } else if (counting || now < shown.until) && lobby.is_open() {
        Some(table(&lobby, standings, &race_on, routes, counting, shown.arrived))
    } else {
        None
    };
    let lines = table.as_ref().map_or(0, |t| t.lines.len());
    let k = scale(&size) * FULL_SIZE_LINES as f32 / lines.max(FULL_SIZE_LINES) as f32;
    if table == shown.table && k == shown.scale {
        return;
    }
    for board in &boards {
        commands.entity(board).despawn();
    }
    if let Some(table) = &table {
        let image = portraits(
            &mut commands,
            loaded.as_deref(),
            &textures.vram,
            &mut images,
        );
        spawn(&mut commands, table, &image, now, k);
    }
    shown.table = table;
    shown.scale = k;
}

/// Whether the countdown the lobby shows is to the next race of its cup's standings.
fn counting_to_next(lobby: &Lobby, now: f32) -> bool {
    let next = (lobby.standings.as_ref()).and_then(|s| s.next.as_ref()).map(|&(track, _)| track);
    lobby
        .starting
        .is_some_and(|s| !s.restart && Some(s.track) == next && s.at > now)
}

/// What the table shows; with the countdown to the cup's next race if `countdown`. The standings
/// came in at `arrived`.
fn table(
    lobby: &Lobby,
    standings: Option<&net::Standings>,
    race_on: &crate::race_on::RaceOn,
    routes: bool,
    countdown: bool,
    arrived: f32,
) -> Table {
    let drivers = drivers(lobby, race_on);
    let ping = |driver: &Driver| match &driver.key {
        _ if driver.you => "you".to_string(),
        None => "BOT".to_string(),
        Some(key) => lobby
            .pings
            .get(key)
            .map_or("...".to_string(), |ping| format!("{} ms", ping.as_millis())),
    };
    let score =
        |scores: &[net::Score], who: &Who| scores.iter().find(|s| who.matches(s)).map(|s| s.points);
    let mut lines: Vec<Driven> = (drivers.iter())
        .map(|driver| Driven {
            character: driver.character,
            name: driver.name.clone(),
            gained: standings.and_then(|s| score(&s.gained, &driver.who)),
            finish: standings.and_then(|s| s.gained.iter().position(|g| driver.who.matches(g))),
            points: standings
                .and_then(|s| score(&s.totals, &driver.who))
                .unwrap_or(0),
            ping: ping(driver),
            route: (driver.key.as_ref())
                .filter(|_| routes && !driver.you)
                .and_then(|key| lobby.relayed.get(key).copied()),
            you: driver.you,
        })
        .collect();
    // The ones the cup scored who are not in the race or the lobby any more.
    for total in standings.map_or(&[][..], |s| &s.totals) {
        if drivers.iter().all(|d| !d.who.matches(total)) {
            let finish = (standings.into_iter())
                .flat_map(|s| s.gained.iter().position(|g| (g.id, g.seat) == (total.id, total.seat)))
                .next();
            let gained = finish.and_then(|i| standings.map(|s| &s.gained[i]));
            lines.push(Driven {
                character: total.character,
                name: total.name.clone(),
                gained: gained.map(|g| g.points),
                finish,
                points: total.points,
                // (Between races only the players are listed: a bot is still in the cup.)
                ping: if Who::is_bot_id(&total.id) {
                    "BOT"
                } else {
                    "left"
                }
                .into(),
                route: None,
                you: false,
            });
        }
    }
    let cup = standings.is_some() || race_on.get().is_some_and(|race| race.retail.cup);
    // In a cup, by the race's order, and each slides to its place by the totals (`slide`); at a
    // tie, the one ahead stays ahead.
    let before = |line: &Driven| line.points.saturating_sub(line.gained.unwrap_or(0));
    let mut after: Vec<usize> = (0..lines.len()).collect();
    if cup {
        // Those who didn't finish it go after, by the points before it.
        lines.sort_by_key(|line| {
            let finish = line.finish.unwrap_or(usize::MAX);
            (finish, std::cmp::Reverse((before(line), line.points)))
        });
        after.sort_by_key(|&i| std::cmp::Reverse((lines[i].points, before(&lines[i]))));
    }
    let (title, footer) = match standings {
        Some(s) if s.stopped || s.next.is_none() => {
            ("Cup: Final standings".into(), None)
        }
        Some(s) => (
            format!("Cup: race {}/{}", s.race as usize + 1, s.races),
            (s.next.as_ref())
                .filter(|_| !countdown)
                .map(|(_, track)| format!("Next: {track}")),
        ),
        None if cup => ("Cup".into(), None),
        None => ("Lobby".into(), None),
    };
    // (A cup's is about the points: the ping only shows outside one.)
    let columns = if cup {
        vec![NAME, POINTS]
    } else {
        vec![NAME, PING]
    };
    let lines = (lines.into_iter().enumerate())
        .map(|(place, line)| {
            let points = cup.then(|| Points {
                total: line.points,
                gained: line.gained.unwrap_or(0),
                at: arrived,
            });
            Line {
                place: place as u32 + 1,
                character: Some(line.character),
                to: after.iter().position(|&i| i == place).unwrap_or(place),
                cells: if cup {
                    vec![line.name, String::new()]
                } else {
                    vec![line.name, line.ping]
                },
                route: line.route,
                points,
                you: line.you,
            }
        })
        .collect();
    Table {
        title,
        columns,
        lines,
        footer,
        countdown,
        hint: None,
    }
}

/// A line of the lobby's table, before it is put in cells.
struct Driven {
    character: u8,
    name: String,
    /// The points of the last race, if it gave any.
    gained: Option<u32>,
    /// Its place in the last race, if it finished it.
    finish: Option<usize>,
    points: u32,
    ping: String,
    route: Option<bool>,
    you: bool,
}

/// A board of the score server as a table: its own ranks, as the server ranks.
fn top_table(title: String, entries: &[score::Entry]) -> Table {
    let lines = (entries.iter().enumerate())
        .map(|(i, entry)| {
            let note = match (entry.perfect, entry.suspect) {
                (_, true) => "suspect",
                (true, false) => "perfect",
                (false, false) => "",
            };
            Line {
                place: entry.rank,
                character: Some(entry.character),
                cells: vec![
                    crate::world_record::who(entry),
                    race::clock::time(entry.final_ms),
                    crate::world_record::date(entry.at),
                    note.to_string(),
                ],
                route: None,
                points: None,
                to: i,
                you: crate::world_record::is_ours(entry),
            }
        })
        .collect();
    Table {
        title,
        columns: vec![NAME, TIME, DATE, NOTE],
        lines,
        footer: entries
            .is_empty()
            .then(|| "Nobody on the board yet".to_string()),
        countdown: false,
        hint: None,
    }
}

/// The karts of the race on, or the players of the lobby between races.
fn drivers(lobby: &Lobby, race_on: &crate::race_on::RaceOn) -> Vec<Driver> {
    if let Some(race) = race_on.get() {
        let characters = race.kart_characters();
        return (0..race.karts())
            .filter_map(|slot| {
                Some(Driver {
                    who: race.who(slot)?,
                    character: characters[slot],
                    name: race.kart_label(slot).to_string(),
                    key: (!race.is_any_bot(slot))
                        .then(|| race.keys().get(slot).cloned())
                        .flatten(),
                    you: race.local(slot),
                })
            })
            .collect();
    }
    (lobby.rows().into_iter())
        .map(|row| Driver {
            who: Who::Player(row.id, row.seat),
            character: row.character,
            name: row.name,
            key: Some(row.key),
            you: row.you,
        })
        .collect()
}

/// `k`: the [`scale`].
fn spawn(commands: &mut Commands, table: &Table, image: &Handle<Image>, now: f32, k: f32) {
    let px = move |v: f32| Val::Px(v * k);
    // The countdown over the table, the two centered as one, whatever their size.
    let outer = commands
        .spawn((
            Scoreboard,
            UiTransform::from_translation(Val2::percent(-50.0, -50.0)),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                top: Val::Percent(50.0),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                ..default()
            },
            // Over the console, as the pause menu: never up with the menu (`show`), it can share
            // its layer.
            GlobalZIndex(i32::MAX),
            Pickable::IGNORE,
        ))
        .id();
    if table.countdown {
        crate::lobby::spawn_starting(commands, Some(outer));
    }
    let root = commands
        .spawn((
            Node {
                flex_direction: FlexDirection::Column,
                padding: UiRect {
                    top: px(TITLE_ABOVE),
                    ..UiRect::all(px(16.0))
                },
                row_gap: px(LINE_GAP),
                ..default()
            },
            BackgroundColor(BACKGROUND),
            Pickable::IGNORE,
            ChildOf(outer),
        ))
        .id();
    let title = text(commands, root, &table.title, TITLE_SIZE * k, Color::WHITE, None);
    let below = px(TITLE_BELOW);
    commands.entity(title).entry::<Node>().and_modify(move |mut node| {
        node.margin.bottom = below;
    });
    let line_node = || Node {
        height: px(LINE_HEIGHT),
        align_items: AlignItems::Center,
        column_gap: px(8.0),
        ..default()
    };
    let color_of = |line: &Line| match line.character {
        None => DIM,
        Some(_) if line.you => HIGHLIGHT,
        Some(_) => Color::WHITE,
    };
    // The cup's points all count in at once (`Points::texts`), and then the lines slide.
    let reorder_at = (table.lines.iter())
        .find_map(|line| line.points)
        .map_or(f32::NEG_INFINITY, |points| {
            counted_at(points.at) + REORDER_DELAY_SECONDS
        });
    for (i, line) in table.lines.iter().enumerate() {
        let row = commands
            .spawn((line_node(), Pickable::IGNORE, ChildOf(root)))
            .id();
        let color = color_of(line);
        let after = (table.lines.iter()).find(|l| l.to == i).map_or(color, color_of);
        let place = text(
            commands,
            row,
            &line.place.to_string(),
            FONT_SIZE * k,
            if now >= reorder_at { after } else { color },
            Some(PLACE_WIDTH * k),
        );
        commands.entity(place).insert(PlaceColor {
            before: color,
            after,
            at: reorder_at,
        });
        let parent = commands
            .spawn((line_node(), Pickable::IGNORE, ChildOf(row)))
            .id();
        if line.to != i {
            let moved = now >= reorder_at;
            commands.entity(parent).insert(Slide {
                from: i,
                to: line.to,
                at: reorder_at,
                y: if moved { line.to } else { i } as f32,
                pop: 0.0,
                moved,
                scale: k,
            });
        }
        let portrait = Node {
            width: px(PORTRAIT_WIDTH),
            height: px(LINE_HEIGHT),
            ..default()
        };
        match line.character {
            Some(character) => commands.spawn((
                // Stretch: `Auto` would keep the picture's square texels, not the HUD's tall ones.
                ImageNode::new(image.clone())
                    .with_rect(portrait_rect(character as usize))
                    .with_mode(NodeImageMode::Stretch),
                portrait,
                Pickable::IGNORE,
                ChildOf(parent),
            )),
            // (The line keeps the height of the others.)
            None => commands.spawn((portrait, Pickable::IGNORE, ChildOf(parent))),
        };
        for (column, cell) in table.columns.iter().zip(&line.cells) {
            let color = if column.dim { DIM } else { color };
            if let Some(points) = line.points.filter(|_| *column == POINTS) {
                spawn_points(commands, parent, points, color, now, k);
                continue;
            }
            let cell = text(commands, parent, cell, FONT_SIZE * k, color, Some(column.width * k));
            if let Some(relayed) = line.route.filter(|_| *column == PING) {
                let (route, tint) = if relayed { (" R", HIGHLIGHT) } else { (" D", DIRECT) };
                commands.spawn((
                    TextSpan::new(route),
                    TextFont::from_font_size(FONT_SIZE * k),
                    TextColor(tint),
                    ChildOf(cell),
                ));
            }
        }
    }
    if let Some(footer) = &table.footer {
        text(commands, root, footer, FONT_SIZE * k, DIM, None);
    }
    if let Some(hint) = &table.hint {
        let corner = commands
            .spawn((
                Node {
                    align_self: AlignSelf::FlexEnd,
                    padding: UiRect::top(px(8.0)),
                    ..default()
                },
                Pickable::IGNORE,
                ChildOf(root),
            ))
            .id();
        commands.spawn((
            CtrText::new(hint, Font::Middle, crate::toast::gradient(DIM)),
            Pickable::IGNORE,
            ChildOf(corner),
        ));
    }
}

/// A [`POINTS`] cell in `parent`: the total in `color`, the race's points still to count in gold
/// after it.
fn spawn_points(
    commands: &mut Commands,
    parent: Entity,
    points: Points,
    color: Color,
    now: f32,
    k: f32,
) {
    let (total, gained) = points.texts(now);
    let cell = commands
        .spawn((
            Node {
                width: Val::Px(POINTS.width * k),
                align_items: AlignItems::Center,
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id();
    let total_box = commands
        .spawn((
            Node {
                width: Val::Px(TOTAL_WIDTH * k),
                justify_content: JustifyContent::FlexEnd,
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(cell),
        ))
        .id();
    let total = text(commands, total_box, &total, FONT_SIZE * k, color, None);
    commands.entity(total).insert(PointsText::Total(points));
    let gained = text(
        commands,
        cell,
        &gained.unwrap_or_default(),
        FONT_SIZE * k,
        Tint::Gold.color(),
        None,
    );
    commands.entity(gained).insert(PointsText::Gained(points));
}

/// Counts the race's points into the totals of the standings up, all at once.
fn count_points(time: Res<Time<Real>>, mut texts: Query<(&PointsText, &mut Text)>) {
    let now = time.elapsed_secs();
    for (part, mut text) in &mut texts {
        let wanted = match *part {
            PointsText::Total(points) => points.texts(now).0,
            PointsText::Gained(points) => points.texts(now).1.unwrap_or_default(),
        };
        if text.0 != wanted {
            text.0 = wanted;
        }
    }
}

/// Slides the lines of the standings to their places once the race's points are in, and colours
/// the places by who is on them.
fn slide(
    time: Res<Time<Real>>,
    mut slides: Query<(&mut Slide, &mut Node)>,
    mut places: Query<(&PlaceColor, &mut TextColor)>,
) {
    let now = time.elapsed_secs();
    let dt = time.delta_secs();
    let follow = 1.0 - (-SLIDE_RATE * dt).exp();
    for (mut slide, mut node) in &mut slides {
        if !slide.moved && now >= slide.at {
            slide.moved = true;
            if slide.to < slide.from {
                slide.pop = 1.0;
            }
        }
        let target = if slide.moved { slide.to } else { slide.from } as f32;
        slide.y += (target - slide.y) * follow;
        slide.pop = (slide.pop - POP_DECAY * dt).max(0.0);
        let top = Val::Px((slide.y - slide.from as f32) * (LINE_HEIGHT + LINE_GAP) * slide.scale);
        let left = Val::Px(slide.pop * POP_DISTANCE * slide.scale);
        if node.top != top || node.left != left {
            node.top = top;
            node.left = left;
        }
    }
    for (place, mut color) in &mut places {
        let wanted = if now >= place.at { place.after } else { place.before };
        color.set_if_neq(TextColor(wanted));
    }
}

/// A piece of text in `parent`, as wide as `width` if given.
fn text(
    commands: &mut Commands,
    parent: Entity,
    text: &str,
    size: f32,
    color: Color,
    width: Option<f32>,
) -> Entity {
    commands
        .spawn((
            Text::new(text),
            TextFont::from_font_size(size),
            TextColor(color),
            Node {
                width: width.map_or(Val::Auto, Val::Px),
                ..default()
            },
            Pickable::IGNORE,
            ChildOf(parent),
        ))
        .id()
}
