//! The message log: a window at the bottom left with the last lines of text the game has to say,
//! and the command line (`command.rs`) as its bottom row.
//!
//! A line is made of pieces of text, each in its own colour (a player's name, then what they said).
//! It gets there in one of two ways:
//!
//! - a [`Log`] message, for systems that want the colours;
//! - `console!("version {VERSION}")`, which is `info!` with the target `console`, for anything
//!   else, including code outside the ECS and other threads. Every `warn!` and `error!` is shown
//!   as well, with the name of where it came from; the rest of what is logged is not, except on
//!   Android, which has no terminal to read it in: there it is all here.
//!
//! Each line fades away on its own a while after it was said, and the background sooner. The
//! ones that are gone are only seen by scrolling back: while the command line is open, the mouse
//! wheel, Page Up and Down, and dragging the lines scroll through up to [`CAPACITY`] lines.

use std::collections::VecDeque;
use std::fmt::Write as _;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, Sender, channel};

use bevy::input::mouse::{MouseScrollUnit, MouseWheel};
use bevy::input::touch::Touches;
use bevy::log::tracing::field::{Field, Visit};
use bevy::log::tracing::{Event as TracingEvent, Subscriber};
use bevy::log::tracing_subscriber::Layer;
use bevy::log::tracing_subscriber::layer::Context;
use bevy::log::{BoxedLayer, Level};
use bevy::prelude::*;
use bevy::ui::UiSystems;
use bevy::window::PrimaryWindow;

use crate::command::{self, Action, CommandLine};
use crate::portrait_row::{Portraits, load_portraits, portrait_rect};

/// The target of what `console!` logs.
pub const TARGET: &str = "console";

/// Writes a line to the console, formatted like `info!`: `console!("{n} peers")`.
macro_rules! console {
    ($($arg:tt)+) => { bevy::log::info!(target: "console", $($arg)+) };
}
pub(crate) use console;

/// How many lines are kept.
const CAPACITY: usize = 1000;

/// How many of the newest lines are on screen at most (the window clips what does not fit).
const VISIBLE: usize = 24;

/// Lines that Page Up and Page Down scroll.
pub const PAGE: i32 = 8;

const FONT_SIZE: f32 = 18.0;

/// A portrait before a line, as large as the text is tall. (Retail draws them on pixels of 2 by
/// 3.)
const ICON_SIZE: Vec2 = Vec2::new(25.0, 22.0);
const LOG_HEIGHT: f32 = 300.0;
const BOTTOM: f32 = 40.0;
const BACKGROUND_ALPHA: f32 = 0.25;

/// Seconds the text stays up after the last line or scroll, and how long it then fades for. The
/// background goes first, after `BACKGROUND_HOLD_SECONDS`.
const HOLD_SECONDS: f32 = 60.0;
/// [`HOLD_SECONDS`] while a race is on: nobody chats then, and the lines are in the way.
const RACE_HOLD_SECONDS: f32 = 8.0;
const BACKGROUND_HOLD_SECONDS: f32 = 2.0;
const FADE_SECONDS: f32 = 1.0;

pub const ERROR_COLOR: Color = Color::srgb(1.0, 0.4, 0.4);
pub const WARN_COLOR: Color = Color::srgb(1.0, 0.8, 0.3);
pub const DIM_COLOR: Color = Color::srgb(0.6, 0.6, 0.6);
/// tracing's colour for `INFO`.
const INFO_COLOR: Color = Color::srgb(0.4, 0.9, 0.4);

/// A piece of a line, in one colour.
#[derive(Clone, Debug)]
pub struct Piece {
    pub text: String,
    pub color: Color,
    /// In Inconsolata Bold.
    pub bold: bool,
}

impl Piece {
    /// The piece's font: the console's, in bold if it is.
    fn font(&self, font: &TextFont) -> TextFont {
        if self.bold {
            crate::font::bold(font.clone())
        } else {
            font.clone()
        }
    }
}

