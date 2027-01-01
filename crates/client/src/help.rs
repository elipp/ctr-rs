//! The help box in the middle of the screen: the pause menu's panel (`rect_menu`) around a page
//! of tips, sections of a subtitle and a paragraph. D-pad Left/Right (Pg Down/Pg Up) cycle the pages that apply where the player is ([`Situation`]).
//! A page that [`Page::opens_itself`] does so once, the first time it applies at a calm moment
//! ([`open`]): the welcome once the first level is up, the host's on first hosting. `/help [page]`
//! opens any page any time. (Not retail.)

use bevy::picking::events::PointerRelease;
use bevy::prelude::*;
use render::font::Font;

use crate::command::Action;
use crate::config::Config;
use crate::font::{CtrText, TexelSize};
use crate::pad_glyph::PadGlyph;
use crate::portrait_row::DIM;
use crate::prompt::Prompt;
use crate::rect_menu::TEXT;
use crate::situation::{Here, Place, Situation};
use crate::version::Release;

const MENU: Prompt = Prompt::new(PadGlyph::Start, KeyCode::Escape, "menu");
const DISMISS: Prompt = Prompt::new(PadGlyph::Triangle, KeyCode::Space, "dismiss");
const PREVIOUS: Prompt = Prompt::new(PadGlyph::DpadLeft, KeyCode::PageDown, "previous");
const NEXT: Prompt = Prompt::new(PadGlyph::DpadRight, KeyCode::PageUp, "next");

/// The widest a paragraph gets, of the window's width. On the paragraphs, not the box: the footer
/// may be wider, and would stick out of a box held narrower, off centre.
const WIDTH_VW: f32 = 46.0;
/// In texels: between a subtitle and its paragraph, between sections, and above the footer.
const SUBTITLE_GAP: usize = 2;
const SECTION_GAP: usize = 7;
const FOOTER_GAP: usize = 12;
const COLUMN_GAP: usize = 8;
/// Bevy's default line height, in the font's sizes: an empty line of a paragraph is as tall.
const LINE_HEIGHT: f32 = 1.2;
/// The pause menu's panel (`pause::PANEL`), less see-through: a page is a lot of text to read.
const PANEL: Color = Color::srgba(0.04, 0.04, 0.06, 0.83);
/// The page arrows' height, in texels.
const ARROW_TEXELS: usize = 10;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Page {
    Update,
    Welcome,
    Host,
    Multiplayer,
    Solo,
    Tracks,
}

impl Page {
    /// In the order they cycle, and the order they open by themselves when several come to apply
    /// at once.
    pub(crate) const ALL: [Page; 6] = [
        Page::Update,
        Page::Welcome,
        Page::Host,
        Page::Multiplayer,
        Page::Solo,
        Page::Tracks,
    ];

