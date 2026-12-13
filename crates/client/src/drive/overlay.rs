//! The text on the screen of a race: wumpa, checkpoint split (a toast), boost reserves, readouts.

use bevy::diagnostic::{DiagnosticsStore, FrameTimeDiagnosticsPlugin};
use bevy::picking::pointer::PointerButton;
use bevy::prelude::*;
use render::font::{Font, Gradient};

use crate::font::CtrText;
use crate::hud;
use crate::hud_view::{HudView, HudViews};
use crate::wumpa_icon::{COUNTER_GAP, COUNTER_X, MIDDLE_Y};

#[derive(Component)]
pub(super) struct Hud;

/// `/debug hud`: the development text of the race, kept in the config (`Config::debug_hud`).
pub(crate) fn debug_text_command(
    mut actions: MessageReader<crate::command::Action>,
    mut config: ResMut<crate::config::Config>,
    mut toasts: MessageWriter<crate::toast::Toast>,
) {
    for action in actions.read() {
        if let crate::command::Action::DebugHud(setting) = action {
            use crate::config::DebugHud;
            config.debug_hud = setting.unwrap_or(match config.debug_hud {
                DebugHud::Off => DebugHud::Full,
                DebugHud::Fps | DebugHud::Full => DebugHud::Off,
            });
            if let Err(why) = config.save() {
                toasts.write(crate::toast::Toast::error(why, 3000));
            }
        }
    }
}

/// The wumpa count: the number after the "x".
#[derive(Component)]
pub(crate) struct WumpaHud;

/// The "x" and the count of a view.
#[derive(Component)]
pub(super) struct WumpaCounter;

/// How long a checkpoint time's toast stays up, in milliseconds.
const SPLIT_SHOW_MS: u64 = 3000;

/// The width of the reserves' text, in pixels: "Reserves: " and 5 digits at the default font size.
const RESERVES_WIDTH: f32 = 150.0;

/// The boost reserves, as a number at the bottom right.
#[derive(Component)]
pub(super) struct ReservesHud;

/// The online race's summary at the top right, with `/config set debug_hud`.
#[derive(Component)]
pub(super) struct NetHud;

/// Our lobby's name if it is public, with `/debug hud`, above [`NetHud`].
#[derive(Component)]
pub(super) struct LobbyHud;

/// `/autopilot`'s reward so far, with `/debug hud`: click it to start over from 0.
#[derive(Component)]
pub(super) struct RewardHud;

pub(crate) fn spawn_hud(mut commands: Commands) {
    commands.spawn((
        ReservesHud,
        Text::new(""),
        // Wide enough for the label and 5 digits, so that the label stays put as the number grows.
        TextLayout::justify(Justify::Left),
        Node {
            position_type: PositionType::Absolute,
            bottom: hud::y(crate::key_hints::TOP + 2.0),
            right: Val::Px(20.0),
            width: Val::Px(RESERVES_WIDTH),
            ..default()
        },
    ));
    // The readouts for development go where the HUD of a race leaves room: the bottom left is
    // the place's and the top right the lap's. These are left of the minimap and the slide meter
    // (the widest map reaches 100 pixels of retail's screen in from the right edge), and under
    // the lap.
    // (A column, the reward's line on top.)
    commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            bottom: hud::y(crate::key_hints::TOP + 2.0),
            right: hud::x(108.0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::FlexEnd,
            ..default()
        })
        .with_children(|column| {
            column
                .spawn((RewardHud, Text::new(""), TextLayout::justify(Justify::Right)))
                .observe(
                    |click: On<PointerClick>, mut brains: ResMut<crate::learned::Brains>| {
                        if click.button == PointerButton::Primary {
                            brains.reset_own_reward();
                        }
                    },
                );
            column.spawn((Hud, Text::new(""), TextLayout::justify(Justify::Right)));
        });
    // A column, so that the summary follows the lobby's line, if any.
    commands
        .spawn(Node {
            position_type: PositionType::Absolute,
            top: hud::y(32.0),
            right: Val::Px(8.0),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::FlexEnd,
            ..default()
        })
        .with_children(|column| {
            column.spawn((LobbyHud, Text::new(""), TextLayout::justify(Justify::Right)));
            column.spawn((NetHud, Text::new(""), TextLayout::justify(Justify::Right)));
        });
}

