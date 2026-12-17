//! The pause menu's Options > Video page: the display settings of `/config set` as menu rows.
//! Every step is an `Action::SetConfig`, as the command line's, so `config::apply` stays the one
//! place that changes, keeps and tells them. The rows are read from `Config`, which the action
//! changes in Update, after the menu's PreUpdate: input gives at most one step a frame, so none
//! builds on a stale value.
//!
//! A browser has no vsync, msaa, full screen (the page's F11), resolution or pixel scale, but a
//! render scale; Android has no resolution. The rows are those `Setting::parse` accepts there.

use bevy::math::UVec2;

use crate::command::Action;
use crate::config::{Config, Setting};
use crate::pause::{Entry, Item, Kind, entry};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VideoItem {
    Fullscreen,
    Resolution,
    Vsync,
    FpsMax,
    Msaa,
    PixelScale,
    RenderScale,
    ShaderEffects,
}

/// The frame limits offered, ascending; "No limit" (`fps_max` 0) is past the last. A limit set
/// by `/config set fps-max` that is not here steps to its neighbours.
const FPS_LIMITS: [u32; 8] = [30, 60, 90, 100, 120, 144, 165, 240];
/// The resolutions offered, by their pixel count; "Auto" (none) is before the first. One set by
/// `/config set resolution` that is not here steps to its neighbours by its pixel count.
const RESOLUTIONS: [[u32; 2]; 5] = [
    [1280, 720],
    [1600, 900],
    [1920, 1080],
    [2560, 1440],
    [3840, 2160],
];
const RENDER_SCALES: [f32; 4] = [0.25, 0.5, 0.75, 1.0];

const ON_OFF: [&str; 2] = ["Off", "On"];

/// `window`: its size in pixels now, which the resolution row shows (Auto, or a window dragged to
/// another size, are whatever that is).
pub(crate) fn items(config: &Config, window: Option<UVec2>) -> Vec<Entry> {
    let row = |item, label, value: String| Entry::new(Item::Video(item), label, Kind::Cycle(value));
    let on_off = |on: bool| ON_OFF[on as usize].to_string();
    let mut items = Vec::new();
    if cfg!(not(target_arch = "wasm32")) {
        items.push(
            row(
                VideoItem::Fullscreen,
                "Full screen",
                on_off(config.fullscreen),
            )
            .help("Also: F11."),
        );
        let resolution = match current(config, window) {
            Some([w, h]) => format!("{w}x{h}"),
            None => "Auto".to_string(),
        };
        if cfg!(not(target_os = "android")) {
            items.push(
                row(VideoItem::Resolution, "Resolution", resolution)
                    .disabled_if(config.fullscreen),
            );
        }
        items.push(
            row(VideoItem::Vsync, "Vsync", on_off(config.vsync))
                .help("On: frames wait for the display, so no tearing occurs."),
        );
    }
    let fps = match config.fps_max {
        0 => "No limit".to_string(),
        max => max.to_string(),
    };
    items.push(row(VideoItem::FpsMax, "Frame limit", fps));

    if cfg!(not(target_arch = "wasm32")) {
        let msaa = match config.msaa().samples() {
            1 => "Off".to_string(),
            n => format!("{n}x"),
        };
        items.push(
            row(VideoItem::Msaa, "Anti-aliasing", msaa)
                .help("Smooths jagged edges. Costs performance, especially in split screen."),
        );
        let pixels = match config.pixel_scale {
            1 => "Off".to_string(),
            n => format!("{n}x"),
        };
        items.push(row(VideoItem::PixelScale, "Pixel scale", pixels).help(
            "Renders the game at a lower resolution for a pixelated look. The HUD isn't affected.",
        ));
    } else {
        let percent = (config.render_scale * 100.0).round();
        items.push(
            row(
                VideoItem::RenderScale,
                "Render scale",
                format!("{percent}%"),
            )
            .help("Renders at a percentage of the screen resolution. Lower is faster."),
        );
    }
    items.push(
        row(
            VideoItem::ShaderEffects,
            "Shader effects",
            on_off(config.shader_effects),
        )
        .help("Full-screen effects like heat shimmer. Turn off for better performance."),
    );
    items.push(entry(Item::Back, "Back").starts_section());
    items
}