/// Asks for a line to be added to the console.
///
/// ```ignore
/// logs.write(Log::colored("Penta", name_color).then(": hello", Color::WHITE));
/// ```
#[derive(Message, Clone, Debug, Default)]
pub struct Log {
    pub pieces: Vec<Piece>,
    /// A portrait before the line: the character (`CHARACTERS` order) it is of.
    pub icon: Option<u8>,
    /// When (`Time<Real>`) it was added to the console.
    at: f32,
}

impl Log {
    /// A line in white.
    #[cfg(test)]
    pub fn new(text: impl Into<String>) -> Log {
        Log::colored(text, Color::WHITE)
    }

    /// A line in that colour.
    pub fn colored(text: impl Into<String>, color: Color) -> Log {
        Log::default().then(text, color)
    }

    /// An error: a line in red.
    pub fn error(text: impl Into<String>) -> Log {
        Log::colored(text, ERROR_COLOR)
    }

    /// A line as tracing writes one: `INFO source: text`.
    pub fn info(source: &str, text: impl Into<String>) -> Log {
        Log::colored("INFO ", INFO_COLOR)
            .then(format!("{source}: "), DIM_COLOR)
            .then(text, Color::WHITE)
    }

    /// Puts the portrait of that character before the line.
    pub fn icon(mut self, character: u8) -> Log {
        self.icon = Some(character);
        self
    }

    /// Adds a piece after the others.
    pub fn then(mut self, text: impl Into<String>, color: Color) -> Log {
        self.pieces.push(Piece {
            text: text.into(),
            color,
            bold: false,
        });
        self
    }
}

/// The lines, and the part of them that is shown.
#[derive(Resource)]
pub struct Console {
    /// The oldest first.
    lines: VecDeque<Log>,
    /// How many lines back from the newest the view is.
    scroll: usize,
    /// Bumped whenever the lines change, for the window to know.
    version: u32,
    /// When (`Time<Real>`) something last happened that the window should be up for.
    active_at: f32,
    /// When the lines were last brought back whole: by opening the command line or scrolling.
    revealed_at: f32,
    /// [`HOLD_SECONDS`] or [`RACE_HOLD_SECONDS`], as `fade` last saw.
    hold: f32,
}

impl Default for Console {
    fn default() -> Console {
        Console {
            lines: VecDeque::new(),
            scroll: 0,
            version: 0,
            active_at: f32::NEG_INFINITY,
            revealed_at: f32::NEG_INFINITY,
            hold: HOLD_SECONDS,
        }
    }
}

impl Console {
    fn push(&mut self, mut line: Log, now: f32) {
        line.at = now;
        if self.lines.len() == CAPACITY {
            self.lines.pop_front();
        }
        self.lines.push_back(line);
        // A view scrolled back stays on the lines it has.
        if self.scroll > 0 {
            self.scroll = (self.scroll + 1).min(self.lines.len() - 1);
        }
        self.version += 1;
        self.active_at = now;
    }

    /// How opaque a line that was added at `born` is at `now`: each fades on its own once its
    /// time is up. The ones that have are back while the view is scrolled back, and go together
    /// as soon as that ends.
    fn text_alpha(&self, born: f32, now: f32) -> f32 {
        opacity(now - born, self.hold).max(opacity(now - self.revealed_at, 0.0))
    }

    /// Scrolls to older lines (positive) or newer (negative).
    pub fn scroll_by(&mut self, lines: i32, now: f32) {
        let furthest = self.lines.len().saturating_sub(1);
        self.scroll = self
            .scroll
            .saturating_add_signed(lines as isize)
            .min(furthest);
        self.active_at = now;
    }

    /// Back to the newest line.
    pub fn scroll_to_end(&mut self) {
        self.scroll = 0;
    }

    fn clear(&mut self) {
        self.lines.clear();
        self.scroll = 0;
        self.version += 1;
    }
}

