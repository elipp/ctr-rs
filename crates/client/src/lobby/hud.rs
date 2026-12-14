//! The labels for the players who wait for the host: to start the race, or to resume it; and
//! quick play's, while it queues.

use super::{Lobby, Queue};
use bevy::prelude::*;
use render::font::{Font, Gradient};

use crate::bands::{self, Band};
use crate::font::CtrText;
use crate::hud;

/// The label for the players who wait for the host.
#[derive(Component)]
pub(super) struct WaitingHud;

/// The label for a race the host paused (`/cup pause`).
#[derive(Component)]
pub(super) struct PausedHud;

/// The label of a quick play session, in the waiting label's place: while it queues, and
/// between the match's races.
#[derive(Component)]
pub(super) struct SearchingHud;

/// The seconds left of a race that its cutoff ends (`progress::CUTOFF_SECONDS`).
#[derive(Component)]
pub(super) struct EndingHud;

/// The seconds left from which it flashes.
const ENDING_FLASH_SECONDS: u32 = 10;

/// How often the label blinks: a second on, a second off.
pub(super) const BLINK_SECONDS: f32 = 1.0;

/// The countdown to a race of the lobby ([`Lobby::starting`]), in the searching label's place,
/// or over the cup's standings (`scoreboard.rs`), which hide the one in its band while they show it.
#[derive(Component)]
pub(crate) struct StartingHud {
    in_table: bool,
}

/// Its lines: the seconds, then the track.
#[derive(Component)]
pub(super) enum StartingLine {
    Seconds,
    Track,
}

pub fn spawn_waiting(mut commands: Commands) {
    spawn_label(&mut commands, WaitingHud, "WAITING FOR HOST TO START THE RACE");
    spawn_label(&mut commands, PausedHud, "RACE PAUSED BY THE HOST");
    // (Two lines: the game's text is one line per `CtrText`.)
    commands.spawn((
        SearchingHud,
        Visibility::Hidden,
        Band::Status.node(),
        Pickable::IGNORE,
        children![
            (CtrText::new("", Font::Middle, Gradient::ORANGE).fixed(hud::PIXEL), Pickable::IGNORE),
            (CtrText::new("", Font::Middle, Gradient::GREY).fixed(hud::PIXEL), Pickable::IGNORE),
        ],
    ));
    spawn_label(&mut commands, EndingHud, "");
    spawn_starting(&mut commands, None);
}

/// The countdown's label: in its band, or first in `table` (the standings' node).
pub(crate) fn spawn_starting(commands: &mut Commands, table: Option<Entity>) {
    let node = match table {
        None => Band::Countdown.node(),
        Some(_) => Node {
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            padding: UiRect::bottom(Val::Px(12.0)),
            ..default()
        },
    };
    let label = commands
        .spawn((
            StartingHud { in_table: table.is_some() },
            Visibility::Hidden,
            Node { row_gap: Val::Px(8.0), ..node },
            Pickable::IGNORE,
            children![
                (
                    StartingLine::Seconds,
                    CtrText::new("", Font::Large, Gradient::ORANGE).fixed(hud::PIXEL),
                    Pickable::IGNORE,
                ),
                (
                    StartingLine::Track,
                    CtrText::new("", Font::Middle, Gradient::WHITE).fixed(hud::PIXEL),
                    Pickable::IGNORE,
                ),
            ],
        ))
        .id();
    if let Some(table) = table {
        commands.entity(label).insert(ChildOf(table));
    }
}

/// How often the countdown changes colour, a second: retail's 30 (every frame) looks off here.
const FLASH_HZ: f32 = 5.0;

/// Shows the countdown to a race, flashing orange and white as retail's text does.
pub(super) fn starting(
    lobby: Res<Lobby>,
    time: Res<Time<Real>>,
    mut labels: Query<(&StartingHud, &mut Visibility)>,
    mut lines: Query<(&StartingLine, &mut CtrText)>,
) {
    let now = time.elapsed_secs();
    let left = lobby.starting.map(|s| (s, (s.at - now).ceil())).filter(|&(_, left)| left > 0.0);
    let in_table = labels.iter().any(|(label, _)| label.in_table);
    for (label, mut visibility) in &mut labels {
        visibility.set_if_neq(match left {
            Some(_) if label.in_table || !in_table => Visibility::Inherited,
            _ => Visibility::Hidden,
        });
    }
    let Some((starting, left)) = left else {
        return;
    };
    let flash = crate::blink::flash(crate::blink::on(now, 1.0 / FLASH_HZ));
    for (line, mut text) in &mut lines {
        let (wanted, gradient) = match line {
            StartingLine::Seconds => {
                let what = if starting.restart { "RACE RESTARTS IN" } else { "RACE STARTS IN" };
                (format!("{what} {left}"), flash)
            }
            StartingLine::Track => (crate::maps::name(starting.track).to_uppercase(), Gradient::WHITE),
        };
        if text.text != wanted {
            text.text = wanted;
        }
        if text.gradient != gradient {
            text.gradient = gradient;
        }
    }
}