/// The window's size, else the one set.
fn current(config: &Config, window: Option<UVec2>) -> Option<[u32; 2]> {
    window.map(|w| w.to_array()).or(config.resolution)
}

/// The lists clamp, as the bots' count does; the toggles flip. The resolution steps from the
/// window's size to the next listed one that way.
pub(crate) fn step(
    item: VideoItem,
    way: i32,
    config: &Config,
    window: Option<UVec2>,
) -> Option<Action> {
    let setting = match item {
        VideoItem::Fullscreen => Setting::Fullscreen(Some(!config.fullscreen)),
        VideoItem::Vsync => Setting::Vsync(!config.vsync),
        VideoItem::Resolution => {
            let at = current(config, window).map_or(0, pixels);
            let to = match neighbour(&RESOLUTIONS.map(pixels), at, way) {
                Some(to) => RESOLUTIONS.into_iter().find(|&r| pixels(r) == to),
                // (Below the smallest is Auto.)
                None if way < 0 && at > 0 => None,
                None => return None,
            };
            Setting::Resolution(to)
        }
        VideoItem::ShaderEffects => Setting::ShaderEffects(!config.shader_effects),
        VideoItem::FpsMax => {
            // (No limit ranks above every limit.)
            let at = match config.fps_max {
                0 => u32::MAX,
                max => max,
            };
            let to = match neighbour(&FPS_LIMITS, at, way) {
                Some(to) => to,
                None if way > 0 => 0,
                None => return None,
            };
            if to == config.fps_max {
                return None;
            }
            Setting::FpsMax(to)
        }
        VideoItem::Msaa => {
            let at = config.msaa().samples() as u8;
            Setting::Msaa(neighbour(crate::config::sample_counts(), at, way)?)
        }
        VideoItem::PixelScale => {
            let to = (config.pixel_scale as i32 + way).clamp(1, crate::pixel::MAX_SCALE as i32);
            if to as u32 == config.pixel_scale {
                return None;
            }
            Setting::PixelScale(to as u32)
        }
        VideoItem::RenderScale => {
            Setting::RenderScale(neighbour(&RENDER_SCALES, config.render_scale, way)?)
        }
    };
    Some(Action::SetConfig(setting))
}

fn pixels([w, h]: [u32; 2]) -> u64 {
    w as u64 * h as u64
}

/// The next of ascending `list` past `at` the `way` given, which `at` need not be one of; `None`
/// past either end.
fn neighbour<T: PartialOrd + Copy>(list: &[T], at: T, way: i32) -> Option<T> {
    if way > 0 {
        list.iter().copied().find(|&v| v > at)
    } else {
        list.iter().rev().copied().find(|&v| v < at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_limit_steps_to_its_neighbours() {
        assert_eq!(neighbour(&FPS_LIMITS, 60, 1), Some(90));
        assert_eq!(neighbour(&FPS_LIMITS, 60, -1), Some(30));
        assert_eq!(neighbour(&FPS_LIMITS, 75, 1), Some(90));
        assert_eq!(neighbour(&FPS_LIMITS, 75, -1), Some(60));
        assert_eq!(neighbour(&FPS_LIMITS, u32::MAX, -1), Some(240));
        assert_eq!(neighbour(&FPS_LIMITS, 240, 1), None);
        assert_eq!(neighbour(&FPS_LIMITS, 30, -1), None);
    }

    #[test]
    fn the_frame_limit_ends_at_no_limit() {
        let mut config = Config {
            fps_max: 240,
            ..Config::default()
        };
        let to = |config: &Config, way| match step(VideoItem::FpsMax, way, config, None) {
            Some(Action::SetConfig(Setting::FpsMax(n))) => Some(n),
            _ => None,
        };
        assert_eq!(to(&config, 1), Some(0));
        config.fps_max = 0;
        assert_eq!(to(&config, 1), None);
        assert_eq!(to(&config, -1), Some(240));
        config.fps_max = 30;
        assert_eq!(to(&config, -1), None);
    }
}