/// Where what the tracing layer picks up waits for `collect`.
#[derive(Resource)]
struct Inbox(Mutex<Receiver<Log>>);

/// Sends the events that are for the console to [`Inbox`]; they may come from any thread.
struct ConsoleLayer(Sender<Log>);

/// `LogPlugin::custom_layer`: the layer that feeds the console.
pub fn layer(app: &mut App) -> Option<BoxedLayer> {
    let (sender, receiver) = channel();
    app.insert_resource(Inbox(Mutex::new(receiver)));
    Some(Box::new(ConsoleLayer(sender)))
}

/// The `message` of an event.
struct Message(String);

impl Visit for Message {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            let _ = write!(self.0, "{value:?}");
        }
    }
}

impl<S: Subscriber> Layer<S> for ConsoleLayer {
    fn on_event(&self, event: &TracingEvent<'_>, _: Context<'_, S>) {
        let meta = event.metadata();
        let ours = meta.target() == TARGET;
        // (More verbose levels are the greater ones.)
        if !ours && *meta.level() > Level::WARN {
            return;
        }
        let color = match *meta.level() {
            Level::ERROR => ERROR_COLOR,
            Level::WARN => WARN_COLOR,
            _ => Color::WHITE,
        };
        let mut message = Message(String::new());
        event.record(&mut message);
        let source = meta.target().rsplit("::").next().unwrap_or_default();
        // The page keeps them for its report if the game crashes (a browser of a tablet has no
        // console to look at).
        #[cfg(target_arch = "wasm32")]
        if !ours {
            crate::web::log_line(&format!("{} {}: {}", meta.level(), meta.target(), message.0));
        }
        for text in message.0.lines() {
            let mut line = Log::default();
            if !ours {
                line = line.then(format!("{source}: "), DIM_COLOR);
            }
            let _ = self.0.send(line.then(text, color));
        }
    }
}

pub struct ConsolePlugin;

impl Plugin for ConsolePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Console>()
            .add_message::<Log>()
            .add_systems(Update, (clear, collect, scroll, fade, rebuild).chain())
            // (Before the layout, for one that appears to take its room right away.)
            .add_systems(PostUpdate, draw_small_portraits.before(UiSystems::Prepare));
        #[cfg(target_arch = "wasm32")]
        app.add_systems(Update, (sync_with_page, report_exit));
        #[cfg(target_os = "android")]
        app.add_systems(Update, (keep_above_keyboard, copy_log));
    }
}

/// The window.
#[derive(Component)]
pub(crate) struct ConsoleWindow;

/// Where the lines are, above the command line.
#[derive(Component)]
struct LogArea;

/// The colour a piece of text has at full opacity.
#[derive(Component)]
struct Ink(Color);

/// When the line a piece of text (or a portrait) is of was added to the console.
#[derive(Component)]
struct Born(f32);

/// A portrait before a line.
#[derive(Component)]
struct ChatIcon;

pub(crate) fn spawn(mut commands: Commands) {
    commands.spawn((
        ConsoleWindow,
        Node {
            position_type: PositionType::Absolute,
            bottom: Val::Px(BOTTOM),
            left: Val::Px(20.0),
            width: Val::Percent(40.0),
            min_width: Val::Px(480.0),
            flex_direction: FlexDirection::Column,
            ..default()
        },
        // Over every other piece of the HUD but the pause menu.
        GlobalZIndex(i32::MAX - 1),
        Visibility::Hidden,
        children![
            (
                LogArea,
                Node {
                    height: Val::Px(LOG_HEIGHT),
                    flex_direction: FlexDirection::Column,
                    // The newest line is at the bottom, and the oldest are clipped off the top.
                    justify_content: JustifyContent::FlexEnd,
                    overflow: Overflow::clip(),
                    padding: UiRect::all(Val::Px(6.0)),
                    ..default()
                },
                BackgroundColor(Color::BLACK.with_alpha(BACKGROUND_ALPHA)),
            ),
            command::input_row(),
        ],
    ));
}