/// Shows how long is left of a race once its winner has finished, while the cutoff is what ends
/// it: not once the players that score have finished, as the race ends soon after anyway.
pub(super) fn ending(
    race_on: Res<crate::race_on::RaceOn>,
    sim: Res<crate::props::Sim>,
    time: Res<Time<Real>>,
    mut label: Query<(&mut Visibility, &Children), With<EndingHud>>,
    mut texts: Query<&mut CtrText>,
) {
    let hz = crate::GAME_TICK_HZ as u32;
    let left = race_on
        .get()
        .filter(|race| race.racing())
        .and_then(|race| super::progress::ends(race, &sim.race))
        .filter(|ends| ends.waited.is_none_or(|waited| ends.cutoff.is_some_and(|c| c < waited)))
        .and_then(|ends| ends.cutoff)
        .map(|cutoff| cutoff.saturating_sub(sim.race.tick()).div_ceil(hz))
        .filter(|&left| left > 0);
    let flash = left.is_some_and(|left| left <= ENDING_FLASH_SECONDS);
    let gradient = if flash {
        crate::blink::flash(crate::blink::on(time.elapsed_secs(), 1.0 / FLASH_HZ))
    } else {
        Gradient::ORANGE
    };
    for (mut visibility, children) in &mut label {
        visibility.set_if_neq(match left {
            Some(_) => Visibility::Inherited,
            None => Visibility::Hidden,
        });
        let Some(left) = left else { continue };
        let wanted = format!("RACE ENDS IN {left}");
        for &child in children {
            if let Ok(mut text) = texts.get_mut(child) {
                if text.text != wanted {
                    text.text = wanted.clone();
                }
                if text.gradient != gradient {
                    text.gradient = gradient;
                }
            }
        }
    }
}

fn spawn_label(commands: &mut Commands, marker: impl Component, text: &str) {
    commands.spawn((
        marker,
        Visibility::Hidden,
        bands::line(
            Band::Status,
            CtrText::new(text, Font::Middle, Gradient::ORANGE).fixed(hud::PIXEL),
        ),
    ));
}

/// Shows a label, blinking: to a player who is in a lobby and has not been started yet, or to
/// everyone in a race the host paused.
pub(super) fn waiting(
    lobby: Res<Lobby>,
    race_on: Res<crate::race_on::RaceOn>,
    time: Res<Time<Real>>,
    mut waiting_label: Query<&mut Visibility, (With<WaitingHud>, Without<PausedHud>)>,
    mut paused_label: Query<&mut Visibility, With<PausedHud>>,
) {
    // Between a cup's races the next one counts down by itself: the host starts nothing.
    let between_cup_races = lobby.standings.as_ref().is_some_and(|s| s.next.is_some());
    let waiting = lobby.joined && !lobby.quick_play && !between_cup_races && lobby.is_waiting(&race_on);
    let paused = race_on.net().is_some_and(|net| net.pause_at.is_some());
    let on = crate::blink::on(time.elapsed_secs(), BLINK_SECONDS);
    let visibility_of = |show: bool| {
        if show && on {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        }
    };
    for mut visibility in &mut waiting_label {
        *visibility = visibility_of(waiting);
    }
    for mut visibility in &mut paused_label {
        *visibility = visibility_of(paused);
    }
}

/// What the quick play label says, steady (it is the only news while queued).
pub(super) fn searching(
    lobby: Res<Lobby>,
    race_on: Res<crate::race_on::RaceOn>,
    time: Res<Time<Real>>,
    mut label: Query<(&mut Visibility, &Children), With<SearchingHud>>,
    mut texts: Query<&mut CtrText>,
) {
    let waiting = lobby.matched_waiting(&race_on);
    let next = lobby.next.as_ref().filter(|_| waiting).map(|next| {
        let track = next.track;
        let name = map::builtin::display_name(track).unwrap_or("A DISC TRACK").to_uppercase();
        let left = (next.at - time.elapsed_secs()).max(0.0).ceil() as u32;
        let votes = match next.votes.iter().find(|&&(t, _)| t == track).map_or(0, |&(_, n)| n) {
            0 => String::new(),
            1 => " (1 VOTE)".into(),
            n => format!(" ({n} VOTES)"),
        };
        format!("NEXT: {name}{votes} IN {left}")
    });
    let counting = lobby.starting.is_some_and(|s| s.at > time.elapsed_secs());
    let text = match &lobby.queue {
        // `newest`, not `is_on`: a race started is not on until the flag covers the window, and
        // the label would show while the flag comes in.
        None if !lobby.quick_play || race_on.newest().is_some() || counting => None,
        // Else waiting for a race (ready is `quick_ready.rs`'s).
        None => next,
        Some(Queue::Searching { players, waited }) => {
            let clock = format!("{}:{:02}", waited / 60, waited % 60);
            Some(match players {
                0 | 1 => {
                    let alone = score::matching::ALONE_AFTER_SECONDS;
                    let by = format!("{}:{:02}", alone / 60, alone % 60);
                    format!("SEARCHING FOR A MATCH  {clock}\n(OPEN LOBBY WITH BOTS WILL BE CREATED AT {by})")
                }
                n => format!("SEARCHING FOR A MATCH  {clock}  {n} IN QUEUE"),
            })
        }
        Some(Queue::Found { accepted: false, .. }) => Some("MATCH FOUND".into()),
        Some(Queue::Found { accepted: true, .. }) => Some("WAITING FOR THE OTHERS".into()),
    };
    for (mut visibility, children) in &mut label {
        *visibility = match text {
            Some(_) => Visibility::Inherited,
            None => Visibility::Hidden,
        };
        if let Some(text) = &text {
            let mut lines = text.lines();
            for &child in children {
                let line = lines.next().unwrap_or_default();
                if let Ok(mut shown) = texts.get_mut(child)
                    && shown.text != line
                {
                    shown.text = line.to_string();
                }
            }
        }
    }
}
