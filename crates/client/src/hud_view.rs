//! Per-view HUD elements. `target` keeps two [`Canvas`]es per view: one on `drive::HudCamera`,
//! one on `UnderCamera`. Element systems spawn their top node straight into one, from a [`Top`]
//! of [`HudViews::missing`] ([`Top::node`] / [`Top::under`]), and update via [`HudViews`]. A
//! canvas takes its elements with it when its view goes; `target` despawns the ones out of their
//! [`Scope`], and the 3D figures (no nodes, carrying just [`HudView`]) of a view that is gone.
//! Not on the window's UI camera: that is the menus', drawn over the HUD (`pause_dim`).
//!
//! A text that each view shows or hides goes through [`ViewTexts`].
//!
//! What is one player's own comes with their [`ViewKart`]: the kart, the device, and what they
//! picked for their HUD ([`HudChoices`], where a new toggle goes, not in a resource of its own).
//!
//! Invariants:
//! - Top nodes must be `PositionType::Absolute`: they are siblings in the canvas, and in-flow ones
//!   would be laid out in a row.
//! - [`MinScale`] pivots on the canvas edges the node is anchored to (`Px` insets), so
//!   elements anchored to the same corner with the same value stay aligned.
//! - The canvas scales by [`split_scale`] about the view's middle (`UiTransform`), so node lengths
//!   stay in unscaled HUD units. Anything placed by hand in window pixels (3D figures, positions
//!   from projections) converts with [`ViewKart::pixel`] / [`ViewKart::unit`].

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use render::font::Gradient;

use crate::drive::{Device, Drive, Grid, HudCamera, MAX_PLAYERS, UnderCamera};
use crate::font::CtrText;
use crate::props::Sim;

/// The local player (the index in [`Drive::views`], ours 0) that an element of the HUD is for. On
/// the top node, which goes to the player's camera, and on the parts of it that are told from the
/// other players' by it.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub struct HudView(pub usize);

/// The views an element is in, on its top node; without one, every view.
#[derive(Component, Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scope {
    Each,
    /// Only while the window is not split (the minimap: retail has none in a split screen; the
    /// free drive's personal bests).
    Unsplit,
}

impl Scope {
    /// Whether a view of `views` has the element.
    fn allows(self, views: usize) -> bool {
        match self {
            Scope::Each => true,
            Scope::Unsplit => views == 1,
        }
    }
}

/// What a local player picked for their own HUD.
#[derive(Clone, Copy, Default)]
pub struct HudChoices {
    /// The speedometer shows instead of the minimap (`HudAndDebugFlags & 8`).
    pub speedometer: bool,
}

/// The [`HudChoices`] of each local player, by view. To write them; the HUD reads
/// [`ViewKart::choices`]. Not in `LocalView`, which a new level makes anew: they outlast it.
#[derive(Resource, Default)]
pub struct PlayerChoices(pub [HudChoices; MAX_PLAYERS]);

/// The views the HUD can show, which is the one place that knows which those are: the leading
/// ones whose kart the race has. (The players are added to the views first, and the race starts
/// over with them a tick later: `drive_tick`. Online the slots are the roster's, so the race of
/// before may have the right number of karts and still lack their slots.) The systems of the HUD
/// go through this, and never to [`Drive::views`] or the race's karts for a view of their own.
#[derive(SystemParam)]
pub struct HudViews<'w, 's> {
    sim: Res<'w, Sim>,
    drive: Res<'w, Drive>,
    size: Res<'w, crate::pixel::RenderSize>,
    ui: Res<'w, UiScale>,
    config: Res<'w, crate::config::Config>,
    choices: Res<'w, PlayerChoices>,
    canvases: Canvases<'w, 's>,
}