    /// As `/help` takes it.
    pub(crate) fn name(self) -> &'static str {
        match self {
            Page::Update => "update",
            Page::Welcome => "welcome",
            Page::Host => "host",
            Page::Multiplayer => "multiplayer",
            Page::Solo => "solo",
            Page::Tracks => "tracks",
        }
    }

    fn applies(self, now: Situation, update: Option<Release>) -> bool {
        match self {
            Page::Update => update.is_some(),
            Page::Welcome => true,
            Page::Host => now.place == Place::Host,
            // (Where the pause menu offers them.)
            Page::Multiplayer | Page::Solo => now.place == Place::Out && !now.racing(),
            Page::Tracks => !now.racing(),
        }
    }

    /// The rest wait to be paged to, or asked for: at the start they would queue up one after
    /// the other.
    fn opens_itself(self) -> bool {
        matches!(self, Page::Update | Page::Welcome | Page::Host)
    }

    fn title(self) -> &'static str {
        match self {
            Page::Update => "GAME UPDATE",
            Page::Welcome => "WELCOME TO CTR-RS!",
            Page::Host => "YOU ARE THE HOST",
            Page::Multiplayer => "MULTIPLAYER",
            Page::Solo => "PLAY SOLO",
            Page::Tracks => "CUSTOM TRACKS",
        }
    }

    /// Its sections: a subtitle, and a paragraph. Read from the config: with a nickname set, how
    /// to set one is left out, and the ghost's key is the one bound.
    fn sections(
        self,
        pad: bool,
        config: &Config,
        update: Option<Release>,
    ) -> Vec<(&'static str, String)> {
        let menu = menu(pad);
        let line = line();
        match self {
            Page::Update => update_sections(update),
            Page::Welcome => vec![
                (
                    "MAIN MENU",
                    format!(
                        "{menu} opens the menu: pick a track or a character, choose between different \
                         game modes, options/configuration etc."
                    ),
                ),
                (
                    "CHAT AND COMMANDS",
                    format!(
                        "{line} opens the chat box. Chat with other players in a lobby, or type \
                        {{gold}}\"/\"{{/}} to see available slash commands. Use {arrows} to go \
                        through the suggestions, and {tab} to pick one.",
                        arrows = suggestion_arrows(),
                        tab = suggestion_pick(),
                    ),
                ),
            ],
            Page::Host => vec![
                (
                    "SINGLE RACES",
                    "Choose a track with {blue}Track select{/} in the menu, then type {gold}/race start{/} to \
                     start a race on it."
                        .into(),
                ),
                (
                    "CUPS",
                    "A cup is several tracks in a row, scored with points. Make one and start \
                     it in {blue}Menu -> Lobby options -> Cup wizard{/}, or with {gold}/cup{/}."
                        .into(),
                ),
                (
                    "LOBBY SLOTS",
                    "A lobby has 8 slots for players and bots. To race with up to 16, change \
                     {blue}Lobby slots{/} in {blue}Menu -> Lobby options{/}, or type {gold}/lobby slots 16{/}."
                        .into(),
                ),
                (
                    "BOTS",
                    "Bots fill empty slots in a lobby: up to 7 by default. Configure number, \
                        difficulty and bot AI type in {blue}Menu -> Lobby options -> Bots{/}, or with {gold}/bots{/}."
                        .into(),
                ),
            ],
            Page::Multiplayer => {
                let mut sections = vec![
                (
                    "QUICK PLAY",
                    "You can find {blue}Quick play{/} in {blue}Menu -> Multiplayer{/}. This option puts you into the \
                        matchmaking queue. Casual only - competitive mode with MMR is not implemented yet."
                        .into(),
                ),
                (
                    "LOBBIES",
                    "{blue}Public lobbies{/} lists lobbies you can join. \
                        {blue}Create lobby{/} with the {blue}public{/} option posts your lobby to the \"realm server\" \
                        for anyone to discover and join, while {blue}private{/} is only available for those you give its address to.\n\n\
                        NOTE: the host is responsible for starting races, cups and configuring race rulesets/bots."
                        .into(),
                ),
                ];
                if config.nickname.is_empty() {
                    sections.push((
                        "NICKNAME",
                        "Set a nickname with {gold}/config set nick <name>{/}.".into(),
                    ));
                }
                sections
            }
            Page::Solo => vec![
                (
                    "RELIC RACE",
                    "Race the currently selected track alone against the clock. Time crates stop the clock, and \
                        breaking all of them takes 10 seconds off your final time (aka \"perfect\")."
                        .into(),
                ),
                (
                    "TIME TRIAL",
                    "Drive a set of 3 laps as quickly as you can.".into(),
                ),
                (
                    "LEADERBOARDS",
                    "You can submit your best scores to the online leaderboards, or see the current top times \
                        for the track you are currently on."
                        .into(),
                ),
                (
                    "GHOSTS",
                    format!(
                        "Race a ghost kart replaying your best run on this track. Turn on \
                         {{blue}}Server record ghost{{/}} to also race the server record. {ghost} \
                         switches between your best, the record, both, or neither.",
                        ghost = crate::ghost::select_prompt(config, "ghosts").button(pad),
                    ),
                ),
            ],
            Page::Tracks => vec![
                ("ADDING CUSTOM TRACKS", drop_hint().into()),
                (
                    "IN MULTIPLAYER LOBBIES",
                    "Custom tracks also work in multiplayer! When you host a race on a custom track, \
                        the track file is automatically shared with players who don't have it already."
                        .into(),
                ),
            ],
        }
    }
}