/// The autopilot's reward so far, as a line of the development text.
pub(super) fn reward_hud(
    brains: Res<crate::learned::Brains>,
    config: Res<crate::config::Config>,
    mut text: Query<&mut Text, With<RewardHud>>,
) {
    for mut text in &mut text {
        let line = match brains.own_reward() {
            Some(reward) if config.debug_hud.full() => format!("Brain reward: {reward:.1} (click to reset)"),
            _ => String::new(),
        };
        if text.0 != line {
            text.0 = line;
        }
    }
}

/// The wumpa count of each local player: a small "x" and the count in the big orange digits,
/// level with the middle of the fruit, right of it. The "x" is orange too, and its middle is the
/// digits' (retail draws it 4 lines down from their top, 8 tall, on digits 16 tall). A solo run
/// has none (`UI_RenderFrame_Racing`).
pub(super) fn wumpa_hud(
    mut commands: Commands,
    hud: HudViews,
    race_on: Res<crate::race_on::RaceOn>,
    mut counters: Query<(&HudView, &Children, &mut Visibility), With<WumpaCounter>>,
    mut counts: Query<&mut CtrText, With<WumpaHud>>,
) {
    let height = Font::Large.line_height() as f32;
    for top in hud.missing(counters.iter().map(|(v, ..)| *v)) {
        commands.spawn((
            WumpaCounter,
            top.node(),
            Node {
                position_type: PositionType::Absolute,
                left: Val::Percent(50.0),
                margin: UiRect::left(hud::x(COUNTER_X)),
                top: hud::y(MIDDLE_Y - height / 2.0),
                align_items: AlignItems::Center,
                column_gap: hud::x(COUNTER_GAP as f32),
                ..default()
            },
            children![
                CtrText::new("x", Font::Middle, Gradient::ORANGE).fixed(hud::PIXEL),
                (
                    WumpaHud,
                    CtrText::new("0", Font::Large, Gradient::ORANGE).fixed(hud::PIXEL),
                ),
            ],
        ));
    }
    let visibility = if race_on.solo().is_some() {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    };
    for (&HudView(view), children, mut shown) in &mut counters {
        shown.set_if_neq(visibility);
        let Some(kart) = hud.get(view) else {
            continue;
        };
        let count = kart.driver.num_wumpas.to_string();
        for &child in children {
            // A changed text puts its glyphs up again: only a new count changes it.
            if let Ok(mut text) = counts.get_mut(child)
                && text.text != count
            {
                text.text = count.clone();
            }
        }
    }
}

/// Toasts the time of each checkpoint we pass (see `race::Race::last_split`) against the first
/// kart to pass it: grey if we were the first there, else red and how far behind the first.
/// A solo attempt has no other kart: it is against the server record's run there, or the
/// personal best's without one, green and how far ahead or red and how far behind. (A replay
/// has none: it would be against itself, or the record would be against our own best.)
/// Each view's kart's, in its view. `announced` is the number of the last checkpoint toasted of
/// each view, so that a rollback that takes a pass back and plays it again does not toast it
/// twice.
pub(super) fn split_toast(
    sim: Res<crate::props::Sim>,
    hud: HudViews,
    race_on: Res<crate::race_on::RaceOn>,
    world_record: Res<crate::world_record::WorldRecord>,
    best_splits: Res<crate::pb::BestSplits>,
    mut announced: Local<Vec<usize>>,
    mut toasts: MessageWriter<crate::toast::Toast>,
) {
    let Some(race) = race_on.get() else {
        announced.clear();
        return;
    };
    for kart in hud.iter() {
        if announced.len() <= kart.view {
            announced.resize(kart.view + 1, 0);
        }
        let announced = &mut announced[kart.view];
        let Some((number, time, behind)) = sim.race.last_split(kart.slot) else {
            *announced = 0;
            continue;
        };
        if number <= *announced {
            continue;
        }
        *announced = number;
        let against = || {
            (world_record.of(race))
                .and_then(|(_, splits, _)| splits)
                .or_else(|| best_splits.of(race))
        };
        if let Some(toast) = split(race, number, time, behind, against) {
            toasts.write(toast.view(kart.view));
        }
    }
}