/// The views' canvases, for spawning into them outside [`HudViews`].
#[derive(SystemParam)]
pub struct Canvases<'w, 's> {
    canvases: Query<'w, 's, (Entity, &'static Canvas)>,
}

impl Canvases<'_, '_> {
    /// View `view`'s, if `target` has made them.
    pub fn top(&self, view: usize) -> Option<Top> {
        let canvas = |under| {
            (self.canvases.iter())
                .find(|(_, c)| **c == Canvas { view, under })
                .map(|(e, _)| e)
        };
        Some(Top {
            view,
            canvas: canvas(false)?,
            under: canvas(true)?,
        })
    }
}

/// A view that lacks an element, with the canvases its top node goes in.
#[derive(Clone, Copy)]
pub struct Top {
    pub view: usize,
    canvas: Entity,
    under: Entity,
}

impl Top {
    /// For the top node: in the view's canvas.
    pub fn node(self) -> (HudView, ChildOf) {
        (HudView(self.view), ChildOf(self.canvas))
    }

    /// For a top node drawn under the figures of the HUD (the fruit and the tracker), as the
    /// weapon's glow is: in the canvas of the camera under them.
    pub fn under(self) -> (HudView, ChildOf) {
        (HudView(self.view), ChildOf(self.under))
    }
}

/// A view that [`HudViews`] has a kart for.
#[derive(Clone, Copy)]
pub struct ViewKart<'a> {
    /// The index in [`Drive::views`].
    pub view: usize,
    /// The race's slot of the kart the view is of: the one the camera follows for ours, which is
    /// another kart for a spectator.
    pub slot: usize,
    pub driver: &'a vehicle::Driver,
    /// What the player drives with.
    pub(crate) device: &'a Device,
    pub choices: HudChoices,
    rect: Rect,
    unit: f32,
}

impl ViewKart<'_> {
    /// Where the view is on the window, in its logical pixels.
    pub fn rect(&self) -> Rect {
        self.rect
    }

    /// A length of the view's HUD (its canvas's), in the window's logical pixels: `UiScale` and
    /// [`split_scale`]. For what is placed by hand in it, as the 3D figures are.
    pub fn unit(&self) -> f32 {
        self.unit
    }

    /// A pixel of retail's screen in the view's HUD ([`crate::hud::PIXEL`]), in the window's
    /// logical pixels.
    pub fn pixel(&self) -> Vec2 {
        crate::hud::PIXEL * self.unit
    }
}

impl HudViews<'_, '_> {
    fn grid(&self) -> Grid {
        Grid::new(self.drive.views().len(), self.config.split_layout)
    }

    /// The view, if the race has its kart.
    pub fn get(&self, view: usize) -> Option<ViewKart<'_>> {
        let local = self.drive.views().get(view)?;
        let slot = local.slot();
        let kart = self.sim.race.karts.get(slot)?;
        // (A view is only usable when all the ones before it are.)
        (view == 0 || self.get(view - 1).is_some()).then_some(ViewKart {
            view,
            slot,
            driver: &kart.driver,
            device: &local.device,
            choices: self.choices.0[view],
            // (Of all the views, whether they have a kart or not.)
            rect: crate::drive::window_rect(view, self.grid(), &self.size),
            unit: self.ui.0 * split_scale(self.grid()),
        })
    }

    pub fn driver(&self, slot: usize) -> Option<&vehicle::Driver> {
        Some(&self.sim.race.karts.get(slot)?.driver)
    }

    /// The usable views, in order.
    pub fn iter(&self) -> impl Iterator<Item = ViewKart<'_>> {
        (0..self.drive.views().len()).map_while(|view| self.get(view))
    }

    /// How many views are usable.
    pub fn len(&self) -> usize {
        self.iter().count()
    }

    /// The usable views that have none of an element in every view yet, given the `have` the
    /// element's top nodes carry. (Not before `target` has made the view's canvases.)
    pub fn missing(&self, have: impl IntoIterator<Item = HudView>) -> Vec<Top> {
        self.missing_in(Scope::Each, have)
    }

    /// [`Self::missing`], of the views in `scope` only.
    pub fn missing_in(&self, scope: Scope, have: impl IntoIterator<Item = HudView>) -> Vec<Top> {
        let have: Vec<usize> = have.into_iter().map(|v| v.0).collect();
        if !scope.allows(self.drive.views().len()) {
            return Vec::new();
        }
        self.iter()
            .filter(|v| !have.contains(&v.view))
            .filter_map(|v| self.canvases.top(v.view))
            .collect()
    }
}

pub struct HudViewPlugin;