#[derive(Resource, Default)]
pub(crate) struct Help {
    up: Option<Page>,
    /// Those that were up already, by themselves or asked for: none opens by itself again.
    seen: Vec<Page>,
    /// The latest release, if it is newer than this build (`version.rs`).
    pub(crate) update: Option<Release>,
}

impl Help {
    /// The box is up: it has our controls (`fx::Hold::has_controls`), and takes the input
    /// ([`keys`]).
    pub(crate) fn is_up(&self) -> bool {
        self.up.is_some()
    }

    /// The pages that apply, in [`Page::ALL`]'s order.
    fn pages(&self, now: Situation) -> Vec<Page> {
        Page::ALL
            .into_iter()
            .filter(|p| p.applies(now, self.update))
            .collect()
    }

    fn show(&mut self, page: Page) {
        self.up = Some(page);
        if !self.seen.contains(&page) {
            self.seen.push(page);
        }
    }

    /// `way` pages on from the one up, among those that apply, round. One asked for that does
    /// not apply counts as before the first.
    fn turn(&mut self, way: i32, now: Situation) {
        let pages = self.pages(now);
        let at = self.up.and_then(|up| pages.iter().position(|p| *p == up));
        let to = match at {
            Some(at) => (at as i32 + way).rem_euclid(pages.len() as i32) as usize,
            None if way > 0 => 0,
            None => pages.len() - 1,
        };
        self.show(pages[to]);
    }
}

#[derive(Component)]
struct HelpBox;

pub struct HelpPlugin;

impl Plugin for HelpPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<Help>()
            .add_systems(
                PreUpdate,
                keys.after(bevy::input::InputSystems)
                    .before(crate::pause::input)
                    .run_if(crate::drive::driving),
            )
            .add_systems(Update, (open, show).chain().run_if(crate::drive::driving));
    }
}

/// Calm: no loading screen to hide it, no race to cover, no ready check (`match_found.rs`, where
/// this box is, with the same keys).
fn open(
    loading: Option<Res<crate::loading::Loading>>,
    mut actions: MessageReader<Action>,
    lobby: Res<crate::lobby::Lobby>,
    here: Here,
    mut help: ResMut<Help>,
) {
    for action in actions.read() {
        if let Action::Help(page) = action {
            help.show(page.unwrap_or(Page::Welcome));
        }
    }
    if lobby.unanswered().is_some() {
        help.up = None;
        return;
    }
    let now = here.situation();
    let calm = loading.is_none() && !now.racing();
    if !calm || help.up.is_some() {
        return;
    }
    let unseen = |p: &Page| p.opens_itself() && !help.seen.contains(p);
    if let Some(page) = help.pages(now).into_iter().find(unseen) {
        help.show(page);
    }
}

