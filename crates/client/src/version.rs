//! `/version`: says the build's version in the console. It is as `build.rs` recorded it: the tag
//! it comes after, and the short sha of its commit unless that commit is the tag's.
//!
//! The realm is asked for the latest release at the start (`config::greet_realm`). If that is newer
//! than this build, the help box has a page that says so (`help::Page::Update`).

use bevy::prelude::*;

use crate::command::Action;
use crate::console::console;

/// The version of this build: `v0.1.0`, or `v0.1.0 (884cbee)` for a commit after the tag.
pub const VERSION: &str = env!("CTR_VERSION");

/// A release's number: `v0.3.14` is (0, 3, 14).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Release(u32, u32, u32);

impl Release {
    /// Of a tag, or of a [`VERSION`]: a commit after a tag counts as the tag's release.
    fn parse(text: &str) -> Option<Release> {
        let number = text.split_whitespace().next()?;
        let mut parts = number.strip_prefix('v').unwrap_or(number).split('.').map(str::parse);
        let mut part = || parts.next()?.ok();
        let release = Release(part()?, part()?, part()?);
        parts.next().is_none().then_some(release)
    }

    /// This build's.
    pub fn ours() -> Option<Release> {
        Release::parse(VERSION)
    }
}

impl std::fmt::Display for Release {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

/// The realm's answer on its way: the tag of the latest release, if it knows.
#[derive(Resource)]
pub struct Asked(pub net::Pending<Option<String>>);

pub struct VersionPlugin;

impl Plugin for VersionPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, (show, hear.run_if(resource_exists::<Asked>)));
    }
}

fn show(mut actions: MessageReader<Action>) {
    for action in actions.read() {
        if matches!(action, Action::Version) {
            console!("Version {VERSION}");
        }
    }
}

fn hear(mut commands: Commands, asked: Res<Asked>, mut help: ResMut<crate::help::Help>) {
    let Some(answer) = asked.0.poll() else {
        return;
    };
    commands.remove_resource::<Asked>();
    let latest = answer.ok().flatten().and_then(|tag| Release::parse(&tag));
    if let (Some(latest), Some(ours)) = (latest, Release::ours())
        && latest > ours
    {
        info!("version {latest} is out, this is {ours}");
        help.update = Some(latest);
    }
}

#[cfg(test)]
mod tests {
    use super::Release;

    #[test]
    fn releases_are_read_and_ordered() {
        assert_eq!(Release::parse("v0.3.14"), Some(Release(0, 3, 14)));
        assert_eq!(Release::parse("v0.3.14 (884cbee)"), Some(Release(0, 3, 14)));
        assert_eq!(Release::parse("0.1.0"), Some(Release(0, 1, 0)));
        for bad in ["", "font-tools", "v0.3", "v0.3.14.1", "v0.3.x"] {
            assert_eq!(Release::parse(bad), None, "{bad}");
        }
        assert!(Release::parse("v0.3.10") > Release::parse("v0.3.9"));
    }
}