/// An exit with an error (Bevy asks for one when rendering fails) is a crash for the page, which
/// shows what was logged.
#[cfg(target_arch = "wasm32")]
fn report_exit(mut exits: MessageReader<AppExit>) {
    if exits.read().any(|exit| exit.is_error()) {
        crate::web::crashed("The game stopped because of an error");
    }
}

/// Keeps the window, and so the command line, above the page's on-screen keyboard, and tells the
/// page where it is.
#[cfg(target_arch = "wasm32")]
fn sync_with_page(
    mut windows: Query<(&mut Node, &ComputedNode, &UiGlobalTransform), With<ConsoleWindow>>,
    ui: Res<UiScale>,
    mut told: Local<Option<Rect>>,
) {
    let bottom = Val::Px(BOTTOM.max(crate::web::keyboard_inset() / ui.0));
    for (mut node, computed, transform) in &mut windows {
        if node.bottom != bottom {
            node.bottom = bottom;
        }
        // (The page's pixels are the window's logical ones, `UiScale` of the node's units.)
        let scale = computed.inverse_scale_factor * ui.0;
        let area = Rect::from_center_size(transform.translation * scale, computed.size * scale);
        if *told != Some(area) {
            crate::web::console_area(area.min.x, area.min.y, area.max.x, area.max.y);
            *told = Some(area);
        }
    }
}

/// Keeps the window, and so the command line, above the on-screen keyboard, which an edge-to-edge
/// window is drawn under.
#[cfg(target_os = "android")]
fn keep_above_keyboard(
    mut windows: Query<&mut Node, With<ConsoleWindow>>,
    primary: Query<&Window, With<PrimaryWindow>>,
    ui: Res<UiScale>,
) {
    let scale = primary.single().map_or(1.0, |w| w.scale_factor());
    let bottom = Val::Px(BOTTOM.max(crate::android_keyboard::keyboard_inset() / scale / ui.0));
    for mut node in &mut windows {
        if node.bottom != bottom {
            node.bottom = bottom;
        }
    }
}

/// `/clear`.
fn clear(mut actions: MessageReader<Action>, mut console: ResMut<Console>) {
    if actions.read().any(|action| matches!(action, Action::Clear)) {
        console.clear();
    }
}

/// `/debug log`, temporary: for reading the log off a phone.
#[cfg(target_os = "android")]
fn copy_log(mut actions: MessageReader<Action>, console: Res<Console>) {
    if !actions.read().any(|action| matches!(action, Action::DebugCopyLog)) {
        return;
    }
    let mut text = String::new();
    for line in &console.lines {
        let _ = write!(text, "[{:.1}] ", line.at);
        for piece in &line.pieces {
            text.push_str(&piece.text);
        }
        text.push('\n');
    }
    match crate::android_clipboard::copy(&text) {
        Ok(()) => console!("Copied {} lines", console.lines.len()),
        Err(e) => error!("could not copy the log: {e}"),
    }
}

/// Takes in the lines that were sent.
fn collect(
    inbox: Res<Inbox>,
    mut logs: MessageReader<Log>,
    mut console: ResMut<Console>,
    time: Res<Time<Real>>,
) {
    let now = time.elapsed_secs();
    let from_tracing: Vec<Log> = inbox
        .0
        .lock()
        .map_or(Vec::new(), |r| r.try_iter().collect());
    for line in from_tracing.into_iter().chain(logs.read().cloned()) {
        if !line.pieces.is_empty() {
            console.push(line, now);
        }
    }
}