/// While the box is up it takes all the input, as the pause menu does: the kart doesn't drive.
/// But the legend's own (Escape/Start for the menu, Enter for the command line) take the box down
/// and are left to do what it says they do, there and then.
fn keys(
    mut keys: ResMut<ButtonInput<KeyCode>>,
    mut pads: crate::drive::Pads,
    menu: Res<crate::pause::PauseMenu>,
    line: Res<crate::command::CommandLine>,
    here: Here,
    sounds: Option<Res<crate::sound::Sounds>>,
    mut help: ResMut<Help>,
) {
    const DISMISS_KEYS: [KeyCode; 1] = [KeyCode::Space];
    const DISMISS_BUTTONS: [GamepadButton; 1] = [GamepadButton::North];
    const PAGE_KEYS: [(KeyCode, i32); 2] = [(KeyCode::PageDown, -1), (KeyCode::PageUp, 1)];
    const PAGE_BUTTONS: [(GamepadButton, i32); 2] =
        [(GamepadButton::DPadLeft, -1), (GamepadButton::DPadRight, 1)];
    if help.up.is_none() || menu.open {
        return;
    }
    // (The line opens on a click or a tap on the console too.)
    let passed = line.is_open()
        || [KeyCode::Enter, KeyCode::Escape]
            .iter()
            .any(|k| keys.just_pressed(*k))
        || pads.iter().any(|p| p.just_pressed(GamepadButton::Start));
    if passed {
        help.up = None;
        return;
    }
    let way: i32 = PAGE_KEYS
        .iter()
        .filter(|(k, _)| keys.just_pressed(*k))
        .map(|(_, w)| w)
        .sum::<i32>()
        + (pads.iter())
            .flat_map(|p| PAGE_BUTTONS.iter().filter(move |(b, _)| p.just_pressed(*b)))
            .map(|(_, w)| w)
            .sum::<i32>();
    let dismissed = DISMISS_KEYS.iter().any(|k| keys.just_pressed(*k))
        || (pads.iter()).any(|p| DISMISS_BUTTONS.iter().any(|b| p.just_pressed(*b)));
    let now = here.situation();
    let sound = if dismissed {
        help.up = None;
        Some(crate::sound::MENU_BACK_SFX)
    } else if way != 0 && help.pages(now).len() > 1 {
        help.turn(way, now);
        Some(crate::sound::MENU_MOVE_SFX)
    } else {
        None
    };
    keys.reset_all();
    pads.consume();
    if let (Some(sounds), Some(sound)) = (sounds, sound) {
        sounds.menu(sound);
    }
}

/// (Under the pause menu, which would cover it anyway, it goes until the menu does.)
fn show(
    mut commands: Commands,
    help: Res<Help>,
    menu: Res<crate::pause::PauseMenu>,
    here: Here,
    last: Res<crate::last_input::LastInput>,
    size: Res<TexelSize>,
    config: Res<crate::config::Config>,
    boxes: Query<Entity, With<HelpBox>>,
    mut shown: Local<Option<(Page, bool, TexelSize, usize, Vec<(&'static str, String)>)>>,
) {
    // The panel is in pixels of the texel size it was built for, the buttons follow the last
    // input, the footer the count of pages that apply, and the text the config.
    let count = help.pages(here.situation()).len();
    let wanted = help.up.filter(|_| !menu.open).map(|page| {
        let pad = last.pad();
        (page, pad, *size, count, page.sections(pad, &config, help.update))
    });
    if wanted == *shown {
        return;
    }
    *shown = wanted;
    for entity in &boxes {
        commands.entity(entity).despawn();
    }
    if let Some((page, pad, size, count, sections)) = &*shown {
        spawn(&mut commands, size, *page, *pad, *count, sections);
    }
}

fn touch() -> bool {
    #[cfg(target_arch = "wasm32")]
    return crate::web::has_touch();
    #[cfg(not(target_arch = "wasm32"))]
    false
}

/// The page's touch controls (`web/play.html`): a tap on the console opens the line, wherever
/// it is (it fades out). The line only opens from the keyboard (`command::open`), so it's Enter
/// on a pad too.
fn line() -> &'static str {
    if touch() {
        "A tap on the chat window (lower left corner, roughly)"
    } else {
        "{key:Enter}"
    }
}

/// The suggestions' keys (`command.rs`): on a touch, the page's buttons by those names.
fn suggestion_arrows() -> &'static str {
    if touch() {
        "the ↑/↓ buttons"
    } else {
        "{key:↑} / {key:↓}"
    }
}

fn suggestion_pick() -> &'static str {
    if touch() { "Tab" } else { "{key:Tab}" }
}

fn menu(pad: bool) -> String {
    if touch() {
        "The Menu button, top right,".into()
    } else {
        MENU.button(pad)
    }
}

/// (`/help update` opens the page with no update too.)
fn update_sections(update: Option<Release>) -> Vec<(&'static str, String)> {
    let Some(latest) = update else {
        return vec![("NO UPDATES", "No newer version was found.".into())];
    };
    let ours = Release::ours().map_or(String::new(), |ours| format!(" You have version {ours}."));
    let how = if cfg!(target_arch = "wasm32") {
        "Reload the page to update."
    } else {
        "Download it from {link}github.com/elipp/ctr-rs/releases{/}."
    };
    vec![
        (
            "NEW VERSION",
            format!("Version {{gold}}{latest}{{/}} is out!{ours} {how}"),
        ),
        (
            "MULTIPLAYER",
            "Players on different versions may not be able to play together, so update before \
             you join a lobby."
                .into(),
        ),
    ]
}