impl Plugin for HudViewPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PlayerChoices>()
            .add_systems(Update, (target, min_scale).chain().run_if(crate::drive::driving));
    }
}

/// How big the HUD of a view is drawn in a split screen of `grid`, against one player's: a
/// quarter of the window has room for half of it, a half for about the square root of that, a
/// ninth for a third.
pub fn split_scale(grid: Grid) -> f32 {
    match grid.cells() {
        0 | 1 => 1.0,
        2 => 0.75,
        3 | 4 => 0.5,
        5 | 6 => 0.4,
        _ => 1.0 / 3.0,
    }
}

/// On a top node: drawn at least this big in a split screen (against one player's), not
/// [`split_scale`]. Pivot: the canvas edges it is anchored to by `Px` insets (`left` before
/// `right`, `top` before `bottom`); its middle on an axis with neither.
#[derive(Component, Clone, Copy)]
pub struct MinScale(pub f32);

/// The node the elements of a view go in, on one of its cameras: laid out `1 / split_scale` as
/// big as the view and drawn `split_scale` as big, about the view's middle, so it covers the view
/// and the whole HUD shrinks towards its edges, with the lengths of the elements unchanged.
/// Spawned with its camera when there is one: elements must never move into a canvas, nor a
/// canvas start on the default camera, or nodes spawned in the frame between (text glyphs) are
/// left out of Bevy's layout for good.
#[derive(Component, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Canvas {
    view: usize,
    under: bool,
}

fn canvas_layout(scale: f32) -> (Node, UiTransform) {
    let size = 100.0 / scale;
    let edge = Val::Percent((100.0 - size) / 2.0);
    (
        Node {
            position_type: PositionType::Absolute,
            left: edge,
            top: edge,
            width: Val::Percent(size),
            height: Val::Percent(size),
            ..default()
        },
        UiTransform::from_scale(Vec2::splat(scale)),
    )
}

/// Keeps each view's two [`Canvas`]es on its cameras, and takes the elements out of their
/// [`Scope`] and the 3D figures of a view that is gone.
/// With one player the canvas under the figures goes to the camera that draws on the window
/// first, which is the one that puts the picture on it (when the pixel scale is on) or else the
/// world's own.
#[allow(clippy::too_many_arguments)]
pub(crate) fn target(
    mut commands: Commands,
    drive: Res<Drive>,
    cameras: Query<(Entity, &HudCamera)>,
    unders: Query<(Entity, &UnderCamera)>,
    presenting: Query<(Entity, &Camera), With<crate::pixel::Present>>,
    scene: Query<(Entity, &Camera), With<Camera3d>>,
    mut canvases: Query<(Entity, &Canvas, &mut Node, &mut UiTransform, Option<&UiTargetCamera>)>,
    elements: Query<(Entity, &HudView, Option<&Scope>, Option<&ChildOf>)>,
    config: Res<crate::config::Config>,
) {
    let players = drive.views().len();
    // (Not up yet: the next frame.)
    let camera = |canvas: Canvas| {
        if !canvas.under {
            cameras.iter().find(|(_, c)| c.0 == canvas.view).map(|(e, _)| e)
        } else if players > 1 {
            unders.iter().find(|(_, c)| c.0 == canvas.view).map(|(e, _)| e)
        } else {
            // (The scene may have been replaced since: it is looked for every frame.)
            presenting
                .iter()
                .find(|(_, c)| c.is_active)
                .or_else(|| scene.iter().find(|(_, c)| c.order == 0))
                .map(|(e, _)| e)
        }
    };
    let (layout, transform) = canvas_layout(split_scale(Grid::new(players, config.split_layout)));
    let mut have = Vec::new();
    for (entity, &canvas, mut node, mut ui_transform, target) in &mut canvases {
        if canvas.view >= players {
            commands.entity(entity).despawn();
            continue;
        }
        have.push(canvas);
        node.set_if_neq(layout.clone());
        ui_transform.set_if_neq(transform);
        match (camera(canvas), target) {
            (Some(camera), target) if target.is_none_or(|t| t.0 != camera) => {
                commands.entity(entity).try_insert(UiTargetCamera(camera));
            }
            (None, Some(_)) if players == 1 || !canvas.under => {
                commands.entity(entity).try_remove::<UiTargetCamera>();
            }
            _ => {}
        }
    }
    for view in 0..players {
        for under in [false, true] {
            let canvas = Canvas { view, under };
            if have.contains(&canvas) {
                continue;
            }
            let Some(camera) = camera(canvas) else {
                continue;
            };
            commands.spawn((
                canvas,
                layout.clone(),
                transform,
                UiTargetCamera(camera),
                Pickable::IGNORE,
            ));
        }
    }
    for (entity, view, scope, parent) in &elements {
        let in_canvas = parent.is_some_and(|p| canvases.contains(p.parent()));
        // (A part of an element, which goes with it.)
        if parent.is_some() && !in_canvas {
            continue;
        }
        let scope = scope.copied().unwrap_or(Scope::Each);
        let gone = view.0 >= players;
        // (One in the canvas of a view that is gone goes with the canvas.)
        if gone && in_canvas {
            continue;
        }
        if gone || !scope.allows(players) {
            commands.entity(entity).despawn();
        }
    }
}