/// The mouse wheel, and a drag that starts on the lines, scroll while the command line is open.
fn scroll(
    mut wheel: MessageReader<MouseWheel>,
    touches: Res<Touches>,
    areas: Query<(&ComputedNode, &UiGlobalTransform), With<LogArea>>,
    windows: Query<&Window, With<PrimaryWindow>>,
    ui: Res<UiScale>,
    line: Res<CommandLine>,
    mut console: ResMut<Console>,
    time: Res<Time<Real>>,
    // Fractions of a line scrolled so far.
    mut carry: Local<f32>,
) {
    if !line.is_open() {
        wheel.clear();
        *carry = 0.0;
        return;
    }
    // Wheel pixels and touches are logical pixels; the text is in `UiScale` units.
    let line_height = FONT_SIZE * 1.5 * ui.0;
    for event in wheel.read() {
        *carry += match event.unit {
            MouseScrollUnit::Line => event.y,
            MouseScrollUnit::Pixel => event.y / line_height,
        };
    }
    // (The layout is physical pixels.) Dragging down brings older lines into view.
    let scale = windows.single().map_or(1.0, |w| w.scale_factor());
    if let Ok((node, transform)) = areas.single() {
        for touch in touches.iter() {
            if node.contains_point(*transform, touch.start_position() * scale) {
                *carry += touch.delta().y / line_height;
            }
        }
    }
    let whole = carry.trunc();
    *carry -= whole;
    if whole != 0.0 {
        console.scroll_by(whole as i32, time.elapsed_secs());
    }
}

/// The portrait of a character as large as the text is tall, as in the chat and after a name the
/// command line offers. With no character (`None`) it takes up no room.
#[derive(Component)]
pub(crate) struct SmallPortrait(pub(crate) Option<usize>);

/// A [`SmallPortrait`] that is as opaque as `alpha`.
pub(crate) fn small_portrait(character: Option<usize>, alpha: f32) -> impl Bundle {
    (
        SmallPortrait(character),
        ImageNode::default()
            .with_mode(NodeImageMode::Stretch)
            .with_color(Color::WHITE.with_alpha(alpha)),
        Node {
            display: Display::None,
            width: Val::Px(ICON_SIZE.x),
            height: Val::Px(ICON_SIZE.y),
            flex_shrink: 0.0,
            ..default()
        },
    )
}

/// Draws each [`SmallPortrait`] that is new or shows another character now. The portraits are made
/// when the first one needs them (the lobby's lists may have by then).
fn draw_small_portraits(
    mut portraits: Query<(&SmallPortrait, &mut ImageNode, &mut Node), Changed<SmallPortrait>>,
    textures: Res<crate::Textures>,
    mut images: ResMut<Assets<Image>>,
    atlas: Option<Res<Portraits>>,
    mut commands: Commands,
) {
    let mut atlas = atlas.map(|a| a.0.clone());
    for (portrait, mut image, mut node) in &mut portraits {
        let Some(character) = portrait.0 else {
            node.display = Display::None;
            continue;
        };
        node.display = Display::Flex;
        image.rect = Some(portrait_rect(character));
        image.image = atlas
            .get_or_insert_with(|| {
                let handle = load_portraits(&textures.vram, &mut images);
                commands.insert_resource(Portraits(handle.clone()));
                handle
            })
            .clone();
    }
}

/// How opaque something is that holds for `hold` seconds, `idle` seconds after something last
/// happened to the window.
fn opacity(idle: f32, hold: f32) -> f32 {
    (1.0 - (idle - hold) / FADE_SECONDS).clamp(0.0, 1.0)
}

