//! The pause menu's weapons page: `/weapons` as menu rows, built like `bots_menu.rs`. Opened from
//! the main view and from the cup wizard (`View::Weapons`, `View::CupWeapons`: they differ only in
//! where Back goes).
//!
//! Every edit is an `Action::Weapons` with the whole mask, so it has `bots_menu.rs`'s one edit a
//! frame caveat. Any mask is valid, an empty roulette too, so unlike the bots' pool no draft.

use vehicle::item::ENABLED;

use crate::command::Action;
use crate::config::Config;
use crate::icon_grid::{self, Icons, Mode, SheetId};
use crate::pause::{Entry, Item, Kind, entry};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WeaponsItem {
    Grid,
    AllOn,
    AllOff,
    Odds,
}

/// What `/weapons only` calls them, in `ENABLED` order.
pub(crate) const NAMES: [&str; ENABLED.len()] = [
    "turbo", "bomb", "missile", "tnt", "potion", "shield", "mask", "clock", "warpball", "3-bombs",
    "3-missiles",
];

const GRID_SIZE: bevy::math::UVec2 = bevy::math::UVec2::new(48, 32);
const GRID_COLUMNS: usize = 4;

/// Icon order is `ENABLED` order, which `take_icon` relies on. Character 0 makes the mask Aku
/// Aku's.
pub(crate) fn icons(config: &Config, size: bevy::math::UVec2, columns: usize) -> Icons {
    Icons {
        sheet: SheetId::Weapons,
        cells: ENABLED
            .iter()
            .map(|&weapon| {
                render::weapons::cell(render::weapons::icon_id(weapon, false, 0)).unwrap_or(0)
            })
            .collect(),
        // Everyone knows them: no caption (user's call, 2026-11-15).
        names: Vec::new(),
        columns,
        size,
        mode: Mode::Mask(icon_grid::mask_of(&ENABLED, &config.masked_weapons)),
    }
}

pub(crate) fn items(config: &Config) -> Vec<Entry> {
    vec![
        Entry::new(
            Item::Weapons(WeaponsItem::Grid),
            "",
            Kind::Grid(icons(config, GRID_SIZE, GRID_COLUMNS)),
        ),
        entry(Item::Weapons(WeaponsItem::AllOn), "All on"),
        entry(Item::Weapons(WeaponsItem::AllOff), "All off"),
        Entry::new(
            Item::Weapons(WeaponsItem::Odds),
            "Odds",
            Kind::Cycle(if config.even_weapon_odds { "Even" } else { "Retail" }.into()),
        )
        .inline(),
        entry(Item::Back, "Back"),
    ]
}

fn set_masked(masked: Vec<u8>) -> Option<Action> {
    Some(Action::Weapons {
        masked: Some(masked),
        even_odds: None,
        quiet: true,
    })
}

pub(crate) fn step(item: WeaponsItem, config: &Config) -> Option<Action> {
    (item == WeaponsItem::Odds).then_some(Action::Weapons {
        masked: None,
        even_odds: Some(!config.even_weapon_odds),
        quiet: true,
    })
}

pub(crate) fn take(item: WeaponsItem) -> Option<Action> {
    match item {
        WeaponsItem::AllOn => set_masked(Vec::new()),
        WeaponsItem::AllOff => set_masked(ENABLED.to_vec()),
        // Handled by kind in pause.rs (Cycle, Grid).
        WeaponsItem::Grid | WeaponsItem::Odds => None,
    }
}

pub(crate) fn take_icon(item: WeaponsItem, icon: usize, config: &Config) -> Option<Action> {
    let &weapon = ENABLED.get(icon).filter(|_| item == WeaponsItem::Grid)?;
    let mut masked = config.masked_weapons.clone();
    icon_grid::toggle(&mut masked, weapon);
    set_masked(masked)
}

/// `/weapons only`: the weapons to leave out for just the named ones to be given.
pub(crate) fn all_but(names: &str) -> Result<Vec<u8>, String> {
    let mut masked = ENABLED.to_vec();
    for name in names
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|name| !name.is_empty())
    {
        let at = NAMES
            .iter()
            .position(|n| n.eq_ignore_ascii_case(name))
            .ok_or_else(|| format!("No weapon is called {name}: {}", NAMES.join(", ")))?;
        masked.retain(|&weapon| weapon != ENABLED[at]);
    }
    Ok(masked)
}

/// The settings, for a toast.
pub(crate) fn describe(config: &Config) -> String {
    let given: Vec<&str> = ENABLED
        .iter()
        .zip(NAMES)
        .filter(|(weapon, _)| !config.masked_weapons.contains(weapon))
        .map(|(_, name)| name)
        .collect();
    let weapons = match given.len() {
        0 => return "Weapons: none".into(),
        n if n == ENABLED.len() => "all".into(),
        _ => given.join(", "),
    };
    let odds = if config.even_weapon_odds { "even" } else { "retail" };
    format!("Weapons: {weapons}\nOdds: {odds}")
}

#[cfg(test)]
mod tests {
    use vehicle::item::held;

    use super::*;

    #[test]
    fn only_leaves_the_others_out() {
        let masked = all_but("missile, 3-BOMBS").unwrap();
        assert_eq!(masked.len(), ENABLED.len() - 2);
        assert!(!masked.contains(&held::MISSILE_1X) && !masked.contains(&held::BOMB_3X));
        assert!(all_but("missile spoon").is_err());
    }

    #[test]
    fn an_icon_toggles_its_weapon() {
        let mut config = Config::default();
        for expected in [vec![ENABLED[3]], vec![]] {
            let Some(Action::Weapons { masked: Some(masked), .. }) =
                take_icon(WeaponsItem::Grid, 3, &config)
            else {
                panic!("no edit");
            };
            assert_eq!(masked, expected);
            config.masked_weapons = masked;
        }
        assert!(take_icon(WeaponsItem::Grid, ENABLED.len(), &config).is_none());
    }
}