/// Grows [`MinScale`] nodes by `min / split_scale` about their pivot. (From last frame's layout
/// size.)
fn min_scale(
    drive: Res<Drive>,
    config: Res<crate::config::Config>,
    mut nodes: Query<(&MinScale, &Node, &ComputedNode, &mut UiTransform)>,
) {
    let split = split_scale(Grid::new(drive.views().len(), config.split_layout));
    for (min, node, computed, mut transform) in &mut nodes {
        let k = min.0.max(split) / split;
        let size = computed.size() * computed.inverse_scale_factor();
        // The middle's offset from the pivot, + towards the far edge: moved by it times `k - 1`.
        let off = |near: Val, far: Val, size: f32| match (near, far) {
            (Val::Px(near), _) => near + size / 2.0,
            (_, Val::Px(far)) => -(far + size / 2.0),
            _ => 0.0,
        };
        let shift = Vec2::new(
            off(node.left, node.right, size.x),
            off(node.top, node.bottom, size.y),
        ) * (k - 1.0);
        transform.set_if_neq(UiTransform {
            translation: Val2::px(shift.x, shift.y),
            scale: Vec2::splat(k),
            ..default()
        });
    }
}

/// A text in each view, on the top nodes marked `M`: the top's own [`CtrText`], or a child's (as a
/// `bands::line`'s).
#[derive(SystemParam)]
pub struct ViewTexts<'w, 's, M: Component + Default> {
    commands: Commands<'w, 's>,
    hud: HudViews<'w, 's>,
    tops: Query<'w, 's, (Entity, &'static HudView, &'static mut Visibility), With<M>>,
    children: Query<'w, 's, &'static Children>,
    texts: Query<'w, 's, &'static mut CtrText>,
}

impl<M: Component + Default> ViewTexts<'_, '_, M> {
    /// Spawns `node(view)` (hidden, with `M`) in each view that lacks one, the first frame or of a
    /// new level (which took the nodes away). Then shows each view's while `wanted` has a text for
    /// it, in that text and gradient, and hides the rest.
    pub fn show<B: Bundle>(
        &mut self,
        node: impl Fn(usize) -> B,
        mut wanted: impl FnMut(ViewKart) -> Option<(String, Gradient)>,
    ) {
        for top in self.hud.missing(self.tops.iter().map(|(_, v, _)| *v)) {
            self.commands
                .spawn((node(top.view), M::default(), top.node(), Visibility::Hidden));
        }
        for (top, &HudView(view), mut visibility) in &mut self.tops {
            let text = self.hud.get(view).and_then(&mut wanted);
            visibility.set_if_neq(if text.is_some() {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            });
            let Some((text, gradient)) = text else {
                continue;
            };
            let under = self.children.get(top).into_iter().flatten().copied();
            let Some(node) = std::iter::once(top).chain(under).find(|&e| self.texts.contains(e))
            else {
                continue;
            };
            let Ok(mut shown) = self.texts.get_mut(node) else {
                continue;
            };
            if shown.text != text {
                shown.text = text;
            }
            if shown.gradient != gradient {
                shown.gradient = gradient;
            }
        }
    }
}