/// Fades the window out when it has been idle, and in when it is not.
fn fade(
    mut console: ResMut<Console>,
    line: Res<CommandLine>,
    time: Res<Time<Real>>,
    race_on: Res<crate::race_on::RaceOn>,
    mut windows: Query<&mut Visibility, With<ConsoleWindow>>,
    mut areas: Query<&mut BackgroundColor, With<LogArea>>,
    mut texts: Query<(&Ink, &Born, &mut TextColor)>,
    mut icons: Query<(&Born, &mut ImageNode), With<ChatIcon>>,
) {
    let now = time.elapsed_secs();
    // While it is open the window stays, and while looking back nothing fades.
    if line.is_open() || console.scroll > 0 {
        console.active_at = now;
    }
    if console.scroll > 0 {
        console.revealed_at = now;
    }
    let hold = if race_on.is_on() {
        RACE_HOLD_SECONDS
    } else {
        HOLD_SECONDS
    };
    if console.hold != hold {
        console.hold = hold;
    }
    let idle = now - console.active_at;
    let background = opacity(idle, BACKGROUND_HOLD_SECONDS);
    let newest = console
        .lines
        .back()
        .map_or(0.0, |newest| console.text_alpha(newest.at, now));
    let shown = if background > 0.0 || newest > 0.0 {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    for mut visibility in &mut windows {
        if *visibility != shown {
            *visibility = shown;
        }
    }
    for mut area in &mut areas {
        let faded = Color::BLACK.with_alpha(BACKGROUND_ALPHA * background);
        if area.0 != faded {
            area.0 = faded;
        }
    }
    for (ink, born, mut color) in &mut texts {
        let faded = faded(ink.0, console.text_alpha(born.0, now));
        if color.0 != faded {
            color.0 = faded;
        }
    }
    for (born, mut icon) in &mut icons {
        let faded = Color::WHITE.with_alpha(console.text_alpha(born.0, now));
        if icon.color != faded {
            icon.color = faded;
        }
    }
}

fn faded(color: Color, alpha: f32) -> Color {
    color.with_alpha(color.alpha() * alpha)
}

/// Puts the lines in view on screen, when they or the view have changed.
fn rebuild(
    console: Res<Console>,
    areas: Query<Entity, With<LogArea>>,
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut shown: Local<Option<(Entity, u32, usize)>>,
) {
    let now = time.elapsed_secs();
    let Ok(area) = areas.single() else {
        return;
    };
    // (The area is new after another level: what it shows is put in it again.)
    let key = (area, console.version, console.scroll);
    if *shown == Some(key) {
        return;
    }
    *shown = Some(key);
    commands.entity(area).despawn_children();
    let end = console.lines.len() - console.scroll;
    let start = end.saturating_sub(VISIBLE);
    for line in console.lines.range(start..end) {
        spawn_line(&mut commands, area, line, console.text_alpha(line.at, now));
    }
    if console.scroll > 0 {
        let mut footer = Log::colored(format!("-- {} newer --", console.scroll), DIM_COLOR);
        // (Never fades.)
        footer.at = f32::INFINITY;
        spawn_line(&mut commands, area, &footer, 1.0);
    }
}

/// A line in the area: the first piece is the text, and the others spans of it. With a portrait
/// the two are side by side, and the text wraps in what is left of the width.
fn spawn_line(commands: &mut Commands, area: Entity, line: &Log, alpha: f32) {
    let font = TextFont::from_font_size(FONT_SIZE);
    let mut pieces = line.pieces.iter();
    let Some(first) = pieces.next() else {
        return;
    };
    // (The area is clipped, not squeezed: nothing shrinks.)
    let mut node = Node {
        flex_shrink: 0.0,
        ..default()
    };
    let mut parent = area;
    if let Some(character) = line.icon {
        parent = commands
            .spawn((
                Node {
                    flex_shrink: 0.0,
                    column_gap: Val::Px(6.0),
                    ..default()
                },
                ChildOf(area),
            ))
            .id();
        commands.spawn((
            ChatIcon,
            Born(line.at),
            small_portrait(Some(character as usize), alpha),
            ChildOf(parent),
        ));
        node = Node {
            flex_grow: 1.0,
            flex_basis: Val::Px(0.0),
            min_width: Val::Px(0.0),
            ..default()
        };
    }
    commands
        .spawn((
            Text::new(first.text.clone()),
            // A word too long for a line is broken, not run out of the window.
            TextLayout::linebreak(LineBreak::WordOrCharacter),
            first.font(&font),
            TextColor(faded(first.color, alpha)),
            Ink(first.color),
            Born(line.at),
            node,
            ChildOf(parent),
        ))
        .with_children(|text| {
            for piece in pieces {
                text.spawn((
                    TextSpan::new(piece.text.clone()),
                    piece.font(&font),
                    TextColor(faded(piece.color, alpha)),
                    Ink(piece.color),
                    Born(line.at),
                ));
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn console_of(n: usize) -> Console {
        let mut console = Console::default();
        for i in 0..n {
            console.push(Log::new(i.to_string()), 0.0);
        }
        console
    }

    #[test]
    fn a_view_scrolled_back_stays_on_its_lines() {
        let mut console = console_of(10);
        console.scroll_by(3, 0.0);
        assert_eq!(console.scroll, 3);
        console.push(Log::new("new"), 0.0);
        assert_eq!(console.scroll, 4);
        console.scroll_to_end();
        console.push(Log::new("newer"), 0.0);
        assert_eq!(console.scroll, 0);
    }

    #[test]
    fn clearing_empties_the_view() {
        let mut console = console_of(10);
        console.scroll_by(3, 0.0);
        let version = console.version;
        console.clear();
        assert!(console.lines.is_empty());
        assert_eq!(console.scroll, 0);
        assert_ne!(console.version, version);
    }

    #[test]
    fn scrolling_stops_at_the_ends() {
        let mut console = console_of(5);
        console.scroll_by(100, 0.0);
        assert_eq!(console.scroll, 4);
        console.scroll_by(-100, 0.0);
        assert_eq!(console.scroll, 0);
        // (Nothing to scroll in.)
        let mut empty = Console::default();
        empty.scroll_by(5, 0.0);
        assert_eq!(empty.scroll, 0);
    }

    #[test]
    fn the_oldest_lines_go_first() {
        let mut console = console_of(CAPACITY + 5);
        assert_eq!(console.lines.len(), CAPACITY);
        assert_eq!(console.lines[0].pieces[0].text, "5");
        console.scroll_by(i32::MAX, 0.0);
        assert_eq!(console.scroll, CAPACITY - 1);
    }

    #[test]
    fn each_line_fades_on_its_own_unless_revealed() {
        let mut console = console_of(0);
        console.push(Log::new("old"), 0.0);
        console.push(Log::new("new"), 8.0);
        let (old, new) = (console.lines[0].at, console.lines[1].at);
        let now = HOLD_SECONDS + FADE_SECONDS + 0.5;
        assert_eq!(console.text_alpha(old, now), 0.0);
        assert_eq!(console.text_alpha(new, now), 1.0);
        // Scrolling back brings the old one back, until that is over.
        console.revealed_at = now;
        assert_eq!(console.text_alpha(old, now), 1.0);
        assert!((console.text_alpha(old, now + FADE_SECONDS / 2.0) - 0.5).abs() < 1e-6);
        assert_eq!(console.text_alpha(old, now + FADE_SECONDS), 0.0);
        // (The newer one is not held back by it.)
        assert_eq!(console.text_alpha(new, now + FADE_SECONDS), 1.0);
    }

    #[test]
    fn the_window_holds_then_fades() {
        let text = |idle| opacity(idle, HOLD_SECONDS);
        assert_eq!(text(0.0), 1.0);
        assert_eq!(text(HOLD_SECONDS), 1.0);
        assert!((text(HOLD_SECONDS + FADE_SECONDS / 2.0) - 0.5).abs() < 1e-6);
        assert_eq!(text(HOLD_SECONDS + FADE_SECONDS), 0.0);
        assert_eq!(text(f32::INFINITY), 0.0);
        // The background is gone while the text is still up.
        assert_eq!(
            opacity(
                BACKGROUND_HOLD_SECONDS + FADE_SECONDS,
                BACKGROUND_HOLD_SECONDS
            ),
            0.0
        );
    }
}
