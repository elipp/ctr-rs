//! Per-view HUD elements. Top node carries [`HudView`] (and optionally [`Scope`]); `target`
//! reparents it into the view's [`Canvas`] on `drive::HudCamera` (or `UnderCamera` if [`Under`]),
//! and despawns it when its view is gone or out of scope. Not on the window's UI camera: that is
//! the menus', drawn over the HUD (`pause_dim`).
//!
//! Element systems: spawn [`HudViews::missing`], update via [`HudViews`]. A text that each view
//! shows or hides goes through [`ViewTexts`].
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

use crate::drive::{Drive, HudCamera, UnderCamera};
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

/// The views the HUD can show, which is the one place that knows which those are: the leading
/// ones whose kart the race has. (The players are added to the views first, and the race starts
/// over with them a tick later: `drive_tick`. Online the slots are the roster's, so the race of
/// before may have the right number of karts and still lack their slots.) The systems of the HUD
/// go through this, and never to [`Drive::views`] or the race's karts for a view of their own.
#[derive(SystemParam)]
pub struct HudViews<'w> {
    sim: Res<'w, Sim>,
    drive: Res<'w, Drive>,
    size: Res<'w, crate::pixel::RenderSize>,
    ui: Res<'w, UiScale>,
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

impl HudViews<'_> {
    /// The view, if the race has its kart.
    pub fn get(&self, view: usize) -> Option<ViewKart<'_>> {
        let local = self.drive.views().get(view)?;
        let slot = if view == 0 { self.sim.own } else { local.slot() };
        let kart = self.sim.race.karts.get(slot)?;
        // (A view is only usable when all the ones before it are.)
        (view == 0 || self.get(view - 1).is_some()).then_some(ViewKart {
            view,
            slot,
            driver: &kart.driver,
            // (Of all the views, whether they have a kart or not.)
            rect: crate::drive::window_rect(view, self.drive.views().len(), &self.size),
            unit: self.ui.0 * split_scale(self.drive.views().len()),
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
    /// element's top nodes carry.
    pub fn missing(&self, have: impl IntoIterator<Item = HudView>) -> Vec<usize> {
        self.missing_in(Scope::Each, have)
    }

    /// [`Self::missing`], of the views in `scope` only.
    pub fn missing_in(&self, scope: Scope, have: impl IntoIterator<Item = HudView>) -> Vec<usize> {
        let have: Vec<usize> = have.into_iter().map(|v| v.0).collect();
        let views = self.drive.views().len();
        self.iter()
            .map(|v| v.view)
            .filter(|&view| scope.allows(views) && !have.contains(&view))
            .collect()
    }
}

/// On an element that is drawn under the figures of the HUD (the fruit and the tracker), as the
/// weapon's glow is: it goes to the camera under them.
#[derive(Component)]
pub struct Under;

pub struct HudViewPlugin;

impl Plugin for HudViewPlugin {
    fn build(&self, app: &mut App) {
        // `target` before Bevy's UI propagation: an element that spent a frame as a UI root
        // and was reparented after it has a frame without a render target, and nodes spawned
        // under it then (text glyphs) are left out of the layout for good.
        app.add_systems(
            PostUpdate,
            (target, min_scale)
                .chain()
                .before(bevy::ui::UiSystems::Prepare)
                .run_if(crate::drive::driving),
        );
    }
}

/// How big the HUD of a view is drawn in a split screen of `views`, against one player's: a
/// quarter of the window has room for half of it, a half for about the square root of that.
pub fn split_scale(views: usize) -> f32 {
    match views {
        0 | 1 => 1.0,
        2 => 0.75,
        _ => 0.5,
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
#[derive(Component, Clone, Copy, PartialEq, Eq)]
struct Canvas {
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

/// Puts each element in its view's [`Canvas`] on the view's HUD camera, and takes the ones of a
/// view that is gone away or out of their [`Scope`]. (The 3D figures, which are no nodes, are
/// placed by their systems.)
/// With one player the ones that go under the figures go to the camera that draws on the window
/// first, which is the one that puts the picture on it (when the pixel scale is on) or else the
/// world's own.
#[allow(clippy::too_many_arguments)]
fn target(
    mut commands: Commands,
    drive: Res<Drive>,
    cameras: Query<(Entity, &HudCamera)>,
    unders: Query<(Entity, &UnderCamera)>,
    presenting: Query<(Entity, &Camera), With<crate::pixel::Present>>,
    scene: Query<(Entity, &Camera), With<Camera3d>>,
    mut canvases: Query<(Entity, &Canvas, &mut Node, &mut UiTransform, Option<&UiTargetCamera>)>,
    elements: Query<(Entity, &HudView, Option<&Scope>, Has<Under>, Has<Node>, Option<&ChildOf>)>,
    mut spawned: Local<Vec<(Canvas, Entity)>>,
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
    let (layout, transform) = canvas_layout(split_scale(players));
    spawned.clear();
    for (entity, &canvas, mut node, mut ui_transform, target) in &mut canvases {
        if canvas.view >= players {
            commands.entity(entity).despawn();
            continue;
        }
        spawned.push((canvas, entity));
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
    for (entity, view, scope, under, is_node, parent) in &elements {
        // (A part of an element, which goes with it.)
        let parent = parent.map(ChildOf::parent);
        if parent.is_some_and(|p| !canvases.contains(p)) {
            continue;
        }
        let scope = scope.copied().unwrap_or(Scope::Each);
        // (One in the canvas of a view that is gone goes with the canvas.)
        let gone = view.0 >= players;
        if gone && parent.is_some() {
            continue;
        }
        if gone || !scope.allows(players) {
            commands.entity(entity).despawn();
            continue;
        }
        if !is_node || parent.is_some() {
            continue;
        }
        let wanted = Canvas { view: view.0, under };
        let canvas = match spawned.iter().find(|(c, _)| *c == wanted) {
            Some(&(_, canvas)) => canvas,
            None => {
                let mut spawn = commands.spawn((wanted, layout.clone(), transform, Pickable::IGNORE));
                if let Some(camera) = camera(wanted) {
                    spawn.insert(UiTargetCamera(camera));
                }
                let canvas = spawn.id();
                spawned.push((wanted, canvas));
                canvas
            }
        };
        commands.entity(entity).try_insert(ChildOf(canvas));
    }
}

/// Grows [`MinScale`] nodes by `min / split_scale` about their pivot. (From last frame's layout
/// size.)
fn min_scale(drive: Res<Drive>, mut nodes: Query<(&MinScale, &Node, &ComputedNode, &mut UiTransform)>) {
    let split = split_scale(drive.views().len());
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
    hud: HudViews<'w>,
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
        for view in self.hud.missing(self.tops.iter().map(|(_, v, _)| *v)) {
            self.commands
                .spawn((node(view), M::default(), HudView(view), Visibility::Hidden));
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