/// A browser lets go of the disc image once the game has started, and a patch is of the whole of
/// it (`drop_map.rs`).
fn drop_hint() -> &'static str {
    if cfg!(target_arch = "wasm32") {
        "Drag and drop a .ctrmap file on the page. It is kept, and listed in {blue}Track select{/} after the \
         game's own tracks."
    } else {
        "Download custom tracks (from e.g. {link}ctrcustomtracks.com{/}), and drag and drop a .xdelta patch or \
        a .ctrmap file onto the window. If successful, it is listed in {blue}Track select{/} after the game's \
        builtin tracks, and playable even in multiplayer lobbies."
    }
}

/// The dismiss hint: none on a touch, which has the X (`spawn`).
fn dismiss_hint(pad: bool) -> String {
    if touch() {
        String::new()
    } else {
        DISMISS.text(pad)
    }
}

/// What turns the page `way`, clickable: on a touch an arrow (a tap on it, or on the box, does),
/// else the button that does, and what it does.
fn spawn_arrow(commands: &mut Commands, parent: Entity, size: &TexelSize, pad: bool, way: i32) {
    let (icon, prompt) = if way < 0 {
        (crate::icons::ARROW_FAT_LEFT, PREVIOUS)
    } else {
        (crate::icons::ARROW_FAT_RIGHT, NEXT)
    };
    let mut arrow = commands.spawn(ChildOf(parent));
    if touch() {
        let px = size.0.y * ARROW_TEXELS as f32;
        arrow.insert(crate::icons::icon(
            crate::icons::Weight::Fill,
            icon,
            px,
            DIM,
        ));
    } else {
        let text = prompt.text(pad);
        arrow.insert(CtrText::new(
            text,
            Font::Middle,
            crate::toast::gradient(DIM),
        ));
    }
    arrow.observe(
        move |mut release: On<PointerRelease>,
              here: Here,
              sounds: Option<Res<crate::sound::Sounds>>,
              mut help: ResMut<Help>| {
            release.propagate(false);
            help.turn(way, here.situation());
            if let Some(sounds) = sounds {
                sounds.menu(crate::sound::MENU_MOVE_SFX);
            }
        },
    );
}

fn open_link(url: String) {
    let open = move || {
        if let Err(e) = webbrowser::open(&url) {
            warn!("could not open {url}: {e}");
        }
    };
    // On Linux it can wait for `xdg-open` to finish. A browser has no threads, and only lets a
    // page open a tab shortly after a click.
    #[cfg(not(target_arch = "wasm32"))]
    std::thread::spawn(open);
    #[cfg(target_arch = "wasm32")]
    open();
}

/// A word at a time, so a keycap or a pad glyph (`{key:Esc}`, `{start}`) can sit in the line:
/// Bevy's text has no room for one, and only the game's ([`CtrText`]) draws them. A word with
/// markup is all the game's font, a comma after it too, and all in the tint it starts in
/// (`tint.rs`): a `CtrText` has one gradient.
/// `font_px`: `font`'s size, in logical pixels.
fn spawn_paragraph(
    commands: &mut Commands,
    parent: Entity,
    paragraph: &str,
    font: &TextFont,
    font_px: f32,
) {
    let mut tinter = crate::tint::Tinter::default();
    // A row per line, which wraps; an empty one is a blank line of the text's height.
    for line in paragraph.split('\n') {
        let row = commands
            .spawn((
                Node {
                    flex_wrap: FlexWrap::Wrap,
                    align_items: AlignItems::Center,
                    column_gap: Val::Px(font_px * crate::font::space_em()),
                    min_height: Val::Px(font_px * LINE_HEIGHT),
                    ..default()
                },
                ChildOf(parent),
            ))
            .id();
        for word in crate::font::words(line) {
            let runs = tinter.runs(word);
            let Some(first) = runs.first() else {
                continue;
            };
            if runs.iter().any(|r| r.text.contains('{')) {
                let text: String = runs.iter().map(|r| r.text).collect();
                let gradient = first.tint.map_or(TEXT, crate::tint::Tint::gradient);
                commands.spawn((CtrText::new(text, Font::Middle, gradient), ChildOf(row)));
            } else {
                let word = commands.spawn((TextLayout::no_wrap(), ChildOf(row))).id();
                crate::tint::insert_text(commands, word, &runs, font, crate::pause::FOOTER_TEXT);
                if let Some(link) = runs.iter().find(|r| r.tint == Some(crate::tint::Tint::Link)) {
                    let url = format!("https://{}", link.text);
                    commands.entity(word).observe(move |mut release: On<PointerRelease>| {
                        // The box turns the page on a release anywhere in it.
                        release.propagate(false);
                        open_link(url.clone());
                    });
                }
            }
        }
    }
}