/// A race's split when we were the first there: neutral, as green reads as beating something.
const LEAD_COLOR: Color = Color::srgb(0.93, 0.93, 0.93);

/// The toast of checkpoint `number` passed at `time`, `behind` the first kart there; `against`
/// gives the run a solo attempt is against.
fn split<'a>(
    race: &crate::race_on::CurrentRace,
    number: usize,
    time: i32,
    behind: i32,
    against: impl FnOnce() -> Option<&'a [i32]>,
) -> Option<crate::toast::Toast> {
    let (green, red) = (crate::toast::SUCCESS_COLOR, crate::toast::ERROR_COLOR);
    let (text, color) = if race.solo.is_none() {
        if behind == 0 {
            (race::clock::time(time), LEAD_COLOR)
        } else {
            (race::clock::delta(behind), red)
        }
    } else {
        race.attempt()?;
        let split = time - against()?.get(number - 1)?;
        (race::clock::delta(split), if split <= 0 { green } else { red })
    };
    Some(crate::toast::Toast::new(text, SPLIT_SHOW_MS).color(color))
}

/// The boost reserves, up to 10000, with the development text.
pub(super) fn reserves_hud(
    sim: Res<crate::props::Sim>,
    config: Res<crate::config::Config>,
    mut text: Query<&mut Text, With<ReservesHud>>,
) {
    for mut text in &mut text {
        text.0 = if config.debug_hud.full() {
            format!("Reserves: {}", sim.driver().reserves)
        } else {
            String::new()
        };
    }
}

/// The development text (see `Config::debug_hud`): the frame rate and the time a frame takes
/// (smoothed over the last few frames), then where the kart is and what it does.
pub(super) fn hud(
    sim: Res<crate::props::Sim>,
    diagnostics: Res<DiagnosticsStore>,
    config: Res<crate::config::Config>,
    mut text: Query<&mut Text, With<Hud>>,
) {
    if config.debug_hud == crate::config::DebugHud::Off {
        for mut text in &mut text {
            if !text.0.is_empty() {
                text.0.clear();
            }
        }
        return;
    }
    let d = sim.driver();
    let grounded = d.actions_flag_set & vehicle::actions::TOUCH_GROUND != 0;
    let read = |path| diagnostics.get(path).and_then(|d| d.smoothed());
    let fps = match (
        read(&FrameTimeDiagnosticsPlugin::FPS),
        read(&FrameTimeDiagnosticsPlugin::FRAME_TIME),
    ) {
        (Some(fps), Some(ms)) => format!("{fps:5.1} fps  {ms:5.2} ms"),
        _ => String::new(),
    };
    if !config.debug_hud.full() {
        for mut text in &mut text {
            if text.0 != fps {
                text.0 = fps.clone();
            }
        }
        return;
    }
    for mut text in &mut text {
        text.0 = format!(
            "{fps}\nspeed {:5}  {:?}{}{}{}",
            d.speed_approx,
            d.phys_state,
            if grounded { "" } else { "  airborne" },
            if d.wall_rub_timer != 0 { "  wall" } else { "" },
            if d.phys_state == vehicle::PhysState::PowerSlide {
                format!("  boosts {}", d.num_boosts_success)
            } else {
                String::new()
            },
        );
    }
}

/// See [`LobbyHud`].
pub(super) fn lobby_hud(
    lobby: Res<crate::lobby::Lobby>,
    config: Res<crate::config::Config>,
    mut text: Query<&mut Text, With<LobbyHud>>,
) {
    let line = match lobby.public_name() {
        Some(name) if config.debug_hud.full() => format!("lobby \"{name}\" (public)"),
        _ => String::new(),
    };
    for mut text in &mut text {
        if text.0 != line {
            text.0 = line.clone();
        }
    }
}
