//! Colour markup for the help texts: `{gold}Quick play{/}` draws "Quick play" in gold, and `{/}`
//! goes back to the text's own colour. Tags don't nest: a tag replaces the one before it. A
//! `{...}` that isn't one of [`Tint`]'s names (`{cross}`, `{key:H}`) is left in the text for
//! `CtrText` to draw.
//!
//! `{link}ctrcustomtracks.com{/}` is a tint too, whose text is the address: without the
//! `https://`, and without spaces, as the tips box makes each word its own button. Only the tips
//! box opens links; elsewhere they just look like one.
//!
//! Read by the tips box (`help.rs`), a word at a time, and the pause menu's footer. `CtrText`
//! doesn't read it: a game-font line has one gradient (`font.rs`).

use bevy::prelude::*;
use render::font::Gradient;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tint {
    Gold,
    Yellow,
    Red,
    Green,
    Cyan,
    Blue,
    Dim,
    Link,
}

impl Tint {
    const ALL: [Tint; 8] = [
        Tint::Gold,
        Tint::Yellow,
        Tint::Red,
        Tint::Green,
        Tint::Cyan,
        Tint::Blue,
        Tint::Dim,
        Tint::Link,
    ];

    fn name(self) -> &'static str {
        match self {
            Tint::Gold => "gold",
            Tint::Yellow => "yellow",
            Tint::Red => "red",
            Tint::Green => "green",
            Tint::Cyan => "cyan",
            Tint::Blue => "blue",
            Tint::Dim => "dim",
            Tint::Link => "link",
        }
    }

    fn parse(name: &str) -> Option<Tint> {
        Tint::ALL
            .into_iter()
            .find(|t| t.name().eq_ignore_ascii_case(name))
    }

    pub(crate) fn color(self) -> Color {
        match self {
            // (`Gradient::ORANGE`'s top: the menus' own.)
            Tint::Gold => Color::srgb_u8(0xff, 0xc8, 0x30),
            Tint::Yellow => Color::srgb_u8(0xff, 0xf0, 0x40),
            Tint::Red => crate::toast::ERROR_COLOR,
            Tint::Green => crate::toast::SUCCESS_COLOR,
            Tint::Cyan => crate::pause::BORDER,
            // (Light: dark blue is lost on the panels' near-black.)
            Tint::Blue => Color::srgb(0.45, 0.65, 1.0),
            Tint::Dim => Color::srgb(0.6, 0.6, 0.6),
            Tint::Link => Tint::Cyan.color(),
        }
    }

    pub(crate) fn gradient(self) -> Gradient {
        crate::toast::gradient(self.color())
    }
}

/// A piece of text in one tint, `None` for the text's own colour. Never empty.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Run<'a> {
    pub tint: Option<Tint>,
    pub text: &'a str,
}

/// The tint in effect, carried across the pieces of a text cut apart before it is read (the tips
/// box's words): `{gold}Quick play{/}` is two words, and "play" is gold too.
#[derive(Default)]
pub(crate) struct Tinter(Option<Tint>);

impl Tinter {
    /// `text` cut where the tint changes, the tags gone.
    pub(crate) fn runs<'a>(&mut self, text: &'a str) -> Vec<Run<'a>> {
        let mut runs = Vec::new();
        let mut start = 0;
        let mut from = 0;
        while let Some(open) = text[from..].find('{').map(|i| from + i) {
            let Some(close) = text[open..].find('}').map(|i| open + i) else {
                break;
            };
            let name = &text[open + 1..close];
            let tag = match name {
                "/" => Some(None),
                _ => Tint::parse(name).map(Some),
            };
            if let Some(tint) = tag {
                push(&mut runs, self.0, &text[start..open]);
                self.0 = tint;
                start = close + 1;
            }
            from = close + 1;
        }
        push(&mut runs, self.0, &text[start..]);
        runs
    }
}

fn push<'a>(runs: &mut Vec<Run<'a>>, tint: Option<Tint>, text: &'a str) {
    if !text.is_empty() {
        runs.push(Run { tint, text });
    }
}

/// `runs` as Bevy text on `entity`, in `font`, untinted ones in `color`: the first in its `Text`,
/// the rest in `TextSpan`s under it. `entity` should have no other children.
pub(crate) fn insert_text(
    commands: &mut Commands,
    entity: Entity,
    runs: &[Run],
    font: &TextFont,
    color: Color,
) {
    let color_of = |run: &Run| TextColor(run.tint.map_or(color, Tint::color));
    let (first, rest) = match runs.split_first() {
        Some((first, rest)) => (Some(first), rest),
        None => (None, &[][..]),
    };
    let is_link = |run: &Run| run.tint == Some(Tint::Link);
    let mut text = commands.entity(entity);
    text.insert((
        Text::new(first.map_or("", |r| r.text)),
        font.clone(),
        first.map_or(TextColor(color), color_of),
    ));
    // (The pause menu's footer reuses its entity from help to help.)
    if first.is_some_and(is_link) {
        text.insert(Underline);
    } else {
        text.remove::<Underline>();
    }
    for run in rest {
        let mut span = commands.spawn((
            TextSpan::new(run.text),
            font.clone(),
            color_of(run),
            ChildOf(entity),
        ));
        if is_link(run) {
            span.insert(Underline);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Vec<(Option<Tint>, &str)> {
        let runs = Tinter::default().runs(text);
        runs.into_iter().map(|r| (r.tint, r.text)).collect()
    }

    #[test]
    fn tags_cut_the_text() {
        assert_eq!(
            read("open {gold}Quick play{/} now"),
            [
                (None, "open "),
                (Some(Tint::Gold), "Quick play"),
                (None, " now"),
            ]
        );
        assert_eq!(read("{RED}x{green}y"), [(Some(Tint::Red), "x"), (Some(Tint::Green), "y")]);
        assert_eq!(read("{gold}{/}"), []);
    }

    #[test]
    fn other_markup_stays() {
        assert_eq!(
            read("{key:Page Up} {gold}{cross}{/} {"),
            [
                (None, "{key:Page Up} "),
                (Some(Tint::Gold), "{cross}"),
                (None, " {"),
            ]
        );
    }

    #[test]
    fn the_tint_carries_across_pieces() {
        let mut tinter = Tinter::default();
        assert_eq!(tinter.runs("{cyan}Quick")[0].tint, Some(Tint::Cyan));
        assert_eq!(tinter.runs("play{/},")[0].tint, Some(Tint::Cyan));
        assert_eq!(tinter.runs("then")[0].tint, None);
    }

    #[test]
    fn no_tint_is_a_pad_glyph() {
        for tint in Tint::ALL {
            assert!(crate::pad_glyph::PadGlyph::parse(tint.name()).is_none(), "{tint:?}");
        }
    }
}