fn spawn(
    commands: &mut Commands,
    size: &TexelSize,
    page: Page,
    pad: bool,
    count: usize,
    sections: &[(&'static str, String)],
) {
    let version = (page == Page::Welcome).then(|| {
        CtrText::new(
            crate::version::VERSION.to_uppercase(),
            Font::Middle,
            crate::toast::gradient(DIM),
        )
    });
    let (root, panel, rows) =
        crate::rect_menu::spawn_centered(commands, size, page.title(), version, |_| {});
    commands.entity(panel).insert(BackgroundColor(PANEL));
    commands
        .entity(root)
        .insert((
            HelpBox,
            // Over the HUD, under the console.
            GlobalZIndex(i32::MAX - 4),
        ))
        // Any pointer: a touch has no press on what it starts over, and so no click.
        .observe(
            |mut release: On<PointerRelease>,
             here: Here,
             mut help: ResMut<Help>| {
                release.propagate(false);
                let now = here.situation();
                let pages = help.pages(now);
                if help
                    .up
                    .is_some_and(|up| pages.last() != Some(&up) && pages.contains(&up))
                {
                    help.turn(1, now);
                } else {
                    help.up = None;
                }
            },
        );
    // (Bevy's text: the game's font has capitals only, which read badly at length.)
    let font_px = size.0.y * crate::pause::FOOTER_TEXELS;
    let font = TextFont::from_font_size(font_px);
    for (n, (subtitle, paragraph)) in sections.iter().enumerate() {
        let gap = if n == 0 { 0 } else { SECTION_GAP };
        commands.spawn((
            CtrText::new(*subtitle, Font::Middle, TEXT),
            Node {
                margin: UiRect::top(size.y(gap)),
                ..default()
            },
            ChildOf(rows),
        ));
        let lines = commands
            .spawn((
                Node {
                    margin: UiRect::top(size.y(SUBTITLE_GAP)),
                    flex_direction: FlexDirection::Column,
                    max_width: Val::Vw(WIDTH_VW),
                    ..default()
                },
                ChildOf(rows),
            ))
            .id();
        spawn_paragraph(commands, lines, paragraph, &font, font_px);
    }
    let footer = commands
        .spawn((
            Node {
                justify_content: JustifyContent::SpaceBetween,
                align_items: AlignItems::Center,
                column_gap: size.x(COLUMN_GAP),
                margin: UiRect::top(size.y(FOOTER_GAP)),
                ..default()
            },
            ChildOf(rows),
        ))
        .id();
    // (Empty ends when there are no pages to turn keep the dismiss hint in the middle.)
    let end = |commands: &mut Commands| commands.spawn((Node::default(), ChildOf(footer))).id();
    if count > 1 {
        spawn_arrow(commands, footer, size, pad, -1);
    } else {
        end(commands);
    }
    commands.spawn((
        CtrText::new(dismiss_hint(pad), Font::Middle, crate::toast::gradient(DIM)),
        ChildOf(footer),
    ));
    if count > 1 {
        spawn_arrow(commands, footer, size, pad, 1);
    } else {
        end(commands);
    }
}
